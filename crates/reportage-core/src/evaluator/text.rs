//! The `text` representation: how every text operation reads actual evidence,
//! and how an operation's outcome becomes the published result.

use std::collections::HashMap;

use super::expectation::evaluate_file_equals_observation;
use super::observation::{FileObservation, SubjectObservation, observe_subject};
use super::{Checkpoint, ExpectedContentsError};
use crate::model::{Binding, Subject, TextOperation, TextValue, TextValueExpression};
use crate::result::{
    ContentsEqualsComparison, ContentsEqualsObservation, ContentsEqualsOutcome, ExpectationKind,
    ExpectationResult, FileContentObservation, TextValueProvenance,
};
use crate::text_value::{ResolveTextValue, ResolvedTextValue, TextResolutionContext};

/// Actual evidence interpreted as `text`: the subject's bytes, unchanged.
///
/// Interpretation is deliberately total. Text operations compare raw bytes, so
/// neither UTF-8 validity nor any normalization is a condition of being text.
/// See docs/reference/semantics.md — stdout/stderr evidence representation.
struct TextEvidence(Vec<u8>);

impl TextEvidence {
    fn interpret(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    fn equals(self, expected: &TextValue) -> ContentsEqualsComparison {
        ContentsEqualsComparison::compare(self.0, expected.as_str().as_bytes().to_vec())
    }

    /// An empty expected text always matches, including against empty evidence
    /// (`emptyExpectedAlwaysMatches`, pinned by `spec/language/semantics/assertion.stdout.text.contains.json`
    /// and `assertion.stderr.text.contains.json`).
    fn contains(&self, expected: &TextValue) -> bool {
        let needle = expected.as_str().as_bytes();
        needle.is_empty() || self.0.windows(needle.len()).any(|w| w == needle)
    }
}

/// Evaluates a `subject × text × operation` expectation.
///
/// The expected side resolves before the subject is observed, so a problem in
/// the test definition is never hidden behind an actual-side failure.
pub(super) fn evaluate_text_expectation(
    subject: &Subject,
    operation: &TextOperation,
    checkpoint: &Checkpoint,
    bindings: &HashMap<String, Binding>,
) -> Result<ExpectationResult, ExpectedContentsError> {
    let (expected, expected_source) = resolve_expected_text(operation.expected(), bindings)?;
    let observation = observe_subject(subject, checkpoint);
    Ok(match operation {
        TextOperation::Equals(_) => equals_result(observation, &expected, expected_source),
        TextOperation::Contains(_) => contains_result(observation, &expected, expected_source),
    })
}

fn equals_result(
    observation: SubjectObservation<'_>,
    expected: &TextValue,
    expected_source: TextValueProvenance,
) -> ExpectationResult {
    let compare = |bytes| TextEvidence::interpret(bytes).equals(expected);
    match observation {
        SubjectObservation::Stdout(bytes) => {
            let comparison = compare(bytes);
            ExpectationResult {
                passed: comparison.outcome == ContentsEqualsOutcome::Match,
                kind: ExpectationKind::StdoutTextEquals {
                    expected_source,
                    comparison,
                },
            }
        }
        SubjectObservation::Stderr(bytes) => {
            let comparison = compare(bytes);
            ExpectationResult {
                passed: comparison.outcome == ContentsEqualsOutcome::Match,
                kind: ExpectationKind::StderrTextEquals {
                    expected_source,
                    comparison,
                },
            }
        }
        SubjectObservation::File { path, observation } => {
            let observation = evaluate_file_equals_observation(observation, compare);
            ExpectationResult {
                passed: matches!(
                    &observation,
                    ContentsEqualsObservation::Compared(comparison)
                        if comparison.outcome == ContentsEqualsOutcome::Match
                ),
                kind: ExpectationKind::FileTextEquals {
                    path: path.to_string(),
                    expected_source,
                    observation,
                },
            }
        }
    }
}

fn contains_result(
    observation: SubjectObservation<'_>,
    expected: &TextValue,
    expected_source: TextValueProvenance,
) -> ExpectationResult {
    match observation {
        SubjectObservation::Stdout(bytes) => {
            let actual = TextEvidence::interpret(bytes);
            ExpectationResult {
                passed: actual.contains(expected),
                kind: ExpectationKind::StdoutContains {
                    expected_source,
                    actual: actual.0,
                },
            }
        }
        SubjectObservation::Stderr(bytes) => {
            let actual = TextEvidence::interpret(bytes);
            ExpectationResult {
                passed: actual.contains(expected),
                kind: ExpectationKind::StderrContains {
                    expected_source,
                    actual: actual.0,
                },
            }
        }
        SubjectObservation::File { path, observation } => {
            let observation = file_contains_observation(observation, expected);
            ExpectationResult {
                passed: observation == FileContentObservation::Found,
                kind: ExpectationKind::FileContains {
                    path: path.to_string(),
                    expected_source,
                    observation,
                },
            }
        }
    }
}

/// `file ... text contains` publishes non-UTF-8 content as its own failure, which
/// the stream subjects do not. That is a contract of this one
/// subject/operation pair, so it is applied here rather than in
/// [`TextEvidence::interpret`], where it would change every text operation.
fn file_contains_observation(
    observation: FileObservation,
    expected: &TextValue,
) -> FileContentObservation {
    match observation {
        FileObservation::Missing => FileContentObservation::Missing,
        FileObservation::NotRegularFile => FileContentObservation::NotRegularFile,
        FileObservation::Unreadable => FileContentObservation::Unreadable,
        FileObservation::Bytes(bytes) if std::str::from_utf8(&bytes).is_err() => {
            FileContentObservation::NotUtf8
        }
        FileObservation::Bytes(bytes) => {
            if TextEvidence::interpret(bytes).contains(expected) {
                FileContentObservation::Found
            } else {
                FileContentObservation::NotFound
            }
        }
    }
}

/// Resolves an expected text expression to the value to compare and the
/// provenance to record.
///
/// Every text operation goes through here, so none of them inspects which source
/// form produced the value — the provenance the resolver attached is what the
/// result carries.
fn resolve_expected_text(
    expression: &TextValueExpression,
    bindings: &HashMap<String, Binding>,
) -> Result<(TextValue, TextValueProvenance), ExpectedContentsError> {
    expression
        .resolve_text_value(&TextResolutionContext::new(bindings))
        .map(ResolvedTextValue::into_parts)
        .map_err(|error| ExpectedContentsError {
            message: error.message,
            diagnostic_code: error.diagnostic_code,
        })
}
