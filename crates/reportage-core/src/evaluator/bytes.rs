//! The `bytes` representation: how every bytes operation resolves its expected
//! file contents, and how an operation's outcome becomes the published result.

use std::path::Path;

use super::expectation::evaluate_file_equals_observation;
use super::observation::{SubjectObservation, observe_subject};
use super::{Checkpoint, ExpectedContentsError};
use crate::diagnostic::DiagnosticCode;
use crate::fixture;
use crate::model::{BytesOperation, FileContentsReference, Subject};
use crate::result::{
    ContentsEqualsComparison, ContentsEqualsExpectedSource, ContentsEqualsObservation,
    ContentsEqualsOutcome, ExpectationKind, ExpectationResult,
};

// Keep each fallible expected-content operation on the same early-return path while allowing
// the call site to provide its own user-facing message and diagnostic code. This is a macro rather
// than repeated `map_err` closures so coverage measures the resolver's actual error branches
// instead of adding one compiler-generated closure function for every operation.
macro_rules! or_expected_contents_error {
    ($expression:expr, $error:ident => $result:expr) => {
        match $expression {
            Ok(value) => value,
            Err($error) => return Err($result),
        }
    };
}

/// Evaluates a `subject × bytes × operation` expectation.
///
/// The expected side resolves before the subject is observed, so a problem in
/// the test definition is never hidden behind an actual-side failure.
pub(super) fn evaluate_bytes_expectation(
    subject: &Subject,
    operation: &BytesOperation,
    checkpoint: &Checkpoint,
) -> Result<ExpectationResult, ExpectedContentsError> {
    let BytesOperation::Equals(reference) = operation;
    let (expected, expected_source) =
        resolve_expected_contents(reference, &checkpoint.workspace.root, &checkpoint.repor_dir)?;
    Ok(equals_result(
        observe_subject(subject, checkpoint),
        expected,
        expected_source,
    ))
}

fn equals_result(
    observation: SubjectObservation<'_>,
    expected: Vec<u8>,
    expected_source: ContentsEqualsExpectedSource,
) -> ExpectationResult {
    let compare = |actual| ContentsEqualsComparison::compare(actual, expected);
    match observation {
        SubjectObservation::Stdout(actual) => {
            let comparison = compare(actual);
            ExpectationResult {
                passed: comparison.outcome == ContentsEqualsOutcome::Match,
                kind: ExpectationKind::StdoutContentsEquals {
                    expected_source,
                    comparison,
                },
            }
        }
        SubjectObservation::Stderr(actual) => {
            let comparison = compare(actual);
            ExpectationResult {
                passed: comparison.outcome == ContentsEqualsOutcome::Match,
                kind: ExpectationKind::StderrContentsEquals {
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
                kind: ExpectationKind::FileContentsEquals {
                    path: path.to_string(),
                    expected_source,
                    observation,
                },
            }
        }
    }
}

/// Resolves a `bytes` operation's expected [`FileContentsReference`] to its bytes and a
/// display-only [`ContentsEqualsExpectedSource`].
///
/// A `Workspace` reference reads directly from the case's isolated workspace; a `Fixture`
/// reference is resolved against `repor_dir` and materialized into a fresh runner-reserved
/// directory before being read, so evaluation never reads directly from the test-definition
/// source tree. See `fixture::resolve_fixture_source` / `fixture::materialize_fixture`.
fn resolve_expected_contents(
    expected: &FileContentsReference,
    workspace_root: &Path,
    repor_dir: &Path,
) -> Result<(Vec<u8>, ContentsEqualsExpectedSource), ExpectedContentsError> {
    match expected {
        FileContentsReference::Workspace(path) => {
            let resolved = workspace_root.join(path.as_str());
            let meta = or_expected_contents_error!(std::fs::metadata(&resolved), _e => ExpectedContentsError {
                message: format!("expected workspace path {:?} does not exist", path.as_str()),
                diagnostic_code: DiagnosticCode::SemanticFileContentsReferenceMissing,
            });
            if !meta.is_file() {
                return Err(ExpectedContentsError {
                    message: format!(
                        "expected workspace path {:?} is not a regular file",
                        path.as_str()
                    ),
                    diagnostic_code: DiagnosticCode::SemanticFileContentsReferenceNotARegularFile,
                });
            }
            let bytes = or_expected_contents_error!(std::fs::read(&resolved), e => ExpectedContentsError {
                message: format!("expected workspace path {:?} could not be read: {e}", path.as_str()),
                diagnostic_code: DiagnosticCode::SemanticFileContentsReferenceReadError,
            });
            Ok((
                bytes,
                ContentsEqualsExpectedSource::Workspace(path.as_str().to_string()),
            ))
        }
        FileContentsReference::Fixture(fixture_ref) => {
            let resolved = or_expected_contents_error!(fixture::resolve_fixture_source(repor_dir, fixture_ref), e => ExpectedContentsError {
                message: e.to_string(),
                diagnostic_code: e.code(),
            });
            let reserved_dir = or_expected_contents_error!(tempfile::TempDir::new(), e => ExpectedContentsError {
                message: format!("failed to create fixture materialization directory: {e}"),
                diagnostic_code: DiagnosticCode::SemanticFixtureReferenceMissing,
            });
            let materialized = or_expected_contents_error!(fixture::materialize_fixture(&resolved, reserved_dir.path()), e => ExpectedContentsError {
                message: format!("fixture reference {:?} could not be materialized: {e}", fixture_ref.as_str()),
                diagnostic_code: DiagnosticCode::SemanticFixtureReferenceMissing,
            });
            let bytes = or_expected_contents_error!(std::fs::read(&materialized), e => ExpectedContentsError {
                message: format!("fixture reference {:?} could not be read after materialization: {e}", fixture_ref.as_str()),
                diagnostic_code: DiagnosticCode::SemanticFixtureReferenceMissing,
            });
            Ok((
                bytes,
                ContentsEqualsExpectedSource::Fixture(fixture_ref.as_str().to_string()),
            ))
        }
    }
}
