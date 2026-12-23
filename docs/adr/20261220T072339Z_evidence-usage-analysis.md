# Derive evidence usage findings from the evidence dependency map

- Created: 2026-12-20T07:23:39Z

## Context

[Issue #43](https://github.com/tooppoo/reportage/issues/43) wants Reportage to point out evidence that a case produced but never asserted. The full feature spans analysis, a command, warnings in `reportage run`, manifest fields and suppression syntax.

Two changes are in progress alongside it. [#233](https://github.com/tooppoo/reportage/issues/233) restructures the parser, the expectation model and the evaluator while keeping the manifest contract. [#303](https://github.com/tooppoo/reportage/issues/303) adds the first command that reads a stored bundle.

The [evidence dependency map](20261218T060000Z_evidence-dependency-map-projection.md) already states which expectation read which evidence, and was designed with this analysis in mind.

## Decision

- Implement only the analysis: one manifest test in, usage records and structured findings out. It covers stdout, stderr and exit codes. [The reference](../reference/artifacts.md#evidence-usage-analysis) defines the result.
- Read the map and the manifest only. The analysis does not refer to the parser, the script model or the evaluator.
- A finding means that no expectation compared the evidence as its actual value. Use through a binding is recorded next to it and does not prevent the finding.
- Report findings only for passed cases, and make "not judged" distinguishable from "no findings".
- Keep the command, run warnings, manifest fields and suppression as [deferred work](../planning/TBD.md#unasserted-evidence-warning-follow-ups).

## Alternatives Considered

### Analyzing the script or the evaluator's results

Either would give access to source-level detail. It would also tie the analysis to the types #233 is replacing, and it could not be applied to a stored bundle.

### Treating evidence used as an expected value as asserted

When one action's stdout is bound and compared with another's, the comparison does exercise both. Counting it as asserted would remove some false positives. It would also hide the case where a wrong value is captured and then compared with itself after a round trip. Recording `usedAsExpectedBy` keeps the distinction and lets each consumer choose.

### Reporting findings for failed cases as well

Evidence of every action but the last could be judged, because an assertion block reads only the latest action. A reader of a failed case needs the failure first, and partial judgment would need its own explanation. The usage records are still available for such cases.

### Omitting empty streams from findings

An unasserted empty stderr is common and usually uninteresting. Whether it matters is a presentation choice, so the finding is kept and `sizeBytes` lets a consumer filter it.

## Consequences

### Positive Consequences

- #233 can proceed without touching this code as long as the manifest contract holds.
- The command, run warnings and evidence-oriented lint can share one definition of "unasserted".

### Negative Consequences

- Nothing is visible to a user of the CLI until a follow-up adds a command or a warning.
- Findings are numerous: a case that asserts only `exit 0` yields at least two per action.

### Neutral Consequences

- The serialized form has its own `schemaVersion`. It is not a stored contract and has no JSON Schema yet. A command that prints it would need one.

## Subsequent Decisions

- [Show unchecked observations as one warning per run, with details on request](20261221T083119Z_unchecked-observation-warning.md) adds the presentation this record deferred and chooses which findings it shows.
- [Declare deliberately unasserted evidence with an `ignore` entry in the assertion block](20261223T020405Z_ignore-entry.md) makes suppression part of the analysis: a finding keeps its place and names the entry and its reason.
