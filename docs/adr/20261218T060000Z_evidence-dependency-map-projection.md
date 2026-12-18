# Derive the evidence dependency map from the canonical manifest

- Status: Accepted
- Created: 2026-12-18T06:00:00Z

## Context

[Issue #50](https://github.com/tooppoo/reportage/issues/50) adopts an evidence dependency map. The map is a machine-readable graph connecting fixtures, actions, outputs, bindings and assertions, so that AI and post-processing tools can trace what each verification relied on without guessing from logs. A [case timeline](20261218T011500Z_case-timeline-projection.md) records what happened and in what order. The map records which evidence each verification rested on.

The issue proposed a separate per-case graph artifact. The [canonical manifest](20260708T130500Z_artifact-run-result-canonical-manifest.md) already stores most of these relations as ids and references: action to stdout and stderr, assertion to checkpoint, expectation to actual evidence, expected value to binding provenance, and diagnostic to step. A second stored copy would need its own writer that agrees with the manifest. Binding names identify bindings within a concrete case because [redeclaration and shadowing are forbidden](20260806T140000Z_before-each-binding-scope.md). Write steps were the gap. Since v3 a write records only its path, so a write fed by `&name` or an interpolated literal loses its link to the action output it used.

## Decision

- Adopt the evidence dependency map. Its main readers are AI and post-processing tools. Human-readable views belong to later tools such as the VS Code extension.
- Do not store a graph artifact. The manifest and its evidence files remain the only canonical record.
- Add only the missing relation. A write step records `bindingRefs`, the binding names its content substituted, in source order without repeats. Names only: the written value stays out of the manifest. Manifest v3 has not been released, so this optional field stays within v3. The CLI JSON projection already omits `steps`.
- Provide the graph as an on-demand conversion: `reportage_core::evidence_graph::project_evidence_graph` reads one manifest test. Node ids reuse manifest identities (action and assertion ids, `step:<phase>:<index>`, evidence derived from action ids). The conversion returns `None` instead of guessing when a record names something the test does not contain. [The reference](../reference/artifacts.md#evidence-dependency-map) defines the node and relation vocabulary.
- Record only relations Reportage knows. `available_to` means Reportage created a file before it attempted an action. It does not mean the command read the file. A workspace path node identifies a path, not file contents. Files a command read, application configuration, databases and network resources, process trees, syscalls, runtime calls, source-code dependencies and command semantics are out of scope. Adapters may describe them in their own artifacts.
- Leave room for future coverage, workspace delta, unasserted evidence warning and lint producers. They should attach to existing case, action, step or evidence ids, and the map projects those associations only when a producer records them. The map is input for such analysis, never a test-quality verdict.
- Do not add a CLI command now. `reportage evidence graph <run>` and `reportage evidence explain <run> <case>` remain proposals. Either would call the same conversion.

## Alternatives Considered

### A persisted graph artifact per case

This is the issue's original proposal. It would duplicate relations the manifest already holds, add a second writer that must agree on identities and failures, and increase the sensitive surface of a run bundle. Unlike the timeline, the graph has no immediate file-based consumer, so the cost buys nothing yet.

### Inferring dependencies from command text or filesystem activity

Parsing `$ cat input.txt`, or watching the workspace, could suggest which files an action read. Either would turn the map into a guess and break the rule that every edge is a fact Reportage itself established. [The timeline decision](20261218T011500Z_case-timeline-projection.md) already excludes process-internal tracing from core.

### Recording the resolved write content

This would let a consumer compare written and asserted bytes. It would also copy captured output and script text into the manifest, against the [binding decision](20260725T180000Z_case-local-runtime-evidence-bindings.md) not to duplicate bound plaintext. Binding names together with the action's stream artifact are sufficient provenance.

## Consequences

### Positive Consequences

- An AI tool can trace a verification from expectation to evidence, binding, action and input write by following references, without reading logs or inferring intent.
- Evidence that was produced but never asserted is visible as a node without an `asserted_by` edge. This is the structural basis for #43 and #46.
- One canonical record remains. The conversion is a pure function of a manifest test, so it can be rebuilt for any stored v3 run that records `bindingRefs`.

### Negative Consequences

- Consumers need Rust or must reimplement the conversion until a CLI exposes it.
- Manifests written before `bindingRefs` existed cannot show which writes used bindings.
- A shared workspace path node can tempt consumers to treat written and asserted contents as identical. The reference states that they are not.

### Neutral Consequences

- The graph has its own `schemaVersion`, independent of the manifest. It is not a stored contract, so it has no JSON Schema yet. A command that prints it would need one.
