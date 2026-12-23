# Show unchecked observations as one warning per run, with details on request

- Created: 2026-12-21T08:31:19Z

## Context

[The evidence usage analysis](20261220T072339Z_evidence-usage-analysis.md) reports a finding for every stdout, stderr and exit code that no expectation compared. [Issue #315](https://github.com/tooppoo/reportage/issues/315) asks which findings a person should see, where, and how to keep the amount bearable.

The findings of this repository's own suites, measured on 2026-12-21 with the scenarios of `b16d6dc`:

| Suite | Judged cases | Findings | Findings after the default filter | Cases that still have one |
| --- | --- | --- | --- | --- |
| `reportage.kdl` (e2e) | 320 | 591 | 146 | 124 |
| `reportage.examples.kdl` | 139 | 293 | 11 | 11 |

Nearly all of the removed findings were empty streams and exit code `0`. There is no way to suppress a finding yet.

## Decision

- Show a finding by default when the observation is output with at least one byte that no binding captured, or an exit code other than `0`.
- Print one warning with totals on stderr after a run that exits `0`, and name the command that lists the details.
- Add `--format human` to `reportage evidence usage` for the details. JSON stays its default and keeps every finding.

[The reference](../reference/artifacts.md#findings-shown-by-default) states the resulting rule.

## Alternatives Considered

### Printing each finding below its case in the run output

This needs no second command. In the e2e suite it would add output to 124 of 320 passing cases, on every run. Repeated output of that size teaches people to ignore it, and without suppression they could not reduce it.

### Leaving the run output alone

`reportage evidence usage` alone would be the quietest choice. Someone who does not already know about the analysis would never learn that a passing suite leaves output unchecked.

### Exempting cases that assert only an exit code

Smoke tests would become silent. So would every case whose author forgot to look at the output, and the two cannot be told apart from the records.

### Showing captured output that no binding use compared

A capture can hide a wrong value that is later compared with itself. The analysis does not follow values through the workspace, so most such warnings would be false. The JSON output still has them.

### Including the warning in `--format=json`

The stdout document is a versioned contract, and stderr text next to it would be neither structured nor expected by its consumers. `evidence usage` already gives them structured findings.

## Consequences

### Positive Consequences

- The size of the run output does not depend on the number of findings.
- An exit code that nobody checked becomes visible when it is not `0`.
- The rule lives in one function, so the run warning and the detailed list cannot disagree.

### Negative Consequences

- Passing runs that wrote nothing to stderr may now write two lines there. A caller that requires empty stderr has to use `--format=json` or check the output.
- A suite that leaves output unchecked on purpose sees the warning on every run until suppression exists.

### Neutral Consequences

- The wording of both human outputs is not a stable contract.

## Subsequent Decisions

- [Declare deliberately unasserted evidence with an `ignore` entry in the assertion block](20261223T020405Z_ignore-entry.md) leaves findings that an `ignore` entry names out of the warning and lists them with their reasons in the human view.
