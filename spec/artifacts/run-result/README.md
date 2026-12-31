# Artifact Run Result (`result.json`)

This directory records the canonical contract for the artifact `result.json` written to `.reportage/runs/<run-id>/` by `reportage run`.

## Canonical record

The artifact bundle — `result.json` plus the raw evidence files it references — is the canonical record of a run. `result.json` is the bundle's canonical manifest: run-level outcome, summary, per-test action and assertion results, diagnostics, evidence references, document-local ids, schema version, and tool version.

Raw byte evidence (captured stdout/stderr and collected coverage files) is never inlined into `result.json`. Each action's captured stream is stored as a separate file inside the bundle (`<test-id>/<action-id>/{stdout,stderr}.bin`), each coverage file under `<test-id>/<action-id>/coverage/`, and each is referenced as `{ artifactRef, sizeBytes, sha256 }`. `artifactRef` is relative to the directory containing `result.json`, and `sha256` makes it verifiable that the referenced file is the one the manifest describes.

## Relationship to `--format=json`

`reportage run --format=json`'s CLI stdout document ([`spec/output/json-report/schema.json`](../../output/json-report/schema.json), issue #89) is a stdout-safe projection derived from this canonical document. The #89 stdout contract is maintained as-is and was not redesigned by issue #102.

The two contracts version independently. Their intentional differences are:

- the stdout document carries `artifactRoot` (this manifest resolves `artifactRef` against its own directory instead);
- the stdout document omits `noop` and the manifest’s [ordered execution records](../../../docs/reference/artifacts.md#case-timeline) in `tests[].steps`;
- the stdout document's `stdout` / `stderr` evidence references omit `sha256`;
- the stdout document omits the run-level `coverage` setting and each action's `coverageCollection` state and `coverage` references to raw coverage files.

Everything else is shared. The projection is implemented as a document transformation (`reportage-cli/src/render/json.rs`, `project_run_result`) over the canonical builder (`reportage-core/src/run_result.rs`), so the relation holds by construction, and projection parity is additionally verified by `crates/reportage-cli/tests/run_result_fixtures.rs`.

## JSON Schema

`schema.json` defines the expected structure of the artifact `result.json` and is useful for editor integration (autocomplete, inline validation). It is the stable path for external consumers.

### Which file to edit

`schema.internal.json` is the only file to edit. `schema.json` is generated from it by `just schema-artifacts-gen` and must never be hand-edited; `just schema-artifacts-check`, which `just check` runs, fails when the committed file drifts from what the internal source generates.

The two documents are identical apart from the `x-reportage-snapshot` snapshot normalization metadata, which the internal source carries and the generated public schema does not. `schema.internal.json` is repository tooling input rather than an external compatibility contract: its annotations and its path may change whenever the repository's own tooling needs change.

### Validation

CI validates each representative fixture run's `result.json` against this schema with the [`jsonschema`](https://docs.rs/jsonschema/) crate, inside `cargo nextest`. Both the internal source schema and the generated public schema are checked, and must agree.

Two further suites check properties the schema does not state: [`crates/reportage-cli/tests/run_result_fixtures.rs`](../../../crates/reportage-cli/tests/run_result_fixtures.rs) deserialises the manifest into the typed Rust structs of [`crates/reportage-cli/src/evidence/manifest.rs`](../../../crates/reportage-cli/src/evidence/manifest.rs), which `reportage evidence graph` reads saved runs with, as a consumer compatibility test, and checks evidence integrity, document-local invariants, and projection parity. [`crates/reportage-cli/tests/json_contract_schemas.rs`](../../../crates/reportage-cli/tests/json_contract_schemas.rs) validates the schema documents themselves and exercises each JSON Schema keyword the contract relies on against hand-built valid and invalid instances.

Because `result.json` is the canonical manifest, the typed consumer structs model the full stable contract this schema defines — every expectation kind, observation enum, and diagnostic shape — not only the shapes the representative fixtures happen to exercise. That is a requirement on the Rust consumer model; contract coverage itself comes from the schema validator. [`crates/reportage-cli/src/evidence/tests.rs`](../../../crates/reportage-cli/src/evidence/tests.rs) compares the two on damaged manifests and lists the violations the structs let through, so a change to only one of them fails. [What CI guarantees](../../output/json-report/README.md#what-ci-guarantees) is the same for both contracts.

The [evidence verify command](../../output/evidence-verify/README.md) checks the public schema and domain invariants of an arbitrary saved bundle, including the referenced raw files.

## Representative fixtures

`tests/fixtures/run_result/*.repor` holds one fixture script per required scenario:

- `passed` — every assertion holds;
- `assertion_failure` — the run completes but an assertion fails;
- `parse_error` — a source file cannot be parsed;
- `semantic_error` — a script-domain rule is violated at evaluation time;
- `runtime_error` — a runtime infrastructure failure before any action ran;
- `partial_execution_after_runtime_error` — evidence recorded before a later runtime error survives;
- `expectation_kinds` — exercises file/dir/text-equals/empty/logical expectation shapes beyond the exit/stdoutContains kinds the scenarios above use, including a failing logical composition, which is the only shape in which a composition carries a `diagnosticRef` and its children must not;
- `contents_equals` — exercises `fileContentsEquals` / `stdoutContentsEquals` with a workspace expected source, including a bounded `mismatch` object and an `observed` value other than `compared`, where no comparison outcome exists to record;
- `noop` — valid zero-case input recorded as `noop: true` with empty `tests` and a zeroed summary;
- `text_equals` — exercises the `fileTextEquals` / `stdoutTextEquals` shapes and their `TextExpectedSource`;
- `interpolated_text` — exercises an interpolated literal's `expectedSource` provenance, including its resolved binding references;
- `write_bindings` — a write whose content substitutes a binding records `bindingRefs`, and an expected value uses a direct `binding` source. Its derived [evidence dependency map](../../../docs/reference/artifacts.md#evidence-dependency-map) is pinned in `write_bindings.evidence-graph.json`;
- `coverage` — an action writes into its `REPORTAGE_COVERAGE_DIR`, so the action records `coverage` references (a nested path included, a symlink skipped), while a later action that writes nothing has none;
- `ignore_entries` — `ignore` entries at two checkpoints, recorded in `tests[].ignores[]` with the checkpoint they name, including a block that holds only an ignore entry;
- `before_each_phase` — a `before_each` action and assertion, so `step.phase` appears as both `before_each` and `case`, and the case body's first assertion pins `checkpoint: "initial"` meaning the body-entry checkpoint rather than "no action has run".

The scenarios `tests/fixtures/json_report/` also requires are a subset of these, so projection parity can be checked over the same run shapes. Each fixture has a companion `<name>.snapshot.json` normalized-output snapshot (`tool.version` and action `durationMs` replaced by placeholders), refreshed via `UPDATE_RUN_RESULT_SNAPSHOTS=1`. See `crates/reportage-cli/tests/run_result_fixtures.rs`.

## Compatibility

The pre-#102 artifact `result.json` (snake_case, inline base64 stream envelopes, `result: pass|fail|script_error`) was an early v0 experimental contract. Issue #102 replaced it with this canonical schema as a deliberate breaking change. The schema remains v0-experimental until the stabilization milestones in [`docs/reference/artifacts.md`](../../../docs/reference/artifacts.md).

`schemaVersion` follows [the bump rule shared by both contracts](../../output/json-report/README.md#versioning). Document-local ids are not stable across runs.

## Background

These records explain how the contract came about. They are not part of it.

- [`docs/adr/20260708T130500Z_artifact-run-result-canonical-manifest.md`](../../../docs/adr/20260708T130500Z_artifact-run-result-canonical-manifest.md) — artifact bundle as canonical record; `result.json` as canonical manifest; `--format=json` as stdout-safe projection; evidence reference policy.
- [`docs/adr/20260727T151234Z_json-schema-artifact-generation.md`](../../../docs/adr/20260727T151234Z_json-schema-artifact-generation.md) — why the public schema is generated from an internal one.
- [`docs/adr/20260728T092956Z_json-contract-validation-policy.md`](../../../docs/adr/20260728T092956Z_json-contract-validation-policy.md) — how this contract is validated in CI, and the boundary between schema validation, consumer compatibility, and domain invariants.
- [`docs/adr/20260707T045900Z_json-output-as-structured-execution-report.md`](../../../docs/adr/20260707T045900Z_json-output-as-structured-execution-report.md) — the diagnostic/failure model both contracts share.
- [`docs/adr/20260707T050000Z_json-stdout-and-captured-output-artifact-contract.md`](../../../docs/adr/20260707T050000Z_json-stdout-and-captured-output-artifact-contract.md) — CLI stdout vs. captured stdout/stderr; artifact reference policy.
