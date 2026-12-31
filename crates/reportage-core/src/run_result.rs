//! The canonical run result document builder (artifact `result.json`).
//!
//! `build_run_result_document` turns an [`ExecutionReport`] into the canonical manifest written to `.reportage/runs/<run-id>/result.json` by [`crate::artifact::ArtifactWriter`].
//! The artifact bundle (`result.json` plus the evidence files it references) is the canonical record of a `reportage run`; the `--format=json` CLI stdout document is a stdout-safe projection derived from this document by the CLI renderer.
//! See `spec/artifacts/run-result/schema.json` for the external contract this builder implements, and docs/adr/20260708T130500Z_artifact-run-result-canonical-manifest.md for the decisions.
//! That schema is generated: a contract change is edited in `spec/artifacts/run-result/schema.internal.json` and regenerated with `just schema-artifacts-gen`.
//!
//! ## Raw byte evidence is referenced, never inlined
//!
//! Captured stdout/stderr bytes are written as separate artifact files (`<test-id>/<action-id>/{stdout,stderr}.bin`, see [`crate::artifact::ArtifactWriter`]) and referenced from this document as `{ artifactRef, sizeBytes, sha256 }`.
//! `artifactRef` is relative to the directory containing `result.json`, and `sha256` makes it verifiable that the referenced evidence file is the one this manifest describes.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::artifact::{action_id, coverage_artifact_ref, test_id};
use crate::contents_diagnostic::mismatch_context;
use crate::diagnostic::{DiagnosticCode, DiagnosticLocation};
use crate::model::{CaptureMode, InterpolatedTextForm, OutputSource};
use crate::result::{
    ActionRecord, CaseResult, CaseStatus, ContentsEqualsComparison, ContentsEqualsExpectedSource,
    ContentsEqualsObservation, ContentsEqualsOutcome, CoverageCollection, DirContainsObservation,
    DirExistsObservation, ExecutionReport, ExpectationKind, ExpectationResult,
    FileContentObservation, FileErrorKind, FileExistsObservation, RunInterruption, StepOrigin,
    StepPhase, TextValueProvenance,
};
use crate::supervision::CleanupStatus;

/// Version of the canonical artifact result contract (`spec/artifacts/run-result/schema.json`).
/// Distinct from the `--format=json` stdout contract's own `schemaVersion` (`spec/output/json-report/schema.json`) and from the reportage CLI/crate version.
pub const RUN_RESULT_SCHEMA_VERSION: u32 = 5;

/// Projects a [`StepOrigin`] into the external contract's `step` object.
///
/// `index` is phase-local and 0-based, counting every step kind, so it indexes
/// directly into the block the `phase` names. A consumer must not compare an
/// index across phases, nor against an action's position in `actions`, which is
/// numbered across the whole concrete case.
fn step_json(origin: StepOrigin) -> Value {
    let phase = match origin.phase {
        StepPhase::BeforeEach => "before_each",
        StepPhase::Case => "case",
    };
    json!({ "phase": phase, "index": origin.step_index })
}

/// The fields one `diagnostics[]` entry is built from.
///
/// Passed as a struct rather than seven positional arguments so a call site
/// names what it is supplying: `origin`, `location`, and `step` are three
/// different answers to "where", and two of them are optional.
struct NewDiagnostic<'a> {
    category: &'a str,
    code: Option<DiagnosticCode>,
    severity: &'a str,
    message: &'a str,
    origin: Value,
    /// `Some` only for parse-domain diagnostics, whose `parser::ParseError`
    /// always carries a real line (and, for syntax errors, a column) — see
    /// `parser::ParseError::to_diagnostic`. Every other diagnostic (semantic,
    /// runtime, assertion, internal) passes `None`: source ranges are not yet
    /// tracked on the evaluator side (see issue #89's non-goals), so those
    /// diagnostics fall back to `location: null` plus `origin`.
    location: Option<DiagnosticLocation>,
    /// `Some` only when the diagnostic is attributed to one step.
    step: Option<StepOrigin>,
}

/// Accumulates `diagnostics[]` entries and assigns each one a document-local id
/// (`diagnostic-1`, `diagnostic-2`, ...) in the order they are pushed.
///
/// See docs/reference/semantic-diagnostics.md for the `category` / `severity` / `code` model this
/// mirrors, and issue #75's "Document-local ids" section for the id stability policy:
/// stable within one document, not a long-term stable identifier.
struct DiagnosticsBuilder {
    entries: Vec<Value>,
}

impl DiagnosticsBuilder {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Pushes one diagnostic and returns its document-local id for a caller
    /// (e.g. an assertion) to reference via `diagnosticRef`.
    fn push(&mut self, diagnostic: NewDiagnostic<'_>) -> String {
        let NewDiagnostic {
            category,
            code,
            severity,
            message,
            origin,
            location,
            step,
        } = diagnostic;
        let id = format!("diagnostic-{}", self.entries.len() + 1);
        let location_json = match location {
            Some(loc) => json!({
                "line": loc.line,
                "column": loc.column,
            }),
            None => Value::Null,
        };
        let mut entry = json!({
            "id": id,
            "category": category,
            "severity": severity,
            "message": message,
            "origin": origin,
            "location": location_json,
        });
        if let Some(step) = step {
            entry["step"] = step_json(step);
        }
        if let Some(code) = code {
            entry["code"] = json!(code.as_str());
        }
        self.entries.push(entry);
        id
    }
}

/// Builds the canonical run result document for `report`.
///
/// The returned document is what `ArtifactWriter::write` persists as `result.json`, and what the CLI's `--format=json` renderer projects its stdout document from.
pub fn build_run_result_document(report: &ExecutionReport) -> Value {
    let mut diagnostics = DiagnosticsBuilder::new();

    for file_error in &report.file_errors {
        let origin = json!({
            "kind": "source",
            "source": file_error.source_path.display().to_string(),
        });
        match &file_error.kind {
            FileErrorKind::ReadError(message) => {
                // A read failure predates parsing, so no `parse.*` / `semantic.*` code
                // applies; it does not fit `parse` / `semantic` / `runtime` / `assertion`
                // either, since it is neither a script-domain failure nor an action
                // execution infrastructure failure. See issue #75's allowance for an
                // `internal` category alongside the four required ones.
                diagnostics.push(NewDiagnostic {
                    category: "internal",
                    code: None,
                    severity: "error",
                    message,
                    origin,
                    location: None,
                    step: None,
                });
            }
            FileErrorKind::ParseError {
                message,
                diagnostic_code,
                location,
            } => {
                diagnostics.push(NewDiagnostic {
                    category: "parse",
                    code: Some(*diagnostic_code),
                    severity: "error",
                    message,
                    origin,
                    location: *location,
                    step: None,
                });
            }
        }
    }

    let tests: Vec<Value> = report
        .cases
        .iter()
        .enumerate()
        .map(|(case_index, case)| case_json(case_index, case, &mut diagnostics))
        .collect();

    match report.interruption {
        Some(RunInterruption::Cancelled(sig))
            if !report
                .cases
                .iter()
                .any(|c| matches!(c.status, CaseStatus::Cancelled(_))) =>
        {
            let message = format!("run cancelled by {}", sig.name());
            diagnostics.push(NewDiagnostic {
                category: "runtime",
                code: Some(DiagnosticCode::RuntimeRunCancelled),
                severity: "error",
                message: &message,
                origin: json!({ "kind": "run" }),
                location: None,
                step: None,
            });
        }
        Some(RunInterruption::RunTimedOut { limit_ms })
            if !report.cases.iter().any(|c| {
                matches!(
                    &c.status,
                    CaseStatus::TimedOut(intr)
                        if intr.diagnostic_code == DiagnosticCode::RuntimeRunTimedOut
                )
            }) =>
        {
            let message = format!("run exceeded timeout ({limit_ms}ms)");
            diagnostics.push(NewDiagnostic {
                category: "runtime",
                code: Some(DiagnosticCode::RuntimeRunTimedOut),
                severity: "error",
                message: &message,
                origin: json!({ "kind": "run" }),
                location: None,
                step: None,
            });
        }
        _ => {}
    }

    let outcome = report.outcome();
    json!({
        "schemaVersion": RUN_RESULT_SCHEMA_VERSION,
        "tool": {
            "name": "reportage",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "status": outcome.status,
        "processExitCode": outcome.exit_code,
        "noop": report.summary().noop,
        "coverage": {
            "collect": report.coverage == CoverageCollection::Enabled,
        },
        "summary": summary_json(report),
        "diagnostics": diagnostics.entries,
        "tests": tests,
    })
}

fn summary_json(report: &ExecutionReport) -> Value {
    // Distinct source files, not concrete cases: a single script file can produce more than
    // one concrete case, and "scripts" is meant to count the former.
    let mut scripts = std::collections::BTreeSet::new();
    let mut actions = 0usize;
    let mut assertions = 0usize;
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut errors = report.file_errors.len();
    let mut timed_out = 0usize;
    let mut cancelled = 0usize;
    let mut skipped = 0usize;

    for case in &report.cases {
        if let Some(path) = &case.source_path {
            scripts.insert(path.clone());
        }
        actions += case.actions.len();
        assertions += case
            .assertion_blocks
            .iter()
            .map(|block| block.expectations.len())
            .sum::<usize>();
        match &case.status {
            CaseStatus::Pass => passed += 1,
            CaseStatus::Fail => failed += 1,
            CaseStatus::ScriptError(_) | CaseStatus::RuntimeError(_) => errors += 1,
            CaseStatus::TimedOut(_) => timed_out += 1,
            CaseStatus::Cancelled(_) => cancelled += 1,
            CaseStatus::Skipped(_) => skipped += 1,
        }
    }

    // Fall back to the case count when no case carries a source path (defensive; every
    // case evaluated through the CLI's `run_scripts` currently has one).
    let scripts_count = if scripts.is_empty() {
        report.cases.len()
    } else {
        scripts.len()
    };

    json!({
        "scripts": scripts_count,
        "actions": actions,
        "assertions": assertions,
        "passed": passed,
        "failed": failed,
        "errors": errors,
        "timedOut": timed_out,
        "cancelled": cancelled,
        "skipped": skipped,
    })
}

fn case_json(case_index: usize, case: &CaseResult, diagnostics: &mut DiagnosticsBuilder) -> Value {
    let id = test_id(case_index);

    let status = match &case.status {
        CaseStatus::Pass => "passed",
        CaseStatus::Fail => "failed",
        CaseStatus::ScriptError(_) | CaseStatus::RuntimeError(_) => "error",
        CaseStatus::TimedOut(_) => "timed_out",
        CaseStatus::Cancelled(_) => "cancelled",
        CaseStatus::Skipped(_) => "skipped",
    };

    let origin = match &case.source_path {
        Some(path) => json!({ "kind": "source", "source": path.display().to_string() }),
        None => json!({ "kind": "test", "test": id }),
    };

    let abort: Option<(StepOrigin, &'static str, String)> = match &case.status {
        CaseStatus::ScriptError(err) => {
            // `ParseMissingAssertionBlock` is the one parse-domain code detected at
            // evaluation time rather than by the parser itself; every other `ScriptError`
            // site carries a `semantic.*` code. See `evaluator/execution.rs`.
            let category = match err.diagnostic_code {
                Some(DiagnosticCode::ParseMissingAssertionBlock) => "parse",
                _ => "semantic",
            };
            let diag_id = diagnostics.push(NewDiagnostic {
                category,
                code: err.diagnostic_code,
                severity: "error",
                message: &err.message,
                origin: origin.clone(),
                location: None,
                step: err.origin,
            });
            err.origin.map(|step| (step, "error", diag_id))
        }
        CaseStatus::RuntimeError(err) => {
            let diag_id = diagnostics.push(NewDiagnostic {
                category: "runtime",
                code: err.diagnostic_code,
                severity: "error",
                message: &err.message,
                origin: origin.clone(),
                location: None,
                step: err.origin,
            });
            err.origin.map(|step| (step, "error", diag_id))
        }
        CaseStatus::TimedOut(intr) => {
            let diag_id = diagnostics.push(NewDiagnostic {
                category: "runtime",
                code: Some(intr.diagnostic_code),
                severity: "error",
                message: &intr.message,
                origin: origin.clone(),
                location: None,
                step: intr.origin,
            });
            intr.origin.map(|step| (step, "timed_out", diag_id))
        }
        CaseStatus::Cancelled(intr) => {
            let diag_id = diagnostics.push(NewDiagnostic {
                category: "runtime",
                code: Some(intr.diagnostic_code),
                severity: "error",
                message: &intr.message,
                origin: origin.clone(),
                location: None,
                step: intr.origin,
            });
            intr.origin.map(|step| (step, "cancelled", diag_id))
        }
        CaseStatus::Pass | CaseStatus::Fail | CaseStatus::Skipped(_) => None,
    };

    let actions: Vec<Value> = case
        .actions
        .iter()
        .enumerate()
        .map(|(action_index, action)| action_json(&id, action_index, action, &origin, diagnostics))
        .collect();

    let mut assertions = Vec::new();
    let mut assertion_counter = 0usize;
    for block in &case.assertion_blocks {
        for expectation in &block.expectations {
            assertion_counter += 1;
            let assertion_id = format!("assertion-{assertion_counter}");
            assertions.push(assertion_json(
                &id,
                &assertion_id,
                block.origin,
                block.checkpoint_action_index,
                expectation,
                diagnostics,
            ));
        }
    }

    let mut ignores = Vec::new();
    for block in &case.assertion_blocks {
        for ignore in &block.ignores {
            ignores.push(json!({
                "id": format!("ignore-{}", ignores.len() + 1),
                "step": step_json(block.origin),
                "checkpoint": checkpoint_id(block.checkpoint_action_index),
                "subject": ignore.evidence.keyword(),
                "reason": ignore.reason,
            }));
        }
    }

    let mut doc = json!({
        "id": id,
        "name": case.name,
        "steps": execution_steps(case, abort),
        "path": case.source_path.as_ref().map(|p| p.display().to_string()),
        "status": status,
        "actions": actions,
        "assertions": assertions,
        "ignores": ignores,
    });
    if let CaseStatus::Skipped(reason) = case.status {
        doc["skipReason"] = json!({ "kind": reason.as_str() });
    }
    doc
}

/// Serialize attempted steps in execution order. Action and assertion details
/// stay in their existing collections, joined by their phase-local origin.
fn execution_steps(
    case: &CaseResult,
    abort: Option<(StepOrigin, &'static str, String)>,
) -> Vec<Value> {
    use crate::result::RecordedStep;
    let mut actions = case.actions.iter().enumerate().peekable();
    let mut blocks = case.assertion_blocks.iter();
    case.steps
        .iter()
        .map(|record| {
            let terminal = abort.as_ref().filter(|(pos, _, _)| *pos == record.origin);
            let step_status = terminal.map_or("completed", |(_, kind, _)| *kind);
            let mut value = json!({
                "step": step_json(record.origin),
                "status": step_status,
            });
            if let Some((_, _, id)) = terminal {
                value["diagnosticRef"] = json!(id);
            }
            if let Some(source) = &record.source {
                value["sourceRange"] =
                    json!({"startLine":source.start_line,"endLine":source.end_line});
                if let Some(text) = &source.text {
                    value["source"] = json!(text);
                }
                if !source.expectations.is_empty() {
                    value["expectationSources"] = source
                        .expectations
                        .iter()
                        .map(|e| {
                            json!({
                                "sourceRange": {"startLine": e.start_line, "endLine": e.end_line},
                                "source": e.text,
                            })
                        })
                        .collect();
                }
            }
            let kind = match &record.kind {
                RecordedStep::Write { path, binding_refs } => {
                    value["path"] = json!(path);
                    if !binding_refs.is_empty() {
                        value["bindingRefs"] = json!(binding_refs);
                    }
                    "write"
                }
                RecordedStep::Binding {
                    name,
                    action_index,
                    stream,
                } => {
                    value["name"] = json!(name);
                    value["actionRef"] = json!(action_id(*action_index));
                    value["stream"] = json!(output_stream_name(*stream));
                    "binding"
                }
                RecordedStep::Action { duration } => {
                    value["durationMs"] = json!(duration.as_millis());
                    if let Some((index, action)) =
                        actions.next_if(|(_, a)| a.origin == record.origin)
                    {
                        debug_assert_eq!(record.origin, action.origin);
                        value["actionRef"] = json!(action_id(index));
                    } else {
                        debug_assert_eq!(step_status, "error");
                    }
                    "action"
                }
                RecordedStep::Assertion => {
                    if terminal.is_none() {
                        let block = blocks.next().expect("evaluated assertion has a result");
                        debug_assert_eq!(record.origin, block.origin);
                        value["status"] = json!(if block.has_failures() {
                            "failed"
                        } else {
                            "passed"
                        });
                    }
                    "assertion"
                }
            };
            value["kind"] = json!(kind);
            value
        })
        .collect()
}

fn action_json(
    test_id: &str,
    action_index: usize,
    action: &ActionRecord,
    case_origin: &Value,
    diagnostics: &mut DiagnosticsBuilder,
) -> Value {
    let id = action_id(action_index);
    let result = &action.result;
    let mut termination = json!({
        "reason": result.termination.reason.as_str(),
        "cleanup": result.termination.cleanup.as_str(),
        "timeoutMs": result.termination.timeout_ms,
    });
    if let Some(sig) = result.termination.signal {
        termination["signal"] = json!(sig);
    }
    if result.termination.cleanup == CleanupStatus::Unreaped {
        let message = format!(
            "action '{}' process group could not be fully reaped within cleanup budget",
            result.command
        );
        let diag_id = diagnostics.push(NewDiagnostic {
            category: "runtime",
            code: Some(DiagnosticCode::RuntimeActionTerminationIncomplete),
            severity: "error",
            message: &message,
            origin: case_origin.clone(),
            location: None,
            step: Some(action.origin),
        });
        termination["diagnosticRef"] = json!(diag_id);
    }

    let mut value = json!({
        "id": id,
        "command": result.command,
        "step": step_json(action.origin),
        "exitCode": result.exit_code,
        "stdout": stream_artifact_json(test_id, &id, "stdout", &result.stdout),
        "stderr": stream_artifact_json(test_id, &id, "stderr", &result.stderr),
        "termination": termination,
        "coverageCollection": result.coverage_collection.as_str(),
    });

    if !result.shim_invocations.is_empty() {
        value["shimInvocations"] = json!(
            result
                .shim_invocations
                .iter()
                .map(|ev| json!({
                    "schemaVersion": ev.schema_version,
                    "commandName": ev.command_name,
                    "shimPath": ev.shim_path.display().to_string(),
                    "target": {
                        "program": ev.target.program.display().to_string(),
                        "args": ev.target.args,
                    },
                    "forwardsCallerArgs": ev.forwards_caller_args,
                }))
                .collect::<Vec<_>>()
        );
    }
    if !result.shim_event_parse_warnings.is_empty() {
        value["shimEventParseWarnings"] = json!(result.shim_event_parse_warnings);
    }
    if !result.coverage.is_empty() {
        value["coverage"] = result
            .coverage
            .iter()
            .map(|file| {
                evidence_ref_json(coverage_artifact_ref(test_id, &id, &file.path), &file.bytes)
            })
            .collect();
    }

    value
}

/// The evidence reference for one action's captured stdout or stderr: a path relative to the directory containing `result.json` (`<test_id>/<action_id>/<stream>.bin`), the byte size, and the SHA-256 digest of the referenced bytes — never the raw bytes themselves.
/// The digest is computed from the same in-memory bytes `ArtifactWriter` writes to the referenced file, so a consumer can verify the bundle's evidence file matches this manifest.
fn stream_artifact_json(test_id: &str, action_id: &str, stream: &str, bytes: &[u8]) -> Value {
    evidence_ref_json(format!("{test_id}/{action_id}/{stream}.bin"), bytes)
}

/// `{ artifactRef, sizeBytes, sha256 }` for bytes the artifact writer stores at `artifact_ref`.
fn evidence_ref_json(artifact_ref: String, bytes: &[u8]) -> Value {
    json!({
        "artifactRef": artifact_ref,
        "sizeBytes": bytes.len(),
        "sha256": sha256_hex(bytes),
    })
}

/// Lowercase hex SHA-256 digest of `bytes`, the format `result.json` evidence references use.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// The `checkpoint` of a record: the action whose result it verifies, or `initial`.
fn checkpoint_id(checkpoint_action_index: Option<usize>) -> String {
    match checkpoint_action_index {
        Some(idx) => action_id(idx),
        None => "initial".to_string(),
    }
}

fn assertion_json(
    test_id: &str,
    assertion_id: &str,
    step: StepOrigin,
    checkpoint_action_index: Option<usize>,
    expectation: &ExpectationResult,
    diagnostics: &mut DiagnosticsBuilder,
) -> Value {
    let checkpoint = checkpoint_id(checkpoint_action_index);

    let mut value = json!({
        "id": assertion_id,
        "status": if expectation.passed { "passed" } else { "failed" },
        "step": step_json(step),
        "checkpoint": checkpoint,
        "expectation": expectation_json(
            test_id,
            step,
            checkpoint_action_index,
            expectation,
            diagnostics,
            true,
        ),
    });

    // The top-level assertion's `diagnosticRef` mirrors its own expectation node's, for
    // callers that only look at `tests[].assertions[]` without descending into
    // `expectation` (e.g. a non-`logical` assertion, the common case).
    if let Some(diagnostic_ref) = value["expectation"].get("diagnosticRef").cloned() {
        value["diagnosticRef"] = diagnostic_ref;
    }

    value
}

/// Builds the `expectation` object for one evaluated expectation, recursing into a `not` /
/// `all` / `any` composition's own children (each already an independently evaluated
/// `ExpectationResult`; see `ExpectationKind::Logical`) so a nested failure's own detail is
/// never lost — every child's `status` reflects its own raw held/did-not-hold outcome,
/// regardless of the composition's outcome, mirroring the human renderer.
///
/// `attribute_diagnostics` controls whether *this* node may register a `diagnostics[]` entry
/// and attach `diagnosticRef` to itself. It is `true` only for the node passed in directly
/// from [`assertion_json`] (the top of one assertion); every recursive call for a `Logical`
/// composition's children passes `false`. This matters because a child's own `passed` is its
/// raw, never-negated result (see `ExpectationKind::Logical`'s doc comment) — for `not`
/// specifically, a child that "did not hold" is exactly what makes the *composition* hold, so
/// treating that child's own failure code as a document-level diagnostic would report a
/// failure on an otherwise-passing assertion (and, conversely, a composition that fails
/// because a child *held* would report no diagnostic at all). Per-child diagnostic
/// attribution across `not` / `all` / `any` is explicitly not required in v0 — see
/// docs/reference/semantic-diagnostics.md, "Logical Composition and Nested Diagnostics" — so instead a
/// failing composition gets exactly one composition-level diagnostic (below), and children
/// contribute descriptive detail only, never their own `diagnostics[]` entry.
fn expectation_json(
    test_id: &str,
    step: StepOrigin,
    checkpoint_action_index: Option<usize>,
    expectation: &ExpectationResult,
    diagnostics: &mut DiagnosticsBuilder,
    attribute_diagnostics: bool,
) -> Value {
    let status = if expectation.passed {
        "passed"
    } else {
        "failed"
    };
    let action_ref = checkpoint_action_index.map(action_id);

    let mut value = match &expectation.kind {
        ExpectationKind::Exit { expected, actual } => json!({
            "kind": "exit",
            "expected": expected,
            "actual": actual,
        }),
        ExpectationKind::StdoutContains {
            expected_source,
            actual,
        } => contains_stream_expectation_json(
            "stdoutContains",
            "stdout",
            test_id,
            action_ref.as_deref(),
            expected_source,
            actual,
        ),
        ExpectationKind::StderrContains {
            expected_source,
            actual,
        } => contains_stream_expectation_json(
            "stderrContains",
            "stderr",
            test_id,
            action_ref.as_deref(),
            expected_source,
            actual,
        ),
        ExpectationKind::StdoutEmpty { actual } => stream_expectation_json(
            "stdoutEmpty",
            "stdout",
            test_id,
            action_ref.as_deref(),
            None,
            actual,
        ),
        ExpectationKind::StderrEmpty { actual } => stream_expectation_json(
            "stderrEmpty",
            "stderr",
            test_id,
            action_ref.as_deref(),
            None,
            actual,
        ),
        ExpectationKind::FileExists { path, observation } => json!({
            "kind": "fileExists",
            "path": path,
            "observed": file_exists_observation_str(*observation),
        }),
        ExpectationKind::FileContains {
            path,
            expected_source,
            observation,
        } => json!({
            "kind": "fileContains",
            "path": path,
            "expected": text_expected_source_display(expected_source),
            "expectedSource": text_equals_expected_source_json(expected_source),
            "observed": file_content_observation_str(*observation),
        }),
        ExpectationKind::FileContentsEquals {
            path,
            expected_source,
            observation,
        } => {
            let mut value = json!({
                "kind": "fileContentsEquals",
                "path": path,
                "expectedSource": expected_source_json(expected_source),
            });
            contents_equals_observation_json(&mut value, observation);
            value
        }
        ExpectationKind::FileTextEquals {
            path,
            expected_source,
            observation,
        } => {
            let mut value = json!({
                "kind": "fileTextEquals",
                "path": path,
                "expectedSource": text_equals_expected_source_json(expected_source),
            });
            contents_equals_observation_json(&mut value, observation);
            value
        }
        ExpectationKind::StdoutContentsEquals {
            expected_source,
            comparison,
        } => stream_contents_equals_json(
            "stdoutContentsEquals",
            "stdout",
            test_id,
            action_ref.as_deref(),
            expected_source,
            comparison,
        ),
        ExpectationKind::StderrContentsEquals {
            expected_source,
            comparison,
        } => stream_contents_equals_json(
            "stderrContentsEquals",
            "stderr",
            test_id,
            action_ref.as_deref(),
            expected_source,
            comparison,
        ),
        ExpectationKind::StdoutTextEquals {
            expected_source,
            comparison,
        } => stream_text_equals_json(
            "stdoutTextEquals",
            "stdout",
            test_id,
            action_ref.as_deref(),
            expected_source,
            comparison,
        ),
        ExpectationKind::StderrTextEquals {
            expected_source,
            comparison,
        } => stream_text_equals_json(
            "stderrTextEquals",
            "stderr",
            test_id,
            action_ref.as_deref(),
            expected_source,
            comparison,
        ),
        ExpectationKind::DirExists { path, observation } => json!({
            "kind": "dirExists",
            "path": path,
            "observed": dir_exists_observation_str(*observation),
        }),
        ExpectationKind::DirContains {
            path,
            expected_entry,
            observation,
        } => json!({
            "kind": "dirContains",
            "path": path,
            "expectedEntry": expected_entry,
            "observed": dir_contains_observation_str(*observation),
        }),
        ExpectationKind::Logical { operator, children } => {
            let children_json: Vec<Value> = children
                .iter()
                .map(|child| {
                    expectation_json(
                        test_id,
                        step,
                        checkpoint_action_index,
                        child,
                        diagnostics,
                        false,
                    )
                })
                .collect();
            json!({
                "kind": "logical",
                "operator": operator.keyword(),
                "children": children_json,
            })
        }
    };

    value["status"] = json!(status);

    if attribute_diagnostics {
        match &expectation.kind {
            ExpectationKind::Logical { operator, .. } => {
                // See this function's doc comment: children never register their own
                // diagnostic, so a failing composition needs its own summary entry here,
                // or a genuinely failing case would surface no diagnostic at all.
                if !expectation.passed {
                    let origin = json!({ "kind": "test", "test": test_id });
                    let message = format!("'{}' composition did not hold", operator.keyword());
                    let diagnostic_id = diagnostics.push(NewDiagnostic {
                        category: "assertion",
                        code: None,
                        severity: "failure",
                        message: &message,
                        origin,
                        location: None,
                        step: Some(step),
                    });
                    value["diagnosticRef"] = json!(diagnostic_id);
                }
            }
            _ => {
                if let Some(code) = expectation.failure_diagnostic_code() {
                    let origin = json!({ "kind": "test", "test": test_id });
                    let message = assertion_failure_message(&expectation.kind, code);
                    let diagnostic_id = diagnostics.push(NewDiagnostic {
                        category: "assertion",
                        code: Some(code),
                        severity: "failure",
                        message: &message,
                        origin,
                        location: None,
                        step: Some(step),
                    });
                    value["diagnosticRef"] = json!(diagnostic_id);
                }
            }
        }
    }

    value
}

/// JSON representation of a `bytes equals` expected value's source.
fn expected_source_json(source: &ContentsEqualsExpectedSource) -> Value {
    match source {
        ContentsEqualsExpectedSource::Workspace(path) => json!({
            "kind": "workspace",
            "path": path,
        }),
        ContentsEqualsExpectedSource::Fixture(path) => json!({
            "kind": "fixture",
            "path": path,
        }),
    }
}

/// JSON representation of a `text equals` expected value's source. Unlike
/// `expected_source_json` (a reference to another file), a raw literal's full inline text is
/// included verbatim — it is already present in the script source, mirroring how `fileContains`'s
/// `expected` field includes its full inline expected text.
///
/// An interpolated literal is the deliberate exception: its resolved result mixes script text with
/// runtime-captured binding values, so it is described by form, source position, and the bindings
/// it substituted, never reproduced in full.
fn text_equals_expected_source_json(source: &TextValueProvenance) -> Value {
    match source {
        TextValueProvenance::Quoted(value) => json!({
            "kind": "quoted",
            "value": value,
        }),
        TextValueProvenance::Heredoc(value) => json!({
            "kind": "heredoc",
            "value": value,
        }),
        TextValueProvenance::Binding { name, source } => json!({
            "kind": "binding",
            "name": name,
            "actionIndex": source.action_index,
            "stream": output_stream_name(source.stream),
            "captureMode": capture_mode_name(source.capture_mode),
        }),
        TextValueProvenance::Interpolated {
            form,
            span,
            references,
        } => json!({
            "kind": "interpolated",
            "form": match form {
                InterpolatedTextForm::String => "string",
                InterpolatedTextForm::Heredoc => "heredoc",
            },
            "line": span.line,
            "column": span.column,
            "references": references
                .iter()
                .map(|reference| json!({
                    "name": reference.name,
                    "line": reference.reference_span.line,
                    "column": reference.reference_span.column,
                    "actionIndex": reference.source.action_index,
                    "stream": output_stream_name(reference.source.stream),
                    "captureMode": capture_mode_name(reference.source.capture_mode),
                }))
                .collect::<Vec<_>>(),
        }),
    }
}

fn output_stream_name(stream: OutputSource) -> &'static str {
    match stream {
        OutputSource::Stdout => "stdout",
        OutputSource::Stderr => "stderr",
    }
}

fn capture_mode_name(mode: CaptureMode) -> &'static str {
    match mode {
        CaptureMode::Exact => "exact",
        CaptureMode::Line => "line",
    }
}

/// Adds `outcome` / `actualSizeBytes` / `expectedSizeBytes`, and on mismatch a bounded `mismatch`
/// object, to `value`. Never adds the full actual/expected bytes — see the module-level raw byte
/// evidence note and docs/reference/semantic-diagnostics.md.
fn contents_equals_comparison_json(value: &mut Value, comparison: &ContentsEqualsComparison) {
    value["actualSizeBytes"] = json!(comparison.actual.len());
    value["expectedSizeBytes"] = json!(comparison.expected.len());
    match &comparison.outcome {
        ContentsEqualsOutcome::Match => {
            value["outcome"] = json!("match");
        }
        ContentsEqualsOutcome::Mismatch(mismatch) => {
            value["outcome"] = json!("mismatch");
            let ctx = mismatch_context(&comparison.actual, &comparison.expected, mismatch);
            value["mismatch"] = json!({
                "firstDiffOffset": mismatch.first_diff_offset,
                "firstDiffLine": ctx.first_diff_line,
                "actualContext": ctx.actual_context,
                "expectedContext": ctx.expected_context,
            });
        }
    }
}

/// Adds `observed`, and (only when the actual side was successfully read) the comparison
/// outcome, to `value`.
fn contents_equals_observation_json(value: &mut Value, observation: &ContentsEqualsObservation) {
    match observation {
        ContentsEqualsObservation::Compared(comparison) => {
            value["observed"] = json!("compared");
            contents_equals_comparison_json(value, comparison);
        }
        ContentsEqualsObservation::ActualMissing => value["observed"] = json!("actualMissing"),
        ContentsEqualsObservation::ActualNotRegularFile => {
            value["observed"] = json!("actualNotARegularFile")
        }
        ContentsEqualsObservation::ActualUnreadable => {
            value["observed"] = json!("actualUnreadable")
        }
    }
}

/// Builds the `expectation` object for `stdout` / `stderr bytes equals`. `actualRef` reuses
/// the same per-action artifact reference `stdoutContains` / `stderrContains` already use (the
/// captured stream is written to `<test_id>/<action_id>/<stream>.bin` regardless of which
/// assertion reads it); no artifact reference is written for the expected side — persisting
/// mismatch bytes as evidence is explicitly not required in v0.
fn stream_contents_equals_json(
    kind: &str,
    stream: &str,
    test_id: &str,
    action_ref: Option<&str>,
    expected_source: &ContentsEqualsExpectedSource,
    comparison: &ContentsEqualsComparison,
) -> Value {
    let mut value = json!({
        "kind": kind,
        "expectedSource": expected_source_json(expected_source),
    });
    if let Some(action_ref) = action_ref {
        value["actualRef"] = json!(format!("{test_id}/{action_ref}/{stream}.bin"));
    }
    contents_equals_comparison_json(&mut value, comparison);
    value
}

/// Builds the `expectation` object for `stdout` / `stderr text equals`. Mirrors
/// `stream_contents_equals_json` — same `actualRef` per-action artifact reference, same
/// comparison fields — differing only in the expected side's shape: an inline
/// `TextExpectedSource`, not a reference to another file.
fn stream_text_equals_json(
    kind: &str,
    stream: &str,
    test_id: &str,
    action_ref: Option<&str>,
    expected_source: &TextValueProvenance,
    comparison: &ContentsEqualsComparison,
) -> Value {
    let mut value = json!({
        "kind": kind,
        "expectedSource": text_equals_expected_source_json(expected_source),
    });
    if let Some(action_ref) = action_ref {
        value["actualRef"] = json!(format!("{test_id}/{action_ref}/{stream}.bin"));
    }
    contents_equals_comparison_json(&mut value, comparison);
    value
}

fn stream_expectation_json(
    kind: &str,
    stream: &str,
    test_id: &str,
    action_ref: Option<&str>,
    expected: Option<&String>,
    actual: &[u8],
) -> Value {
    let mut value = json!({ "kind": kind });
    if let Some(expected) = expected {
        value["expected"] = json!(expected);
    }
    if let Some(action_ref) = action_ref {
        value["actualRef"] = json!(format!("{test_id}/{action_ref}/{stream}.bin"));
    }
    value["actualSizeBytes"] = json!(actual.len());
    value
}

fn contains_stream_expectation_json(
    kind: &str,
    stream: &str,
    test_id: &str,
    action_ref: Option<&str>,
    expected_source: &TextValueProvenance,
    actual: &[u8],
) -> Value {
    let expected = text_expected_source_display(expected_source);
    let mut value =
        stream_expectation_json(kind, stream, test_id, action_ref, Some(&expected), actual);
    value["expectedSource"] = text_equals_expected_source_json(expected_source);
    value
}

fn text_expected_source_display(source: &TextValueProvenance) -> String {
    match source {
        TextValueProvenance::Quoted(value) | TextValueProvenance::Heredoc(value) => value.clone(),
        TextValueProvenance::Binding { name, .. } => format!("&{name}"),
        TextValueProvenance::Interpolated {
            form,
            span,
            references,
        } => TextValueProvenance::describe_interpolated(*form, *span, references),
    }
}

fn assertion_failure_message(kind: &ExpectationKind, code: DiagnosticCode) -> String {
    match kind {
        ExpectationKind::Exit { expected, actual } => match actual {
            Some(actual) => format!("expected exit code {expected}, but got {actual}"),
            None => format!(
                "expected exit code {expected}, but the process terminated by signal without an exit code"
            ),
        },
        ExpectationKind::StdoutContains {
            expected_source, ..
        } => {
            format!(
                "stdout did not contain expected substring {:?}",
                text_expected_source_display(expected_source)
            )
        }
        ExpectationKind::StderrContains {
            expected_source, ..
        } => {
            format!(
                "stderr did not contain expected substring {:?}",
                text_expected_source_display(expected_source)
            )
        }
        ExpectationKind::StdoutEmpty { .. } => "stdout was expected to be empty".to_string(),
        ExpectationKind::StderrEmpty { .. } => "stderr was expected to be empty".to_string(),
        ExpectationKind::FileExists { path, .. } => {
            format!("file {path:?} did not satisfy the exists check")
        }
        ExpectationKind::FileContains {
            path,
            expected_source,
            ..
        } => {
            format!(
                "file {path:?} did not contain expected substring {:?}",
                text_expected_source_display(expected_source)
            )
        }
        ExpectationKind::FileContentsEquals {
            path, observation, ..
        } => match observation {
            ContentsEqualsObservation::Compared(comparison) => {
                contents_equals_mismatch_message(&format!("file {path:?}"), comparison)
            }
            ContentsEqualsObservation::ActualMissing => format!("file {path:?} does not exist"),
            ContentsEqualsObservation::ActualNotRegularFile => {
                format!("file {path:?} is not a regular file (e.g. a directory)")
            }
            ContentsEqualsObservation::ActualUnreadable => {
                format!("file {path:?} could not be read")
            }
        },
        ExpectationKind::FileTextEquals {
            path, observation, ..
        } => match observation {
            ContentsEqualsObservation::Compared(comparison) => {
                contents_equals_mismatch_message(&format!("file {path:?}"), comparison)
            }
            ContentsEqualsObservation::ActualMissing => format!("file {path:?} does not exist"),
            ContentsEqualsObservation::ActualNotRegularFile => {
                format!("file {path:?} is not a regular file (e.g. a directory)")
            }
            ContentsEqualsObservation::ActualUnreadable => {
                format!("file {path:?} could not be read")
            }
        },
        ExpectationKind::StdoutContentsEquals { comparison, .. } => {
            contents_equals_mismatch_message("stdout", comparison)
        }
        ExpectationKind::StderrContentsEquals { comparison, .. } => {
            contents_equals_mismatch_message("stderr", comparison)
        }
        ExpectationKind::StdoutTextEquals { comparison, .. } => {
            contents_equals_mismatch_message("stdout", comparison)
        }
        ExpectationKind::StderrTextEquals { comparison, .. } => {
            contents_equals_mismatch_message("stderr", comparison)
        }
        ExpectationKind::DirExists { path, .. } => {
            format!("dir {path:?} did not satisfy the exists check")
        }
        ExpectationKind::DirContains {
            path,
            expected_entry,
            ..
        } => {
            format!("dir {path:?} did not contain expected entry {expected_entry:?}")
        }
        // `Logical`'s own `failure_diagnostic_code()` is always `None` (see
        // `ExpectationKind::failure_diagnostic_code`), so this function is never called for it.
        ExpectationKind::Logical { .. } => {
            unreachable!("a `Logical` expectation never has its own diagnostic code: {code}")
        }
    }
}

/// Human-facing summary of a `bytes equals` mismatch, for the `diagnostics[]` entry's
/// `message` field. Bounded and escaped, like every other diagnostic derived from `comparison`
/// — see `contents_equals_comparison_json`.
fn contents_equals_mismatch_message(
    subject: &str,
    comparison: &ContentsEqualsComparison,
) -> String {
    match &comparison.outcome {
        ContentsEqualsOutcome::Mismatch(mismatch) => {
            let ctx = mismatch_context(&comparison.actual, &comparison.expected, mismatch);
            format!(
                "{subject} contents did not match expected bytes (first differing byte at offset {}, line {})",
                mismatch.first_diff_offset, ctx.first_diff_line,
            )
        }
        ContentsEqualsOutcome::Match => {
            unreachable!("a matching comparison never has a failure diagnostic code")
        }
    }
}

fn file_exists_observation_str(observation: FileExistsObservation) -> &'static str {
    match observation {
        FileExistsObservation::RegularFile => "regularFile",
        FileExistsObservation::NotRegularFile => "notRegularFile",
        FileExistsObservation::Missing => "missing",
    }
}

fn file_content_observation_str(observation: FileContentObservation) -> &'static str {
    match observation {
        FileContentObservation::Found => "found",
        FileContentObservation::NotFound => "notFound",
        FileContentObservation::Missing => "missing",
        FileContentObservation::NotRegularFile => "notRegularFile",
        FileContentObservation::Unreadable => "unreadable",
        FileContentObservation::NotUtf8 => "notUtf8",
    }
}

fn dir_exists_observation_str(observation: DirExistsObservation) -> &'static str {
    match observation {
        DirExistsObservation::Directory => "directory",
        DirExistsObservation::NotADirectory => "notADirectory",
        DirExistsObservation::Missing => "missing",
    }
}

fn dir_contains_observation_str(observation: DirContainsObservation) -> &'static str {
    match observation {
        DirContainsObservation::Found => "found",
        DirContainsObservation::EntryMissing => "entryMissing",
        DirContainsObservation::SubjectMissing => "subjectMissing",
        DirContainsObservation::SubjectNotADirectory => "subjectNotADirectory",
        DirContainsObservation::SubjectUnreadable => "subjectUnreadable",
    }
}

#[cfg(test)]
mod tests;
