# Evidence usage output

This directory holds the external contract of `reportage evidence usage`, which prints the [evidence usage analysis](../../../docs/reference/artifacts.md#evidence-usage-analysis) of each case in a saved run: which stdout, stderr and exit codes its expectations verified, and which they did not.

```sh
reportage evidence usage <run-directory>
reportage evidence usage <run-directory> --case test-1
reportage evidence usage <run-directory> --format human
```

The command shares its arguments, manifest checks and refusals with [`reportage evidence graph`](../evidence-graph/README.md): `<run-directory>` is always explicit, `--case` takes a `tests[].id` of `result.json`, and [a manifest that fails a check](../evidence-graph/README.md#what-is-checked) is refused as a whole.

## Output

A successful inspection prints to stdout and nothing to stderr.

| `--format` | Output | Stable contract |
| --- | --- | --- |
| `json` (default) | one document with every observation and finding | yes, [`schema.json`](schema.json) |
| `human` | [the findings shown by default](../../../docs/reference/artifacts.md#findings-shown-by-default), then the observations [`ignore` entries](../../../docs/reference/semantics.md#ignore-entry) left unasserted with their reasons, then how many findings were left out and how many cases were not judged | no; do not parse it |

The human format escapes control characters in recorded text, so a bundle from elsewhere cannot control the terminal.

The JSON document has these fields:

| Field | Content |
| --- | --- |
| `schemaVersion` | version of this document |
| `run` | `status`, `processExitCode` and `noop` of the inspected run, copied from `result.json` |
| `cases` | one usage per case in manifest order, or exactly the selected one with `--case` |

Each case has its own `schemaVersion`. [The artifacts reference](../../../docs/reference/artifacts.md#usage-v3) defines its fields and [what a finding means](../../../docs/reference/artifacts.md#findings).

`cases` is `[]` for a run that recorded no cases. `run` tells [the two causes](../evidence-graph/README.md#output) apart.

## Judged and not judged

`findings` is present exactly when the case's `status` is `passed`. A consumer must not read a missing `findings` as "nothing unasserted":

| `findings` | Meaning |
| --- | --- |
| absent | the case did not pass (`failed`, `error`, `timed_out`, `cancelled`, or `skipped`), so it was not judged |
| `[]` | the case was judged, and every observation is asserted |
| non-empty | the case was judged, and each entry names an observation that no expectation compared; `ignoredBy` and `reason` mark one that an `ignore` entry left unasserted on purpose |

The usage records in `evidence` are present in every case.

## Exit code

The exit code describes the inspection. Neither a failed run nor a finding changes it. [Exit codes](../../../docs/reference/exit-codes.md#evidence-exit-codes) lists the causes of a refusal, which leaves stdout empty and prints one `error:` line to stderr.

## What the output cannot tell you

- **Verification quality.** An asserted observation is not necessarily verified well, and an unasserted one is not necessarily a gap.
- **Evidence integrity.** The command opens only `result.json`. `artifactRef` and `sizeBytes` are copied as recorded. Before opening an `artifactRef` from an untrusted bundle, check that it stays inside the run directory.

The output holds no captured bytes, commands or script source text. Case names, script paths and exit codes are copied as recorded.
