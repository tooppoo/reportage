//! Syntax conformance fixtures for the production `parse()` entrypoint.
//!
//! These tests intentionally avoid raw pest parser access.
//! They lock down which checked-in scripts are accepted or rejected after grammar parsing plus parser construction validation.

use std::fs;
use std::path::{Path, PathBuf};

use reportage_core::model::{
    BytesOperation, CountOp, DirMatcher, Expectation, FileContentsReference, FileMatcher,
    InterpolatedTextForm, InterpolatedTextSegment, LogicalOperator, OutputMatcher, OutputSource,
    RepresentationExpectation, RuntimeEvidenceSource, SideEffectingStep, Step, Subject,
    TextLiteral, TextOperation, TextValueExpression,
};
use reportage_core::parser::{ParseError, parse};
use reportage_core::source::{SourceCase, SourceFile};
use serde::Serialize;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture_paths(kind: &str) -> Vec<PathBuf> {
    let pattern = repo_root()
        .join(format!("tests/fixtures/syntax/{kind}/*.repor"))
        .to_str()
        .expect("fixture glob path must be valid UTF-8")
        .to_string();

    let mut paths = glob::glob(&pattern)
        .expect("syntax fixture glob pattern must be valid")
        .map(|entry| entry.expect("syntax fixture path must be readable"))
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

fn snapshot_paths() -> Vec<PathBuf> {
    let pattern = repo_root()
        .join("tests/fixtures/syntax/valid/*.ast.json")
        .to_str()
        .expect("snapshot glob path must be valid UTF-8")
        .to_string();

    let mut paths = glob::glob(&pattern)
        .expect("AST snapshot glob pattern must be valid")
        .map(|entry| entry.expect("AST snapshot path must be readable"))
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

fn read_fixture(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("failed to read syntax fixture {}: {e}", path.display()))
}

fn fixture_stem(path: &Path) -> &str {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .expect("syntax fixture file name must be valid UTF-8")
}

fn snapshot_stem(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".ast.json"))
        .expect("AST snapshot file name must end with .ast.json")
}

fn snapshot_path_for_fixture(path: &Path) -> PathBuf {
    path.with_extension("ast.json")
}

fn format_snapshot(source_file: &SourceFile) -> String {
    let snapshot = SnapshotScript::from(source_file);
    let mut json =
        serde_json::to_string_pretty(&snapshot).expect("AST snapshot serialization must succeed");
    json.push('\n');
    json
}

fn update_snapshots_enabled() -> bool {
    std::env::var_os("UPDATE_AST_SNAPSHOTS").is_some()
}

#[derive(Serialize)]
struct SnapshotScript<'a> {
    /// Omitted (not `null`) when the source declares no `document file`
    /// block: absence in the snapshot mirrors absence in the source-level
    /// model, and keeps the snapshots of the pre-existing, undocumented
    /// fixtures unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    file_documentation: Option<SnapshotFileDocumentation<'a>>,
    /// Omitted when the source declares no `before_each` block, mirroring
    /// `file_documentation` above.
    #[serde(skip_serializing_if = "Option::is_none")]
    before_each: Option<SnapshotBeforeEach<'a>>,
    cases: Vec<SnapshotCase<'a>>,
}

impl<'a> From<&'a SourceFile> for SnapshotScript<'a> {
    fn from(source_file: &'a SourceFile) -> Self {
        Self {
            file_documentation: source_file
                .file_documentation()
                .map(SnapshotFileDocumentation::from),
            before_each: source_file.before_each().map(SnapshotBeforeEach::from),
            cases: source_file.cases().iter().map(SnapshotCase::from).collect(),
        }
    }
}

/// Mirrors `model::BeforeEach`. Steps reuse `SnapshotStep` because the model
/// holds the same `Step` as a case body, so any step the parser accepts here
/// snapshots in exactly the shape it has in a case body.
#[derive(Serialize)]
struct SnapshotBeforeEach<'a> {
    steps: Vec<SnapshotStep<'a>>,
}

impl<'a> From<&'a reportage_core::model::BeforeEach> for SnapshotBeforeEach<'a> {
    fn from(before_each: &'a reportage_core::model::BeforeEach) -> Self {
        Self {
            steps: before_each.steps().iter().map(SnapshotStep::from).collect(),
        }
    }
}

/// Mirrors `source::FileDocumentation`. Unset fields serialize as `null`
/// rather than being omitted, so the snapshot shows that the model holds
/// only what the source explicitly stated (no fallback materialization).
#[derive(Serialize)]
struct SnapshotFileDocumentation<'a> {
    title: Option<&'a str>,
    group: Option<&'a str>,
    order: Option<u64>,
    description: Option<&'a str>,
}

impl<'a> From<&'a reportage_core::source::FileDocumentation> for SnapshotFileDocumentation<'a> {
    fn from(documentation: &'a reportage_core::source::FileDocumentation) -> Self {
        Self {
            title: documentation.title.as_deref(),
            group: documentation.group.as_deref(),
            order: documentation.order,
            description: documentation.description.as_ref().map(|text| text.as_str()),
        }
    }
}

#[derive(Serialize)]
struct SnapshotCase<'a> {
    name: &'a str,
    /// Omitted (not `null`) when no `document case` block precedes the case,
    /// mirroring `file_documentation` above: absence in the snapshot mirrors
    /// absence in the source-level model, and keeps the snapshots of the
    /// pre-existing, undocumented fixtures unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    documentation: Option<SnapshotCaseDocumentation<'a>>,
    /// The case block's byte range in the fixture source, so span drift is
    /// visible in the snapshot diff without duplicating the source text here.
    span: SnapshotSpan,
    steps: Vec<SnapshotStep<'a>>,
}

impl<'a> From<&'a SourceCase> for SnapshotCase<'a> {
    fn from(source_case: &'a SourceCase) -> Self {
        let case = source_case.case();
        Self {
            name: &case.name,
            documentation: source_case
                .documentation()
                .map(SnapshotCaseDocumentation::from),
            span: SnapshotSpan {
                start: source_case.span().start(),
                end: source_case.span().end(),
            },
            steps: case.steps.iter().map(SnapshotStep::from).collect(),
        }
    }
}

/// Mirrors `source::CaseDocumentation`. Unset fields serialize as `null`
/// rather than being omitted, so the snapshot shows that the model holds
/// only what the source explicitly stated (no case-name fallback
/// materialization).
#[derive(Serialize)]
struct SnapshotCaseDocumentation<'a> {
    title: Option<&'a str>,
    description: Option<&'a str>,
}

impl<'a> From<&'a reportage_core::source::CaseDocumentation> for SnapshotCaseDocumentation<'a> {
    fn from(documentation: &'a reportage_core::source::CaseDocumentation) -> Self {
        Self {
            title: documentation.title.as_deref(),
            description: documentation.description.as_ref().map(|text| text.as_str()),
        }
    }
}

#[derive(Serialize)]
struct SnapshotSpan {
    start: usize,
    end: usize,
}

#[derive(Serialize)]
struct SnapshotIgnore<'a> {
    evidence: &'static str,
    reason: &'a str,
    span: SnapshotSpan,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SnapshotStep<'a> {
    Action {
        command: &'a str,
    },
    AssertionBlock {
        expectations: Vec<SnapshotExpectation<'a>>,
        /// Omitted when empty, which keeps every snapshot from before `ignore` byte-identical.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        ignores: Vec<SnapshotIgnore<'a>>,
    },
    WriteFile {
        path: &'a str,
        content: SnapshotTextExpression<'a>,
        /// Rendered as the `0oXYZ` the script wrote, not as the decimal a
        /// derived `Debug` would print, so a snapshot diff is readable against
        /// the fixture. Omitted entirely when the step names no mode, which
        /// keeps every pre-`mode` fixture's snapshot byte-identical.
        #[serde(skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
    },
    Binding {
        name: &'a str,
        source: &'static str,
        span: SnapshotSpan,
    },
}

impl<'a> From<&'a Step> for SnapshotStep<'a> {
    fn from(step: &'a Step) -> Self {
        match step {
            Step::Action(action) => Self::Action {
                command: &action.command,
            },
            Step::AssertionBlock(block) => Self::AssertionBlock {
                expectations: block
                    .expectations()
                    .iter()
                    .map(SnapshotExpectation::from)
                    .collect(),
                ignores: block
                    .ignores()
                    .iter()
                    .map(|ignore| SnapshotIgnore {
                        evidence: ignore.evidence.keyword(),
                        reason: &ignore.reason,
                        span: SnapshotSpan {
                            start: ignore.span.start,
                            end: ignore.span.end,
                        },
                    })
                    .collect(),
            },
            Step::SideEffect(side_effect) => Self::from(side_effect),
            Step::Binding(binding) => Self::Binding {
                name: &binding.name,
                source: match binding.source {
                    RuntimeEvidenceSource::StdoutExact => "stdout",
                    RuntimeEvidenceSource::StderrExact => "stderr",
                    RuntimeEvidenceSource::StdoutLine => "stdout_line",
                    RuntimeEvidenceSource::StderrLine => "stderr_line",
                },
                span: SnapshotSpan {
                    start: binding.declaration_span.start,
                    end: binding.declaration_span.end,
                },
            },
        }
    }
}

impl<'a> From<&'a SideEffectingStep> for SnapshotStep<'a> {
    fn from(step: &'a SideEffectingStep) -> Self {
        let SideEffectingStep::WriteFile(write_step) = step;
        Self::WriteFile {
            path: write_step.path.as_str(),
            content: SnapshotTextExpression::from(&write_step.content),
            mode: write_step.mode.map(|mode| format!("0o{:03o}", mode.bits())),
        }
    }
}

/// Mirrors `model::TextValueExpression`, keeping the source form (`quoted` /
/// `heredoc` / `binding` / `interpolated`) visible in the AST snapshot rather
/// than flattening straight to a resolved value. An interpolated literal keeps
/// its segments, so a change in how markers or escapes are recognized shows up
/// as a snapshot diff.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SnapshotTextExpression<'a> {
    Quoted {
        value: &'a str,
    },
    Heredoc {
        value: &'a str,
    },
    Binding {
        name: &'a str,
    },
    Interpolated {
        form: &'static str,
        segments: Vec<SnapshotInterpolatedSegment<'a>>,
    },
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SnapshotInterpolatedSegment<'a> {
    Literal { value: &'a str },
    Binding { name: &'a str },
}

impl<'a> From<&'a TextLiteral> for SnapshotTextExpression<'a> {
    fn from(literal: &'a TextLiteral) -> Self {
        match literal {
            TextLiteral::Quoted(value) => Self::Quoted { value },
            TextLiteral::Heredoc(value) => Self::Heredoc { value },
        }
    }
}

impl<'a> From<&'a TextValueExpression> for SnapshotTextExpression<'a> {
    fn from(expression: &'a TextValueExpression) -> Self {
        match expression {
            TextValueExpression::Raw(literal) => Self::from(literal),
            TextValueExpression::Binding(reference) => Self::Binding {
                name: &reference.name,
            },
            TextValueExpression::Interpolated(text) => Self::Interpolated {
                form: match text.form() {
                    InterpolatedTextForm::String => "string",
                    InterpolatedTextForm::Heredoc => "heredoc",
                },
                segments: text
                    .segments()
                    .iter()
                    .map(|segment| match segment {
                        InterpolatedTextSegment::Literal(value) => {
                            SnapshotInterpolatedSegment::Literal {
                                value: value.as_str(),
                            }
                        }
                        InterpolatedTextSegment::Binding(reference) => {
                            SnapshotInterpolatedSegment::Binding {
                                name: &reference.name,
                            }
                        }
                    })
                    .collect(),
            },
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SnapshotExpectation<'a> {
    Represented {
        subject: SnapshotSubject<'a>,
        #[serde(flatten)]
        expectation: SnapshotRepresentationExpectation<'a>,
    },
    Exit {
        expected: u8,
    },
    Stdout {
        matcher: SnapshotOutputMatcher<'a>,
    },
    Stderr {
        matcher: SnapshotOutputMatcher<'a>,
    },
    File {
        path: &'a str,
        matcher: SnapshotFileMatcher<'a>,
    },
    Dir {
        path: &'a str,
        matcher: SnapshotDirMatcher<'a>,
    },
    FileCount {
        glob: &'a str,
        op: SnapshotCountOp,
        count: usize,
    },
    Jq {
        source: SnapshotOutputSource,
        expression: &'a str,
    },
    Logical {
        operator: SnapshotLogicalOperator,
        children: Vec<SnapshotExpectation<'a>>,
    },
}

impl<'a> From<&'a Expectation> for SnapshotExpectation<'a> {
    fn from(expectation: &'a Expectation) -> Self {
        match expectation {
            Expectation::Represented(represented) => Self::Represented {
                subject: SnapshotSubject::from(&represented.subject),
                expectation: SnapshotRepresentationExpectation::from(&represented.expectation),
            },
            Expectation::Exit(exit) => Self::Exit {
                expected: exit.expected,
            },
            Expectation::Stdout(output) => Self::Stdout {
                matcher: SnapshotOutputMatcher::from(&output.matcher),
            },
            Expectation::Stderr(output) => Self::Stderr {
                matcher: SnapshotOutputMatcher::from(&output.matcher),
            },
            Expectation::File(file) => Self::File {
                path: &file.path,
                matcher: SnapshotFileMatcher::from(&file.matcher),
            },
            Expectation::Dir(dir) => Self::Dir {
                path: &dir.path,
                matcher: SnapshotDirMatcher::from(&dir.matcher),
            },
            Expectation::FileCount(file_count) => Self::FileCount {
                glob: &file_count.glob,
                op: SnapshotCountOp::from(&file_count.op),
                count: file_count.count,
            },
            Expectation::Jq(jq) => Self::Jq {
                source: SnapshotOutputSource::from(&jq.source),
                expression: &jq.expression,
            },
            Expectation::Logical(logical) => Self::Logical {
                operator: SnapshotLogicalOperator::from(logical.operator()),
                children: logical.children().iter().map(Self::from).collect(),
            },
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SnapshotSubject<'a> {
    Stdout,
    Stderr,
    File { path: &'a str },
}

impl<'a> From<&'a Subject> for SnapshotSubject<'a> {
    fn from(subject: &'a Subject) -> Self {
        match subject {
            Subject::Stdout => Self::Stdout,
            Subject::Stderr => Self::Stderr,
            Subject::File(path) => Self::File { path },
        }
    }
}

#[derive(Serialize)]
#[serde(
    tag = "representation",
    content = "operation",
    rename_all = "snake_case"
)]
enum SnapshotRepresentationExpectation<'a> {
    Text(SnapshotTextOperation<'a>),
    Bytes(SnapshotBytesOperation<'a>),
}

impl<'a> From<&'a RepresentationExpectation> for SnapshotRepresentationExpectation<'a> {
    fn from(expectation: &'a RepresentationExpectation) -> Self {
        match expectation {
            RepresentationExpectation::Text(operation) => {
                Self::Text(SnapshotTextOperation::from(operation))
            }
            RepresentationExpectation::Bytes(operation) => {
                Self::Bytes(SnapshotBytesOperation::from(operation))
            }
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SnapshotTextOperation<'a> {
    Equals { value: SnapshotTextExpression<'a> },
    Contains { value: SnapshotTextExpression<'a> },
}

impl<'a> From<&'a TextOperation> for SnapshotTextOperation<'a> {
    fn from(operation: &'a TextOperation) -> Self {
        match operation {
            TextOperation::Equals(value) => Self::Equals {
                value: SnapshotTextExpression::from(value),
            },
            TextOperation::Contains(value) => Self::Contains {
                value: SnapshotTextExpression::from(value),
            },
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SnapshotBytesOperation<'a> {
    Equals {
        value: SnapshotFileContentsReference<'a>,
    },
}

impl<'a> From<&'a BytesOperation> for SnapshotBytesOperation<'a> {
    fn from(operation: &'a BytesOperation) -> Self {
        match operation {
            BytesOperation::Equals(value) => Self::Equals {
                value: SnapshotFileContentsReference::from(value),
            },
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum SnapshotLogicalOperator {
    Not,
    All,
    Any,
}

impl From<LogicalOperator> for SnapshotLogicalOperator {
    fn from(operator: LogicalOperator) -> Self {
        match operator {
            LogicalOperator::Not => Self::Not,
            LogicalOperator::All => Self::All,
            LogicalOperator::Any => Self::Any,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SnapshotOutputMatcher<'a> {
    Empty,
    NotContains { value: &'a str },
    Matches { value: &'a str },
}

impl<'a> From<&'a OutputMatcher> for SnapshotOutputMatcher<'a> {
    fn from(matcher: &'a OutputMatcher) -> Self {
        match matcher {
            OutputMatcher::Empty => Self::Empty,
            OutputMatcher::NotContains(value) => Self::NotContains { value },
            OutputMatcher::Matches(value) => Self::Matches { value },
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SnapshotFileMatcher<'a> {
    Exists,
    NotExists,
    Matches { value: &'a str },
}

impl<'a> From<&'a FileMatcher> for SnapshotFileMatcher<'a> {
    fn from(matcher: &'a FileMatcher) -> Self {
        match matcher {
            FileMatcher::Exists => Self::Exists,
            FileMatcher::NotExists => Self::NotExists,
            FileMatcher::Matches(value) => Self::Matches { value },
        }
    }
}

/// Mirrors `model::FileContentsReference`, keeping the reference kind
/// (`workspace` vs. `fixture`) visible in the AST snapshot.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SnapshotFileContentsReference<'a> {
    Workspace { path: &'a str },
    Fixture { path: &'a str },
}

impl<'a> From<&'a FileContentsReference> for SnapshotFileContentsReference<'a> {
    fn from(value: &'a FileContentsReference) -> Self {
        match value {
            FileContentsReference::Workspace(path) => Self::Workspace {
                path: path.as_str(),
            },
            FileContentsReference::Fixture(path) => Self::Fixture {
                path: path.as_str(),
            },
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SnapshotDirMatcher<'a> {
    Exists,
    NotExists,
    Contains { value: &'a str },
}

impl<'a> From<&'a DirMatcher> for SnapshotDirMatcher<'a> {
    fn from(matcher: &'a DirMatcher) -> Self {
        match matcher {
            DirMatcher::Exists => Self::Exists,
            DirMatcher::NotExists => Self::NotExists,
            DirMatcher::Contains(value) => Self::Contains { value },
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum SnapshotCountOp {
    Eq,
    Gte,
}

impl From<&CountOp> for SnapshotCountOp {
    fn from(op: &CountOp) -> Self {
        match op {
            CountOp::Eq => Self::Eq,
            CountOp::Gte => Self::Gte,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum SnapshotOutputSource {
    Stdout,
    Stderr,
}

impl From<&OutputSource> for SnapshotOutputSource {
    fn from(source: &OutputSource) -> Self {
        match source {
            OutputSource::Stdout => Self::Stdout,
            OutputSource::Stderr => Self::Stderr,
        }
    }
}

#[test]
fn valid_syntax_fixtures_parse_successfully() {
    let paths = fixture_paths("valid");
    assert!(
        !paths.is_empty(),
        "expected at least one valid syntax fixture"
    );

    for path in paths {
        let source = read_fixture(&path);
        parse(&source).unwrap_or_else(|e| {
            panic!(
                "valid syntax fixture {} must parse successfully: {e}",
                path.display()
            )
        });
    }
}

#[test]
fn ast_snapshots_for_valid_syntax_fixtures_are_current() {
    let paths = fixture_paths("valid");
    assert!(
        !paths.is_empty(),
        "expected at least one valid syntax fixture"
    );

    let update_snapshots = update_snapshots_enabled();
    for path in paths {
        let source = read_fixture(&path);
        let source_file = parse(&source).unwrap_or_else(|e| {
            panic!(
                "valid syntax fixture {} must parse successfully before snapshotting: {e}",
                path.display()
            )
        });

        let snapshot_path = snapshot_path_for_fixture(&path);
        let actual = format_snapshot(&source_file);

        if update_snapshots {
            fs::write(&snapshot_path, actual).unwrap_or_else(|e| {
                panic!(
                    "failed to update AST snapshot {}: {e}",
                    snapshot_path.display()
                )
            });
            continue;
        }

        let expected = fs::read_to_string(&snapshot_path).unwrap_or_else(|e| {
            panic!(
                "failed to read AST snapshot {}: {e}\n\
                 run `UPDATE_AST_SNAPSHOTS=1 cargo test -p reportage-core --test syntax_conformance ast_snapshots_for_valid_syntax_fixtures_are_current` to create or refresh snapshots",
                snapshot_path.display()
            )
        });

        assert_eq!(
            expected,
            actual,
            "AST snapshot for {} is stale; run \
             `UPDATE_AST_SNAPSHOTS=1 cargo test -p reportage-core --test syntax_conformance ast_snapshots_for_valid_syntax_fixtures_are_current` \
             and review the JSON diff",
            path.display()
        );
    }
}

#[test]
fn valid_syntax_fixture_snapshots_have_matching_fixtures() {
    let valid_stems = fixture_paths("valid")
        .into_iter()
        .map(|path| fixture_stem(&path).to_string())
        .collect::<std::collections::BTreeSet<_>>();
    let snapshot_stems = snapshot_paths()
        .into_iter()
        .map(|path| snapshot_stem(&path).to_string())
        .collect::<std::collections::BTreeSet<_>>();

    assert_eq!(
        valid_stems, snapshot_stems,
        "AST snapshot files must exactly match valid syntax fixtures; run \
         `UPDATE_AST_SNAPSHOTS=1 cargo test -p reportage-core --test syntax_conformance ast_snapshots_for_valid_syntax_fixtures_are_current` \
         after adding, removing, or renaming valid fixtures"
    );
}

#[test]
fn invalid_syntax_fixtures_are_rejected() {
    let paths = fixture_paths("invalid");
    assert!(
        !paths.is_empty(),
        "expected at least one invalid syntax fixture"
    );

    for path in paths {
        let source = read_fixture(&path);
        let err = match parse(&source) {
            Ok(_) => panic!("invalid syntax fixture {} must be rejected", path.display()),
            Err(err) => err,
        };

        match fixture_stem(&path) {
            // `before_each_empty_action` too: a `before_each` step is parsed by
            // the same parser a case body step uses, so it reports the same
            // step-level diagnostic rather than a bare syntax error.
            "empty_action" | "whitespace_only_action" | "before_each_empty_action" => {
                assert!(matches!(err, ParseError::EmptyAction { .. }));
                assert_eq!(err.code().as_str(), "parse.empty_action");
            }
            "empty_case_block" => {
                assert!(matches!(err, ParseError::EmptyCase { .. }));
                assert_eq!(err.code().as_str(), "parse.empty_case");
            }
            // A `before_each` assertion verifies setup and never counts toward
            // a case body's own assertion requirement, so both shapes reach the
            // same diagnostic.
            // An `ignore` entry asserts nothing, so a block of only ignores
            // does not satisfy the requirement either.
            "case_without_assertion_block"
            | "before_each_only_assertion_block"
            | "case_with_only_ignore_block" => {
                assert!(matches!(err, ParseError::MissingAssertionBlock { .. }));
                assert_eq!(err.code().as_str(), "parse.missing_assertion_block");
            }
            "exit_code_out_of_range" => {
                assert!(matches!(err, ParseError::InvalidExitCode { .. }));
                assert_eq!(err.code().as_str(), "parse.invalid_exit_code");
            }
            "empty_not_block" => {
                assert!(matches!(
                    err,
                    ParseError::EmptyLogicalCompositionBlock { .. }
                ));
                assert_eq!(err.code().as_str(), "semantic.expectation.empty_block");
            }
            // Covers the case body and the `before_each` body: both write
            // step positions share the same `WorkspacePath::parse` policy.
            "write_step_absolute_path" | "before_each_write_step_absolute_path" => {
                assert!(matches!(err, ParseError::InvalidWorkspacePath { .. }));
                assert_eq!(err.code().as_str(), "semantic.workspace_path.absolute");
            }
            "write_step_dot_segment_path" => {
                assert!(matches!(err, ParseError::InvalidWorkspacePath { .. }));
                assert_eq!(err.code().as_str(), "semantic.workspace_path.dot_segment");
            }
            "write_step_empty_path" => {
                assert!(matches!(err, ParseError::InvalidWorkspacePath { .. }));
                assert_eq!(err.code().as_str(), "semantic.workspace_path.empty");
            }
            "write_step_shallow_indent" => {
                assert!(matches!(err, ParseError::ShallowHeredocIndent { .. }));
                assert_eq!(err.code().as_str(), "parse.heredoc_literal.shallow_indent");
            }
            // An interpolated literal's `&` markers are recognized during parser
            // construction, so each malformed shape gets its own parse-domain
            // diagnostic instead of one bare syntax error. See #71.
            // Covers both interpolated forms: the marker scan and its
            // diagnostics are shared, and the heredoc form additionally
            // exercises the dedented-body-to-source span mapping.
            "interpolated_string_lone_ampersand" | "interpolated_heredoc_lone_ampersand" => {
                assert!(matches!(
                    err,
                    ParseError::MalformedInterpolationMarker { .. }
                ));
                assert_eq!(
                    err.code().as_str(),
                    "parse.interpolated_text.malformed_marker"
                );
            }
            // Covers both interpolated forms: a reference is a single-line
            // token, so neither swallows the text that follows it.
            "interpolated_string_unterminated_reference"
            | "interpolated_heredoc_unterminated_reference" => {
                assert!(matches!(
                    err,
                    ParseError::UnterminatedInterpolationReference { .. }
                ));
                assert_eq!(
                    err.code().as_str(),
                    "parse.interpolated_text.unterminated_reference"
                );
            }
            "interpolated_string_empty_binding_name"
            | "interpolated_heredoc_empty_binding_name" => {
                assert!(matches!(
                    err,
                    ParseError::EmptyInterpolationBindingName { .. }
                ));
                assert_eq!(
                    err.code().as_str(),
                    "parse.interpolated_text.empty_binding_name"
                );
            }
            // Document block body rules the grammar deliberately leaves open
            // (see the "Document block" section of reportage.pest) are
            // rejected during parser construction with fine-grained codes.
            // Covers both the field-less body and the comment-only body:
            // comment lines are not documentation fields.
            "document_file_empty_block"
            | "document_file_comment_only_block"
            | "document_case_empty_block"
            | "document_case_comment_only_block" => {
                assert!(matches!(err, ParseError::EmptyDocumentBlock { .. }));
                assert_eq!(err.code().as_str(), "parse.document_block.empty");
            }
            "document_file_duplicate_field" | "document_case_duplicate_field" => {
                assert!(matches!(err, ParseError::DuplicateDocumentationField { .. }));
                assert_eq!(err.code().as_str(), "parse.document_block.duplicate_field");
            }
            "document_file_order_out_of_range" => {
                assert!(matches!(err, ParseError::InvalidDocumentationOrder { .. }));
                assert_eq!(err.code().as_str(), "parse.document_block.invalid_order");
            }
            "document_file_duplicate_block" => {
                assert!(matches!(err, ParseError::DuplicateDocumentFile { .. }));
                assert_eq!(err.code().as_str(), "parse.document_file.duplicate");
            }
            // `document file` placement covers the whole canonical top-level
            // form `document file? before_each? (document case? case)*`: the
            // block is rejected after the first case, after a pending
            // `document case`, and after a `before_each` block.
            // See #168 / #169 / #70.
            "document_file_after_case"
            | "document_case_then_document_file"
            | "before_each_then_document_file" => {
                assert!(matches!(err, ParseError::DocumentFileAfterCase { .. }));
                assert_eq!(err.code().as_str(), "parse.document_file.after_case");
            }
            // `document case` association rules: a second block before the
            // target case, and a block with no case to attach to. See #169.
            "document_case_duplicate_block" => {
                assert!(matches!(err, ParseError::DuplicateDocumentCase { .. }));
                assert_eq!(err.code().as_str(), "parse.document_case.duplicate");
            }
            "document_case_orphan" => {
                assert!(matches!(err, ParseError::OrphanDocumentCase { .. }));
                assert_eq!(err.code().as_str(), "parse.document_case.orphan");
            }
            // `before_each` placement and body rules: at most one block, before
            // the first case, at least one step. `before_each` accepts every
            // case body step kind, so the body's own rules are the binding
            // scope ones, covered by the `before_each_*` and
            // `case_body_binding_*` semantic-invalid fixtures below.
            // See #70, #227, and the before_each ADRs.
            "before_each_duplicate" => {
                assert!(matches!(err, ParseError::DuplicateBeforeEach { .. }));
                assert_eq!(err.code().as_str(), "parse.before_each.duplicate");
            }
            "before_each_after_case" => {
                assert!(matches!(err, ParseError::BeforeEachAfterCase { .. }));
                assert_eq!(err.code().as_str(), "parse.before_each.after_case");
            }
            "before_each_empty" => {
                assert!(matches!(err, ParseError::EmptyBeforeEach { .. }));
                assert_eq!(err.code().as_str(), "parse.before_each.empty");
            }
            // Literal kind mismatches parse at the grammar level and are
            // rejected as semantic invalid cases with an actionable
            // diagnostic. See docs/reference/semantic-diagnostics.md and
            // docs/adr/20260706T160000Z_workspace-path-literal-syntax.md.
            "file_subject_string_literal"
            | "file_subject_fixture_reference"
            | "dir_subject_string_literal"
            | "write_step_path_string_literal"
            | "write_step_content_workspace_path_literal"
            | "file_contains_expected_workspace_path_literal"
            | "file_text_equals_workspace_path_literal"
            | "stdout_text_equals_workspace_path_literal"
            | "stdout_contains_workspace_path_literal"
            | "dir_contains_entry_workspace_path_literal"
            // A FixtureReference is only valid in a FileContentsReference
            // expected position: never as a `file` checkpoint subject, never
            // as `text equals` expected text, and never outside an assertion
            // block (`write`'s path / content positions). See #92 and
            // docs/adr/20260706T170000Z_fixture-reference-value-syntax.md.
            | "file_bytes_equals_subject_fixture_reference"
            | "file_text_equals_fixture_reference"
            | "stderr_text_equals_fixture_reference"
            | "write_step_path_fixture_reference"
            | "write_step_content_fixture_reference"
            // Documentation field positions parse the kind-agnostic
            // value_literal too: `title` / `group` require a string literal,
            // `description` requires a text literal. See #168 / #169.
            | "document_file_title_workspace_path_literal"
            | "document_file_description_fixture_reference"
            | "document_case_title_workspace_path_literal"
            | "document_case_description_fixture_reference" => {
                assert!(matches!(err, ParseError::LiteralKindMismatch { .. }));
                assert_eq!(err.code().as_str(), "semantic.literal.kind_mismatch");
            }
            // An `@"<path>"` fixture reference literal's lexical validation
            // (empty / absolute / `.` / `..` segment) mirrors WorkspacePath's
            // policy. See #92 and
            // docs/adr/20260706T170000Z_fixture-reference-value-syntax.md.
            "fixture_reference_empty_path" => {
                assert!(matches!(err, ParseError::InvalidFixtureReference { .. }));
                assert_eq!(err.code().as_str(), "semantic.fixture_reference.empty");
            }
            "fixture_reference_absolute_path" => {
                assert!(matches!(err, ParseError::InvalidFixtureReference { .. }));
                assert_eq!(err.code().as_str(), "semantic.fixture_reference.absolute");
            }
            // Covers every dot-segment shape: a leading `.` / `..` segment,
            // and a `.` / `..` segment in the middle of the path.
            "fixture_reference_dot_segment_leading_parent_path"
            | "fixture_reference_dot_segment_leading_current_path"
            | "fixture_reference_dot_segment_middle_current_path"
            | "fixture_reference_dot_segment_middle_parent_path" => {
                assert!(matches!(err, ParseError::InvalidFixtureReference { .. }));
                assert_eq!(
                    err.code().as_str(),
                    "semantic.fixture_reference.dot_segment"
                );
            }
            // Remaining fixtures are rejected as plain pest syntax errors; they share the coarse-grained "parse.syntax" code and are not asserted individually here.
            // See docs/reference/diagnostics.md.
            _ => {
                assert_eq!(err.code().as_str(), "parse.syntax");
            }
        }
    }
}

#[test]
fn semantic_invalid_fixtures_parse_grammar_but_fail_construction_validation() {
    // A binding reference inside an interpolated literal is validated by the
    // same scope walk as a direct `&name` reference, so the two forms share
    // these diagnostics. See #71.
    //
    // The identifier check has three independent call sites — the `let`
    // declaration, a direct `&name` reference, and a `&{name}` reference — so
    // each is pinned separately: the grammar's `binding_identifier` accepts a
    // leading digit, and only parser construction rejects it.
    let expected = [
        (
            "before_each_binding_requires_action",
            "semantic.binding.requires_action",
        ),
        (
            "before_each_reference_to_case_body_binding",
            "semantic.binding.undefined",
        ),
        (
            "before_each_use_before_declaration",
            "semantic.binding.use_before_declaration",
        ),
        (
            "binding_declaration_invalid_identifier",
            "semantic.binding.invalid_identifier",
        ),
        ("binding_duplicate", "semantic.binding.duplicate"),
        (
            "binding_redeclared_in_case_body",
            "semantic.binding.duplicate",
        ),
        (
            "binding_reference_invalid_identifier",
            "semantic.binding.invalid_identifier",
        ),
        ("binding_type_mismatch", "semantic.binding.type_mismatch"),
        (
            "binding_use_before_declaration",
            "semantic.binding.use_before_declaration",
        ),
        (
            "case_body_binding_requires_case_body_action",
            "semantic.binding.requires_action",
        ),
        ("ignore_asserted_evidence", "semantic.ignore.asserted"),
        ("ignore_asserted_in_later_block", "semantic.ignore.asserted"),
        ("ignore_duplicate", "semantic.ignore.duplicate"),
        (
            "interpolated_text_invalid_identifier",
            "semantic.binding.invalid_identifier",
        ),
        (
            "interpolated_text_undefined_binding",
            "semantic.binding.undefined",
        ),
        (
            "interpolated_text_use_before_declaration",
            "semantic.binding.use_before_declaration",
        ),
    ];
    let paths = fixture_paths("semantic-invalid");
    assert_eq!(paths.len(), expected.len());
    for (path, (stem, code)) in paths.into_iter().zip(expected) {
        assert_eq!(fixture_stem(&path), stem);
        let error = parse(&read_fixture(&path)).unwrap_err();
        assert!(
            !matches!(error, ParseError::Syntax { .. }),
            "{} must pass the pest grammar before semantic construction validation",
            path.display()
        );
        assert_eq!(error.code().as_str(), code);
    }
}
