use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{
    Checkpoint,
    expectation::{evaluate_expectation_with_bindings, validate_expectation_paths},
};
use crate::diagnostic::DiagnosticCode;
use crate::executor::{ExecutionEnvironment, execute_action};
use crate::model::{
    BeforeEach, Binding, BindingSource, BoundValue, CaptureMode, Case, RuntimeEvidenceSource,
    Script, SideEffectingStep, Step, TextValue,
};
use crate::result::{
    ActionRecord, AssertionBlockResult, CaseInterruption, CaseResult, CaseStatus, ExecutionReport,
    ExpectationResult, IgnoreRecord, NoCasesPolicy, RecordedStep, RuntimeError, ScriptError,
    SkipReason, StepOrigin, StepPhase, StepRecord,
};
use crate::shim::CommandRegistry;
use crate::supervision::{ActionStopReason, duration_ms};
use crate::text_value::{ResolveTextValue, TextResolutionContext};
use crate::workspace::{Workspace, WorkspaceSetup};

/// Evaluates every case in `script`, loaded from the file at `source_path`.
///
/// `source_path` is recorded on every `CaseResult` and its parent directory is used to resolve
/// a `bytes equals` expected `FixtureReference` (`@"<path>"`) relative to it — see
/// `Checkpoint::repor_dir`.
pub fn evaluate(
    script: &Script,
    env: &ExecutionEnvironment,
    source_path: &Path,
    commands: &CommandRegistry,
) -> ExecutionReport {
    evaluate_with_workspace(
        script,
        env,
        source_path,
        commands,
        &WorkspaceSetup::default(),
    )
}

/// Evaluates cases with the config-driven initial workspace state.
pub fn evaluate_with_workspace(
    script: &Script,
    env: &ExecutionEnvironment,
    source_path: &Path,
    commands: &CommandRegistry,
    workspace: &WorkspaceSetup,
) -> ExecutionReport {
    evaluate_with(
        script,
        env,
        source_path,
        CaseSetup {
            commands,
            workspace,
        },
        Workspace::new,
        build_case_execution_environment,
    )
}

pub(super) struct CaseSetup<'a> {
    pub commands: &'a CommandRegistry,
    pub workspace: &'a WorkspaceSetup,
}

pub(super) fn evaluate_with(
    script: &Script,
    env: &ExecutionEnvironment,
    source_path: &Path,
    setup: CaseSetup<'_>,
    create_workspace: fn() -> std::io::Result<Workspace>,
    build_environment: fn(
        &ExecutionEnvironment,
        &CommandRegistry,
        &Path,
    ) -> std::io::Result<ExecutionEnvironment>,
) -> ExecutionReport {
    let cases: Vec<CaseResult> = script
        .cases
        .iter()
        .enumerate()
        .map(|(index, c)| {
            if env.supervision.cancelled_signal().is_some() {
                return CaseResult::skipped(&c.name, source_path, SkipReason::Cancelled);
            }
            if env.supervision.is_run_timed_out() {
                return CaseResult::skipped(&c.name, source_path, SkipReason::RunTimedOut);
            }
            let mut case = evaluate_case(
                c,
                script.before_each.as_ref(),
                env,
                source_path,
                &setup,
                create_workspace,
                build_environment,
            );
            for record in &mut case.steps {
                let sources = match record.origin.phase {
                    StepPhase::BeforeEach => Some(&script.sources.before_each),
                    StepPhase::Case => script.sources.cases.get(index),
                };
                record.source = sources
                    .and_then(|steps| steps.get(record.origin.step_index))
                    .cloned();
            }
            case
        })
        .collect();

    let interruption = env.supervision.run_interruption();

    ExecutionReport {
        cases,
        file_errors: vec![],
        no_cases: NoCasesPolicy::default(),
        coverage: env.coverage,
        interruption,
    }
}

/// The evidence one concrete case has accumulated so far, threaded through
/// every step it executes.
///
/// Held as one value rather than as separate locals because every exit path —
/// pass, assertion failure, script error, runtime error — must report the same
/// accumulated evidence: a step that aborts the case must not drop the actions
/// and assertion blocks that already ran.
struct CaseExecution {
    /// The evidence context the next assertion block verifies: the initial
    /// checkpoint until a `$` action replaces it.
    checkpoint: Checkpoint,
    steps: Vec<StepRecord>,
    actions: Vec<ActionRecord>,
    bindings: HashMap<String, Binding>,
    assertion_blocks: Vec<AssertionBlockResult>,
    /// Successful `write` (and future side-effecting) step count, independent
    /// of `actions`. See `RunSummary::steps_executed`.
    side_effects_executed: usize,
}

impl CaseExecution {
    fn new(checkpoint: Checkpoint) -> Self {
        Self {
            checkpoint,
            steps: vec![],
            actions: Vec::new(),
            bindings: HashMap::new(),
            assertion_blocks: Vec::new(),
            side_effects_executed: 0,
        }
    }

    /// Ends the case with `status`, reporting the evidence gathered so far.
    fn finish(self, case_name: &str, source_path: &Path, status: CaseStatus) -> CaseResult {
        CaseResult {
            name: case_name.to_string(),
            source_path: Some(source_path.to_path_buf()),
            status,
            steps: self.steps,
            actions: self.actions,
            assertion_blocks: self.assertion_blocks,
            side_effects_executed: self.side_effects_executed,
        }
    }
}

/// The case-local inputs that stay fixed for every step of one step sequence.
struct StepContext<'a> {
    /// Which source block the steps being executed come from. Held here rather
    /// than decided at each origin-producing site, so one sequence cannot
    /// attribute its steps to two phases.
    phase: StepPhase,
    /// Used only to build diagnostic messages, which name the failing case.
    case_name: &'a str,
    /// This concrete case's isolated workspace: the root every `$` action runs
    /// in and every `write` step and workspace expectation resolves against.
    workspace: &'a Workspace,
    /// The environment `$` actions run under, with this case's own shim `bin`
    /// directory already prepended. See [`build_case_execution_environment`].
    env: &'a ExecutionEnvironment,
    /// Directory containing the `*.repor` file this case was loaded from.
    /// See `Checkpoint::repor_dir`.
    repor_dir: &'a Path,
}

impl StepContext<'_> {
    /// The prefix a diagnostic message uses to name the block a step is in.
    ///
    /// Empty for a case body: those messages predate `before_each` holding
    /// steps, and are what the existing e2e expectations and snapshots pin.
    fn phase_prefix(&self) -> &'static str {
        match self.phase {
            StepPhase::BeforeEach => "before_each ",
            StepPhase::Case => "",
        }
    }
}

/// How a step sequence ended when no step aborted the case.
enum StepSequenceOutcome {
    /// Every step ran.
    Completed,
    /// An assertion block failed, so the remaining steps were skipped.
    AssertionFailed,
}

/// A failure that ends a case before its remaining steps run.
///
/// Narrower than [`CaseStatus`] on purpose: a step can only ever abort a case
/// with a script error or a runtime error, so `Pass` / `Fail` stay
/// unrepresentable on the abort path rather than relying on every future
/// return site to pick the right variant.
enum StepAbort {
    Script(ScriptError),
    Runtime(RuntimeError),
    TimedOut(CaseInterruption),
    Cancelled(CaseInterruption),
}

impl From<StepAbort> for CaseStatus {
    fn from(abort: StepAbort) -> Self {
        match abort {
            StepAbort::Script(error) => CaseStatus::ScriptError(error),
            StepAbort::Runtime(error) => CaseStatus::RuntimeError(error),
            StepAbort::TimedOut(interruption) => CaseStatus::TimedOut(interruption),
            StepAbort::Cancelled(interruption) => CaseStatus::Cancelled(interruption),
        }
    }
}

/// A case that ends before any step runs, and so has no evidence to report.
fn abort_before_execution(case_name: &str, source_path: &Path, status: CaseStatus) -> CaseResult {
    CaseResult {
        name: case_name.to_string(),
        source_path: Some(source_path.to_path_buf()),
        status,
        steps: vec![],
        actions: vec![],
        assertion_blocks: vec![],
        side_effects_executed: 0,
    }
}

fn evaluate_case(
    case: &Case,
    before_each: Option<&BeforeEach>,
    env: &ExecutionEnvironment,
    source_path: &Path,
    setup: &CaseSetup<'_>,
    create_workspace: fn() -> std::io::Result<Workspace>,
    build_environment: fn(
        &ExecutionEnvironment,
        &CommandRegistry,
        &Path,
    ) -> std::io::Result<ExecutionEnvironment>,
) -> CaseResult {
    // Every case must contain at least one assertion block.
    let has_assertion_block = case
        .steps
        .iter()
        .any(|s| matches!(s, Step::AssertionBlock(_)));
    if !has_assertion_block {
        return abort_before_execution(
            &case.name,
            source_path,
            CaseStatus::ScriptError(ScriptError {
                message: format!(
                    "case '{}' has no assertion block; every case requires at least one assert {{ ... }} block",
                    case.name
                ),
                diagnostic_code: Some(DiagnosticCode::ParseMissingAssertionBlock),
                origin: None,
            }),
        );
    }

    // Each concrete case gets its own isolated workspace, destroyed when
    // this function returns. See docs/reference/semantics.md — Workspace lifecycle.
    let mut workspace = match create_workspace() {
        Ok(w) => w,
        Err(e) => {
            return abort_before_execution(
                &case.name,
                source_path,
                CaseStatus::RuntimeError(RuntimeError {
                    message: format!(
                        "case '{}': failed to create isolated case workspace: {e}",
                        case.name
                    ),
                    diagnostic_code: None,
                    origin: None,
                }),
            );
        }
    };

    if let Err(error) = workspace.materialize(setup.workspace) {
        return abort_before_execution(
            &case.name,
            source_path,
            CaseStatus::RuntimeError(RuntimeError {
                message: format!(
                    "case '{}': failed to materialize workspace: {error}",
                    case.name
                ),
                diagnostic_code: Some(DiagnosticCode::RuntimeWorkspaceMaterializationFailed),
                origin: None,
            }),
        );
    }

    // When commands are registered, materialize a fresh set of shims into this case's own `bin`
    // directory and prepend it to `env`'s PATH prefixes, so `$` steps resolve registered command
    // names through the shim before falling through to `env`'s own prefixes and the inherited
    // PATH. See docs/reference/semantics.md — Command resolution through PATH shims.
    let case_env = match build_environment(env, setup.commands, workspace.root()) {
        Ok(case_env) => case_env,
        Err(e) => {
            return abort_before_execution(
                &case.name,
                source_path,
                CaseStatus::RuntimeError(RuntimeError {
                    message: format!(
                        "case '{}': failed to set up registered command shims: {e}",
                        case.name
                    ),
                    diagnostic_code: None,
                    origin: None,
                }),
            );
        }
    };

    // The directory containing the referencing `*.repor` file, used to resolve a
    // `bytes equals` expected `FixtureReference` relative to it.
    //
    // `Path::parent()` returns `Some("")` — not `None` — for a bare relative filename with no
    // directory component (e.g. `reportage script.repor` run from the script's own directory),
    // since "" and "." are lexically distinct even though both mean "here". Treat that empty
    // parent the same as a missing one, or `fixture::resolve_fixture_source` fails to
    // canonicalize an empty path (`No such file or directory`) even when the fixture exists.
    let repor_dir = match source_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };

    let step_context = |phase| StepContext {
        phase,
        case_name: &case.name,
        workspace: &workspace,
        env: &case_env,
        repor_dir: &repor_dir,
    };
    let mut execution = CaseExecution::new(Checkpoint::initial(
        workspace.root().to_path_buf(),
        repor_dir.clone(),
    ));

    // `before_each` setup replays inside this concrete case's own workspace,
    // before the case body's first step runs, through the same executor and
    // against the same accumulating evidence. Its failures therefore belong to
    // this concrete case, and its steps are told apart from case body steps by
    // their `StepPhase`, not by a separate execution path.
    // See docs/reference/execution-model.md — Execution order and `before_each`.
    if let Some(before_each) = before_each {
        match execute_steps(
            before_each.steps(),
            &mut execution,
            &step_context(StepPhase::BeforeEach),
        ) {
            Ok(StepSequenceOutcome::Completed) => {}
            // A setup assertion failure ends the case without running its body:
            // the case never reached the behavior it exists to verify, so there
            // is nothing to report beyond the setup that did not hold.
            Ok(StepSequenceOutcome::AssertionFailed) => {
                return execution.finish(&case.name, source_path, CaseStatus::Fail);
            }
            Err(abort) => {
                return execution.finish(&case.name, source_path, abort.into());
            }
        }

        // The body-entry checkpoint. Workspace state carries over — it is the
        // live workspace directory, which is the point of running setup — but
        // the last setup action's process evidence does not. A case body's
        // first `exit` / `stdout` / `stderr` must describe something that case
        // body did, never a command the module-level setup happened to end
        // with; a setup action's own result is verified inside `before_each`.
        // See docs/reference/execution-model.md — Checkpoint lifecycle.
        execution.checkpoint =
            Checkpoint::initial(workspace.root().to_path_buf(), repor_dir.clone());
    }

    let status = match execute_steps(&case.steps, &mut execution, &step_context(StepPhase::Case)) {
        Ok(StepSequenceOutcome::Completed) => CaseStatus::Pass,
        Ok(StepSequenceOutcome::AssertionFailed) => CaseStatus::Fail,
        Err(abort) => abort.into(),
    };

    execution.finish(&case.name, source_path, status)
}

/// Executes `steps` in source order, updating `execution` as each step
/// produces evidence.
///
/// `Err` carries the [`StepAbort`] of a case that cannot continue. The evidence
/// gathered before that point stays in `execution`, so the caller reports it
/// either way.
///
/// Steps are never reordered into phases, and an assertion block failure stops
/// the sequence before the next step.
/// See docs/reference/semantics.md — Assertion block and the checkpoint-based assertion ADR.
fn execute_steps(
    steps: &[Step],
    execution: &mut CaseExecution,
    ctx: &StepContext<'_>,
) -> Result<StepSequenceOutcome, StepAbort> {
    let case_name = ctx.case_name;
    let phase = ctx.phase_prefix();

    for (step_idx, step) in steps.iter().enumerate() {
        if let Some(sig) = ctx.env.supervision.cancelled_signal() {
            return Err(StepAbort::Cancelled(CaseInterruption {
                message: format!(
                    "case '{}': {}cancelled by {} before step {}",
                    case_name,
                    phase,
                    sig.name(),
                    step_idx + 1,
                ),
                diagnostic_code: DiagnosticCode::RuntimeRunCancelled,
                origin: None,
            }));
        }
        if ctx.env.supervision.is_run_timed_out() {
            let limit_ms = ctx
                .env
                .supervision
                .run_deadline
                .as_ref()
                .map(|d| duration_ms(d.limit))
                .unwrap_or(0);
            return Err(StepAbort::TimedOut(CaseInterruption {
                message: format!(
                    "case '{}': {}exceeded run timeout ({}ms) before step {}",
                    case_name,
                    phase,
                    limit_ms,
                    step_idx + 1,
                ),
                diagnostic_code: DiagnosticCode::RuntimeRunTimedOut,
                origin: None,
            }));
        }

        let origin = StepOrigin::new(ctx.phase, step_idx);
        let mut record = |kind| {
            execution.steps.push(StepRecord {
                origin,
                kind,
                source: None,
            })
        };
        match step {
            Step::Action(action) => {
                let start = std::time::Instant::now();
                let outcome = execute_action(&action.command, ctx.env, ctx.workspace.root());
                record(RecordedStep::Action {
                    duration: start.elapsed(),
                });
                match outcome {
                    Ok(result) => {
                        let termination = result.termination;
                        execution.actions.push(ActionRecord {
                            origin,
                            result: result.clone(),
                        });
                        match termination.reason {
                            ActionStopReason::Completed | ActionStopReason::Signal => {
                                execution.checkpoint = Checkpoint::after_action(
                                    result,
                                    ctx.workspace.root().to_path_buf(),
                                    ctx.repor_dir.to_path_buf(),
                                );
                            }
                            ActionStopReason::ActionTimedOut => {
                                let ms = termination.timeout_ms.unwrap_or(0);
                                return Err(StepAbort::TimedOut(CaseInterruption {
                                    message: format!(
                                        "case '{}': {}action at step {} timed out after {}ms",
                                        case_name,
                                        phase,
                                        step_idx + 1,
                                        ms,
                                    ),
                                    diagnostic_code: DiagnosticCode::RuntimeActionTimedOut,
                                    origin: Some(origin),
                                }));
                            }
                            ActionStopReason::RunTimedOut => {
                                let ms = termination.timeout_ms.unwrap_or(0);
                                return Err(StepAbort::TimedOut(CaseInterruption {
                                    message: format!(
                                        "case '{}': {}action at step {} exceeded run timeout ({}ms)",
                                        case_name,
                                        phase,
                                        step_idx + 1,
                                        ms,
                                    ),
                                    diagnostic_code: DiagnosticCode::RuntimeRunTimedOut,
                                    origin: Some(origin),
                                }));
                            }
                            ActionStopReason::Cancelled => {
                                let sig_label = ctx
                                    .env
                                    .supervision
                                    .cancelled_signal()
                                    .map_or("signal", |s| s.name());
                                return Err(StepAbort::Cancelled(CaseInterruption {
                                    message: format!(
                                        "case '{}': {}action at step {} cancelled by {}",
                                        case_name,
                                        phase,
                                        step_idx + 1,
                                        sig_label,
                                    ),
                                    diagnostic_code: DiagnosticCode::RuntimeActionCancelled,
                                    origin: Some(origin),
                                }));
                            }
                        }
                    }
                    Err(e) => {
                        if let Some(result) = e.action_result {
                            execution.actions.push(ActionRecord {
                                origin,
                                result: *result,
                            });
                        }
                        return Err(StepAbort::Runtime(RuntimeError {
                            message: e.message,
                            diagnostic_code: None,
                            origin: Some(origin),
                        }));
                    }
                }
            }

            Step::SideEffect(SideEffectingStep::WriteFile(write_step)) => {
                let mut binding_refs = Vec::new();
                for reference in write_step.content.binding_references() {
                    if !binding_refs.contains(&reference.name) {
                        binding_refs.push(reference.name.clone());
                    }
                }
                record(RecordedStep::Write {
                    path: write_step.path.as_str().to_owned(),
                    binding_refs,
                });
                // The same resolver every text matcher uses: a raw literal, a
                // direct binding reference, and an interpolated literal all
                // reach `write_file` as one resolved `TextValue`.
                let content = match write_step
                    .content
                    .resolve_text_value(&TextResolutionContext::new(&execution.bindings))
                {
                    Ok(resolved) => resolved.into_value(),
                    Err(error) => {
                        return Err(StepAbort::Runtime(RuntimeError {
                            message: format!(
                                "case '{}': {}write step at step {} could not resolve its content: {}",
                                case_name,
                                phase,
                                step_idx + 1,
                                error.message,
                            ),
                            diagnostic_code: Some(error.diagnostic_code),
                            origin: Some(origin),
                        }));
                    }
                };
                match ctx
                    .workspace
                    .write_file(&write_step.path, content.as_str(), write_step.mode)
                {
                    Ok(()) => execution.side_effects_executed += 1,
                    Err(e) => {
                        return Err(StepAbort::Runtime(RuntimeError {
                            message: format!(
                                "case '{}': {}write step at step {} failed: {e}",
                                case_name,
                                phase,
                                step_idx + 1,
                            ),
                            diagnostic_code: Some(e.code()),
                            origin: Some(origin),
                        }));
                    }
                }
            }

            Step::Binding(declaration) => {
                // `validate_bindings` runs over each phase's own step list and
                // rejects a `let` with no preceding action in that phase, so
                // both this `expect` and the `actions.len() - 1` below are
                // unreachable. The index is case-global: a `before_each`
                // binding's provenance names the setup action it captured.
                let action = execution
                    .checkpoint
                    .last_action
                    .as_ref()
                    .expect("binding capture is validated to follow an action");
                record(RecordedStep::Binding {
                    name: declaration.name.clone(),
                    action_index: execution.actions.len() - 1,
                    stream: declaration.source.stream(),
                });
                let bytes = match declaration.source.stream() {
                    crate::model::OutputSource::Stdout => &action.stdout,
                    crate::model::OutputSource::Stderr => &action.stderr,
                };
                let captured = match capture_text(bytes, declaration.source) {
                    Ok(value) => value,
                    Err((message, diagnostic_code)) => {
                        return Err(StepAbort::Runtime(RuntimeError {
                            message: format!(
                                "case '{}': {}binding '{}' at step {} failed: {message}",
                                case_name,
                                phase,
                                declaration.name,
                                step_idx + 1,
                            ),
                            diagnostic_code: Some(diagnostic_code),
                            origin: Some(origin),
                        }));
                    }
                };
                let capture_mode = match declaration.source {
                    RuntimeEvidenceSource::StdoutExact | RuntimeEvidenceSource::StderrExact => {
                        CaptureMode::Exact
                    }
                    RuntimeEvidenceSource::StdoutLine | RuntimeEvidenceSource::StderrLine => {
                        CaptureMode::Line
                    }
                };
                execution.bindings.insert(
                    declaration.name.clone(),
                    Binding {
                        name: declaration.name.clone(),
                        value: BoundValue::Text(captured),
                        declaration_span: declaration.declaration_span,
                        source: BindingSource {
                            action_index: execution.actions.len() - 1,
                            stream: declaration.source.stream(),
                            capture_mode,
                        },
                    },
                );
            }

            Step::AssertionBlock(block) => {
                record(RecordedStep::Assertion);
                // An `ignore` entry names the last action's process evidence, so it needs an
                // action exactly as a process expectation does.
                let names_process_evidence = if block
                    .expectations()
                    .iter()
                    .any(|expectation| expectation.required_evidence().needs_action_result())
                {
                    Some("a process expectation")
                } else if !block.ignores().is_empty() {
                    Some("an ignore entry")
                } else {
                    None
                };
                if let (Some(what), None) =
                    (names_process_evidence, &execution.checkpoint.last_action)
                {
                    return Err(StepAbort::Script(ScriptError {
                        message: format!(
                            "case '{}': {}assertion block at step {} uses {what} \
                             (exit, stdout, stderr) but no '$' action has run yet; \
                             the initial checkpoint has no last action result",
                            case_name,
                            phase,
                            step_idx + 1,
                        ),
                        diagnostic_code: Some(DiagnosticCode::SemanticExpectationRequiresAction),
                        origin: Some(origin),
                    }));
                }
                for expectation in block.expectations() {
                    // A file assertion path, a dir assertion subject path, and (for `dir`
                    // `contains`) its entry name, must all satisfy reportage's path / entry-name
                    // policy before evidence comparison begins. This is a semantic error, not an
                    // assertion failure. Recurses into `not` / `all` / `any` children so a
                    // `file`/`dir` assertion nested inside a logical composition is validated the
                    // same as a bare one — a composition combines assertion outcomes, it must
                    // never let an unvalidated path reach the filesystem.
                    // See docs/reference/semantic-diagnostics.md,
                    // docs/adr/20260704T112155Z_subject-first-file-assertion-syntax.md, and
                    // docs/adr/20260706T000000Z_subject-first-directory-assertion-syntax.md.
                    if let Err(semantic_err) = validate_expectation_paths(expectation) {
                        return Err(StepAbort::Script(ScriptError {
                            message: format!(
                                "case '{}': {}assertion block at step {} has an invalid \
                                 expectation: {semantic_err}",
                                case_name,
                                phase,
                                step_idx + 1,
                            ),
                            diagnostic_code: Some(semantic_err.code()),
                            origin: Some(origin),
                        }));
                    }
                }

                // Evaluate all expectations in the block independently. A `bytes equals`
                // expected value that fails to resolve (a missing/non-regular/unreadable
                // expected `WorkspacePath`, or a fixture reference error) is a test-definition
                // problem, not an assertion outcome: it aborts the case immediately as a
                // `ScriptError`, exactly like the path-policy check above.
                // See docs/adr/20260707T012055Z_contents-equals-evaluation.md.
                let expectation_results: Vec<ExpectationResult> = match block
                    .expectations()
                    .iter()
                    .map(|exp| {
                        evaluate_expectation_with_bindings(
                            exp,
                            &execution.checkpoint,
                            &execution.bindings,
                        )
                    })
                    .collect()
                {
                    Ok(results) => results,
                    Err(err) => {
                        return Err(StepAbort::Script(ScriptError {
                            message: format!(
                                "case '{}': {}assertion block at step {} has an unresolvable \
                                 bytes equals expected value: {}",
                                case_name,
                                phase,
                                step_idx + 1,
                                err.message,
                            ),
                            diagnostic_code: Some(err.diagnostic_code),
                            origin: Some(origin),
                        }));
                    }
                };

                let block_result = AssertionBlockResult {
                    origin,
                    expectations: expectation_results,
                    // Derived from the checkpoint this block actually evaluated
                    // against, not from how many actions the concrete case has
                    // run. Those differ at a phase-entry checkpoint: a case body
                    // assertion placed before the body's first action must not
                    // reference the last `before_each` action.
                    checkpoint_action_index: execution
                        .checkpoint
                        .last_action
                        .as_ref()
                        .map(|_| execution.actions.len() - 1),
                    ignores: block
                        .ignores()
                        .iter()
                        .map(|ignore| IgnoreRecord {
                            evidence: ignore.evidence,
                            reason: ignore.reason.clone(),
                        })
                        .collect(),
                };
                let failed = block_result.has_failures();
                execution.assertion_blocks.push(block_result);

                if failed {
                    return Ok(StepSequenceOutcome::AssertionFailed);
                }
            }
        }
    }

    Ok(StepSequenceOutcome::Completed)
}

fn capture_text(
    bytes: &[u8],
    source: RuntimeEvidenceSource,
) -> Result<TextValue, (String, DiagnosticCode)> {
    let mut value = std::str::from_utf8(bytes)
        .map_err(|_| {
            (
                "captured output is not valid UTF-8".to_string(),
                DiagnosticCode::StepBindingNonUtf8,
            )
        })?
        .to_string();
    if matches!(
        source,
        RuntimeEvidenceSource::StdoutLine | RuntimeEvidenceSource::StderrLine
    ) {
        if value.ends_with("\r\n") {
            value.truncate(value.len() - 2);
        } else if value.ends_with('\n') {
            value.pop();
        }
        if value.contains(['\r', '\n']) {
            return Err((
                "captured output contains more than one line".to_string(),
                DiagnosticCode::StepBindingNotSingleLine,
            ));
        }
    }
    Ok(TextValue::new(value))
}

/// Builds the case-local execution environment used for every `$` step in one concrete case.
///
/// When `commands` is empty this is equivalent to `env` (no case-local `bin` directory is
/// created, matching pre-config-command behavior exactly). When `commands` is non-empty, a fresh
/// `bin` directory is created under `workspace_root`, every registered command is materialized
/// into it as a shim, and that directory is prepended to `env`'s own PATH prefixes — so a
/// registered command shadows both `env`'s prefixes and the inherited `PATH`.
///
/// Shims are materialized per case, not once at config-parse time, because each concrete case has
/// its own isolated workspace and `bin` directory. See docs/reference/semantics.md — Execution order and
/// Command resolution through PATH shims.
pub(super) fn build_case_execution_environment(
    env: &ExecutionEnvironment,
    commands: &CommandRegistry,
    workspace_root: &Path,
) -> std::io::Result<ExecutionEnvironment> {
    if commands.is_empty() {
        return Ok(ExecutionEnvironment {
            path_prefixes: env.path_prefixes.clone(),
            coverage: env.coverage,
            supervision: env.supervision.clone(),
        });
    }

    let bin_dir = workspace_root.join("bin");
    std::fs::create_dir(&bin_dir)?;
    commands
        .materialize(&bin_dir)
        .map_err(|e| std::io::Error::other(e.to_string()))?;

    let mut path_prefixes = vec![bin_dir];
    path_prefixes.extend(env.path_prefixes.iter().cloned());
    Ok(ExecutionEnvironment {
        path_prefixes,
        coverage: env.coverage,
        supervision: env.supervision.clone(),
    })
}
