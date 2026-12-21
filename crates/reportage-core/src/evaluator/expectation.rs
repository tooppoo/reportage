use std::collections::HashMap;
use std::path::Path;

use super::bytes::evaluate_bytes_expectation;
use super::text::evaluate_text_expectation;
use super::{Checkpoint, observation};
use crate::diagnostic::DiagnosticCode;
use crate::model::{
    Binding, DirExpectation, DirMatcher, Expectation, FileExpectation, FileMatcher,
    LogicalOperator, OutputMatcher, RepresentationExpectation, Subject,
};
use crate::result::{
    ContentsEqualsComparison, ContentsEqualsObservation, DirContainsObservation,
    DirExistsObservation, ExpectationKind, ExpectationResult, FileExistsObservation,
};
use crate::semantic::{
    SemanticError, validate_dir_entry_name, validate_dir_path, validate_file_path,
};

/// An expected value could not be resolved: not a subject-under-test
/// failure but a problem with the test definition itself (a missing / non-regular / unreadable
/// expected `WorkspacePath`, or any `FixtureReference` resolution failure). Surfaces as
/// `CaseStatus::ScriptError` (exit code 2), never as an assertion failure. See
/// docs/reference/semantics.md — `bytes equals` comparison semantics.
#[derive(Debug)]
pub struct ExpectedContentsError {
    pub message: String,
    pub diagnostic_code: DiagnosticCode,
}

/// Validates every `file` / `dir` subject path (and `dir` `contains` entry name) reachable from
/// `expectation`, recursing into `not` / `all` / `any` children.
///
/// A logical composition combines assertion *outcomes*; it must never let an invalid path or
/// entry name bypass semantic validation just because it is nested inside `not { ... }` — that
/// would let a path escape the case workspace sandbox (e.g. `not { dir <"../../etc"> exists }`)
/// while merely looking like an ordinary assertion failure.
/// See docs/adr/20260704T112155Z_subject-first-file-assertion-syntax.md and
/// docs/adr/20260706T000000Z_subject-first-directory-assertion-syntax.md.
pub(super) fn validate_expectation_paths(expectation: &Expectation) -> Result<(), SemanticError> {
    match expectation {
        Expectation::Represented(represented) => match &represented.subject {
            Subject::File(path) => validate_file_path(path),
            Subject::Stdout | Subject::Stderr => Ok(()),
        },
        Expectation::File(file_exp) => validate_file_path(&file_exp.path),
        Expectation::Dir(dir_exp) => {
            validate_dir_path(&dir_exp.path)?;
            if let DirMatcher::Contains(name) = &dir_exp.matcher {
                validate_dir_entry_name(name)?;
            }
            Ok(())
        }
        Expectation::Logical(l) => {
            for child in l.children() {
                validate_expectation_paths(child)?;
            }
            Ok(())
        }
        Expectation::Exit(_) | Expectation::Stdout(_) | Expectation::Stderr(_) => Ok(()),
        _ => unreachable!("expectation variant not implemented in v0 parser"),
    }
}

/// Evaluate one expectation against the current checkpoint.
///
/// This is the checkpoint-level semantic evaluator used by normal case execution.
/// Semantic conformance tests call the same entry point with static JSON checkpoint fixtures so those specs validate the production evaluator behavior without running an external command.
///
/// Returns `Err` only when an expected value fails to resolve — a
/// test-definition problem, not an assertion outcome. See `evaluate_case`'s caller, which turns
/// that into `CaseStatus::ScriptError` and aborts the case, exactly like the path-policy checks
/// that run before this function is ever called.
pub fn evaluate_expectation_at_checkpoint(
    expectation: &Expectation,
    checkpoint: &Checkpoint,
) -> Result<ExpectationResult, ExpectedContentsError> {
    evaluate_expectation_with_bindings(expectation, checkpoint, &HashMap::new())
}

pub(super) fn evaluate_expectation_with_bindings(
    expectation: &Expectation,
    checkpoint: &Checkpoint,
    bindings: &HashMap<String, Binding>,
) -> Result<ExpectationResult, ExpectedContentsError> {
    match expectation {
        Expectation::Represented(exp) => match &exp.expectation {
            RepresentationExpectation::Text(operation) => {
                evaluate_text_expectation(&exp.subject, operation, checkpoint, bindings)
            }
            RepresentationExpectation::Bytes(operation) => {
                evaluate_bytes_expectation(&exp.subject, operation, checkpoint)
            }
        },
        Expectation::Exit(exp) => {
            let actual = checkpoint
                .last_action
                .as_ref()
                .map(|a| a.exit_code)
                .unwrap_or(-1);
            let passed = actual == exp.expected as i32;
            Ok(ExpectationResult {
                kind: ExpectationKind::Exit {
                    expected: exp.expected,
                    actual,
                },
                passed,
            })
        }
        Expectation::Stdout(exp) => {
            let actual = observation::observe_stdout(checkpoint);
            match &exp.matcher {
                OutputMatcher::Empty => {
                    let passed = actual.is_empty();
                    Ok(ExpectationResult {
                        kind: ExpectationKind::StdoutEmpty { actual },
                        passed,
                    })
                }
                _ => unreachable!("output matcher variant not implemented in v0 evaluator"),
            }
        }
        Expectation::Stderr(exp) => {
            let actual = observation::observe_stderr(checkpoint);
            match &exp.matcher {
                OutputMatcher::Empty => {
                    let passed = actual.is_empty();
                    Ok(ExpectationResult {
                        kind: ExpectationKind::StderrEmpty { actual },
                        passed,
                    })
                }
                _ => unreachable!("output matcher variant not implemented in v0 evaluator"),
            }
        }
        Expectation::File(exp) => Ok(evaluate_file_expectation(exp, &checkpoint.workspace.root)),
        Expectation::Dir(exp) => Ok(evaluate_dir_expectation(exp, &checkpoint.workspace.root)),
        Expectation::Logical(l) => {
            // Evaluate every child regardless of earlier results, so a failing composition still
            // reports each child's own outcome. A child whose expected value
            // fails to resolve short-circuits the whole composition as a script error, the same
            // as a bare (non-composed) expectation — a composition combines assertion outcomes,
            // it must not mask a test-definition problem in one of its children.
            // See docs/reference/semantics.md — Logical composition.
            let children: Vec<ExpectationResult> = l
                .children()
                .iter()
                .map(|child| evaluate_expectation_with_bindings(child, checkpoint, bindings))
                .collect::<Result<Vec<_>, _>>()?;

            // `not` negates the implicit-`all` grouping of its children, not each child individually: `not { A B }` is `not(all(A, B))`, never `not(A) and not(B)`.
            let all_children_passed = children.iter().all(|c| c.passed);
            let passed = match l.operator() {
                LogicalOperator::All => all_children_passed,
                LogicalOperator::Any => children.iter().any(|c| c.passed),
                LogicalOperator::Not => !all_children_passed,
            };

            Ok(ExpectationResult {
                kind: ExpectationKind::Logical {
                    operator: l.operator(),
                    children,
                },
                passed,
            })
        }
        _ => unreachable!("expectation variant not implemented in v0 evaluator"),
    }
}

/// Classifies a file observation for an equality comparison, leaving how the
/// bytes are compared to the caller.
pub(super) fn evaluate_file_equals_observation(
    observation: observation::FileObservation,
    compare: impl FnOnce(Vec<u8>) -> ContentsEqualsComparison,
) -> ContentsEqualsObservation {
    match observation {
        observation::FileObservation::Missing => ContentsEqualsObservation::ActualMissing,
        observation::FileObservation::NotRegularFile => {
            ContentsEqualsObservation::ActualNotRegularFile
        }
        observation::FileObservation::Unreadable => ContentsEqualsObservation::ActualUnreadable,
        observation::FileObservation::Bytes(actual) => {
            ContentsEqualsObservation::Compared(compare(actual))
        }
    }
}

fn evaluate_dir_contains_observation(
    observation: observation::DirObservation,
    expected_entry: &str,
) -> DirContainsObservation {
    match observation {
        observation::DirObservation::Missing => DirContainsObservation::SubjectMissing,
        observation::DirObservation::NotADirectory => DirContainsObservation::SubjectNotADirectory,
        observation::DirObservation::Unreadable => DirContainsObservation::SubjectUnreadable,
        observation::DirObservation::Entries(mut entries) => {
            if entries.any(|entry| entry == std::ffi::OsStr::new(expected_entry)) {
                DirContainsObservation::Found
            } else {
                DirContainsObservation::EntryMissing
            }
        }
    }
}

/// Evaluates a `file <"path"> ...` expectation against the real filesystem.
///
/// The path policy (relative, no `.`/`..` segments) is checked earlier, in `evaluate_case`, before this function runs.
/// By the time this function is called, `exp.path` is known to be policy-valid.
///
/// `exp.path` is resolved relative to `workspace_root`, the current concrete case's isolated workspace.
/// Actions never change that directory for the process (each `$` step runs in a fresh child shell), so file assertion paths are always resolved relative to the case workspace root, never affected by a `cd` performed inside an action.
/// See docs/reference/semantics.md.
fn evaluate_file_expectation(exp: &FileExpectation, workspace_root: &Path) -> ExpectationResult {
    match &exp.matcher {
        FileMatcher::Exists => {
            let observation = observation::observe_file_exists(workspace_root, &exp.path);
            let passed = matches!(observation, FileExistsObservation::RegularFile);
            ExpectationResult {
                kind: ExpectationKind::FileExists {
                    path: exp.path.clone(),
                    observation,
                },
                passed,
            }
        }
        FileMatcher::NotExists | FileMatcher::Matches(_) => {
            unreachable!("file matcher variant not implemented in v0 parser or evaluator")
        }
    }
}

/// Evaluates a `dir <"path"> ...` expectation against the real filesystem.
///
/// The subject path policy (relative, no `.`/`..` segments, non-empty), and for `contains` the entry name policy, are checked earlier, in `evaluate_case`, before this function runs.
///
/// `exp.path` is resolved relative to `workspace_root`, the current concrete case's isolated workspace, exactly like `file` assertion paths. See docs/reference/semantics.md.
fn evaluate_dir_expectation(exp: &DirExpectation, workspace_root: &Path) -> ExpectationResult {
    match &exp.matcher {
        DirMatcher::Exists => {
            let observation = observation::observe_dir_exists(workspace_root, &exp.path);
            let passed = matches!(observation, DirExistsObservation::Directory);
            ExpectationResult {
                kind: ExpectationKind::DirExists {
                    path: exp.path.clone(),
                    observation,
                },
                passed,
            }
        }
        DirMatcher::Contains(entry_name) => {
            let observation = evaluate_dir_contains_observation(
                observation::observe_dir(workspace_root, &exp.path),
                entry_name,
            );
            let passed = matches!(observation, DirContainsObservation::Found);
            ExpectationResult {
                kind: ExpectationKind::DirContains {
                    path: exp.path.clone(),
                    expected_entry: entry_name.clone(),
                    observation,
                },
                passed,
            }
        }
        DirMatcher::NotExists => {
            unreachable!("dir matcher variant not implemented in v0 parser or evaluator")
        }
    }
}
