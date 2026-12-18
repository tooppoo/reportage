# Derive case timelines from the canonical evidence bundle

- Status: Accepted
- Created: 2026-12-18T01:15:00Z

## Context

[Issue #49](https://github.com/tooppoo/reportage/issues/49) proposed a per-case artifact to explain fixture creation, actions, captured evidence, assertion evaluation and failures in execution order. Since that proposal, the [canonical manifest](20260708T130500Z_artifact-run-result-canonical-manifest.md) has become the common source for post-processing. Its v2 action and assertion lists omit writes, bindings and actions that never produced process evidence. Gaps between step indices cannot identify those operations.

## Decision

Record every attempted Reportage step in execution order in `result.json` under `tests[].steps`. Preserve [phase-local origins](20260808T140000Z_phase-aware-step-origin-in-json-contracts.md), source lines and explicit evidence relationships. The parser hands selected spellings and locations to execution through `Script`. This keeps the view reproducible even when a command changes the source file.

The canonical evidence bundle consists of this manifest and its referenced evidence files. Automatically materialize [a timeline](../reference/artifacts.md#case-timeline) for each test from its manifest entry. Consumers can discard and rebuild that view. Resolve disagreements from the bundle. Keep the CLI JSON projection at v2 by omitting the new records. The closed manifest schema requires v3.

Only record externally observable facts at Reportage step boundaries. Process trees, syscall and network traces, filesystem watchers, continuous tracing, browser and framework internals belong outside core. In particular, a write followed by an action does not establish that the command read the file.

## Alternatives Considered

- An independently recorded timeline would require two writers to agree on failures, checkpoints and evidence identities. It would also leave [the dependency map](https://github.com/tooppoo/reportage/issues/50) dependent on a display format.
- Sorting the old result arrays cannot recover missing steps or original source ranges. A second parse after execution could describe different input.

## Consequences

- A VS Code artifact view and AI analysis can explain state changes and follow evidence back to the same assertions. A failure reproduction bundle can package the inputs and environment needed to repeat the run alongside this explanation.
- Consumers of v2 manifests must support v3 before ingesting new runs. Older runs cannot supply complete timelines.
- Extra files and copied source increase storage and disclosure risk. Treat both JSON files as sensitive. Bindings and write contents are not expanded into records. Durations vary across runs and are normalized only in fixture snapshots.
