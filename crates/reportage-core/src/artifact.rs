use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::result::ExecutionReport;
use crate::run_result::build_run_result_document;

pub const TIMELINE_SCHEMA_VERSION: u32 = 2;

/// Error rejecting an unsafe run id value.
///
/// A run id becomes a single path component under `<artifact-root>/runs/`, so it must not be usable to escape or corrupt that layout.
#[derive(Debug, PartialEq, Eq)]
pub enum RunIdError {
    Empty,
    ContainsPathSeparator(String),
    ReservedSegment(String),
    ContainsControlChar(String),
}

impl std::fmt::Display for RunIdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunIdError::Empty => write!(f, "run id must not be empty"),
            RunIdError::ContainsPathSeparator(id) => {
                write!(f, "run id '{id}' must not contain a path separator")
            }
            RunIdError::ReservedSegment(id) => {
                write!(f, "run id '{id}' must not be '.' or '..'")
            }
            RunIdError::ContainsControlChar(id) => {
                write!(f, "run id '{id}' must not contain control characters")
            }
        }
    }
}

impl std::error::Error for RunIdError {}

/// A validated run id: a single safe path component for `<artifact-root>/runs/<id>`.
///
/// This is an internal development / self-testing affordance (`--debug-run-id`), not a public stable interface.
/// See docs/planning/TBD.md — "Self-test run ID control".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunId(String);

impl RunId {
    pub fn new(raw: impl Into<String>) -> Result<Self, RunIdError> {
        let raw = raw.into();
        if raw.is_empty() {
            return Err(RunIdError::Empty);
        }
        if raw.contains('/') || raw.contains('\\') {
            return Err(RunIdError::ContainsPathSeparator(raw));
        }
        if raw == "." || raw == ".." {
            return Err(RunIdError::ReservedSegment(raw));
        }
        if raw.chars().any(|c| c.is_control()) {
            return Err(RunIdError::ContainsControlChar(raw));
        }
        Ok(Self(raw))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Error constructing an `ArtifactWriter` for a fixed run id.
#[derive(Debug)]
pub enum ArtifactWriterError {
    /// The target run directory already exists.
    /// A fixed run id must not silently overwrite a previous run's artifacts.
    RunDirectoryExists(PathBuf),
}

impl std::fmt::Display for ArtifactWriterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArtifactWriterError::RunDirectoryExists(path) => write!(
                f,
                "run directory '{}' already exists; refusing to overwrite a previous run",
                path.display()
            ),
        }
    }
}

impl std::error::Error for ArtifactWriterError {}

#[derive(Debug)]
pub struct ArtifactWriter {
    run_dir: PathBuf,
}

impl ArtifactWriter {
    pub fn for_run(base_dir: &Path) -> Self {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        ArtifactWriter {
            run_dir: base_dir.join("runs").join(millis.to_string()),
        }
    }

    /// Construct a writer for a fixed, caller-chosen run id.
    ///
    /// Internal development / self-testing affordance behind `--debug-run-id`; not a public stable interface.
    /// Rejects with `RunDirectoryExists` rather than silently overwriting a run directory that already exists.
    pub fn for_fixed_run(base_dir: &Path, run_id: &RunId) -> Result<Self, ArtifactWriterError> {
        let run_dir = base_dir.join("runs").join(run_id.as_str());
        if run_dir.exists() {
            return Err(ArtifactWriterError::RunDirectoryExists(run_dir));
        }
        Ok(ArtifactWriter { run_dir })
    }

    /// The run directory this writer writes into (e.g. `.reportage/runs/<id>`).
    ///
    /// This is the `artifactRoot` that `--format=json` output resolves `artifactRef` values
    /// against. See [`test_id`] / [`action_id`] for the path segments used underneath it.
    pub fn run_dir(&self) -> &Path {
        &self.run_dir
    }

    /// Writes the artifact bundle for `result`: the canonical `result.json` manifest plus captured output and derived timelines.
    /// See [`crate::run_result::build_run_result_document`] and `spec/artifacts/run-result/schema.json`.
    pub fn write(&self, result: &ExecutionReport) -> std::io::Result<()> {
        self.write_with_manifest(result).map(drop)
    }

    /// Writes the bundle and returns the same manifest for console rendering.
    pub fn write_with_manifest(
        &self,
        result: &ExecutionReport,
    ) -> std::io::Result<serde_json::Value> {
        std::fs::create_dir_all(&self.run_dir)?;
        let value = build_run_result_document(result);
        self.write_captured_output(result)?;
        for test in value["tests"].as_array().unwrap() {
            let dir = self.run_dir.join(test["id"].as_str().unwrap());
            std::fs::create_dir_all(&dir)?;
            let timeline = project_timeline(test).ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "inconsistent timeline records",
                )
            })?;
            write_atomic(
                &self.run_dir,
                &dir.join("timeline.json"),
                &serde_json::to_vec_pretty(&timeline)?,
            )?;
        }
        let json =
            serde_json::to_vec_pretty(&value).expect("result JSON serialization should not fail");
        // Write `result.json` last via atomic rename so an external SIGKILL never leaves a half-written
        // manifest or a manifest pointing at evidence files that have not yet been flushed.
        write_atomic(&self.run_dir, &self.run_dir.join("result.json"), &json)?;
        Ok(value)
    }

    /// Writes each action's captured stdout/stderr as raw bytes under
    /// `<run-dir>/<test_id>/<action_id>/{stdout,stderr}.bin`.
    ///
    /// This is the artifact-file side of the "captured stdout/stderr are never inlined" policy: the `result.json` manifest and the `--format=json` document reference these files by relative path (`artifactRef`) instead of embedding raw bytes.
    /// See `crate::run_result` and docs/adr/20260708T130500Z_artifact-run-result-canonical-manifest.md.
    fn write_captured_output(&self, result: &ExecutionReport) -> std::io::Result<()> {
        for (case_index, case) in result.cases.iter().enumerate() {
            for (action_index, action) in case.actions.iter().enumerate() {
                let dir = self
                    .run_dir
                    .join(test_id(case_index))
                    .join(action_id(action_index));
                std::fs::create_dir_all(&dir)?;
                std::fs::write(dir.join("stdout.bin"), &action.result.stdout)?;
                std::fs::write(dir.join("stderr.bin"), &action.result.stderr)?;
                for file in &action.result.coverage {
                    let target = self.run_dir.join(coverage_artifact_ref(
                        &test_id(case_index),
                        &action_id(action_index),
                        &file.path,
                    ));
                    if let Some(parent) = target.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::write(target, &file.bytes)?;
                }
            }
        }
        Ok(())
    }
}

fn write_atomic(temp_dir: &Path, destination: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(temp_dir)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(destination).map_err(|e| e.error)?;
    Ok(())
}

/// Derive the display view solely from one canonical v5 manifest test.
/// No workspace, original file, clock or in-memory execution state is needed.
/// Returns None for missing record collections or an unresolved result.
/// Callers reading untrusted documents should validate the manifest schema first.
pub fn project_timeline(test: &Value) -> Option<Value> {
    let mut actions = test["actions"].as_array()?.iter();
    let mut assertions = test["assertions"].as_array()?.iter().peekable();
    let mut timeline = test["steps"].clone();
    for event in timeline.as_array_mut()? {
        if event["kind"] == "action" {
            if event["status"] == "error" && event.get("actionRef").is_none() {
                continue;
            }
            let action = actions
                .next()
                .filter(|a| a["id"] == event["actionRef"] && a["step"] == event["step"])?;
            event["exitCode"] = action["exitCode"].clone();
            event["stdoutPath"] = action["stdout"]["artifactRef"].clone();
            event["stderrPath"] = action["stderr"]["artifactRef"].clone();
            if let Some(warnings) = action.get("shimEventParseWarnings") {
                event["shimEventParseWarnings"] = warnings.clone();
            }
        } else if event["status"] == "error" {
            continue;
        } else if event["kind"] == "assertion" {
            let sources = event.as_object_mut()?.remove("expectationSources");
            let mut sources = sources
                .as_ref()
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            let mut expectations = Vec::new();
            while let Some(assertion) = assertions.next_if(|a| a["step"] == event["step"]) {
                event["checkpoint"] = assertion["checkpoint"].clone();
                let mut item = project_expectation(&assertion["expectation"], &mut sources);
                item["assertionRef"] = assertion["id"].clone();
                expectations.push(item);
            }
            if expectations.is_empty() {
                // A block of only `ignore` entries: its ignore records name the checkpoint.
                let ignore = test["ignores"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|ignore| ignore["step"] == event["step"])?;
                event["checkpoint"] = ignore["checkpoint"].clone();
            }
            event["expectations"] = Value::Array(expectations);
        }
    }
    let mut doc = json!({
        "schemaVersion": TIMELINE_SCHEMA_VERSION,
        "caseId": test["id"],
        "name": test["name"],
        "path": test["path"],
        "status": test["status"],
        "timeline": timeline,
    });
    if let Some(skip_reason) = test.get("skipReason") {
        doc["skipReason"] = skip_reason.clone();
    }
    Some(doc)
}

fn project_expectation<'a>(node: &Value, sources: &mut impl Iterator<Item = &'a Value>) -> Value {
    let mut item = sources.next().cloned().unwrap_or_else(|| json!({}));
    for key in [
        "kind",
        "operator",
        "status",
        "actualRef",
        "diagnosticRef",
        "path",
    ] {
        if let Some(value) = node.get(key) {
            item[key] = value.clone();
        }
    }
    if let Some(children) = node["children"].as_array() {
        item["children"] = children
            .iter()
            .map(|child| project_expectation(child, sources))
            .collect();
    }
    item
}

/// The document-local id for the case at `case_index` (0-based) within an `ExecutionReport`.
///
/// Shared between artifact file paths (`<run-dir>/<test_id>/...`) and the `--format=json`
/// renderer's `tests[].id`, so a JSON `artifactRef` and the file it names always agree.
pub fn test_id(case_index: usize) -> String {
    format!("test-{}", case_index + 1)
}

/// The document-local id for the action at `action_index` (0-based) within one case.
///
/// See [`test_id`].
pub fn action_id(action_index: usize) -> String {
    format!("action-{}", action_index + 1)
}

/// The run-relative location of one collected coverage file, shared by the writer and the manifest's `artifactRef`.
/// `path` is relative to the action's coverage directory, which the executor guarantees contains no `..` segment.
pub fn coverage_artifact_ref(test_id: &str, action_id: &str, path: &str) -> String {
    format!("{test_id}/{action_id}/coverage/{path}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::{
        ActionRecord, ActionResult, CaseResult, CaseStatus, StepOrigin, StepPhase,
    };
    use tempfile::TempDir;

    fn empty_result() -> ExecutionReport {
        ExecutionReport::default()
    }

    #[test]
    fn run_id_rejects_empty() {
        assert_eq!(RunId::new("").unwrap_err(), RunIdError::Empty);
    }

    #[test]
    fn run_id_rejects_path_separator() {
        assert!(matches!(
            RunId::new("a/b").unwrap_err(),
            RunIdError::ContainsPathSeparator(_)
        ));
        assert!(matches!(
            RunId::new("a\\b").unwrap_err(),
            RunIdError::ContainsPathSeparator(_)
        ));
    }

    #[test]
    fn run_id_rejects_dot_segments() {
        assert!(matches!(
            RunId::new(".").unwrap_err(),
            RunIdError::ReservedSegment(_)
        ));
        assert!(matches!(
            RunId::new("..").unwrap_err(),
            RunIdError::ReservedSegment(_)
        ));
    }

    #[test]
    fn run_id_rejects_control_characters() {
        assert!(matches!(
            RunId::new("a\nb").unwrap_err(),
            RunIdError::ContainsControlChar(_)
        ));
    }

    #[test]
    fn run_id_accepts_ordinary_name() {
        let id = RunId::new("file-assertion-selftest").unwrap();
        assert_eq!(id.as_str(), "file-assertion-selftest");
    }

    #[test]
    fn for_fixed_run_writes_to_named_run_directory() {
        let base = TempDir::new().unwrap();
        let run_id = RunId::new("fixed-run").unwrap();
        let writer = ArtifactWriter::for_fixed_run(base.path(), &run_id).unwrap();
        writer.write(&empty_result()).unwrap();

        assert!(base.path().join("runs/fixed-run/result.json").is_file());
    }

    #[test]
    fn for_fixed_run_rejects_existing_run_directory() {
        let base = TempDir::new().unwrap();
        let run_id = RunId::new("fixed-run").unwrap();
        ArtifactWriter::for_fixed_run(base.path(), &run_id)
            .unwrap()
            .write(&empty_result())
            .unwrap();

        let err = ArtifactWriter::for_fixed_run(base.path(), &run_id).unwrap_err();
        assert!(matches!(err, ArtifactWriterError::RunDirectoryExists(_)));
    }

    #[test]
    fn write_captures_action_stdout_and_stderr_as_artifact_files() {
        let base = TempDir::new().unwrap();
        let run_id = RunId::new("captured-output").unwrap();
        let writer = ArtifactWriter::for_fixed_run(base.path(), &run_id).unwrap();

        let case = CaseResult {
            name: "one action".to_string(),
            source_path: None,
            status: CaseStatus::Pass,
            actions: vec![ActionRecord {
                origin: StepOrigin::new(StepPhase::Case, 0),
                result: ActionResult::completed_for_test(
                    "echo hello",
                    Some(0),
                    b"hello\n".to_vec(),
                    b"".to_vec(),
                ),
            }],
            assertion_blocks: vec![],
            steps: vec![],
            side_effects_executed: 0,
        };
        writer
            .write(&ExecutionReport {
                cases: vec![case],
                ..ExecutionReport::default()
            })
            .unwrap();

        let action_dir = writer.run_dir().join(test_id(0)).join(action_id(0));
        assert_eq!(
            std::fs::read(action_dir.join("stdout.bin")).unwrap(),
            b"hello\n"
        );
        assert_eq!(std::fs::read(action_dir.join("stderr.bin")).unwrap(), b"");
    }
}
