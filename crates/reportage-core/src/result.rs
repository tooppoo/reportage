use std::path::{Path, PathBuf};

use crate::diagnostic::{DiagnosticCode, DiagnosticLocation};
use crate::model::{LogicalOperator, ProcessEvidence, Script};
use crate::shim_event::ShimInvocationEvent;
use crate::supervision::{
    ActionStopReason, ActionTermination, CancelSignal, CleanupStatus, DEFAULT_ACTION_TIMEOUT,
    duration_ms,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CoverageCollectionState {
    #[default]
    Complete,
    Partial,
    Uncollected,
    Disabled,
}

impl CoverageCollectionState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Partial => "partial",
            Self::Uncollected => "uncollected",
            Self::Disabled => "disabled",
        }
    }
}

/// The captured output of a single `$` action step.
///
/// Produced by the executor and stored in the checkpoint as the last action
/// result. Recorded in `CaseResult` inside an [`ActionRecord`], which pairs it
/// with the step it ran from — a position this type deliberately does not
/// carry, since the executor cannot know it and a checkpoint has no use for it.
#[derive(Debug, Clone)]
pub struct ActionResult {
    pub command: String,
    /// Present only when the process terminated with a normal POSIX exit status (`0..=255`).
    /// `None` when terminated by a signal or left unreaped after forced termination.
    pub exit_code: Option<u8>,
    // Raw process output bytes, not decoded text. See docs/reference/semantics.md and the accompanying ADR
    // on raw byte semantics for stdout/stderr: non-UTF-8 output must survive unmodified through
    // capture and evaluation; lossy decoding is confined to display layers (CLI, artifact JSON's
    // optional `text` helper view).
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Shim invocation events collected from the action-scoped event directory.
    /// Empty when no protocol-compliant shim was observed during this action.
    pub shim_invocations: Vec<ShimInvocationEvent>,
    /// Runner-level warnings about shim event file parsing. Surfaced as diagnostics.
    /// Does not affect exit_code, stdout, or stderr.
    pub shim_event_parse_warnings: Vec<String>,
    /// Raw files an adapter wrote into this action's coverage directory, in path order.
    /// Empty when collection is disabled or nothing was written.
    /// Execution reach only: never evidence that an assertion verified anything.
    pub coverage: Vec<CoverageFile>,
    pub coverage_collection: CoverageCollectionState,
    pub termination: ActionTermination,
}

impl ActionResult {
    pub fn completed_for_test(
        command: impl Into<String>,
        exit_code: Option<u8>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    ) -> Self {
        let (reason, signal) = match exit_code {
            Some(_) => (ActionStopReason::Completed, None),
            None => (ActionStopReason::Signal, Some(9)),
        };
        Self {
            command: command.into(),
            exit_code,
            stdout,
            stderr,
            shim_invocations: vec![],
            shim_event_parse_warnings: vec![],
            coverage: vec![],
            coverage_collection: CoverageCollectionState::Complete,
            termination: ActionTermination {
                reason,
                cleanup: CleanupStatus::Clean,
                signal,
                timeout_ms: Some(duration_ms(DEFAULT_ACTION_TIMEOUT)),
            },
        }
    }
}

/// One raw coverage file, kept byte for byte and never interpreted by the core.
/// See docs/adr/20261218T120000Z_case-addressable-coverage-evidence.md.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageFile {
    /// `/`-separated path relative to the action's coverage directory.
    pub path: String,
    pub bytes: Vec<u8>,
}

/// The kind and actual vs. expected values of a single evaluated expectation.
#[derive(Debug)]
pub enum ExpectationKind {
    Exit {
        expected: u8,
        actual: Option<u8>,
    },
    StdoutContains {
        expected_source: TextValueProvenance,
        actual: Vec<u8>,
    },
    StderrContains {
        expected_source: TextValueProvenance,
        actual: Vec<u8>,
    },
    StdoutEmpty {
        actual: Vec<u8>,
    },
    StderrEmpty {
        actual: Vec<u8>,
    },
    FileExists {
        path: String,
        observation: FileExistsObservation,
    },
    FileContains {
        path: String,
        expected_source: TextValueProvenance,
        observation: FileContentObservation,
    },
    FileContentsEquals {
        path: String,
        expected_source: ContentsEqualsExpectedSource,
        observation: ContentsEqualsObservation,
    },
    StdoutContentsEquals {
        expected_source: ContentsEqualsExpectedSource,
        comparison: ContentsEqualsComparison,
    },
    StderrContentsEquals {
        expected_source: ContentsEqualsExpectedSource,
        comparison: ContentsEqualsComparison,
    },
    FileTextEquals {
        path: String,
        expected_source: TextValueProvenance,
        observation: ContentsEqualsObservation,
    },
    StdoutTextEquals {
        expected_source: TextValueProvenance,
        comparison: ContentsEqualsComparison,
    },
    StderrTextEquals {
        expected_source: TextValueProvenance,
        comparison: ContentsEqualsComparison,
    },
    DirExists {
        path: String,
        observation: DirExistsObservation,
    },
    DirContains {
        path: String,
        expected_entry: String,
        observation: DirContainsObservation,
    },
    /// A `not` / `all` / `any` logical composition.
    /// `children` holds each nested expectation's own result (independently evaluated, never flipped by a `not`), so which child passed or failed is never lost — see docs/reference/semantics.md — Logical composition.
    Logical {
        operator: LogicalOperator,
        children: Vec<ExpectationResult>,
    },
}

impl ExpectationKind {
    /// The stable diagnostic code for a failing expectation of this kind, if one is defined.
    /// Passing expectations, and expectation kinds without a dedicated diagnostic code, return `None`.
    ///
    /// `Exit` / `StdoutContains` / `StderrContains` / `StdoutEmpty` / `StderrEmpty` are not
    /// covered here: unlike `File*`/`Dir*`, they carry no independent "observation" enum that
    /// already encodes pass/fail, so determining their code requires the sibling
    /// `ExpectationResult.passed` computed during evaluation. See
    /// `ExpectationResult::failure_diagnostic_code`.
    ///
    /// See docs/reference/semantic-diagnostics.md.
    pub fn failure_diagnostic_code(&self) -> Option<DiagnosticCode> {
        match self {
            ExpectationKind::FileExists { observation, .. } => match observation {
                FileExistsObservation::RegularFile => None,
                FileExistsObservation::Missing => Some(DiagnosticCode::AssertionFileExistsMissing),
                FileExistsObservation::NotRegularFile => {
                    Some(DiagnosticCode::AssertionFileExistsNotAFile)
                }
            },
            ExpectationKind::FileContains { observation, .. } => match observation {
                FileContentObservation::Found => None,
                FileContentObservation::NotFound => {
                    Some(DiagnosticCode::AssertionFileTextContainsMismatch)
                }
                FileContentObservation::Missing
                | FileContentObservation::NotRegularFile
                | FileContentObservation::Unreadable
                | FileContentObservation::NotUtf8 => {
                    Some(DiagnosticCode::AssertionFileTextContainsPreconditionUnmet)
                }
            },
            ExpectationKind::FileContentsEquals { observation, .. } => match observation {
                ContentsEqualsObservation::Compared(comparison) => match comparison.outcome {
                    ContentsEqualsOutcome::Match => None,
                    ContentsEqualsOutcome::Mismatch(_) => {
                        Some(DiagnosticCode::AssertionFileBytesEqualsMismatch)
                    }
                },
                ContentsEqualsObservation::ActualMissing => {
                    Some(DiagnosticCode::AssertionFileBytesEqualsActualMissing)
                }
                ContentsEqualsObservation::ActualNotRegularFile => {
                    Some(DiagnosticCode::AssertionFileBytesEqualsActualNotARegularFile)
                }
                ContentsEqualsObservation::ActualUnreadable => {
                    Some(DiagnosticCode::AssertionFileBytesEqualsActualUnreadable)
                }
            },
            ExpectationKind::StdoutContentsEquals { comparison, .. } => match comparison.outcome {
                ContentsEqualsOutcome::Match => None,
                ContentsEqualsOutcome::Mismatch(_) => {
                    Some(DiagnosticCode::AssertionStdoutBytesEqualsMismatch)
                }
            },
            ExpectationKind::StderrContentsEquals { comparison, .. } => match comparison.outcome {
                ContentsEqualsOutcome::Match => None,
                ContentsEqualsOutcome::Mismatch(_) => {
                    Some(DiagnosticCode::AssertionStderrBytesEqualsMismatch)
                }
            },
            ExpectationKind::FileTextEquals { observation, .. } => match observation {
                ContentsEqualsObservation::Compared(comparison) => match comparison.outcome {
                    ContentsEqualsOutcome::Match => None,
                    ContentsEqualsOutcome::Mismatch(_) => {
                        Some(DiagnosticCode::AssertionFileTextEqualsMismatch)
                    }
                },
                ContentsEqualsObservation::ActualMissing => {
                    Some(DiagnosticCode::AssertionFileTextEqualsActualMissing)
                }
                ContentsEqualsObservation::ActualNotRegularFile => {
                    Some(DiagnosticCode::AssertionFileTextEqualsActualNotARegularFile)
                }
                ContentsEqualsObservation::ActualUnreadable => {
                    Some(DiagnosticCode::AssertionFileTextEqualsActualUnreadable)
                }
            },
            ExpectationKind::StdoutTextEquals { comparison, .. } => match comparison.outcome {
                ContentsEqualsOutcome::Match => None,
                ContentsEqualsOutcome::Mismatch(_) => {
                    Some(DiagnosticCode::AssertionStdoutTextEqualsMismatch)
                }
            },
            ExpectationKind::StderrTextEquals { comparison, .. } => match comparison.outcome {
                ContentsEqualsOutcome::Match => None,
                ContentsEqualsOutcome::Mismatch(_) => {
                    Some(DiagnosticCode::AssertionStderrTextEqualsMismatch)
                }
            },
            ExpectationKind::DirExists { observation, .. } => match observation {
                DirExistsObservation::Directory => None,
                DirExistsObservation::Missing => Some(DiagnosticCode::AssertionDirExistsMissing),
                DirExistsObservation::NotADirectory => {
                    Some(DiagnosticCode::AssertionDirExistsNotADirectory)
                }
            },
            ExpectationKind::DirContains { observation, .. } => match observation {
                DirContainsObservation::Found => None,
                DirContainsObservation::EntryMissing => {
                    Some(DiagnosticCode::AssertionDirContainsEntryMissing)
                }
                DirContainsObservation::SubjectMissing => {
                    Some(DiagnosticCode::AssertionDirContainsSubjectMissing)
                }
                DirContainsObservation::SubjectNotADirectory => {
                    Some(DiagnosticCode::AssertionDirContainsSubjectNotADirectory)
                }
                DirContainsObservation::SubjectUnreadable => {
                    Some(DiagnosticCode::AssertionDirContainsSubjectUnreadable)
                }
            },
            _ => None,
        }
    }
}

/// What was observed on the filesystem for a `file <"path"> exists` expectation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileExistsObservation {
    /// `path` resolves (following symlinks) to a regular file.
    RegularFile,
    /// `path` resolves to something other than a regular file (e.g. a directory).
    NotRegularFile,
    /// `path` does not exist (including a broken symlink).
    Missing,
}

/// Runtime compatibility model for the evaluated result of a `file <"path"> text contains "<text>"` expectation.
///
/// The evaluator's expectation layer constructs this after interpreting raw filesystem bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileContentObservation {
    /// `path` is a readable UTF-8 regular file whose content contains the expected substring.
    Found,
    /// `path` is a readable UTF-8 regular file, but its content does not contain the expected substring.
    NotFound,
    /// `path` does not exist.
    Missing,
    /// `path` exists but is not a regular file (e.g. a directory).
    NotRegularFile,
    /// `path` is a regular file but could not be read.
    Unreadable,
    /// `path` is a regular file, but its content is not valid UTF-8.
    NotUtf8,
}

/// Where a `bytes equals` expected value came from, for display purposes only.
///
/// Carries the raw path/reference string as written in the script, not a resolved
/// filesystem path: a `Fixture` reference resolves relative to the `*.repor` file's
/// directory, which is not otherwise visible in an `ExpectationKind`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentsEqualsExpectedSource {
    /// A `<"...">` workspace path literal.
    Workspace(String),
    /// An `@"..."` fixture reference literal.
    Fixture(String),
}

/// Where an expected `TextValue` came from, for display purposes only.
///
/// Re-exported from the resolver that produces it: an expectation records the
/// provenance resolution already attached, rather than deriving a second
/// display model by re-examining the source expression.
///
/// The runtime comparison always operates on the resolved `TextValue`'s UTF-8 bytes,
/// which are identical regardless of source form; only diagnostic rendering may
/// differentiate on the form (e.g. to show heredoc body line numbers).
/// See docs/adr — text equals evaluation.
pub use crate::text_value::TextValueProvenance;

/// A completed byte-for-byte `bytes equals` comparison: the full actual and expected
/// byte buffers (kept for artifact evidence, exactly like `ExpectationKind::StdoutContains`
/// keeps full captured output), plus the resulting [`ContentsEqualsOutcome`].
///
/// CLI diagnostic rendering must never print `actual` / `expected` in full — only a
/// bounded, escaped window derived from [`ContentsMismatch`]. See docs/reference/semantic-diagnostics.md.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentsEqualsComparison {
    pub actual: Vec<u8>,
    pub expected: Vec<u8>,
    pub outcome: ContentsEqualsOutcome,
}

impl ContentsEqualsComparison {
    /// Compares `actual` and `expected` byte-for-byte, with no normalization of any kind.
    pub fn compare(actual: Vec<u8>, expected: Vec<u8>) -> Self {
        let outcome = match first_byte_diff(&actual, &expected) {
            None => ContentsEqualsOutcome::Match,
            Some(offset) => ContentsEqualsOutcome::Mismatch(ContentsMismatch {
                actual_len: actual.len(),
                expected_len: expected.len(),
                first_diff_offset: offset,
            }),
        };
        ContentsEqualsComparison {
            actual,
            expected,
            outcome,
        }
    }
}

/// The outcome of a byte-for-byte `bytes equals` comparison. See docs/reference/semantic-diagnostics.md.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentsEqualsOutcome {
    Match,
    Mismatch(ContentsMismatch),
}

/// Bounded facts about a `bytes equals` byte mismatch, sufficient to render a bounded,
/// escaped diagnostic without printing the full actual/expected byte buffers.
/// See docs/reference/semantic-diagnostics.md — `bytes equals` mismatch diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentsMismatch {
    pub actual_len: usize,
    pub expected_len: usize,
    /// Byte offset of the first differing byte. When one buffer is a strict prefix of
    /// the other, this is the shorter buffer's length (the point truncation begins).
    pub first_diff_offset: usize,
}

/// The first byte offset at which `a` and `b` differ, or `None` if they are equal.
/// A length mismatch where one is a prefix of the other counts as differing at the
/// shorter buffer's length (e.g. a missing trailing newline).
fn first_byte_diff(a: &[u8], b: &[u8]) -> Option<usize> {
    let common_len = a.len().min(b.len());
    for i in 0..common_len {
        if a[i] != b[i] {
            return Some(i);
        }
    }
    if a.len() != b.len() {
        Some(common_len)
    } else {
        None
    }
}

/// Runtime compatibility model for an evaluated `file <"path"> bytes equals <expected>` or `text equals <expected>` expectation.
///
/// Unlike the expected side (a test-definition error when unavailable), a missing /
/// non-regular / unreadable actual `file` is the subject under test failing to produce
/// the expected output, so it is always an assertion failure. See docs/reference/semantic-diagnostics.md.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentsEqualsObservation {
    Compared(ContentsEqualsComparison),
    /// The actual path does not exist.
    ActualMissing,
    /// The actual path exists but is not a regular file (e.g. a directory).
    ActualNotRegularFile,
    /// The actual path is a regular file but could not be read.
    ActualUnreadable,
}

/// What was observed on the filesystem for a `dir <"path"> exists` expectation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirExistsObservation {
    /// `path` resolves (following symlinks) to a directory.
    Directory,
    /// `path` resolves to something other than a directory (e.g. a regular file).
    NotADirectory,
    /// `path` does not exist (including a broken symlink).
    Missing,
}

/// Runtime compatibility model for the evaluated result of a `dir <"path"> contains "<name>"` expectation.
///
/// The evaluator's expectation layer constructs this after comparing the expected name with raw direct-child entry names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirContainsObservation {
    /// `path` is a directory containing an entry named `name`, directly under `path`.
    Found,
    /// `path` is a directory, but it has no entry named `name` directly under it.
    EntryMissing,
    /// `path` does not exist.
    SubjectMissing,
    /// `path` exists but is not a directory (e.g. a regular file).
    SubjectNotADirectory,
    /// `path` is a directory, but its entries could not be read (e.g. a permission error).
    SubjectUnreadable,
}

/// The result of evaluating one expectation within an assertion block.
///
/// Failures are reported per expectation, independently of other expectations in the same block.
/// See docs/reference/semantics.md — Expectation.
#[derive(Debug)]
pub struct ExpectationResult {
    pub kind: ExpectationKind,
    pub passed: bool,
}

impl ExpectationResult {
    /// The stable diagnostic code for this expectation, if it failed and one is defined.
    ///
    /// Delegates to [`ExpectationKind::failure_diagnostic_code`] for kinds whose own
    /// observation already encodes pass/fail (`File*`/`Dir*`). For `Exit` / `StdoutContains` /
    /// `StderrContains` / `StdoutEmpty` / `StderrEmpty`, which carry no such observation, this
    /// gates on `passed` directly instead of re-deriving pass/fail from `expected`/`actual`
    /// (that comparison already happened once, in the evaluator).
    pub fn failure_diagnostic_code(&self) -> Option<DiagnosticCode> {
        if self.passed {
            return None;
        }
        match &self.kind {
            ExpectationKind::Exit { .. } => Some(DiagnosticCode::AssertionExitMismatch),
            ExpectationKind::StdoutContains { .. } => {
                Some(DiagnosticCode::AssertionStdoutTextContainsMismatch)
            }
            ExpectationKind::StderrContains { .. } => {
                Some(DiagnosticCode::AssertionStderrTextContainsMismatch)
            }
            ExpectationKind::StdoutEmpty { .. } => Some(DiagnosticCode::AssertionStdoutNotEmpty),
            ExpectationKind::StderrEmpty { .. } => Some(DiagnosticCode::AssertionStderrNotEmpty),
            other => other.failure_diagnostic_code(),
        }
    }
}

/// Which source block a step belongs to.
///
/// A step index alone cannot locate a step, because `before_each` and a case
/// body are separate source blocks that each number their steps from zero. The
/// phase is what makes a [`StepOrigin`] unambiguous.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepPhase {
    /// The module-level `before_each` block, replayed inside each concrete
    /// case. Its `step_index` is local to that block, so it restarts at zero
    /// independently of the case body it precedes.
    BeforeEach,
    /// The case body.
    Case,
}

/// Where a step-attributed result or diagnostic occurred.
///
/// `step_index` is phase-local and 0-based, and counts every step kind —
/// action, assertion block, binding, and write alike — so it indexes directly
/// into that phase's own step list. Human-readable output may present it as a
/// 1-based step number; internal consumers must not renumber it.
///
/// Unrelated to the `origin` field of a JSON diagnostic (see
/// `run_result::case_json`), which identifies the source file or test a
/// diagnostic belongs to rather than a position within a step list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepOrigin {
    pub phase: StepPhase,
    pub step_index: usize,
}

impl StepOrigin {
    pub fn new(phase: StepPhase, step_index: usize) -> Self {
        Self { phase, step_index }
    }
}

/// The result of evaluating one assertion block.
///
/// All expectations within the block are evaluated; `has_failures` reflects whether any of them failed.
/// See docs/reference/semantics.md — Assertion block.
#[derive(Debug)]
pub struct AssertionBlockResult {
    /// Which step of which phase this assertion block is.
    pub origin: StepOrigin,
    pub expectations: Vec<ExpectationResult>,
    /// Index into the case's `actions` of the action-updated checkpoint this block
    /// evaluated process expectations against.
    ///
    /// `None` means the block ran at the phase-entry checkpoint of its own
    /// [`StepOrigin::phase`] — the setup-entry checkpoint for `before_each`, the
    /// body-entry checkpoint for a case body — which has no last action result. A
    /// case body's first assertion reports `None` even when `before_each` already
    /// ran actions, because the body-entry checkpoint does not carry their process
    /// evidence. `None` is only reachable when the block has no process expectation
    /// (`exit`/`stdout`/`stderr`) — see `execute_steps`'s "uses a process expectation
    /// ... but no '$' action has run yet" check.
    pub checkpoint_action_index: Option<usize>,
    /// The block's `ignore` entries, in source order. They are recorded, never evaluated.
    pub ignores: Vec<IgnoreRecord>,
}

/// An `ignore` entry of an evaluated assertion block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoreRecord {
    pub evidence: ProcessEvidence,
    pub reason: String,
}

impl AssertionBlockResult {
    /// Returns true if one or more expectations in this block failed.
    pub fn has_failures(&self) -> bool {
        self.expectations.iter().any(|e| !e.passed)
    }
}

/// Why a concrete case was suppressed before execution started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    RunTimedOut,
    Cancelled,
}

impl SkipReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RunTimedOut => "run_timed_out",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Structured detail for a case stopped by timeout or external cancellation.
#[derive(Debug, Clone)]
pub struct CaseInterruption {
    pub message: String,
    pub diagnostic_code: DiagnosticCode,
    pub origin: Option<StepOrigin>,
}

/// The outcome of a concrete case execution.
#[derive(Debug)]
pub enum CaseStatus {
    Pass,
    Fail,
    /// A structural problem with the test script itself: empty assertion block, process expectation at the initial checkpoint, etc.
    ScriptError(ScriptError),
    /// A runtime infrastructure failure: cannot spawn the shell, cannot create the case workspace, a side-effecting step (`write`) failed at runtime, etc.
    RuntimeError(RuntimeError),
    /// An action or the overall run exceeded its configured deadline during this case.
    TimedOut(CaseInterruption),
    /// External signal cancellation stopped this case before completion.
    Cancelled(CaseInterruption),
    /// Suppressed before starting because the run had already timed out or been cancelled.
    Skipped(SkipReason),
}

/// Structured detail for a [`CaseStatus::ScriptError`].
///
/// Covers both parse-domain problems detected at evaluation time (e.g. a missing
/// assertion block, which reuses `DiagnosticCode::ParseMissingAssertionBlock`) and
/// semantic errors (e.g. a path policy violation, or a process expectation used
/// before any action has run). `diagnostic_code` and `origin` let callers
/// (CLI rendering, the `--format=json` renderer) surface the failure structurally
/// instead of parsing it back out of `message`.
#[derive(Debug)]
pub struct ScriptError {
    pub message: String,
    /// The stable diagnostic code for this failure, when one is defined.
    pub diagnostic_code: Option<DiagnosticCode>,
    /// The step this failure occurred at, when applicable.
    /// `None` for case-level problems not tied to one step (e.g. a missing assertion block).
    pub origin: Option<StepOrigin>,
}

/// Structured detail for a [`CaseStatus::RuntimeError`].
///
/// A runtime error can originate from a side-effecting step with its own stable
/// diagnostic code (e.g. `step.write.target_exists`); `diagnostic_code` and
/// `origin` let callers (CLI rendering, the `result.json` artifact) surface
/// that structurally instead of parsing it back out of `message`.
#[derive(Debug)]
pub struct RuntimeError {
    pub message: String,
    /// The stable diagnostic code for this failure, when one is defined.
    /// `None` for infrastructure failures that predate a diagnostic code
    /// (e.g. shell spawn failure, workspace creation failure).
    pub diagnostic_code: Option<DiagnosticCode>,
    /// The step this failure occurred at, when applicable.
    pub origin: Option<StepOrigin>,
}

/// One `$` action a concrete case executed, paired with where in the case it
/// came from.
///
/// The origin is not part of what the executor captured, so it is recorded
/// here rather than added to [`ActionResult`]: a checkpoint's last action
/// result is evidence about a process, and has no use for a step position.
///
/// Actions are numbered across the whole concrete case in execution order, so
/// a `before_each` action and a case body action share one sequence. The
/// `origin` says which block a given action was written in; its index into
/// `CaseResult::actions` says when it ran.
#[derive(Debug)]
pub struct ActionRecord {
    pub origin: StepOrigin,
    pub result: ActionResult,
}

/// One attempted step, including a step that ended the case with an error.
#[derive(Debug)]
pub struct StepRecord {
    pub origin: StepOrigin,
    pub source: Option<crate::model::StepSource>,
    pub kind: RecordedStep,
}

#[derive(Debug)]
pub enum RecordedStep {
    Write {
        path: String,
        /// Names of the bindings the content substituted, in source order
        /// without repeats. Names only: the written value is never recorded.
        binding_refs: Vec<String>,
    },
    Binding {
        name: String,
        action_index: usize,
        stream: crate::model::OutputSource,
    },
    Action {
        duration: std::time::Duration,
    },
    Assertion,
}

/// The full result of one concrete case.
#[derive(Debug)]
pub struct CaseResult {
    pub steps: Vec<StepRecord>,
    pub name: String,
    /// Source file this case was loaded from. Set by the caller after evaluation.
    pub source_path: Option<PathBuf>,
    pub status: CaseStatus,
    pub actions: Vec<ActionRecord>,
    pub assertion_blocks: Vec<AssertionBlockResult>,
    /// Number of side-effecting steps (`write`, etc.) that ran to completion
    /// before this case finished, including `before_each` steps replayed into
    /// this concrete case's workspace. See [`RunSummary::steps_executed`].
    pub side_effects_executed: usize,
}

/// Kind of a file-level error encountered during the pre-execution validation phase.
#[derive(Debug)]
pub enum FileErrorKind {
    /// The file could not be read (e.g. missing, permission denied). Carries no diagnostic
    /// code: this predates parsing, so no `parse.*` / `semantic.*` code applies.
    ReadError(String),
    /// The file was read but failed to parse. `diagnostic_code` is the stable code the parser
    /// attached to this failure (see `parser::ParseError::code`). `location` is the parser's own
    /// line/column for the failure (see `parser::ParseError::to_diagnostic`); every `ParseError`
    /// variant carries one, unlike the evaluator-side `ScriptError` / `RuntimeError` below, whose
    /// source ranges are not yet tracked.
    ParseError {
        message: String,
        diagnostic_code: DiagnosticCode,
        location: Option<DiagnosticLocation>,
    },
}

/// A file-level error: a test file that could not be read or parsed.
///
/// Collected during the pre-execution validation phase.
/// If any file errors exist, no `$` actions execute from any file.
/// See docs/reference/execution-model.md — Suite pre-execution validation.
#[derive(Debug)]
pub struct FileError {
    pub source_path: PathBuf,
    pub kind: FileErrorKind,
}

/// A test file that has been read and parsed successfully.
///
/// Used to carry the script to the evaluation phase after pre-execution validation.
pub struct ValidatedFile {
    pub source_path: PathBuf,
    pub script: Script,
}

impl CaseResult {
    pub fn skipped(name: impl Into<String>, source_path: &Path, reason: SkipReason) -> Self {
        Self {
            steps: vec![],
            name: name.into(),
            source_path: Some(source_path.to_path_buf()),
            status: CaseStatus::Skipped(reason),
            actions: vec![],
            assertion_blocks: vec![],
            side_effects_executed: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunInterruption {
    RunTimedOut { limit_ms: u64 },
    Cancelled(CancelSignal),
}

/// The result of a complete run (all concrete cases from all files).
#[derive(Debug, Default)]
pub struct ExecutionReport {
    pub cases: Vec<CaseResult>,
    /// File-level errors from the pre-execution validation phase.
    pub file_errors: Vec<FileError>,
    /// How a run that finds no cases is judged; set from the CLI's `--fail-on-no-cases`.
    pub no_cases: NoCasesPolicy,
    /// Whether actions were given a coverage directory, so consumers can tell "off" from "nothing written".
    pub coverage: CoverageCollection,
    /// Run-wide timeout or external signal cancellation, when one occurred.
    pub interruption: Option<RunInterruption>,
}

/// Whether the runner gives every action a fresh `REPORTAGE_COVERAGE_DIR` and records the files written there.
/// On by default; `coverage { collect #false }` or `--no-coverage` turns it off.
/// See docs/adr/20261218T120000Z_case-addressable-coverage-evidence.md.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CoverageCollection {
    #[default]
    Enabled,
    Disabled,
}

/// How a run whose valid input produced zero concrete cases is judged.
///
/// The default keeps a zero-case run a no-op success (exit code 0), the policy in docs/adr/20260703T000000Z_empty-and-whitespace-scripts-are-no-op-success.md.
/// `Fail` is the opt-in for callers such as CI, where a run that tested nothing usually means a broken selection rather than an empty suite.
/// See docs/adr/20261213T181500Z_opt-in-failure-for-zero-case-runs.md.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NoCasesPolicy {
    #[default]
    Succeed,
    Fail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunSummary {
    pub noop: bool,
    pub cases_total: usize,
    pub cases_passed: usize,
    pub cases_failed: usize,
    pub steps_executed: usize,
    pub assertions_total: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunOutcome {
    pub status: &'static str,
    pub exit_code: i32,
}

impl ExecutionReport {
    /// A no-op run has valid selected input but no concrete cases to execute.
    pub fn is_noop(&self) -> bool {
        self.file_errors.is_empty() && self.cases.is_empty()
    }

    /// Whether this run is a no-op that [`NoCasesPolicy::Fail`] turns into an error.
    ///
    /// The run stays a no-op either way (`is_noop` describes what was executed, not how it is judged); only its exit code and top-level status change.
    pub fn is_rejected_noop(&self) -> bool {
        self.no_cases == NoCasesPolicy::Fail && self.is_noop()
    }

    pub fn summary(&self) -> RunSummary {
        let cases_total = self.cases.len();
        let cases_passed = self
            .cases
            .iter()
            .filter(|case| matches!(case.status, CaseStatus::Pass))
            .count();
        let cases_failed = cases_total.saturating_sub(cases_passed);
        let steps_executed = self
            .cases
            .iter()
            .map(|case| case.actions.len() + case.side_effects_executed)
            .sum();
        let assertions_total = self
            .cases
            .iter()
            .flat_map(|case| &case.assertion_blocks)
            .map(|block| block.expectations.len())
            .sum();

        RunSummary {
            noop: self.is_noop(),
            cases_total,
            cases_passed,
            cases_failed,
            steps_executed,
            assertions_total,
        }
    }

    /// Canonical top-level status and process exit code for the run.
    ///
    /// External signal cancellation takes precedence (`130` for `SIGINT`, `143` for `SIGTERM`).
    /// Otherwise severity order is: `3` (runtime error) > `2` (script/config error) > `5` (timeout) > `1` (assertion failure) > `0` (pass).
    /// See docs/reference/exit-codes.md for the full table and precedence rule.
    pub fn outcome(&self) -> RunOutcome {
        if let Some(RunInterruption::Cancelled(signal)) = self.interruption {
            return RunOutcome {
                status: "cancelled",
                exit_code: signal.exit_code(),
            };
        }
        if self.cases.iter().any(|c| {
            matches!(
                c.status,
                CaseStatus::Cancelled(_) | CaseStatus::Skipped(SkipReason::Cancelled)
            )
        }) {
            return RunOutcome {
                status: "cancelled",
                exit_code: CancelSignal::SigInt.exit_code(),
            };
        }
        if !self.file_errors.is_empty() || self.is_rejected_noop() {
            return RunOutcome {
                status: "error",
                exit_code: 2,
            };
        }
        let mut has_runtime_error = false;
        let mut has_script_error = false;
        let mut has_timeout =
            matches!(self.interruption, Some(RunInterruption::RunTimedOut { .. }));
        let mut has_failure = false;

        for case in &self.cases {
            match &case.status {
                CaseStatus::RuntimeError(_) => has_runtime_error = true,
                CaseStatus::ScriptError(_) => has_script_error = true,
                CaseStatus::TimedOut(_) | CaseStatus::Skipped(SkipReason::RunTimedOut) => {
                    has_timeout = true;
                }
                CaseStatus::Fail => has_failure = true,
                CaseStatus::Pass
                | CaseStatus::Cancelled(_)
                | CaseStatus::Skipped(SkipReason::Cancelled) => {}
            }
        }

        if has_runtime_error {
            RunOutcome {
                status: "error",
                exit_code: 3,
            }
        } else if has_script_error {
            RunOutcome {
                status: "error",
                exit_code: 2,
            }
        } else if has_timeout {
            RunOutcome {
                status: "timed_out",
                exit_code: 5,
            }
        } else if has_failure {
            RunOutcome {
                status: "failed",
                exit_code: 1,
            }
        } else {
            RunOutcome {
                status: "passed",
                exit_code: 0,
            }
        }
    }

    pub fn exit_code(&self) -> i32 {
        self.outcome().exit_code
    }
}
