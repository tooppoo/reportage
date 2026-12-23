# Files that should be generated

This file records every document in this repository that is produced by a generator or protected by a mechanical drift check, plus the hand-written sections that are candidates for the same treatment. Generated documents are not confined to `docs/`. Per this repository's documentation policy, generated output is never hand-edited: change the source or the generator, then regenerate.

## Generated documents under `docs/`

| Path | Generator and source | Reason |
| --- | --- | --- |
| [`docs/reference/syntax.md`](reference/syntax.md) | [`scripts/gen-grammar-doc.sh`](../scripts/gen-grammar-doc.sh) (`just lang-docs-gen`, drift-checked by `just lang-docs-check`), from [`crates/reportage-core/src/reportage.pest`](../crates/reportage-core/src/reportage.pest) | The pest file is the normative syntax source; a hand-written grammar reference would drift from it. |
| [`docs/reference/semantic-rules.md`](reference/semantic-rules.md) | [`crates/reportage-core/src/bin/gen_semantic_docs.rs`](../crates/reportage-core/src/bin/gen_semantic_docs.rs) (`just semantic-docs-gen`, drift-checked by `just semantic-docs-check`), from the JSON specs under [`spec/language/semantics/`](../spec/language/semantics/README.md) | The JSON specs are the source of truth for each rule's normative fields and conformance cases; the catalog is a read-only view of them. |
| [`docs/ai/reading-order.generated.md`](ai/reading-order.generated.md) | [`crates/reportage-cli/src/bin/gen_ai_reading_order.rs`](../crates/reportage-cli/src/bin/gen_ai_reading_order.rs) (`just ai-docs-gen`, drift-checked by `just ai-docs-check`), from the `DOCUMENTS` table in [`crates/reportage-cli/src/references.rs`](../crates/reportage-cli/src/references.rs) | Generating the reading order from the same table `reportage references --format=json` reads keeps the two from drifting apart. |

## Generated example regions

| Path | Generator and source | Reason |
| --- | --- | --- |
| [README](../README.md) and [user guides](guide/README.md) | [`scripts/docs/sync-guide-examples.py`](../scripts/docs/sync-guide-examples.py) (`just guide-docs-gen`, drift-checked by `just guide-docs-check`) embeds source files from [`examples/`](../examples/) between example markers | The same runnable scripts drive the examples suite and the published examples. The surrounding prose is maintained by hand. |

## Generated documents outside `docs/`

| Path | Generator and source | Reason |
| --- | --- | --- |
| [`examples/README.md`](../examples/README.md) | `reportage docs-reportage` (`just examples-docs-gen`, drift-checked by `just examples-docs-check`), from [`examples/*.repor`](../examples/) | The index restates each example's `document file` / `document case` metadata and its case bodies; generating it from the executable examples keeps the published index and the scripts CI runs from diverging. The examples document reportage itself, so the generator is the Reportage-source one — see [Documentation generation](reference/docs-generation.md). |

Not yet registered: the VS Code extension's generated outputs — the `<!-- BEGIN GENERATED: snippets -->` region of [`editors/vscode/README.md`](../editors/vscode/README.md) and [`editors/vscode/examples/full-syntax.repor`](../editors/vscode/examples/full-syntax.repor), both produced by [`editors/vscode/scripts/generate-readme.mjs`](../editors/vscode/scripts/generate-readme.mjs) and drift-checked by `pnpm run check:readme` in CI. Recording them needs a row shape this table does not have, since only a region of that README is generated and the generator reads two sources; until then, both files say so at the point of editing.

## Generated contract artifacts outside `docs/`

These are not documents, but they follow the same rule: the generated file is never hand-edited.

| Path | Generator and source | Reason |
| --- | --- | --- |
| [`spec/output/json-report/schema.json`](../spec/output/json-report/schema.json) | [`crates/xtask/src/schema_artifacts.rs`](../crates/xtask/src/schema_artifacts.rs) (`just schema-artifacts-gen`, drift-checked by `just schema-artifacts-check`), from [`spec/output/json-report/schema.internal.json`](../spec/output/json-report/schema.internal.json) | The internal source schema carries `x-reportage-snapshot` snapshot normalization metadata that must not appear in the published contract; maintaining both by hand would let them drift. See [`docs/adr/20260727T151234Z_json-schema-artifact-generation.md`](adr/20260727T151234Z_json-schema-artifact-generation.md). |
| [`spec/artifacts/run-result/schema.json`](../spec/artifacts/run-result/schema.json) | [`crates/xtask/src/schema_artifacts.rs`](../crates/xtask/src/schema_artifacts.rs) (`just schema-artifacts-gen`, drift-checked by `just schema-artifacts-check`), from [`spec/artifacts/run-result/schema.internal.json`](../spec/artifacts/run-result/schema.internal.json) | Same arrangement as the `--format=json` contract above. |

## Mechanically checked documents under `docs/`

| Path | Check | Reason |
| --- | --- | --- |
| [`docs/reference/artifacts.md`](reference/artifacts.md) | `run_result_fixtures.rs::docs_artifacts_examples_match_their_fixture_snapshots` | The `<!-- checked-against: ... -->` JSON examples are verified byte-for-byte against the `tests/fixtures/run_result/` snapshots, so they cannot silently drift from real output. |

## New generation candidates

These are hand-written today but state facts that are derivable from the implementation or a registry. They are candidates for generation or for embedded generated sections; each stays hand-written until a generator exists.

| Path | Reason |
| --- | --- |
| [`docs/reference/semantic-diagnostics.md`](reference/semantic-diagnostics.md) — the code inventory ("Naming Convention" examples list) and the per-code stable `details` list | The set of `semantic.*` / `assertion.*` / `step.*` codes is owned by `reportage_core::semantic_rule_registry::SEMANTIC_RULE_REGISTRY` and the diagnostic constructors, and CI already checks rule/code correspondence ([`crates/reportage-core/tests/semantic_rule_coverage.rs`](../crates/reportage-core/tests/semantic_rule_coverage.rs)). A generated inventory (or a drift check against the registry) would stop the hand-maintained list from silently missing newly added codes. The surrounding model/policy prose should stay hand-written. |
| [`docs/reference/diagnostics.md`](reference/diagnostics.md) — the `parse.*` code examples list | The `parse.*` codes are defined by `DiagnosticCode::as_str()` in [`crates/reportage-core/src/diagnostic.rs`](../crates/reportage-core/src/diagnostic.rs). Generating the code list (or checking it against the enum) would keep it complete as codes are added. The naming convention, granularity policy, and compatibility policy should stay hand-written. |
| [`docs/reference/exit-codes.md`](reference/exit-codes.md) — the exit code tables | Exit codes are asserted by integration tests and e2e self-tests; the tables could be checked against a small registry (or the tests' expected values) so a new subcommand's exit code cannot be documented inconsistently. The policy and precedence prose should stay hand-written. |
| [`docs/reference/configuration.md`](reference/configuration.md) — the per-node rule lists ("Rules:" bullets) and the validation error list | These enumerate exactly what `config.rs` validation accepts and rejects, and drift is only caught by review today. A config-schema-derived section or a fixture-backed check (valid/invalid config fixtures asserted against the documented rules) would protect them. The loading model and examples should stay hand-written. |
| [`docs/reference/shim-scaffold.md`](reference/shim-scaffold.md) — the builtin template list and per-template generated-script descriptions | The template registry (`reportage_core::shim_scaffold::TemplateRegistry`) owns which templates exist, and the described script behavior restates the template bodies. A generated template inventory, or a drift check that the documented flags (`--clean=false`, `--quiet`, `cd` behavior) appear in the rendered templates, would keep this in sync. The purpose/assumptions prose should stay hand-written. |
