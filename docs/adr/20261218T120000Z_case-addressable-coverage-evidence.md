# Record raw coverage files against the action that produced them

- Status: Accepted
- Created: 2026-12-18T12:00:00Z

## Context

[Issue #42](https://github.com/tooppoo/reportage/issues/42) adopts *case-addressable coverage evidence* as the concept that sets Reportage apart. Being able to call a coverage tool is not enough, because Bats or project-specific glue can do that too. Reportage should join three kinds of evidence:

| Evidence | Question it answers |
| --- | --- |
| Execution | What ran |
| Coverage | Which implementation code it reached |
| Assertion | What was verified about the observations |

With these joined, a consumer can start from a source line and follow it to the cases that executed it, the evidence each case produced and the expectations evaluated against that evidence. Coverage shows execution reach only. Code a case executed is not code its assertions verified. The issue keeps this distinction, and every artifact and term here must keep it too.

The [design principles](../design/design-principles.md) keep coverage measurement out of the core: adapters and shims run the runtime's own tooling. Before this decision, the example shims wrote every profile into one shared directory, so the run bundle could not say which case produced which profile. A normalized coverage schema and support for every runtime are explicitly not needed first. The first step is to bind a concrete case to its raw coverage artifacts, proven on one runtime (Rust).

## Decision

- **One coverage directory per action.** Before each `$` action, the runner creates a fresh, empty directory and exposes it as `REPORTAGE_COVERAGE_DIR`. This mirrors the action-scoped [shim event directory](20260628T210000Z_shim-invocation-event-side-channel.md). A file in it belongs to exactly the action whose processes wrote it. A case's coverage is the union of its actions' files, `before_each` actions included, and `step.phase` tells them apart.
- **Raw files, uninterpreted.** After the action, the runner collects every regular file in the directory, recursively. It copies each file byte for byte to `<test-id>/<action-id>/coverage/<relative path>` in the run bundle and records `actions[].coverage = [{artifactRef, sizeBytes, sha256}]`, sorted by path. The core never parses a file or assumes a format. Symlinks are skipped rather than followed, so an adapter cannot pull an arbitrary file into the bundle. A file that cannot be read, or a name that is not UTF-8, makes the action a runtime error. A silently missing artifact would otherwise read as code the case never executed.
- **On by default, switchable off.** Collection follows [artifacts by default](20260627T100400Z_generate-artifacts-by-default.md). `coverage { collect #false }` in `reportage.kdl`, or the root flag `--no-coverage`, turns it off. The flag takes precedence and cannot turn collection on. Explicit script mode reads no config, so it is on unless the flag is given. When collection is off, the runner creates no directory and removes `REPORTAGE_COVERAGE_DIR` from the action environment, so a value inherited from an enclosing run cannot misattribute coverage. The manifest records `coverage.collect` at run level so a consumer can tell "off" apart from "on, but nothing written".
- **Manifest v3, additive.** Both fields are additions to unreleased manifest v3. The `--format=json` v2 stdout projection omits them, as it omits `steps`.
- **Coverage stays separate from assertion evidence in the graph.** The [evidence dependency map](20261218T060000Z_evidence-dependency-map-projection.md) projects each file as a `coverage` node. It is connected by a `recorded_coverage` edge from its action and by nothing else. Coverage nodes never enter the scope that expectations resolve `actualRef` against. They therefore never gain `asserted_by` and are not reported as unasserted output. A record that claims an expectation compared a coverage file makes the projection return `None`. "Verified by" cannot be derived from coverage by construction.
- **Rust first.** The `rust` scaffold template and `examples/shims/rust` set `LLVM_PROFILE_FILE` inside `REPORTAGE_COVERAGE_DIR` when it is set, and fall back to the fixed `cover_dir` otherwise. The examples recipes read the profiles from the run bundle. CI checks 100% aggregate coverage, and checks that the line printing `Hello, World!` is attributed to exactly the case that greets with `hello`.
- **Vocabulary.** Say a line was *executed by* a case, or *covered by* a case when that means execution coverage. Never say *verified by*.

## Alternatives Considered

### One directory per concrete case

This is simpler, but it loses which action executed the code. Action-scoped files can always be merged into a case view, but a case-scoped directory cannot be split back into actions. The shim event directory already established the action-scoped lifecycle.

### Opt-in through configuration

This would add contract surface before any reason to avoid collection is known. An unused empty temporary directory per action is cheap. The off switch covers the cases where an adapter's behaviour under the variable is unwanted.

### Setting runtime variables such as `LLVM_PROFILE_FILE` in the core

This would make the core runtime-specific, against the design principles. One neutral variable lets every adapter choose its own file naming.

### A normalized coverage schema or a line-to-case index now

These are deferred by the issue. Raw files with digests are enough to compute both directions, as the Rust example recipe demonstrates. A normalized form or a `reportage` command can build on them later without changing what is recorded.

### Projecting coverage as `produced` evidence

Coverage would then look like stdout to every analysis that walks `produced`. The unasserted-evidence analysis would flag every profile as unverified output, and coverage would sit one edge away from `asserted_by`. A distinct node kind and relation keep the two kinds of evidence structurally apart.

## Consequences

### Positive Consequences

- A run bundle answers which raw coverage files each action and case produced, with digests that tie the files to the manifest.
- The graph connects source-level coverage to the action, its evidence and the expectations that read that evidence, while keeping execution and verification distinct.
- The Rust example demonstrates both directions, case to lines and line to cases, using only the bundle and LLVM's own tools.

### Negative Consequences

- Bundles grow by the size of the raw coverage files. `--no-coverage` or the config switch avoids this.
- Collected files are held in memory until the bundle is written, like captured stdout.
- Files written after an action completes, for example by a background process, are not collected, because the directory is removed with the action.
- Adapters must opt in by honouring `REPORTAGE_COVERAGE_DIR`. The Go and TypeScript templates and examples still write to their fixed directories.

### Neutral Consequences

- Absence of `actions[].coverage` while `coverage.collect` is true means no adapter wrote anything for that action. It does not mean no code ran.
- The evidence graph gains a node kind and a relation within graph schema version 1, because the graph is not a stored contract.
