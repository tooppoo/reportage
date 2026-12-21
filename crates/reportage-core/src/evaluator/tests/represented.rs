use rstest::rstest;

use super::*;

/// Every subject, holding the same bytes, so one table can state what an
/// operation does regardless of where its evidence came from.
fn checkpoint_with(workspace: &Path, bytes: &[u8]) -> Checkpoint {
    std::fs::write(workspace.join("actual"), bytes).unwrap();
    let mut checkpoint = checkpoint_after_output(bytes.to_vec(), bytes.to_vec());
    checkpoint.workspace.root = workspace.to_path_buf();
    checkpoint
}

fn raw(text: &str) -> TextValueExpression {
    TextValueExpression::Raw(TextLiteral::Quoted(text.to_string()))
}

fn unbound() -> TextValueExpression {
    TextValueExpression::Binding(BindingReference {
        name: "unbound".to_string(),
        reference_span: zero_span(),
    })
}

#[rstest]
#[case::equal(b"a\n", TextOperation::Equals(raw("a\n")), true)]
#[case::newline_is_significant(b"a\n", TextOperation::Equals(raw("a")), false)]
#[case::crlf_is_not_lf(b"a\r\n", TextOperation::Equals(raw("a\n")), false)]
#[case::non_utf8_never_equals(b"ok\xff", TextOperation::Equals(raw("ok\u{fffd}")), false)]
#[case::substring(b"say ok", TextOperation::Contains(raw("ok")), true)]
#[case::multibyte_substring("caf\u{e9}!".as_bytes(), TextOperation::Contains(raw("\u{e9}")), true)]
#[case::no_substring(b"say", TextOperation::Contains(raw("ok")), false)]
#[case::expected_longer_than_actual(b"o", TextOperation::Contains(raw("ok")), false)]
#[case::empty_expected_in_empty_actual(b"", TextOperation::Contains(raw("")), true)]
fn text_operations_judge_the_same_bytes_alike_for_every_subject(
    #[case] actual: &[u8],
    #[case] operation: TextOperation,
    #[case] passes: bool,
    #[values(Subject::Stdout, Subject::Stderr, file("actual"))] subject: Subject,
) {
    let workspace = tempfile::tempdir().unwrap();
    let checkpoint = checkpoint_with(workspace.path(), actual);
    let result =
        evaluate_expectation_at_checkpoint(&text_expectation(subject, operation), &checkpoint)
            .unwrap();
    assert_eq!(result.passed, passes);
}

/// `bytes equals` judges every subject by the same bytes, including evidence
/// that is not UTF-8, which no expected text could spell.
#[rstest]
#[case::equal(b"\xff\x00\n", b"\xff\x00\n", true)]
#[case::both_empty(b"", b"", true)]
#[case::newline_is_significant(b"\xff\n", b"\xff", false)]
#[case::crlf_is_not_lf(b"a\r\n", b"a\n", false)]
fn bytes_equals_judges_the_same_bytes_alike_for_every_subject(
    #[case] actual: &[u8],
    #[case] expected: &[u8],
    #[case] passes: bool,
    #[values(Subject::Stdout, Subject::Stderr, file("actual"))] subject: Subject,
) {
    let workspace = tempfile::tempdir().unwrap();
    let checkpoint = checkpoint_with(workspace.path(), actual);
    std::fs::write(workspace.path().join("expected"), expected).unwrap();
    let result = evaluate_expectation_at_checkpoint(
        &bytes_expectation(subject, workspace_reference("expected")),
        &checkpoint,
    )
    .unwrap();
    assert_eq!(result.passed, passes);
}

#[rstest]
#[case(Subject::Stdout, "assertion.stdout.bytes.equals.mismatch")]
#[case(Subject::Stderr, "assertion.stderr.bytes.equals.mismatch")]
#[case(file("actual"), "assertion.file.bytes.equals.mismatch")]
#[case(file("missing"), "assertion.file.bytes.equals.actual_missing")]
#[case(
    file("directory"),
    "assertion.file.bytes.equals.actual_not_regular_file"
)]
fn bytes_equals_failures_name_their_subject(#[case] subject: Subject, #[case] code: &str) {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir(workspace.path().join("directory")).unwrap();
    let checkpoint = checkpoint_with(workspace.path(), b"actual");
    std::fs::write(workspace.path().join("expected"), b"other").unwrap();
    let result = evaluate_expectation_at_checkpoint(
        &bytes_expectation(subject, workspace_reference("expected")),
        &checkpoint,
    )
    .unwrap();
    assert_eq!(
        result.failure_diagnostic_code().map(|code| code.as_str()),
        Some(code)
    );
}

/// The published kind and code name the subject and operation, so a swapped
/// mapping would report one stream's failure as the other's.
#[rstest]
#[case(
    Subject::Stdout,
    "assertion.stdout.text.contains.mismatch",
    "assertion.stdout.text.equals.mismatch"
)]
#[case(
    Subject::Stderr,
    "assertion.stderr.text.contains.mismatch",
    "assertion.stderr.text.equals.mismatch"
)]
#[case(
    file("actual"),
    "assertion.file.text.contains.mismatch",
    "assertion.file.text.equals.mismatch"
)]
#[case(
    file("missing"),
    "assertion.file.text.contains.precondition_unmet",
    "assertion.file.text.equals.actual_missing"
)]
#[case(
    file("directory"),
    "assertion.file.text.contains.precondition_unmet",
    "assertion.file.text.equals.actual_not_regular_file"
)]
fn failures_keep_the_published_code_of_their_subject_and_operation(
    #[case] subject: Subject,
    #[case] contains_code: &str,
    #[case] equals_code: &str,
    #[values(true, false)] contains: bool,
) {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir(workspace.path().join("directory")).unwrap();
    let checkpoint = checkpoint_with(workspace.path(), b"actual");
    let (operation, code) = if contains {
        (TextOperation::Contains(raw("other")), contains_code)
    } else {
        (TextOperation::Equals(raw("other")), equals_code)
    };
    let result =
        evaluate_expectation_at_checkpoint(&text_expectation(subject, operation), &checkpoint)
            .unwrap();
    assert_eq!(
        result.failure_diagnostic_code().map(|code| code.as_str()),
        Some(code)
    );
}

/// A stream matches bytes inside non-UTF-8 output; `file ... text contains` instead
/// publishes the encoding as its own failure, even when the bytes occur.
#[test]
fn non_utf8_evidence_fails_contains_for_a_file_but_not_for_a_stream() {
    let workspace = tempfile::tempdir().unwrap();
    let checkpoint = checkpoint_with(workspace.path(), b"ok\xff");
    let contains = |subject| {
        evaluate_expectation_at_checkpoint(
            &text_expectation(subject, TextOperation::Contains(raw("ok"))),
            &checkpoint,
        )
        .unwrap()
    };

    assert!(contains(Subject::Stdout).passed);
    assert!(contains(Subject::Stderr).passed);

    let result = contains(file("actual"));
    assert!(!result.passed);
    assert!(matches!(
        result.kind,
        ExpectationKind::FileContains {
            observation: FileContentObservation::NotUtf8,
            ..
        }
    ));
}

/// An expected side that cannot be resolved is a test-definition error. It must
/// surface over a missing actual file, and `not` must not turn it into a pass.
#[rstest]
#[case::text_equals(text_expectation(file("missing"), TextOperation::Equals(unbound())))]
#[case::text_contains(text_expectation(file("missing"), TextOperation::Contains(unbound())))]
#[case::bytes_equals(bytes_expectation(file("missing"), workspace_reference("also-missing")))]
fn an_unresolvable_expected_side_is_an_error_before_any_actual_failure(
    #[case] mut expectation: Expectation,
    #[values(true, false)] negated: bool,
) {
    let workspace = tempfile::tempdir().unwrap();
    let checkpoint = checkpoint_with(workspace.path(), b"");
    if negated {
        expectation = logical(LogicalOperator::Not, vec![expectation]);
    }
    assert!(evaluate_expectation_at_checkpoint(&expectation, &checkpoint).is_err());
}

#[test]
fn only_stream_subjects_need_a_preceding_action() {
    let needs_action = |subject| {
        text_expectation(subject, TextOperation::Equals(raw("")))
            .required_evidence()
            .needs_action_result()
    };
    assert!(needs_action(Subject::Stdout));
    assert!(needs_action(Subject::Stderr));
    assert!(!needs_action(file("actual")));
}
