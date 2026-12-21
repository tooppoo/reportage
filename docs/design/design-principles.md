# Design Principles

reportage is an E2E-oriented test runner. It should make E2E scenarios easier to write, execute, and inspect, but it must not add avoidable overhead to environments that are already heavy by nature.

## Summary

The design constraint is simple:

```text
core is thin
shims are transparent
adapters are opt-in
heavy lifecycle management is external
analysis is post-processing
```

reportage should be useful for E2E without inheriting all heavyweight behavior into its own core. It should make expensive systems testable without becoming an expensive system itself.

## Goal of reportage

The goal is not to make E2E itself cheap. Databases, Redis, containers, browsers, web frameworks, and external service fixtures may be expensive to start and run. That cost belongs to the target system and its test environment. The goal of reportage is to keep its own overhead small, predictable, and structurally bounded.

```text
total cost
= target system cost
+ scenario execution cost
+ reportage core overhead
+ shim / adapter overhead
```

reportage is responsible for the last two terms. It should not hide or amplify the cost of the first two.

## Core: thin execution and assertion engine

The core should remain a thin runner, parser, and assertion engine.

Core responsibilities are limited to:

- parsing scenario files;
- building an execution plan;
- spawning commands;
- capturing stdout, stderr, exit status, and declared artifacts;
- applying assertions;
- reporting results.

The core should not own heavyweight lifecycle management. In particular, the core should not directly manage:

- database servers;
- Redis or other backing services;
- container orchestration;
- browser automation;
- framework-specific application lifecycles;
- coverage instrumentation internals;
- long-running background daemons;
- repository-wide source analysis.

Those concerns may still be useful, but they belong to external tools, shims, adapters, or post-processing systems.

## Structural performance constraints

The default execution path should be approximately linear in:

- the number of scenario steps;
- the number of assertions;
- the size of captured outputs;
- the number of declared artifacts.

The default execution path must not implicitly perform work proportional to:

- the repository size;
- the dependency graph size;
- the number of source files;
- the number of installed packages;
- the number of available framework components.

Any operation with those costs must be explicit and isolated behind an adapter, evaluator, reporter, or other opt-in extension point.

## Internal layer boundaries

These dependency directions keep each responsibility in one place. New code must preserve them.

- **Execution does not render.** The runner produces one `ExecutionReport` and knows nothing about output formats. Each renderer reads that report, so adding or changing an output format does not change how a run executes, and no format can state something the report does not.
- **Observation does not know expectations.** Observation in the evaluator takes only the checkpoint and the subject, and returns what it found: captured bytes, or for a filesystem subject a missing path, the wrong type, an unreadable subject, or the raw content. Decoding, comparison, pass/fail decisions, and result construction belong to the expectation layer. The dependency goes from expectation to observation, never back.
- **Repository tooling stays out of the product.** Maintenance tasks such as schema artifact generation live in the unpublished `xtask` crate, so they add no dependency, binary, or public API to the shipped crates.

The boundary between the source-level model and the execution model is described in [the execution model reference](../reference/execution-model.md).

## Expectation model

An expectation that compares content is composed from three axes rather than named by a compound matcher:

```text
subject × representation × operation
```

- **Subject** says where the actual evidence comes from. It acquires raw evidence and never decodes, compares, or judges it.
- **Representation** says which domain the evidence is compared in: `text`, whose expected value is inline text, or `bytes`, whose expected value is the content of a file. It owns the actual-side decoding and parsing, once, for all of its operations.
- **Operation** is a side-effect-free judgment on the represented value. It owns its expected-input type, its comparison rule, and its mismatch detail.

The axes separate responsibilities; they do not promise every combination. Each representation has its own operation type, so an unsupported pair cannot be constructed. A representation or operation enters the model together with its first implementation, never as a reserved variant. Expectations that have no representation, such as `exit`, `empty`, and `exists`, stay outside this model.

These rules hold for every representation:

- **The expected side comes first.** Resolve and validate the expected input before observing the subject, so an error in the test definition is never hidden by an actual-side failure. Such an error is not an assertion outcome, so logical composition must not invert it.
- **`text` compares raw bytes.** It requires neither valid UTF-8 nor any normalization of the actual side. `file <"path"> text contains` additionally reports non-UTF-8 content as a failure; that is a contract of this one combination, not of `text`.
- **The syntax spells the axes.** An author writes `<subject> <representation> <operation>`, and the grammar rule of a representation is shared by every subject. There is no compound keyword and no alias.
- **Published names are a projection.** Result kinds, JSON fields, and diagnostic codes are produced from the three axes when the result is built. A flat published name is no reason for a flat internal variant.

A change that adds a representation or an operation must settle:

- the supported subjects and the supported representation and operation pairs;
- the accepted expected-value sources and their errors;
- the actual-side parsing rules and the operation's comparison rules;
- the precedence between expected-side and actual-side errors;
- whether logical composition accepts it;
- the result and artifact contract, and the stable diagnostic codes, named `assertion.<subject>.<representation>.<operation>.<reason>`.

The extension points are the model in [`model.rs`](../../crates/reportage-core/src/model.rs), the syntax mapping in [`parser/expectation.rs`](../../crates/reportage-core/src/parser/expectation.rs), and one evaluator module per representation, [`evaluator/text.rs`](../../crates/reportage-core/src/evaluator/text.rs) and [`evaluator/bytes.rs`](../../crates/reportage-core/src/evaluator/bytes.rs), which also map outcomes to result kinds. Diagnostic codes are derived from result kinds in [`result.rs`](../../crates/reportage-core/src/result.rs).

## Shims: transparent PATH proxies

A shim exists to route command execution without changing the user's scenario syntax. It should behave as a transparent PATH proxy.

A shim may:

- resolve the original command;
- inject required environment variables;
- route execution through a coverage tool;
- preserve stdout, stderr, and exit status semantics;
- collect minimal execution metadata.

A shim should avoid:

- deep stdout or stderr interpretation;
- full process-tree analysis unless explicitly requested;
- continuous filesystem watching;
- daemon processes;
- framework-specific behavior;
- coverage result interpretation;
- language-runtime helpers that are expensive to load for every command.

Coverage integration should usually be a connection mechanism, not an implementation of coverage measurement. reportage should rely on each language ecosystem's coverage tooling and consume the resulting artifacts when needed.

## Adapters: opt-in, lazy, and thin

Adapters are the boundary for heavier integrations. They may connect reportage to web frameworks, browsers, containers, coverage systems, or other runtime-specific tools, but they must not turn the core into a framework-specific runner.

Adapters should be:

- opt-in: unused adapters must not affect the default execution path;
- lazy: adapter setup should happen only when a scenario asks for it;
- thin: adapters should normalize evidence for the core rather than expanding the core's domain model;
- isolated: framework-specific behavior should stay inside the adapter.

An adapter should return normalized evidence, such as command results, HTTP responses, generated files, or coverage artifact locations. The core should not need to understand the internals of the framework that produced that evidence.

## Default and optional capabilities

The default core should prioritize lightweight capabilities:

- scenario parsing;
- command execution;
- stdout, stderr, and exit-status assertions;
- file existence and file-content assertions;
- external tool integration for structured assertions, such as jq;
- simple result and artifact output.

Heavier capabilities should remain optional:

- coverage adapters;
- web framework adapters;
- browser or Playwright integration;
- container lifecycle helpers;
- rich report generation;
- LLM-based evaluation;
- testography integration;
- repository-wide static or runtime analysis.

Optional capabilities may be valuable, but they should not change the cost model of the default runner.

## Web E2E boundary

reportage may support web E2E, but it should not become a browser automation framework by default.

The primary web-oriented use case should be declarative assertion over observable outputs:

- HTTP status, headers, and body;
- HTML structure;
- JSON responses;
- generated files;
- logs;
- coverage artifacts.

Complex interaction testing, such as clicking, dragging, form choreography, SPA state transitions, and visual timing behavior, should be delegated to specialized tools when needed. reportage may call those tools or validate their artifacts, but it should not make them part of the default execution model.

## Evidence first, analysis later

reportage should produce evidence. Heavy analysis should happen after evidence is produced.

This keeps the runner small and allows other tools to evaluate the same evidence in different ways. For example, testography, LLM evaluators, or rich reporters may analyze reportage outputs, but they should not be required for ordinary scenario execution.

This separation preserves the main architectural boundary:

```text
reportage
  -> execute scenarios
  -> collect evidence
  -> apply direct assertions

post-processing tools
  -> evaluate coverage meaning
  -> inspect test patterns
  -> generate rich reports
  -> support human review
```
