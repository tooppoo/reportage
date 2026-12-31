# Semantic and Assertion Diagnostics

This document defines the diagnostic model and stable diagnostic code system for semantic errors and assertion failures produced by the semantic evaluator, and the format for verifying expected diagnostic codes in semantic conformance cases.

See [ADR: Semantic and Assertion Diagnostic Model](../adr/20260702T133734Z_semantic-and-assertion-diagnostic-model.md) for the decision record.

This document is a specification. It does not require immediate, full application to the parser, evaluator, or CLI diagnostic rendering; that application is handled by follow-up issues as needed.

## Relationship to Parse Diagnostics

[Parse diagnostics](diagnostics.md) defines the `parse.*` namespace and the minimal diagnostic model for parser and validator errors. That document reserved a `semantic.*` namespace without defining it. This document defines the `semantic.*` and `assertion.*` namespaces and extends the diagnostic model with `severity`, `origin`, and a range-capable `location`.

This document does not redesign the `parse.*` codes or the parse-side diagnostic model. Applying the extended model (severity, origin, source ranges) to existing parse diagnostics is follow-up work.

## Top-Level Namespaces

Diagnostic codes are dot-separated strings, consistent with the `parse.*` convention. The top-level namespaces are:

- `parse.*` — syntax parse or parse-domain validation failures (defined in [Parse diagnostics](diagnostics.md)).
- `semantic.*` — the script, normalized semantic model, or expectation definition is invalid, and the evaluator must reject it before evidence comparison can begin.
- `assertion.*` — the script and expectation are valid, but the observed evidence does not satisfy the expectation.
- `runtime.*` — case environment initialization failed before a step ran, an action or run exceeded its timeout, external signal cancellation stopped execution, or process-group termination remained incomplete.
- `step.*` — a side-effecting step (e.g. `write`) is valid, but failed while actually running: a runtime step error. Unlike `assertion.*`, there is no expectation being compared against evidence; unlike `semantic.*`, the step was not rejected before it ran. See [Language semantics](semantics.md) — Write step.

Uppercase prefix forms such as `RPT-ASSERT-EXIT-MISMATCH` are **not** adopted.

## Naming Convention

Semantic codes use the form:

```text
semantic.<subject>.<reason>
```

Assertion codes are owned by exactly one semantic rule, so they embed the owning rule's id (see [`crates/reportage-core/src/semantic_rule_registry.rs`](../../crates/reportage-core/src/semantic_rule_registry.rs)):

```text
<semantic-rule-id>.<reason>
```

For example, `assertion.file.exists.missing` is the `missing` reason of the `assertion.file.exists` semantic rule.
CI verifies this correspondence for every rule-owned code in the registry: the code must carry the `<rule-id>.` prefix followed by a non-empty reason (`tests/semantic_rule_coverage.rs`).
`semantic.*` codes are exempt because the same validation can fire from several syntactic positions (e.g. `semantic.workspace_path.*` from both a `write` step's path and a `dir` subject path); their namespace, not a rule id, owns the name.

All segments are lowercase; multi-word segments use `snake_case`.

Examples:

```text
assertion.exit.equals.mismatch
assertion.stdout.text.contains.mismatch
assertion.stderr.text.contains.mismatch
assertion.file.exists.missing
assertion.file.text.contains.mismatch
assertion.dir.exists.missing
assertion.dir.contains.entry_missing
semantic.file_path.absolute
semantic.file_path.dot_segment
semantic.dir_entry_name.empty
semantic.dir_entry_name.path_separator
semantic.dir_entry_name.dot_entry
semantic.dir_entry_name.control_char
semantic.expectation.unsupported
semantic.expectation.empty_block
semantic.workspace_path.empty
semantic.workspace_path.absolute
semantic.workspace_path.dot_segment
semantic.literal.kind_mismatch
semantic.fixture_reference.empty
semantic.fixture_reference.absolute
semantic.fixture_reference.dot_segment
semantic.fixture_reference.missing
semantic.fixture_reference.not_a_regular_file
semantic.fixture_reference.escapes_repor_directory
semantic.file_contents_reference.missing
semantic.file_contents_reference.not_regular_file
semantic.file_contents_reference.read_error
semantic.binding.invalid_identifier
semantic.binding.duplicate
semantic.binding.undefined
semantic.binding.use_before_declaration
semantic.binding.requires_action
semantic.binding.type_mismatch
semantic.ignore.asserted
semantic.ignore.duplicate
assertion.file.bytes.equals.mismatch
assertion.file.bytes.equals.actual_missing
assertion.file.bytes.equals.actual_not_regular_file
assertion.file.bytes.equals.actual_unreadable
assertion.stdout.bytes.equals.mismatch
assertion.stderr.bytes.equals.mismatch
assertion.file.text.equals.mismatch
assertion.file.text.equals.actual_missing
assertion.file.text.equals.actual_not_regular_file
assertion.file.text.equals.actual_unreadable
assertion.stdout.text.equals.mismatch
assertion.stderr.text.equals.mismatch
runtime.workspace.materialization_failed
runtime.action.timed_out
runtime.run.timed_out
runtime.action.cancelled
runtime.run.cancelled
runtime.action.termination_incomplete
step.write.target_exists
step.write.parent_not_a_directory
step.write.io_error
step.binding.non_utf8
step.binding.not_single_line
```

The `semantic.binding.*` codes are not specific to the direct `&name` form. A `&{name}` reference inside an interpolated text literal is validated by the same scope walk and produces the same codes, so a reference's diagnostic never depends on which form carried it. See [Language semantics](semantics.md) — Text value expression; the interpolated literal's own marker structure is a parse-domain concern (`parse.interpolated_text.*`, see [Parse diagnostics](diagnostics.md)).

As with `parse.*` codes, a diagnostic code is **not** the Rust error enum variant name that produces it. Internal enum structure may be renamed or restructured freely; the published code string is the external, stable identifier that tests and tooling depend on.

## Semantic Errors vs. Assertion Failures

Reportage separates two failure kinds on the semantic evaluator side:

```text
semantic error:
  The script, normalized semantic model, or expectation definition is invalid, and the evaluator must reject it before entering evidence comparison.

assertion failure:
  The script and expectation are valid, but evidence acquisition or comparison shows the expectation is not satisfied.
```

Assertion failures **are** diagnostics. They are represented in the same diagnostic model as errors, distinguished by namespace and severity.

Classification examples:

- `exit 0` observed with actual exit code `1` — assertion failure.
- A path policy violation such as `file <"../secret.txt"> exists` — semantic error.
- An unsupported expectation form — semantic error, or a parse-domain validation error depending on where it is detected.
- A valid path whose target does not exist for `file <"path"> exists` — assertion failure.
- A valid path whose target does not exist for `file <"path"> text contains "text"` — assertion failure.
- A valid path whose target is a directory or has non-UTF-8 content for `file <"path"> text contains "text"` — assertion failure in principle, because the expectation itself is valid and the observed evidence fails the predicate's requirement.
- An invalid entry name such as `dir <"artifacts"> contains "a/b"` — semantic error, for the same reason as a path policy violation: the value violates a policy the evaluator must reject before evidence comparison.
- A literal of the wrong kind, such as `file "out.txt" exists` (a `StringLiteral` where the `file` subject requires a `WorkspacePath`) — semantic error (`semantic.literal.kind_mismatch`), detected during AST construction. The script parses at the grammar level; the diagnostic names the expected kind, the actual kind, and the suggested replacement (`use <"out.txt"> instead`). See [Language semantics](semantics.md) — Value literals.
- A fixture reference literal (`@"<path>"`) in a position that does not accept a `FileContentsReference`, such as a `file` checkpoint subject (`file @"actual.txt" bytes equals ...`) or `text equals` expected text (`file <"out.txt"> text equals @"expected.txt"`, `stdout text equals @"expected.txt"`) — semantic error (`semantic.literal.kind_mismatch`), for the same reason as any other literal kind mismatch.
- A fixture reference literal whose raw path is empty, absolute, or contains a `.` / `..` segment — semantic error (`semantic.fixture_reference.empty` / `.absolute` / `.dot_segment`), detected during AST construction, mirroring `semantic.workspace_path.*`.
- A fixture reference whose resolved source is missing, is not a regular file, or escapes the referencing `*.repor` file's directory once canonicalized (e.g. via a symlink) — semantic error (`semantic.fixture_reference.missing` / `.not_a_regular_file` / `.escapes_repor_directory`). See [Language semantics](semantics.md) — Fixture reference value.
- A valid `dir <"path"> exists` whose target does not exist, or is a regular file rather than a directory — assertion failure.
- `file <"actual"> bytes equals <"expected">` whose *actual* side is missing, not a regular file, or unreadable — assertion failure (`assertion.file.bytes.equals.actual_missing` / `.actual_not_regular_file` / `.actual_unreadable`): the subject under test did not produce the expected output.
- `bytes equals`'s expected `WorkspacePath` side missing, not a regular file, or unreadable — semantic error (`semantic.file_contents_reference.missing` / `.not_regular_file` / `.read_error`), surfaced as `CaseStatus::ScriptError` (exit code 2): the expected value itself, not the subject under test, could not be sourced. An unresolvable expected `FixtureReference` is classified the same way, reusing `semantic.fixture_reference.*`.
- `bytes equals` observing byte-for-byte equal actual and expected content — pass, no diagnostic; a mismatch — assertion failure (`assertion.file.bytes.equals.mismatch` / `assertion.stdout.bytes.equals.mismatch` / `assertion.stderr.bytes.equals.mismatch`).
- `file <"actual"> text equals <text_literal>` whose *actual* side is missing, not a regular file, or unreadable — assertion failure (`assertion.file.text.equals.actual_missing` / `.actual_not_regular_file` / `.actual_unreadable`), the same classification as `bytes equals`'s actual side. `text equals` has no expected-side test-definition error: its expected value is always an inline `TextValue`, never a reference that could fail to resolve.
- `text equals` observing byte-for-byte equal actual bytes and expected `TextValue` UTF-8 bytes — pass, no diagnostic; a mismatch — assertion failure (`assertion.file.text.equals.mismatch` / `assertion.stdout.text.equals.mismatch` / `assertion.stderr.text.equals.mismatch`). `stdout` / `stderr text equals` have no `actual_*` codes: captured output is always available once an action has run, exactly as for `stdout` / `stderr bytes equals`.

This classification is a premise for the diagnostic design of file assertions (#24), logical composition (#25), and directory assertions (#66).

## Severity

Severity is classified as:

```text
error
  Parse / validation / semantic errors. The script or semantic model is invalid, and normal assertion evaluation cannot proceed.

failure
  Assertion failures. The script is valid, but evidence does not satisfy the expectation.

warning
  Reserved for future non-fatal diagnostics. Not required in v0.
```

Semantic errors have severity `error`. Assertion failures have severity `failure`. An assertion failure may count as a failed CI / test result, but that is distinct from the script or semantic model being invalid; the two must not be conflated into a single severity.

## Diagnostic Structure

The minimal diagnostic structure separates:

- `code` — the machine-readable, stable diagnostic code.
- `severity` — `error` / `failure` / `warning`.
- `message` — a human-readable view (not a stable contract; see below).
- `location` — a range in source text. Optional, because some input paths have no source text.
- `origin` — where the diagnostic came from: which input, spec, or case.
- `details` — structured auxiliary information defined per code.

A diagnostic carries an `origin` in principle. At minimum, a diagnostic without a `location` **must** carry an `origin`, so that no diagnostic is untraceable.

Example (source-derived):

```json
{
  "code": "assertion.exit.equals.mismatch",
  "severity": "failure",
  "message": "expected exit code 0, but got 1",
  "origin": {
    "kind": "source",
    "source": "tests/example.rpt"
  },
  "location": {
    "source": "tests/example.rpt",
    "start": { "line": 3, "column": 3 },
    "end": { "line": 3, "column": 9 }
  },
  "details": {
    "expected": 0,
    "actual": 1
  }
}
```

Example (no source text — a semantic conformance case):

```json
{
  "code": "assertion.stdout.text.contains.mismatch",
  "severity": "failure",
  "message": "stdout did not contain expected substring",
  "origin": {
    "kind": "semantic_conformance_case",
    "spec_id": "assertion.stdout.text.contains",
    "rule_id": "stdout-contains-substring",
    "case_id": "stdout_contains_mismatch"
  },
  "location": null,
  "details": {
    "expected_substring": "PASS"
  }
}
```

## Location and Source Ranges

A diagnostic `location` is not a single line / column point. It is a model capable of expressing a **source range**, represented by start / end line / column positions:

```json
{
  "source": "tests/example.rpt",
  "start": { "line": 4, "column": 8 },
  "end": { "line": 4, "column": 23 }
}
```

The range points at the source node the diagnostic is about. Examples:

- a path policy violation — the range of the path literal;
- an unsupported expectation form — the range of the whole expectation;
- an assertion mismatch — the range of the expectation, or of the literal / predicate at the center of the problem.

`SourceRange.end` is an **exclusive** position: it points at the position immediately after the last character of the diagnosed range, not at the last character itself. This aligns with Rust ranges, string slices, and LSP ranges.

Reportage is a testing DSL, so locating a failed test quickly matters. For diagnostics generated from source DSL text — parse errors, validation errors, semantic errors, and assertion failures alike — the goal is to carry a `location` whenever a corresponding source node exists.

However, `location` is optional in the diagnostic model as a whole. Input paths such as semantic conformance cases have no `.rpt` source text, so no Reportage source location can be produced naturally. When `location` is absent, `origin` must carry identifying information — spec id / rule id / case id — so the failure site can still be tracked.

v0 does not require byte offsets in the stable contract. If needed, they are an implementation detail or a later extension.

## Origin

`origin` identifies which input, spec, case, or run a diagnostic came from.

- For source-derived diagnostics, `origin` identifies the source input (e.g. `{ "kind": "source", "source": "tests/example.rpt" }`).
- For test-derived diagnostics without a source path, `origin` identifies the concrete case (`{ "kind": "test", "test": "test-1" }`).
- For run-wide diagnostics emitted outside an active concrete case (such as `runtime.run.timed_out` or `runtime.run.cancelled` occurring between cases), `origin` is `{ "kind": "run" }`.
- For semantic conformance cases, `origin` carries spec id / rule id / case id, so the failing case can be identified without any source location.

## Message Stability

`message` is a human-readable view, **not** a stable contract. Treating message text as stable would make every wording improvement a breaking change.

The stable contract is limited, in principle, to `code` and the stable `details` fields defined per code. Tests and tooling must not depend on full-message matches.

## Details Stability

The `details` field itself is part of the diagnostic model, but `details` as a whole is **not** unconditionally stable API. Stable fields are defined per diagnostic code:

```text
assertion.exit.equals.mismatch:
  stable details:
    expected: number
    actual: number

assertion.stdout.text.contains.mismatch:
  stable details:
    expected_substring: string

assertion.file.exists.missing:
  stable details:
    path: string

assertion.file.text.contains.mismatch:
  stable details:
    path: string
    expected_substring: string

assertion.dir.exists.missing:
  stable details:
    path: string

assertion.dir.contains.entry_missing:
  stable details:
    path: string
    expected_entry: string

semantic.literal.kind_mismatch:
  stable details:
    raw_value: string       # the offending literal as written, e.g. "out.txt" or <"out.txt">
    expected_kind: string   # WorkspacePath | TextValue | StringLiteral | FileContentsReference
    actual_kind: string     # StringLiteral | WorkspacePath | FixtureReference
```

`semantic.literal.kind_mismatch` also carries a `suggestion` detail (the suggested replacement, e.g. `<"out.txt">`). Like `message`, `suggestion` is free-form, human-facing text that may be improved over time; it is **not** part of the stable details contract. The `expected_kind` / `actual_kind` names above are the stable kind identifiers.

Structured `expected` / `actual` values such as the above **are** part of the stable contract for the codes that define them.

The following are **not** part of the v0 stable details contract:

```text
rendered_message
debug_dump
pest_message
full_actual_stdout
full_actual_stderr
full_actual_file_content
filesystem_error_message
```

Full actual stdout / stderr / file content is excluded because it can be large, volatile, and may contain sensitive data.

## Expected Diagnostic Codes in Semantic Conformance Cases

A semantic conformance case may specify an expected diagnostic code via the optional `expectedDiagnosticCode` field (see [the semantic specs README](../../spec/language/semantics/README.md)):

```json
{
  "description": "stdout missing the expected substring fails",
  "expectedResult": "fail",
  "expectedDiagnosticCode": "assertion.stdout.text.contains.mismatch"
}
```

The value is a diagnostic code string as defined by this document. At minimum, the code string itself is verifiable; richer per-diagnostic expectations (multiple diagnostics, details assertions) may be added later without invalidating this form.

Sequencing with #30:

- #30 may proceed with pass/fail result verification independently of this contract; expected diagnostic code verification was not mandatory there before this contract existed.
- Now that the code format is defined, #30 or a follow-up issue can enable code verification for cases that specify `expectedDiagnosticCode`.
- Cases without an expected diagnostic code are verified by pass/fail result only.

## Logical Composition and Nested Diagnostics

The logical composition diagnostics of #25 will want to preserve each alternative's failure reason when all alternatives of `any` / `or` fail.

This document does **not** require implementing nested / child diagnostics. It does, however, keep room for a future structure such as:

```json
{
  "code": "assertion.any.all_failed",
  "severity": "failure",
  "message": "all alternatives failed",
  "origin": { "kind": "source", "source": "tests/example.rpt" },
  "location": {
    "source": "tests/example.rpt",
    "start": { "line": 5, "column": 3 },
    "end": { "line": 10, "column": 4 }
  },
  "details": {},
  "children": [
    {
      "code": "assertion.file.exists.missing",
      "severity": "failure",
      "details": { "path": "a.txt" }
    },
    {
      "code": "assertion.stdout.text.contains.mismatch",
      "severity": "failure",
      "details": { "expected_substring": "PASS" }
    }
  ]
}
```

Nothing in this document's model prevents adding a `children` field later.

## Compatibility Policy

Semantic and assertion diagnostic codes follow the same compatibility policy as `parse.*` codes (see [diagnostics.md — Compatibility Policy](diagnostics.md#compatibility-policy)):

- Renaming or removing an existing code is a breaking change.
- Adding a new code is a non-breaking change.
- Improving `message` text is a non-breaking change.
- Adding stable details fields to a code is a non-breaking change; removing or renaming a stable details field is a breaking change for that code.
- Changing non-stable details contents is a non-breaking change.

## Out of Scope

- Full application to the parser / evaluator / CLI diagnostic rendering (follow-up issues, as needed).
- Redesign of the `parse.*` codes defined for #35.
- Mandatory implementation of nested / child diagnostics.
- Byte offsets in the stable location contract.
- LSP / editor integration, localization / i18n.
