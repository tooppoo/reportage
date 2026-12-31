//! `reportage evidence`: prints what can be derived from the evidence records of a saved run.
//!
//! Graph and usage read only `<run-directory>/result.json`. Verification additionally reads
//! the canonical raw evidence files through its own constrained file-access boundary.
//! Output contracts live under `spec/output/evidence-*/`.

mod manifest;
mod usage_text;
pub mod verify;
mod verify_domain;
mod verify_files;

use std::collections::HashSet;
use std::path::Path;

use reportage_core::evidence_graph::project_evidence_graph;
use reportage_core::evidence_usage::analyze_evidence_usage;
use reportage_core::run_result::RUN_RESULT_SCHEMA_VERSION;
use serde_json::{Value, json};

/// What to print about a run. Every view accepts and refuses the same manifests.
#[derive(Debug, Clone, Copy)]
pub enum View {
    /// A JSON document that holds one item per case.
    Json(Derived),
    /// The usage findings worth a person's attention.
    UsageText,
}

/// What a JSON document holds for each case.
#[derive(Debug, Clone, Copy)]
pub enum Derived {
    /// The evidence dependency map.
    Graph,
    /// Which observations the case's expectations verified.
    Usage,
}

impl Derived {
    /// Version of the stdout document, independent of the version of what it holds per case and
    /// of the manifest's.
    fn output_schema_version(self) -> u32 {
        match self {
            Derived::Graph => 2,
            Derived::Usage => 3,
        }
    }

    /// Member of the stdout document that lists the derived cases.
    fn list_name(self) -> &'static str {
        match self {
            Derived::Graph => "graphs",
            Derived::Usage => "cases",
        }
    }
}

/// Builds what `view` prints for the run saved in `run_dir`, or explains why it cannot be used.
pub fn inspect_run(run_dir: &Path, view: View, case: Option<&str>) -> Result<String, String> {
    let path = run_dir.join("result.json");
    read_manifest(&path)
        .and_then(|text| match view {
            View::Json(derived) => Ok(format!("{:#}", document(&text, derived, case)?)),
            View::UsageText => usage_text::render(&text, case),
        })
        .map_err(|reason| format!("{}: {reason}", path.display()))
}

fn read_manifest(path: &Path) -> Result<Vec<u8>, String> {
    // Reportage writes a regular file. Anything else could redirect the read or never end.
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|e| format!("cannot read the run manifest: {e}; pass a run directory such as .reportage/runs/<run-id>"))?;
    if !metadata.is_file() {
        return Err("the run manifest is not a regular file".to_owned());
    }
    std::fs::read(path).map_err(|e| format!("cannot read the run manifest: {e}"))
}

fn document(text: &[u8], derived: Derived, case: Option<&str>) -> Result<Value, String> {
    let manifest = parse_manifest(text)?;
    let list = checked_cases(&manifest, case, |test, graph| match derived {
        Derived::Graph => Some(graph),
        Derived::Usage => analyze_evidence_usage(test).map(|usage| json!(usage)),
    })?;
    Ok(json!({
        "schemaVersion": derived.output_schema_version(),
        "run": {
            "status": manifest["status"],
            "processExitCode": manifest["processExitCode"],
            "noop": manifest["noop"],
        },
        derived.list_name(): list,
    }))
}

/// Applies `derive` to each test and its graph, checking every case even when `case` selects one.
fn checked_cases<T>(
    manifest: &Value,
    case: Option<&str>,
    derive: impl Fn(&Value, Value) -> Option<T>,
) -> Result<Vec<T>, String> {
    let diagnostics: HashSet<&Value> = items(&manifest["diagnostics"]).map(|d| &d["id"]).collect();
    let mut case_ids = Vec::new();
    let mut derived = Vec::new();
    for test in items(&manifest["tests"]) {
        let id = test["id"].as_str().unwrap_or_default();
        if case_ids.contains(&id) {
            return Err(format!("two cases share the id {id:?}"));
        }
        case_ids.push(id);

        let disagreement = || format!("the records of case {id:?} do not agree with each other");
        let graph = project_evidence_graph(test)
            .filter(|graph| covers_every_record(graph, test))
            .ok_or_else(disagreement)?;
        for node in items(&graph["nodes"]) {
            match node.get("diagnosticRef") {
                Some(reference) if !diagnostics.contains(reference) => {
                    return Err(format!(
                        "case {id:?} refers to the diagnostic {reference}, which the manifest does not contain"
                    ));
                }
                None if matches!(
                    node["status"].as_str(),
                    Some("error" | "timed_out" | "cancelled")
                ) =>
                {
                    return Err(format!(
                        "case {id:?} has a step that ended in an error without naming a diagnostic"
                    ));
                }
                _ => {}
            }
        }
        for action in items(&test["actions"]) {
            if let Some(reference) = action["termination"].get("diagnosticRef")
                && !diagnostics.contains(&reference)
            {
                return Err(format!(
                    "case {id:?} refers to the diagnostic {reference}, which the manifest does not contain"
                ));
            }
        }
        let item = derive(test, graph).ok_or_else(disagreement)?;
        if case.is_none_or(|selected| selected == id) {
            derived.push(item);
        }
    }

    if let (Some(selected), true) = (case, derived.is_empty()) {
        let recorded = match case_ids.as_slice() {
            [] => "no cases".to_owned(),
            [only] => format!("only {only:?}"),
            [first, .., last] => format!("{} cases, {first:?} to {last:?}", case_ids.len()),
        };
        return Err(format!(
            "no case has the id {selected:?}; the run recorded {recorded}"
        ));
    }

    Ok(derived)
}

/// Parses `text` and checks it against the contract. Messages give positions, never values,
/// because a manifest can hold captured output.
fn parse_manifest(text: &[u8]) -> Result<Value, String> {
    let manifest: Value = serde_json::from_slice(text)
        .map_err(|e| format!("the run manifest is not valid JSON: {e}"))?;
    check_manifest_shape(text, &manifest)?;
    Ok(manifest)
}

fn check_manifest_shape(text: &[u8], manifest: &Value) -> Result<(), String> {
    let version = manifest.get("schemaVersion").and_then(Value::as_u64);
    if version != Some(RUN_RESULT_SCHEMA_VERSION.into()) {
        let found = version.map_or("no usable schemaVersion".to_owned(), |v| {
            format!("schemaVersion {v}")
        });
        return Err(format!(
            "the run manifest has {found}; this reportage supports only {RUN_RESULT_SCHEMA_VERSION}"
        ));
    }

    // The projection reads the untyped value, so the typed one only proves the shape.
    serde_json::from_slice::<manifest::RunResultDocument>(text).map_err(|e| {
        format!(
            "the run manifest violates the schemaVersion {RUN_RESULT_SCHEMA_VERSION} contract near line {}, column {}",
            e.line(),
            e.column()
        )
    })?;
    if !items(&manifest["tests"]).all(|test| kinds_are_text(&test["assertions"])) {
        return Err(format!(
            "the run manifest violates the schemaVersion {RUN_RESULT_SCHEMA_VERSION} contract: an expectation has a kind that is not text"
        ));
    }
    Ok(())
}

/// Inside a tagged enum, serde also accepts a variant's position as its tag, so `"kind": 0` passes
/// the typed model. The projection would then skip relations it cannot recognize.
fn kinds_are_text(value: &Value) -> bool {
    match value {
        Value::Object(members) => members
            .iter()
            .all(|(key, member)| (key != "kind" || member.is_string()) && kinds_are_text(member)),
        Value::Array(elements) => elements.iter().all(kinds_are_text),
        _ => true,
    }
}

/// The projection follows `steps`, so a result no step accounts for would otherwise vanish silently.
fn covers_every_record(graph: &Value, test: &Value) -> bool {
    let nodes: HashSet<&Value> = items(&graph["nodes"]).map(|node| &node["id"]).collect();
    items(&test["actions"])
        .chain(items(&test["assertions"]))
        .all(|record| nodes.contains(&record["id"]))
}

fn items(array: &Value) -> impl Iterator<Item = &Value> {
    array.as_array().into_iter().flatten()
}

#[cfg(test)]
mod tests;
