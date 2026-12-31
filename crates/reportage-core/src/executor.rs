use std::path::{Path, PathBuf};
use std::process::Command;

use crate::result::{ActionResult, CoverageCollection, CoverageCollectionState, CoverageFile};
use crate::shim_event::{SHIM_EVENT_DIR_VAR, collect_from_dir};
use crate::supervision::{CleanupStatus, SupervisionContext, spawn_and_supervise};

/// Environment variable naming the action-scoped directory where coverage adapters write raw files.
/// See docs/reference/execution-model.md — Coverage directory.
pub const COVERAGE_DIR_VAR: &str = "REPORTAGE_COVERAGE_DIR";

#[derive(Debug)]
pub struct ExecutionError {
    pub message: String,
    /// Preserved when the action shell actually spawned and produced observable evidence
    /// before a post-execution step (such as coverage collection) failed.
    pub action_result: Option<Box<ActionResult>>,
}

impl ExecutionError {
    fn pre_spawn(message: String) -> Self {
        Self {
            message,
            action_result: None,
        }
    }
}

impl std::fmt::Display for ExecutionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for ExecutionError {}

/// Execution environment for action steps.
///
/// Owns PATH construction logic for action execution.
/// PATH prefixes are prepended before the inherited process PATH.
///
/// See docs/reference/execution-model.md for the general shim injection model.
#[derive(Debug, Clone, Default)]
pub struct ExecutionEnvironment {
    /// Directories prepended to PATH before each action shell invocation.
    ///
    /// Multiple prefixes are prepended in the provided order.
    /// For example, `[A, B]` produces `PATH=A:B:<inherited PATH>`.
    pub path_prefixes: Vec<PathBuf>,
    /// Whether each action gets a fresh coverage directory whose files are recorded.
    pub coverage: CoverageCollection,
    /// Timeout, cancellation, and process-group supervision state for action execution.
    pub supervision: SupervisionContext,
}

impl ExecutionEnvironment {
    pub fn with_path_prefixes(prefixes: Vec<PathBuf>) -> Self {
        Self {
            path_prefixes: prefixes,
            coverage: CoverageCollection::default(),
            supervision: SupervisionContext::default(),
        }
    }

    /// Returns the PATH string to set on the action shell, or `None` when no override is needed.
    ///
    /// `None` means "no prefixes configured — let the shell inherit PATH from the current process without modification".
    /// It is a control signal, not an empty path value.
    fn effective_path(&self) -> Option<String> {
        if self.path_prefixes.is_empty() {
            return None;
        }
        Some(self.build_path_string(std::env::var("PATH").ok().as_deref()))
    }

    /// Build the PATH string by prepending `path_prefixes` before `inherited`.
    ///
    /// Only called when `path_prefixes` is non-empty.
    /// Exposed for testing so tests can verify path construction without relying on the process PATH.
    pub(crate) fn build_path_string(&self, inherited: Option<&str>) -> String {
        let mut parts: Vec<String> = self
            .path_prefixes
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        match inherited {
            Some(base) if !base.is_empty() => parts.push(base.to_string()),
            _ => {}
        }
        parts.join(":")
    }
}

pub fn execute_action(
    command: &str,
    env: &ExecutionEnvironment,
    workspace_root: &Path,
) -> Result<ActionResult, ExecutionError> {
    // Create a fresh, action-scoped event directory so shim events from this action are isolated from events produced by any other action.
    // See docs/reference/shim-event-protocol.md.
    let event_dir = tempfile::TempDir::new().map_err(|e| {
        ExecutionError::pre_spawn(format!(
            "failed to create shim event directory for action '{command}': {e}"
        ))
    })?;

    // Coverage uses the same action-scoped lifecycle, so a file is attributed to exactly the action whose processes wrote it.
    let coverage_dir = match env.coverage {
        CoverageCollection::Enabled => Some(tempfile::TempDir::new().map_err(|e| {
            ExecutionError::pre_spawn(format!(
                "failed to create coverage directory for action '{command}': {e}"
            ))
        })?),
        CoverageCollection::Disabled => None,
    };

    // Shell semantics are delegated to `sh -c` rather than parsed by the runner.
    // See ADR 20260627T100500Z_use-posix-shell-and-path-shims for the rationale.
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(command);

    // Run in the concrete case's isolated workspace. A `cd` performed inside
    // the action's own shell never escapes this for the *next* action or
    // for file expectations, because each action spawns a fresh child shell.
    // See docs/reference/execution-model.md — Workspace lifecycle.
    cmd.current_dir(workspace_root);

    // Prepend runner-owned PATH prefixes so the action shell resolves commands through shims before falling through to the inherited PATH.
    // Shell selection remains separate: `sh` is chosen before the shim PATH applies.
    if let Some(path) = env.effective_path() {
        cmd.env("PATH", path);
    }

    // Expose the event directory so protocol-compliant shims can write invocation events before exec-ing their target.
    // The runner reads these events after the action completes; the shim must not write post-execution data because POSIX exec replaces the shim process.
    cmd.env(SHIM_EVENT_DIR_VAR, event_dir.path());

    // When collection is off, remove the variable so a value inherited from an enclosing run cannot attribute this action's coverage elsewhere.
    match &coverage_dir {
        Some(dir) => cmd.env(COVERAGE_DIR_VAR, dir.path()),
        None => cmd.env_remove(COVERAGE_DIR_VAR),
    };

    let output = spawn_and_supervise(cmd, &env.supervision).map_err(|e| {
        ExecutionError::pre_spawn(format!("failed to spawn shell for action '{command}': {e}"))
    })?;

    // Collect shim invocation events written by protocol-compliant shims.
    // Malformed event files are returned as warnings, not hard errors, so they do not silently corrupt the action result.
    let (shim_invocations, shim_event_parse_warnings) = collect_from_dir(event_dir.path());

    let (coverage, coverage_collection, coverage_error) = match &coverage_dir {
        None => (Vec::new(), CoverageCollectionState::Disabled, None),
        Some(_) if output.termination.cleanup == CleanupStatus::Unreaped => {
            (Vec::new(), CoverageCollectionState::Uncollected, None)
        }
        Some(dir) => {
            let (files, first_err) = collect_coverage_best_effort(dir.path());
            let state = classify_coverage_collection(
                output.termination.reason.is_interrupted(),
                first_err.is_some(),
                !files.is_empty(),
            );
            (files, state, first_err)
        }
    };

    let result = ActionResult {
        command: command.to_string(),
        exit_code: output.exit_code,
        // Raw bytes, not decoded text — see result::ActionResult and the raw byte semantics ADR.
        stdout: output.stdout,
        stderr: output.stderr,
        shim_invocations,
        shim_event_parse_warnings,
        coverage,
        coverage_collection,
        termination: output.termination,
    };

    // For normal completions and spontaneous signal exits, an unreadable coverage file remains a
    // hard runtime error while still preserving the spawned action's captured evidence.
    if let Some(err) = coverage_error
        && !result.termination.reason.is_interrupted()
    {
        return Err(ExecutionError {
            message: format!("failed to collect coverage files for action '{command}': {err}"),
            action_result: Some(Box::new(result)),
        });
    }

    Ok(result)
}

fn classify_coverage_collection(
    interrupted: bool,
    had_error: bool,
    has_files: bool,
) -> CoverageCollectionState {
    if interrupted {
        if had_error && !has_files {
            CoverageCollectionState::Uncollected
        } else {
            CoverageCollectionState::Partial
        }
    } else if had_error {
        if has_files {
            CoverageCollectionState::Partial
        } else {
            CoverageCollectionState::Uncollected
        }
    } else {
        CoverageCollectionState::Complete
    }
}

/// Reads every regular file under `dir`, recursively, sorted by relative path, while keeping
/// readable files when another entry fails to read.
///
/// Symlinks are skipped rather than followed, because following one could copy an arbitrary file into the artifact bundle.
/// A non-UTF-8 name is reported as an error because the manifest's `artifactRef` must name the stored file exactly.
fn collect_coverage_best_effort(dir: &Path) -> (Vec<CoverageFile>, Option<std::io::Error>) {
    let mut files = Vec::new();
    let mut first_error: Option<std::io::Error> = None;
    let mut record_error = |err: std::io::Error| {
        if first_error.is_none() {
            first_error = Some(err);
        }
    };
    let mut pending = vec![(dir.to_path_buf(), String::new())];
    while let Some((current, prefix)) = pending.pop() {
        let entries = match std::fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(err) => {
                record_error(err);
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    record_error(err);
                    continue;
                }
            };
            let name = match entry.file_name().into_string() {
                Ok(name) => name,
                Err(raw) => {
                    record_error(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("coverage file name {raw:?} is not valid UTF-8"),
                    ));
                    continue;
                }
            };
            let path = format!("{prefix}{name}");
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(err) => {
                    record_error(err);
                    continue;
                }
            };
            if file_type.is_dir() {
                pending.push((entry.path(), format!("{path}/")));
            } else if file_type.is_file() {
                match std::fs::read(entry.path()) {
                    Ok(bytes) => files.push(CoverageFile { path, bytes }),
                    Err(err) => record_error(err),
                }
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    (files, first_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_env() -> ExecutionEnvironment {
        ExecutionEnvironment::default()
    }

    fn tmp_workspace() -> tempfile::TempDir {
        tempfile::TempDir::new().unwrap()
    }

    // --- existing behaviour (no prefix) ---

    #[test]
    fn true_exits_zero() {
        let out = execute_action("true", &default_env(), tmp_workspace().path()).unwrap();
        assert_eq!(out.exit_code, Some(0));
    }

    #[test]
    fn false_exits_one() {
        let out = execute_action("false", &default_env(), tmp_workspace().path()).unwrap();
        assert_eq!(out.exit_code, Some(1));
    }

    #[test]
    fn stdout_is_captured() {
        let out = execute_action("echo hello", &default_env(), tmp_workspace().path()).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hello");
    }

    #[test]
    fn stderr_is_captured() {
        let out = execute_action("echo error >&2", &default_env(), tmp_workspace().path()).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stderr).trim(), "error");
    }

    #[test]
    fn non_utf8_stdout_is_captured_as_raw_bytes_without_lossy_substitution() {
        // 0xff is never valid UTF-8 in any position. If capture still went through
        // String::from_utf8_lossy, this byte would be replaced with U+FFFD (which encodes as
        // 0xEF 0xBF 0xBD) before the assertion ever saw it.
        let out =
            execute_action("printf 'ok\\377'", &default_env(), tmp_workspace().path()).unwrap();
        assert_eq!(out.stdout, vec![b'o', b'k', 0xff]);
    }

    // --- effective_path: None/Some decision ---

    #[test]
    fn no_prefix_does_not_override_path() {
        // None means "no override needed — inherit PATH from the current process".
        let env = ExecutionEnvironment::default();
        assert!(env.effective_path().is_none());
    }

    #[test]
    fn with_prefix_effective_path_returns_some() {
        let env = ExecutionEnvironment::with_path_prefixes(vec![PathBuf::from("/a")]);
        assert!(env.effective_path().is_some());
    }

    // --- build_path_string: PATH string construction (always called with prefixes present) ---

    #[test]
    fn single_prefix_prepended_before_base() {
        let env = ExecutionEnvironment::with_path_prefixes(vec![PathBuf::from("/a")]);
        assert_eq!(env.build_path_string(Some("/usr/bin")), "/a:/usr/bin");
    }

    #[test]
    fn multiple_prefixes_preserve_given_order() {
        let env = ExecutionEnvironment::with_path_prefixes(vec![
            PathBuf::from("/first"),
            PathBuf::from("/second"),
        ]);
        assert_eq!(
            env.build_path_string(Some("/usr/bin")),
            "/first:/second:/usr/bin"
        );
    }

    #[test]
    fn absent_inherited_path_produces_prefixes_only() {
        let env = ExecutionEnvironment::with_path_prefixes(vec![PathBuf::from("/a")]);
        assert_eq!(env.build_path_string(None), "/a");
    }

    #[test]
    fn empty_inherited_path_produces_prefixes_only() {
        let env = ExecutionEnvironment::with_path_prefixes(vec![PathBuf::from("/a")]);
        assert_eq!(env.build_path_string(Some("")), "/a");
    }

    // --- PATH prefix integration through execute_action ---

    #[test]
    #[cfg(unix)]
    fn command_in_path_prefix_is_found() {
        use std::os::unix::fs::PermissionsExt;
        use tempfile::TempDir;

        let dir = TempDir::new().unwrap();
        let cmd_path = dir.path().join("reportage-test-custom-cmd");
        std::fs::write(&cmd_path, "#!/bin/sh\necho found-via-prefix\n").unwrap();
        std::fs::set_permissions(&cmd_path, std::fs::Permissions::from_mode(0o755)).unwrap();

        let env = ExecutionEnvironment::with_path_prefixes(vec![dir.path().to_path_buf()]);
        let out =
            execute_action("reportage-test-custom-cmd", &env, tmp_workspace().path()).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "found-via-prefix"
        );
    }

    #[test]
    #[cfg(unix)]
    fn multiple_path_prefixes_first_wins() {
        use std::os::unix::fs::PermissionsExt;
        use tempfile::TempDir;

        let dir_a = TempDir::new().unwrap();
        let dir_b = TempDir::new().unwrap();

        for (dir, label) in [(&dir_a, "from-a"), (&dir_b, "from-b")] {
            let cmd = dir.path().join("reportage-test-precedence-cmd");
            std::fs::write(&cmd, format!("#!/bin/sh\necho {label}\n")).unwrap();
            std::fs::set_permissions(&cmd, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        // dir_a is first, so it should shadow dir_b.
        let env = ExecutionEnvironment::with_path_prefixes(vec![
            dir_a.path().to_path_buf(),
            dir_b.path().to_path_buf(),
        ]);
        let out = execute_action(
            "reportage-test-precedence-cmd",
            &env,
            tmp_workspace().path(),
        )
        .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "from-a");
    }

    #[test]
    fn no_prefix_preserves_existing_behaviour() {
        let env = ExecutionEnvironment::default();
        let out = execute_action("true", &env, tmp_workspace().path()).unwrap();
        assert_eq!(out.exit_code, Some(0));
    }

    // --- shim invocation event collection ---

    #[test]
    fn non_shim_action_has_no_shim_invocations() {
        let out = execute_action("true", &default_env(), tmp_workspace().path()).unwrap();
        assert!(
            out.shim_invocations.is_empty(),
            "plain action must not produce shim invocations"
        );
        assert!(out.shim_event_parse_warnings.is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn shim_invocation_is_recorded_in_action_result() {
        use crate::shim::{CommandName, CommandShim, ExecutableInvocation};
        use tempfile::TempDir;

        let shim_dir = TempDir::new().unwrap();
        let name = CommandName::new("reportage-test-shim-cmd").unwrap();
        let true_path = PathBuf::from(
            String::from_utf8_lossy(
                &std::process::Command::new("which")
                    .arg("true")
                    .output()
                    .unwrap()
                    .stdout,
            )
            .trim()
            .to_string(),
        );
        let invocation = ExecutableInvocation::new(true_path.clone(), vec![]).unwrap();
        let shim = CommandShim::new(name, invocation);
        shim.materialize(shim_dir.path()).unwrap();

        let env = ExecutionEnvironment::with_path_prefixes(vec![shim_dir.path().to_path_buf()]);
        let out = execute_action("reportage-test-shim-cmd", &env, tmp_workspace().path()).unwrap();

        assert_eq!(out.exit_code, Some(0));
        assert_eq!(out.shim_invocations.len(), 1, "one shim event expected");
        assert_eq!(
            out.shim_invocations[0].command_name,
            "reportage-test-shim-cmd"
        );
        assert_eq!(out.shim_invocations[0].target.program, true_path);
        assert!(out.shim_event_parse_warnings.is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn events_from_one_action_are_not_attached_to_another_action() {
        use crate::shim::{CommandName, CommandShim, ExecutableInvocation};
        use tempfile::TempDir;

        let shim_dir = TempDir::new().unwrap();
        let name = CommandName::new("reportage-test-isolation-cmd").unwrap();
        let true_path = PathBuf::from(
            String::from_utf8_lossy(
                &std::process::Command::new("which")
                    .arg("true")
                    .output()
                    .unwrap()
                    .stdout,
            )
            .trim()
            .to_string(),
        );
        let invocation = ExecutableInvocation::new(true_path, vec![]).unwrap();
        let shim = CommandShim::new(name, invocation);
        shim.materialize(shim_dir.path()).unwrap();

        let env = ExecutionEnvironment::with_path_prefixes(vec![shim_dir.path().to_path_buf()]);

        // First action: invokes the shim.
        let first =
            execute_action("reportage-test-isolation-cmd", &env, tmp_workspace().path()).unwrap();
        assert_eq!(first.shim_invocations.len(), 1);

        // Second action: does not invoke the shim — must not see the first action's events.
        let second = execute_action("true", &env, tmp_workspace().path()).unwrap();
        assert!(
            second.shim_invocations.is_empty(),
            "second action must not inherit events from the first"
        );
    }

    #[test]
    #[cfg(unix)]
    fn multiple_shim_invocations_in_one_action_are_all_collected() {
        use crate::shim::{CommandName, CommandShim, ExecutableInvocation};
        use tempfile::TempDir;

        let shim_dir = TempDir::new().unwrap();
        let true_path = PathBuf::from(
            String::from_utf8_lossy(
                &std::process::Command::new("which")
                    .arg("true")
                    .output()
                    .unwrap()
                    .stdout,
            )
            .trim()
            .to_string(),
        );

        // Materialize two distinct shims in the same directory.
        for cmd_name in ["reportage-test-multi-a", "reportage-test-multi-b"] {
            let name = CommandName::new(cmd_name).unwrap();
            let invocation = ExecutableInvocation::new(true_path.clone(), vec![]).unwrap();
            CommandShim::new(name, invocation)
                .materialize(shim_dir.path())
                .unwrap();
        }

        let env = ExecutionEnvironment::with_path_prefixes(vec![shim_dir.path().to_path_buf()]);
        // Invoke both shims in a single action.
        let out = execute_action(
            "reportage-test-multi-a && reportage-test-multi-b",
            &env,
            tmp_workspace().path(),
        )
        .unwrap();

        assert_eq!(
            out.shim_invocations.len(),
            2,
            "both shim invocations must be collected"
        );
    }

    #[test]
    fn malformed_event_file_produces_warning_not_error() {
        use tempfile::TempDir;

        let event_dir = TempDir::new().unwrap();
        std::fs::write(event_dir.path().join("bad.json"), "not valid json").unwrap();

        // Run an action that will see the pre-existing malformed event file.
        // We inject it by using a custom action that writes the bad file to the event dir directly — but since execute_action creates a fresh dir per action, we test collect_from_dir indirectly via the shim_event module.
        // Here we test that the runner handles parse failures gracefully.
        let (events, warnings) = crate::shim_event::collect_from_dir(event_dir.path());
        assert!(events.is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("malformed shim event file"));
    }

    // --- coverage directory ---

    fn coverage_paths(result: &ActionResult) -> Vec<&str> {
        result.coverage.iter().map(|f| f.path.as_str()).collect()
    }

    #[test]
    #[cfg(unix)]
    fn regular_files_in_the_coverage_directory_are_collected_in_path_order_without_symlinks() {
        let out = execute_action(
            "cd \"$REPORTAGE_COVERAGE_DIR\" && mkdir sub && printf b > sub/b && printf a > z && ln -s z link",
            &default_env(),
            tmp_workspace().path(),
        )
        .unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert_eq!(coverage_paths(&out), vec!["sub/b", "z"]);
        assert_eq!(out.coverage[1].bytes, b"a");
    }

    #[test]
    fn every_action_starts_with_an_empty_coverage_directory() {
        let env = default_env();
        let workspace = tmp_workspace();
        let first = execute_action(
            "printf x > \"$REPORTAGE_COVERAGE_DIR/first\"",
            &env,
            workspace.path(),
        )
        .unwrap();
        assert_eq!(coverage_paths(&first), vec!["first"]);
        let second =
            execute_action("ls -A \"$REPORTAGE_COVERAGE_DIR\"", &env, workspace.path()).unwrap();
        assert_eq!(second.exit_code, Some(0));
        assert!(second.stdout.is_empty());
        assert!(second.coverage.is_empty());
    }

    #[test]
    fn disabled_collection_provides_no_coverage_directory() {
        let env = ExecutionEnvironment {
            coverage: CoverageCollection::Disabled,
            ..default_env()
        };
        let out = execute_action(
            "test -z \"${REPORTAGE_COVERAGE_DIR+set}\"",
            &env,
            tmp_workspace().path(),
        )
        .unwrap();
        assert_eq!(out.exit_code, Some(0), "the variable must be unset");
        assert!(out.coverage.is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn an_unreadable_coverage_file_is_an_execution_error_not_a_silent_gap() {
        // Root can read a mode-000 file, so the premise only holds for an unprivileged user.
        let uid = std::process::Command::new("id").arg("-u").output().unwrap();
        if uid.stdout.trim_ascii() == b"0" {
            return;
        }
        let err = execute_action(
            "printf 'kept-out'; printf x > \"$REPORTAGE_COVERAGE_DIR/ok\" && printf y > \"$REPORTAGE_COVERAGE_DIR/locked\" && chmod 000 \"$REPORTAGE_COVERAGE_DIR/locked\"",
            &default_env(),
            tmp_workspace().path(),
        )
        .unwrap_err();
        assert!(
            err.message.contains("failed to collect coverage files"),
            "{}",
            err.message
        );
        let preserved = err
            .action_result
            .expect("spawned action evidence must survive coverage error");
        assert_eq!(preserved.stdout, b"kept-out");
        assert_eq!(preserved.exit_code, Some(0));
        assert_eq!(
            preserved.coverage_collection,
            CoverageCollectionState::Partial
        );
        assert_eq!(coverage_paths(&preserved), vec!["ok"]);
    }

    #[test]
    #[cfg(unix)]
    fn interrupted_action_keeps_readable_coverage_files_when_another_file_is_unreadable() {
        let uid = std::process::Command::new("id").arg("-u").output().unwrap();
        if uid.stdout.trim_ascii() == b"0" {
            return;
        }
        let mut env = default_env();
        env.supervision.timeouts.action = Some(std::time::Duration::from_millis(120));
        let out = execute_action(
            "printf ok > \"$REPORTAGE_COVERAGE_DIR/good\" && printf bad > \"$REPORTAGE_COVERAGE_DIR/locked\" && chmod 000 \"$REPORTAGE_COVERAGE_DIR/locked\"; sleep 5",
            &env,
            tmp_workspace().path(),
        )
        .unwrap();
        assert_eq!(out.coverage_collection, CoverageCollectionState::Partial);
        assert_eq!(coverage_paths(&out), vec!["good"]);
    }

    #[test]
    fn coverage_collection_classification_table() {
        assert_eq!(
            classify_coverage_collection(false, false, false),
            CoverageCollectionState::Complete
        );
        assert_eq!(
            classify_coverage_collection(false, true, true),
            CoverageCollectionState::Partial
        );
        assert_eq!(
            classify_coverage_collection(false, true, false),
            CoverageCollectionState::Uncollected
        );
        assert_eq!(
            classify_coverage_collection(true, false, false),
            CoverageCollectionState::Partial
        );
        assert_eq!(
            classify_coverage_collection(true, true, true),
            CoverageCollectionState::Partial
        );
        assert_eq!(
            classify_coverage_collection(true, true, false),
            CoverageCollectionState::Uncollected
        );
    }
}
