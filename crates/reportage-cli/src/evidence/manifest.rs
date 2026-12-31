//! The Rust shape of the artifact manifest `result.json`, schemaVersion 5.
//!
//! The contract itself is stated in `spec/artifacts/run-result/schema.internal.json`; this is the
//! reader's view of it. Graph and usage rely on this model; verify also validates the public
//! schema using `jsonschema`. `tests.rs` beside this file compares the two on damaged manifests and lists every kind
//! of violation this model lets through, so a change to only one of them fails there.
//!
//! The structs model the *full* contract, including shapes no fixture produces, in the schema's
//! order. `tests/run_result_fixtures/typed_consumer_model.rs` reads producer output through them.

// Fields are checked by being deserialized; nothing reads them afterwards.
#![allow(dead_code)]

use std::num::{NonZeroU32, NonZeroU64};

use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// Reads an optional member that must not be `null`: the contract allows it to be absent only.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RunResultDocument {
    schema_version: u32,
    tool: Tool,
    status: TopStatus,
    process_exit_code: i32,
    noop: bool,
    coverage: CoverageSetting,
    summary: Summary,
    diagnostics: Vec<Diagnostic>,
    tests: Vec<TestEntry>,
}

/// Whether actions were given a coverage directory during this run.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CoverageSetting {
    collect: bool,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum TopStatus {
    Passed,
    Failed,
    Error,
    TimedOut,
    Cancelled,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Tool {
    name: String,
    version: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Summary {
    scripts: u32,
    actions: u32,
    assertions: u32,
    passed: u32,
    failed: u32,
    errors: u32,
    timed_out: u32,
    cancelled: u32,
    skipped: u32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Diagnostic {
    id: String,
    category: Category,
    severity: Severity,
    message: String,
    origin: Origin,
    /// `null` or a `Location`, but never missing: naming a deserializer turns off serde's
    /// treatment of a missing `Option` as `None`.
    #[serde(deserialize_with = "Option::deserialize")]
    location: Option<Location>,
    #[serde(default, deserialize_with = "present")]
    code: Option<String>,
    /// Present only when the diagnostic is attributed to a step.
    #[serde(default, deserialize_with = "present")]
    step: Option<StepOrigin>,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Category {
    Parse,
    Semantic,
    Runtime,
    Assertion,
    Internal,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Severity {
    Error,
    Failure,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Origin {
    Source { source: String },
    Test { test: String },
    Run {},
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Location {
    line: NonZeroU32,
    column: Option<NonZeroU32>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum SkipReason {
    RunTimedOut {},
    Cancelled {},
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct TestEntry {
    id: String,
    name: String,
    #[serde(deserialize_with = "Option::deserialize")]
    path: Option<String>,
    status: TestStatus,
    #[serde(default, deserialize_with = "present")]
    skip_reason: Option<SkipReason>,
    actions: Vec<Action>,
    assertions: Vec<Assertion>,
    ignores: Vec<Ignore>,
    steps: Vec<ExecutionStep>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Ignore {
    id: String,
    step: StepOrigin,
    checkpoint: String,
    subject: IgnoredEvidence,
    reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
enum IgnoredEvidence {
    Stdout,
    Stderr,
    Exit,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SourceRange {
    start_line: NonZeroU32,
    end_line: NonZeroU32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ExpectationSource {
    source_range: SourceRange,
    source: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum ExecutionStep {
    #[serde(rename_all = "camelCase")]
    Write {
        status: StepStatus,
        step: StepOrigin,
        #[serde(default, deserialize_with = "present")]
        source: Option<String>,
        #[serde(default, deserialize_with = "present")]
        source_range: Option<SourceRange>,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
        path: String,
        #[serde(default, deserialize_with = "present")]
        binding_refs: Option<Vec<String>>,
    },
    #[serde(rename_all = "camelCase")]
    Action {
        status: ActionStepStatus,
        step: StepOrigin,
        #[serde(default, deserialize_with = "present")]
        source: Option<String>,
        #[serde(default, deserialize_with = "present")]
        source_range: Option<SourceRange>,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
        duration_ms: u64,
        #[serde(default, deserialize_with = "present")]
        action_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Binding {
        status: StepStatus,
        step: StepOrigin,
        #[serde(default, deserialize_with = "present")]
        source: Option<String>,
        #[serde(default, deserialize_with = "present")]
        source_range: Option<SourceRange>,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
        name: String,
        stream: Stream,
        action_ref: String,
    },
    #[serde(rename_all = "camelCase")]
    Assertion {
        status: AssertionStepStatus,
        step: StepOrigin,
        #[serde(default, deserialize_with = "present")]
        source: Option<String>,
        #[serde(default, deserialize_with = "present")]
        source_range: Option<SourceRange>,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
        #[serde(default, deserialize_with = "present")]
        expectation_sources: Option<Vec<ExpectationSource>>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
enum StepStatus {
    Completed,
    Error,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ActionStepStatus {
    Completed,
    TimedOut,
    Cancelled,
    Error,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
enum AssertionStepStatus {
    Passed,
    Failed,
    Error,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Stream {
    Stdout,
    Stderr,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
enum CaptureMode {
    Exact,
    Line,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
enum TextForm {
    String,
    Heredoc,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum TestStatus {
    Passed,
    Failed,
    Error,
    TimedOut,
    Cancelled,
    Skipped,
}

/// Mirrors the schema's `StepOrigin`: which block a step belongs to, and its
/// 0-based position within that block.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct StepOrigin {
    phase: StepPhase,
    index: usize,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum StepPhase {
    BeforeEach,
    Case,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TerminationReason {
    Completed,
    Signal,
    ActionTimedOut,
    RunTimedOut,
    Cancelled,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TerminationCleanup {
    Clean,
    EscalatedSigkill,
    Unreaped,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CoverageCollectionState {
    Complete,
    Partial,
    Uncollected,
    Disabled,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ActionTermination {
    reason: TerminationReason,
    cleanup: TerminationCleanup,
    #[serde(deserialize_with = "Option::deserialize")]
    timeout_ms: Option<NonZeroU64>,
    #[serde(default, deserialize_with = "present")]
    signal: Option<NonZeroU32>,
    #[serde(default, deserialize_with = "present")]
    diagnostic_ref: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Action {
    id: String,
    command: String,
    step: StepOrigin,
    #[serde(deserialize_with = "Option::deserialize")]
    exit_code: Option<u8>,
    stdout: EvidenceReference,
    stderr: EvidenceReference,
    termination: ActionTermination,
    coverage_collection: CoverageCollectionState,
    #[serde(default)]
    shim_invocations: Vec<Value>,
    #[serde(default)]
    shim_event_parse_warnings: Vec<String>,
    /// Raw coverage files an adapter wrote during this action; absent when none were collected.
    #[serde(default)]
    coverage: Vec<EvidenceReference>,
}

/// The `{ artifactRef, sizeBytes, sha256 }` evidence reference triple.
/// `sha256` is required here, unlike the `--format=json` stdout contract's two-field reference.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct EvidenceReference {
    artifact_ref: String,
    size_bytes: u64,
    sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Assertion {
    id: String,
    status: Status,
    step: StepOrigin,
    checkpoint: String,
    expectation: Expectation,
    #[serde(default, deserialize_with = "present")]
    diagnostic_ref: Option<String>,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Status {
    Passed,
    Failed,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Outcome {
    Match,
    Mismatch,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum ExpectedSource {
    Workspace { path: String },
    Fixture { path: String },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum TextExpectedSource {
    Quoted {
        value: String,
    },
    Heredoc {
        value: String,
    },
    // `rename_all` on the enum renames variants only; the fields need their own.
    #[serde(rename_all = "camelCase")]
    Binding {
        name: String,
        action_index: u64,
        stream: Stream,
        capture_mode: CaptureMode,
    },
    #[serde(rename_all = "camelCase")]
    Interpolated {
        form: TextForm,
        line: NonZeroU32,
        column: NonZeroU32,
        references: Vec<InterpolatedBindingReference>,
    },
}

/// One binding an interpolated expected value substituted. This object records
/// only where each part came from, never the resolved value that combines
/// script text with captured process output; a failing comparison's bounded
/// mismatch context remains the only field showing any part of it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct InterpolatedBindingReference {
    name: String,
    line: NonZeroU32,
    column: NonZeroU32,
    action_index: u64,
    stream: Stream,
    capture_mode: CaptureMode,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ContentsMismatch {
    first_diff_offset: u64,
    first_diff_line: NonZeroU32,
    actual_context: String,
    expected_context: String,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum FileExistsObserved {
    RegularFile,
    NotRegularFile,
    Missing,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum FileContentObserved {
    Found,
    NotFound,
    Missing,
    NotRegularFile,
    Unreadable,
    NotUtf8,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum ContentsEqualsObserved {
    Compared,
    ActualMissing,
    #[serde(rename = "actualNotARegularFile")]
    ActualNotARegularFile,
    ActualUnreadable,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum DirExistsObserved {
    Directory,
    NotADirectory,
    Missing,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum DirContainsObserved {
    Found,
    EntryMissing,
    SubjectMissing,
    SubjectNotADirectory,
    SubjectUnreadable,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum LogicalOperator {
    Not,
    All,
    Any,
}

/// The full expectation contract of `spec/artifacts/run-result/schema.json`.
/// Every variant the schema defines is modelled, whether or not a fixture currently exercises it.
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Expectation {
    // `rename_all` on the enum itself only renames variant names, not the fields inside a struct-like variant, so each variant needs its own `rename_all` for its fields.
    #[serde(rename_all = "camelCase")]
    Exit {
        status: Status,
        expected: u8,
        #[serde(deserialize_with = "Option::deserialize")]
        actual: Option<u8>,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    StdoutContains {
        status: Status,
        expected: String,
        expected_source: TextExpectedSource,
        #[serde(default, deserialize_with = "present")]
        actual_ref: Option<String>,
        actual_size_bytes: u64,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    StderrContains {
        status: Status,
        expected: String,
        expected_source: TextExpectedSource,
        #[serde(default, deserialize_with = "present")]
        actual_ref: Option<String>,
        actual_size_bytes: u64,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    StdoutEmpty {
        status: Status,
        #[serde(default, deserialize_with = "present")]
        actual_ref: Option<String>,
        actual_size_bytes: u64,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    StderrEmpty {
        status: Status,
        #[serde(default, deserialize_with = "present")]
        actual_ref: Option<String>,
        actual_size_bytes: u64,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    FileExists {
        status: Status,
        path: String,
        observed: FileExistsObserved,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    FileContains {
        status: Status,
        path: String,
        expected: String,
        expected_source: TextExpectedSource,
        observed: FileContentObserved,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    FileContentsEquals {
        status: Status,
        path: String,
        expected_source: ExpectedSource,
        observed: ContentsEqualsObserved,
        #[serde(default, deserialize_with = "present")]
        outcome: Option<Outcome>,
        #[serde(default, deserialize_with = "present")]
        actual_size_bytes: Option<u64>,
        #[serde(default, deserialize_with = "present")]
        expected_size_bytes: Option<u64>,
        #[serde(default, deserialize_with = "present")]
        mismatch: Option<ContentsMismatch>,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    FileTextEquals {
        status: Status,
        path: String,
        expected_source: TextExpectedSource,
        observed: ContentsEqualsObserved,
        #[serde(default, deserialize_with = "present")]
        outcome: Option<Outcome>,
        #[serde(default, deserialize_with = "present")]
        actual_size_bytes: Option<u64>,
        #[serde(default, deserialize_with = "present")]
        expected_size_bytes: Option<u64>,
        #[serde(default, deserialize_with = "present")]
        mismatch: Option<ContentsMismatch>,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    StdoutContentsEquals {
        status: Status,
        expected_source: ExpectedSource,
        #[serde(default, deserialize_with = "present")]
        actual_ref: Option<String>,
        outcome: Outcome,
        actual_size_bytes: u64,
        expected_size_bytes: u64,
        #[serde(default, deserialize_with = "present")]
        mismatch: Option<ContentsMismatch>,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    StderrContentsEquals {
        status: Status,
        expected_source: ExpectedSource,
        #[serde(default, deserialize_with = "present")]
        actual_ref: Option<String>,
        outcome: Outcome,
        actual_size_bytes: u64,
        expected_size_bytes: u64,
        #[serde(default, deserialize_with = "present")]
        mismatch: Option<ContentsMismatch>,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    StdoutTextEquals {
        status: Status,
        expected_source: TextExpectedSource,
        #[serde(default, deserialize_with = "present")]
        actual_ref: Option<String>,
        outcome: Outcome,
        actual_size_bytes: u64,
        expected_size_bytes: u64,
        #[serde(default, deserialize_with = "present")]
        mismatch: Option<ContentsMismatch>,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    StderrTextEquals {
        status: Status,
        expected_source: TextExpectedSource,
        #[serde(default, deserialize_with = "present")]
        actual_ref: Option<String>,
        outcome: Outcome,
        actual_size_bytes: u64,
        expected_size_bytes: u64,
        #[serde(default, deserialize_with = "present")]
        mismatch: Option<ContentsMismatch>,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    DirExists {
        status: Status,
        path: String,
        observed: DirExistsObserved,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    DirContains {
        status: Status,
        path: String,
        expected_entry: String,
        observed: DirContainsObserved,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Logical {
        status: Status,
        operator: LogicalOperator,
        children: Vec<Expectation>,
        #[serde(default, deserialize_with = "present")]
        diagnostic_ref: Option<String>,
    },
}
