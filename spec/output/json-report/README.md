# JSON Execution Report

This directory records the external contract for `reportage run --format=json`'s CLI stdout document.

## Relationship to other machine-readable outputs

This is **not** the same document as `result.json`, the artifact manifest written under `artifactRoot` by `ArtifactWriter::write` (see [`spec/artifacts/run-result/schema.json`](../../artifacts/run-result/schema.json), issue #102). The artifact bundle is the canonical record of a run, and the `--format=json` document defined here is a stdout-safe projection derived from the canonical run result document: it adds `artifactRoot`, and omits the artifact-only `noop`, `tests[].steps`, run-level `coverage`, per-action `coverage` and `coverageCollection` fields, and the evidence `sha256` digests. The two contracts version independently; projection parity is verified by `crates/reportage-cli/tests/run_result_fixtures.rs`.

## JSON Schema

`schema.json` defines the expected structure of the `--format=json` document and is useful for editor integration (autocomplete, inline validation). It is the stable path for external consumers.

### Which file to edit

`schema.internal.json` is the only file to edit. `schema.json` is generated from it by `just schema-artifacts-gen` and must never be hand-edited; `just schema-artifacts-check`, which `just check` runs, fails when the committed file drifts from what the internal source generates.

The two documents are identical apart from the `x-reportage-snapshot` snapshot normalization metadata, which the internal source carries and the generated public schema does not. `schema.internal.json` is repository tooling input rather than an external compatibility contract: its annotations and its path may change whenever the repository's own tooling needs change.

### Validation

CI validates each representative fixture's output against this schema with the [`jsonschema`](https://docs.rs/jsonschema/) crate, inside `cargo nextest`. Both the internal source schema and the generated public schema are checked, and must agree.

Two further suites check properties the schema does not state: [`crates/reportage-cli/tests/json_report_fixtures.rs`](../../../crates/reportage-cli/tests/json_report_fixtures.rs) deserialises the output into typed Rust structs as a consumer compatibility test, and checks document-local invariants such as `diagnosticRef` resolution. [`crates/reportage-cli/tests/json_contract_schemas.rs`](../../../crates/reportage-cli/tests/json_contract_schemas.rs) validates the schema documents themselves and exercises each JSON Schema keyword the contract relies on against hand-built valid and invalid instances.

Typed deserialization is not schema validation: it enforces neither `const`, `pattern`, `minimum`, nor conditional requirements. Test names, comments, and documentation must not describe it as schema validation.

### What CI guarantees

The following applies to this contract and to [the artifact run result contract](../../artifacts/run-result/README.md). The schema is the authoritative statement of each contract; no Rust type or test is a second definition of it.

CI guarantees that:

- each schema artifact is a valid JSON Schema Draft 2020-12 document;
- every representative fixture's raw output conforms to both the internal source and the public schema, checked before snapshot normalization rewrites anything;
- each JSON Schema keyword the contracts rely on accepts and rejects hand-built instances as intended;
- typed Rust consumers can deserialize real producer output;
- the document-local invariants the schema cannot state hold.

CI does not guarantee that:

- the schema and the Rust types accept the same set of documents;
- the representative fixtures cover everything the schema describes;
- the internal source and public schemas are equivalent for every possible document;
- the `jsonschema` crate conforms to JSON Schema beyond the keywords tested here.

A requirement the schema states must not be restated as a hand-written Rust check. Validation must not fetch external resources: it has to give the same result without network access.

## Versioning

`schemaVersion` must be bumped when a document produced by the new code would fail validation against the previous version's published schema, or when an existing value changes meaning. `additionalProperties: false` makes any new key invalid under the previous schema, so:

- adding a property bumps it, required or optional;
- removing a property bumps it;
- changing what an existing value means bumps it, even when the shape is unchanged.

Adding a diagnostic code does not bump it: `DiagnosticCode` is declared an open, growing set. The `--format=json` and artifact `result.json` contracts version independently, and each is bumped only when that contract changes. `--format=json` omits the manifest-only fields, so a manifest change often leaves this version alone.

Ids such as `test-1` and `diagnostic-1` are local to one document. They are not stable across runs.

## Background

These records explain how the contract came about. They are not part of it.

- [`docs/adr/20260707T045900Z_json-output-as-structured-execution-report.md`](../../../docs/adr/20260707T045900Z_json-output-as-structured-execution-report.md) — JSON output as a structured execution report, not a human-output derivative; the diagnostic/failure model.
- [`docs/adr/20260707T050000Z_json-stdout-and-captured-output-artifact-contract.md`](../../../docs/adr/20260707T050000Z_json-stdout-and-captured-output-artifact-contract.md) — CLI stdout vs. captured stdout/stderr; artifact reference policy; `processExitCode`.
- [`docs/adr/20260707T050100Z_json-output-schema-and-validation-policy.md`](../../../docs/adr/20260707T050100Z_json-output-schema-and-validation-policy.md) — schema/fixture policy; `location`/`origin` fallback.
- [`docs/adr/20260708T130500Z_artifact-run-result-canonical-manifest.md`](../../../docs/adr/20260708T130500Z_artifact-run-result-canonical-manifest.md) — why this document is a projection of the artifact manifest.
- [`docs/adr/20260727T151234Z_json-schema-artifact-generation.md`](../../../docs/adr/20260727T151234Z_json-schema-artifact-generation.md) — why the public schema is generated from an internal one.
- [`docs/adr/20260728T092956Z_json-contract-validation-policy.md`](../../../docs/adr/20260728T092956Z_json-contract-validation-policy.md) — how this contract is validated in CI, and the boundary between schema validation, consumer compatibility, and domain invariants.

## Representative fixtures

`tests/fixtures/json_report/*.repor` holds one fixture script per required scenario (passed, assertion failure, parse error, semantic error, runtime error, partial execution after a runtime error, and a `before_each` phase case that makes `step.phase` appear as both `before_each` and `case`), each with a companion `*.snapshot.json` normalized-output snapshot. See `crates/reportage-cli/tests/json_report_fixtures.rs`.
