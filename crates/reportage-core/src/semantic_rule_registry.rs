//! Semantic rule registry — the inventory of semantic rules known to exist in Reportage.
//!
//! This module owns semantic rule identity ([`SemanticRuleId`]) and the coverage obligations attached to each known semantic rule.
//! It is not the runtime implementation of semantic behavior: parser construction, semantic validation, and evaluation remain owned by `parser`, `semantic`, `evaluator`, and the domain model.
//!
//! The registry is a coverage inventory. It answers:
//!
//! - which semantic rules are known to exist;
//! - which category each rule belongs to;
//! - whether a rule must have a semantic spec, conformance cases, and generated docs;
//! - which diagnostics and syntax rules are related to the rule for cross-reference checks.
//!
//! [`SemanticRuleId::as_str`] is the canonical string representation used by spec JSON, generated docs, and coverage checks.
//! [`DiagnosticCode`] remains the canonical identity for diagnostics, and `reportage.pest` remains the canonical syntax definition.
//! The registry links these identities, but it does not make diagnostic codes or pest grammar rules subordinate to semantic rules.
//!
//! `spec/language/semantics/*.json` remains the source of truth for each rule's normative fields and conformance cases; this registry does not duplicate that detail.
//! See docs/adr/20260708T065700Z_semantic-rule-coverage-registry.md for the full rationale, including how cross-references are verified in CI.

use crate::diagnostic::DiagnosticCode;
use std::fmt;

/// The broad classification of a semantic rule. `runner-lifecycle`, `artifact`, and `diagnostic`
/// concerns are owned elsewhere (see spec/language/semantics/README.md) and are deliberately not represented here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleCategory {
    Assertion,
    LogicalComposition,
    ValueReference,
}

/// Whether a rule's evaluation behavior exists in the runtime today. This is not the coverage
/// check's primary judgment; it is auxiliary context surfaced in failure messages and inventory
/// output. See the `spec_required` / `conformance_required` / `docs_required` fields for the
/// fields the coverage check actually gates on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImplementationStatus {
    Implemented,
    Planned,
    Deferred,
}

/// The identity of a semantic rule known to exist in Reportage.
///
/// This enum is the source of truth for semantic rule identity.
/// Rust code that needs to name a semantic rule must reference a variant, not a string literal; [`SemanticRuleId::as_str`] is the only place the string form is defined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SemanticRuleId {
    AssertionExitEquals,
    AssertionStdoutTextContains,
    AssertionStderrTextContains,
    AssertionStdoutEmpty,
    AssertionStderrEmpty,
    AssertionStdoutBytesEquals,
    AssertionStderrBytesEquals,
    AssertionFileExists,
    AssertionFileTextContains,
    AssertionFileBytesEquals,
    AssertionFileTextEquals,
    AssertionStdoutTextEquals,
    AssertionStderrTextEquals,
    AssertionDirExists,
    AssertionDirContains,
    LogicalCompositionExpectationNot,
    LogicalCompositionExpectationAll,
    LogicalCompositionExpectationAny,
    ValueReferenceWorkspacePathResolve,
    ValueReferenceFilePathValidate,
    ValueReferenceDirEntryNameValidate,
    ValueReferenceFixtureReferenceResolve,
    ValueReferenceFileContentsReferenceResolve,
    ValueReferenceLiteralKindMismatch,
    ValueReferenceInterpolatedTextResolve,
}

impl SemanticRuleId {
    /// Every variant, in declaration order, for iteration by coverage checks.
    ///
    /// When adding a variant, add it here too; `all_lists_every_variant_once_in_declaration_order` fails on any non-trailing omission, duplicate, or ordering drift.
    pub const ALL: &'static [SemanticRuleId] = &[
        Self::AssertionExitEquals,
        Self::AssertionStdoutTextContains,
        Self::AssertionStderrTextContains,
        Self::AssertionStdoutEmpty,
        Self::AssertionStderrEmpty,
        Self::AssertionStdoutBytesEquals,
        Self::AssertionStderrBytesEquals,
        Self::AssertionFileExists,
        Self::AssertionFileTextContains,
        Self::AssertionFileBytesEquals,
        Self::AssertionFileTextEquals,
        Self::AssertionStdoutTextEquals,
        Self::AssertionStderrTextEquals,
        Self::AssertionDirExists,
        Self::AssertionDirContains,
        Self::LogicalCompositionExpectationNot,
        Self::LogicalCompositionExpectationAll,
        Self::LogicalCompositionExpectationAny,
        Self::ValueReferenceWorkspacePathResolve,
        Self::ValueReferenceFilePathValidate,
        Self::ValueReferenceDirEntryNameValidate,
        Self::ValueReferenceFixtureReferenceResolve,
        Self::ValueReferenceFileContentsReferenceResolve,
        Self::ValueReferenceLiteralKindMismatch,
        Self::ValueReferenceInterpolatedTextResolve,
    ];

    /// The canonical string representation of this rule id.
    ///
    /// Spec JSON `id` fields, generated docs section headings, and coverage checks all match against this string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AssertionExitEquals => "assertion.exit.equals",
            Self::AssertionStdoutTextContains => "assertion.stdout.text.contains",
            Self::AssertionStderrTextContains => "assertion.stderr.text.contains",
            Self::AssertionStdoutEmpty => "assertion.stdout.empty",
            Self::AssertionStderrEmpty => "assertion.stderr.empty",
            Self::AssertionStdoutBytesEquals => "assertion.stdout.bytes.equals",
            Self::AssertionStderrBytesEquals => "assertion.stderr.bytes.equals",
            Self::AssertionFileExists => "assertion.file.exists",
            Self::AssertionFileTextContains => "assertion.file.text.contains",
            Self::AssertionFileBytesEquals => "assertion.file.bytes.equals",
            Self::AssertionFileTextEquals => "assertion.file.text.equals",
            Self::AssertionStdoutTextEquals => "assertion.stdout.text.equals",
            Self::AssertionStderrTextEquals => "assertion.stderr.text.equals",
            Self::AssertionDirExists => "assertion.dir.exists",
            Self::AssertionDirContains => "assertion.dir.contains",
            Self::LogicalCompositionExpectationNot => "logical-composition.expectation.not",
            Self::LogicalCompositionExpectationAll => "logical-composition.expectation.all",
            Self::LogicalCompositionExpectationAny => "logical-composition.expectation.any",
            Self::ValueReferenceWorkspacePathResolve => "value-reference.workspace-path.resolve",
            Self::ValueReferenceFilePathValidate => "value-reference.file-path.validate",
            Self::ValueReferenceDirEntryNameValidate => "value-reference.dir-entry-name.validate",
            Self::ValueReferenceFixtureReferenceResolve => {
                "value-reference.fixture-reference.resolve"
            }
            Self::ValueReferenceFileContentsReferenceResolve => {
                "value-reference.file-contents-reference.resolve"
            }
            Self::ValueReferenceLiteralKindMismatch => "value-reference.literal.kind-mismatch",
            Self::ValueReferenceInterpolatedTextResolve => {
                "value-reference.interpolated-text.resolve"
            }
        }
    }
}

impl fmt::Display for SemanticRuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a diagnostic code relates to the semantic rule whose entry references it.
///
/// The relation kind decides which naming check CI applies to the cross-reference; see `tests/semantic_rule_coverage.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelatedDiagnostic {
    /// A diagnostic code owned by exactly this rule.
    /// Its string form must be `<rule-id>.<reason>` with a non-empty reason, and no other registry entry may reference it.
    RuleOwned(DiagnosticCode),
    /// A diagnostic code shared by two or more semantic rules, e.g. the empty-block diagnostic of `not` / `all` / `any`.
    /// Exempt from the rule-id prefix check; CI instead verifies that at least two registry entries reference it.
    Shared(DiagnosticCode),
    /// A diagnostic code emitted by validating or resolving a value that this rule describes.
    ///
    /// These codes live in the `semantic.*` namespace defined by docs/reference/semantic-diagnostics.md, because the same validation also fires outside the rule's own assertion position (e.g. `semantic.workspace_path.*` from a `write` step's path, `semantic.literal.kind_mismatch` from any argument position).
    /// Renaming them to `<rule-id>.<reason>` would misattribute those emissions to one syntactic position, so they are exempt from the rule-id prefix check; CI instead verifies the `semantic.` namespace.
    SemanticValidation(DiagnosticCode),
}

impl RelatedDiagnostic {
    pub const fn code(self) -> DiagnosticCode {
        match self {
            Self::RuleOwned(code) | Self::Shared(code) | Self::SemanticValidation(code) => code,
        }
    }
}

/// One semantic rule's coverage-requirement record.
///
/// `related_diagnostic_codes` references [`DiagnosticCode`] values directly, so a diagnostic rename or removal that misses the registry fails to compile instead of going stale.
/// `related_syntax_rule` stays a plain pest grammar rule name because grammar rule identity is owned by `reportage.pest`, not by Rust code; its existence is verified against the grammar file in CI.
#[derive(Debug, Clone, Copy)]
pub struct SemanticRuleEntry {
    pub id: SemanticRuleId,
    pub category: RuleCategory,
    pub implementation_status: ImplementationStatus,
    pub spec_required: bool,
    pub conformance_required: bool,
    pub docs_required: bool,
    pub related_syntax_rule: Option<&'static str>,
    pub related_diagnostic_codes: &'static [RelatedDiagnostic],
}

use ImplementationStatus::Implemented;
use RelatedDiagnostic::{RuleOwned, SemanticValidation, Shared};
use RuleCategory::{Assertion, LogicalComposition, ValueReference};

/// The full semantic rule inventory, one entry per [`SemanticRuleId`] variant.
///
/// `#[doc(hidden)]` because this is consumed by integration tests, the docs generator, and CI
/// checks within this workspace, not by external `reportage-core` consumers; it is not part of the
/// crate's stable public API. `assertion.exit.equals` / `assertion.stdout.text.contains` /
/// `assertion.stderr.text.contains` had specs before #101. #101 added specs for the `assertion`,
/// `logical-composition`, and `value-reference` rules in its scope (see
/// spec/language/semantics/README.md), so those entries now have `spec_required`,
/// `conformance_required`, and `docs_required` all `true` too. `assertion.stdout.bytes.equals`,
/// `assertion.stderr.bytes.equals`, `value-reference.file-path.validate`, and
/// `value-reference.dir-entry-name.validate` were explicitly out of #101's scope and remain known
/// rules awaiting a semantic spec.
#[doc(hidden)]
pub const SEMANTIC_RULE_REGISTRY: &[SemanticRuleEntry] = &[
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionExitEquals,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("exit_exp"),
        related_diagnostic_codes: &[RuleOwned(DiagnosticCode::AssertionExitMismatch)],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionStdoutTextContains,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("stdout_exp"),
        related_diagnostic_codes: &[RuleOwned(
            DiagnosticCode::AssertionStdoutTextContainsMismatch,
        )],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionStderrTextContains,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("stderr_exp"),
        related_diagnostic_codes: &[RuleOwned(
            DiagnosticCode::AssertionStderrTextContainsMismatch,
        )],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionStdoutEmpty,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("stdout_exp"),
        related_diagnostic_codes: &[RuleOwned(DiagnosticCode::AssertionStdoutNotEmpty)],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionStderrEmpty,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("stderr_exp"),
        related_diagnostic_codes: &[RuleOwned(DiagnosticCode::AssertionStderrNotEmpty)],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionStdoutBytesEquals,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: false,
        conformance_required: false,
        docs_required: false,
        related_syntax_rule: Some("bytes_equals"),
        related_diagnostic_codes: &[RuleOwned(
            DiagnosticCode::AssertionStdoutBytesEqualsMismatch,
        )],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionStderrBytesEquals,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: false,
        conformance_required: false,
        docs_required: false,
        related_syntax_rule: Some("bytes_equals"),
        related_diagnostic_codes: &[RuleOwned(
            DiagnosticCode::AssertionStderrBytesEqualsMismatch,
        )],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionFileExists,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("file_exp"),
        related_diagnostic_codes: &[
            RuleOwned(DiagnosticCode::AssertionFileExistsMissing),
            RuleOwned(DiagnosticCode::AssertionFileExistsNotAFile),
        ],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionFileTextContains,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("file_exp"),
        related_diagnostic_codes: &[
            RuleOwned(DiagnosticCode::AssertionFileTextContainsPreconditionUnmet),
            RuleOwned(DiagnosticCode::AssertionFileTextContainsMismatch),
        ],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionFileBytesEquals,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("file_exp"),
        related_diagnostic_codes: &[
            RuleOwned(DiagnosticCode::AssertionFileBytesEqualsMismatch),
            RuleOwned(DiagnosticCode::AssertionFileBytesEqualsActualMissing),
            RuleOwned(DiagnosticCode::AssertionFileBytesEqualsActualNotARegularFile),
            RuleOwned(DiagnosticCode::AssertionFileBytesEqualsActualUnreadable),
        ],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionFileTextEquals,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("file_exp"),
        related_diagnostic_codes: &[
            RuleOwned(DiagnosticCode::AssertionFileTextEqualsMismatch),
            RuleOwned(DiagnosticCode::AssertionFileTextEqualsActualMissing),
            RuleOwned(DiagnosticCode::AssertionFileTextEqualsActualNotARegularFile),
            RuleOwned(DiagnosticCode::AssertionFileTextEqualsActualUnreadable),
        ],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionStdoutTextEquals,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("text_equals"),
        related_diagnostic_codes: &[RuleOwned(DiagnosticCode::AssertionStdoutTextEqualsMismatch)],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionStderrTextEquals,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("text_equals"),
        related_diagnostic_codes: &[RuleOwned(DiagnosticCode::AssertionStderrTextEqualsMismatch)],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionDirExists,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("dir_exp"),
        related_diagnostic_codes: &[
            RuleOwned(DiagnosticCode::AssertionDirExistsMissing),
            RuleOwned(DiagnosticCode::AssertionDirExistsNotADirectory),
        ],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::AssertionDirContains,
        category: Assertion,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("dir_exp"),
        related_diagnostic_codes: &[
            RuleOwned(DiagnosticCode::AssertionDirContainsSubjectMissing),
            RuleOwned(DiagnosticCode::AssertionDirContainsSubjectNotADirectory),
            RuleOwned(DiagnosticCode::AssertionDirContainsEntryMissing),
            RuleOwned(DiagnosticCode::AssertionDirContainsSubjectUnreadable),
        ],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::LogicalCompositionExpectationNot,
        category: LogicalComposition,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("not_block"),
        related_diagnostic_codes: &[Shared(DiagnosticCode::SemanticExpectationEmptyBlock)],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::LogicalCompositionExpectationAll,
        category: LogicalComposition,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("all_block"),
        related_diagnostic_codes: &[Shared(DiagnosticCode::SemanticExpectationEmptyBlock)],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::LogicalCompositionExpectationAny,
        category: LogicalComposition,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("any_block"),
        related_diagnostic_codes: &[Shared(DiagnosticCode::SemanticExpectationEmptyBlock)],
    },
    SemanticRuleEntry {
        // `dir <"path">`'s subject path reuses this exact rule (via `WorkspacePath::parse` and
        // the same three diagnostic codes) rather than defining a separate dir-path rule; see
        // `semantic::validate_dir_path`.
        id: SemanticRuleId::ValueReferenceWorkspacePathResolve,
        category: ValueReference,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("workspace_path_literal"),
        related_diagnostic_codes: &[
            SemanticValidation(DiagnosticCode::SemanticWorkspacePathEmpty),
            SemanticValidation(DiagnosticCode::SemanticWorkspacePathAbsolute),
            SemanticValidation(DiagnosticCode::SemanticWorkspacePathDotSegment),
        ],
    },
    SemanticRuleEntry {
        // Distinct from `value-reference.workspace-path.resolve`: `file <"path">`'s subject
        // path is validated by `semantic::validate_file_path`, a separate, narrower check (no
        // leading `/`, no `.`/`..` segments) with its own diagnostic codes, not by
        // `WorkspacePath::parse`. See docs/adr/20260704T112155Z_subject-first-file-assertion-syntax.md.
        id: SemanticRuleId::ValueReferenceFilePathValidate,
        category: ValueReference,
        implementation_status: Implemented,
        spec_required: false,
        conformance_required: false,
        docs_required: false,
        related_syntax_rule: Some("file_exp"),
        related_diagnostic_codes: &[
            SemanticValidation(DiagnosticCode::SemanticFilePathAbsolute),
            SemanticValidation(DiagnosticCode::SemanticFilePathDotSegment),
        ],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::ValueReferenceDirEntryNameValidate,
        category: ValueReference,
        implementation_status: Implemented,
        spec_required: false,
        conformance_required: false,
        docs_required: false,
        related_syntax_rule: Some("dir_contains"),
        related_diagnostic_codes: &[
            SemanticValidation(DiagnosticCode::SemanticDirEntryNameEmpty),
            SemanticValidation(DiagnosticCode::SemanticDirEntryNamePathSeparator),
            SemanticValidation(DiagnosticCode::SemanticDirEntryNameDotEntry),
            SemanticValidation(DiagnosticCode::SemanticDirEntryNameControlChar),
        ],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::ValueReferenceFixtureReferenceResolve,
        category: ValueReference,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("fixture_reference_literal"),
        related_diagnostic_codes: &[
            SemanticValidation(DiagnosticCode::SemanticFixtureReferenceEmpty),
            SemanticValidation(DiagnosticCode::SemanticFixtureReferenceAbsolute),
            SemanticValidation(DiagnosticCode::SemanticFixtureReferenceDotSegment),
            SemanticValidation(DiagnosticCode::SemanticFixtureReferenceMissing),
            SemanticValidation(DiagnosticCode::SemanticFixtureReferenceNotARegularFile),
            SemanticValidation(DiagnosticCode::SemanticFixtureReferenceEscapesReporDirectory),
        ],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::ValueReferenceFileContentsReferenceResolve,
        category: ValueReference,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: None,
        related_diagnostic_codes: &[
            SemanticValidation(DiagnosticCode::SemanticFileContentsReferenceMissing),
            SemanticValidation(DiagnosticCode::SemanticFileContentsReferenceNotARegularFile),
            SemanticValidation(DiagnosticCode::SemanticFileContentsReferenceReadError),
        ],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::ValueReferenceLiteralKindMismatch,
        category: ValueReference,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("value_literal"),
        related_diagnostic_codes: &[SemanticValidation(
            DiagnosticCode::SemanticLiteralKindMismatch,
        )],
    },
    SemanticRuleEntry {
        id: SemanticRuleId::ValueReferenceInterpolatedTextResolve,
        category: ValueReference,
        implementation_status: Implemented,
        spec_required: true,
        conformance_required: true,
        docs_required: true,
        related_syntax_rule: Some("interpolated_string"),
        // Left empty deliberately. This rule's own rejections are parse-domain
        // codes (`parse.interpolated_text.*`, see docs/reference/diagnostics.md),
        // which the registry's relation kinds do not model, and its binding scope
        // rejections reuse the `semantic.binding.*` codes that the direct binding
        // reference form already owns outside this registry. The rule's spec file
        // records both sets under `normative.diagnosticCodes`.
        related_diagnostic_codes: &[],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_matches_as_str() {
        for id in SemanticRuleId::ALL {
            assert_eq!(id.to_string(), id.as_str());
        }
    }

    /// `as usize` yields the declaration index of a fieldless variant, so requiring `ALL[i] as usize == i` proves `ALL` matches declaration order with no duplicate and no gap.
    /// A variant appended after the last `ALL` element is the one omission this cannot see; the doc comment on `ALL` covers that case.
    #[test]
    fn all_lists_every_variant_once_in_declaration_order() {
        for (index, id) in SemanticRuleId::ALL.iter().enumerate() {
            assert_eq!(
                *id as usize, index,
                "SemanticRuleId::ALL out of sync at index {index} ({id})"
            );
        }
    }
}
