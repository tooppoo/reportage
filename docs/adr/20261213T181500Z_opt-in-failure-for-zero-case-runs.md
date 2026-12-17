# Opt-in failure for zero-case runs

- Status: Accepted
- Created: 2026-12-13T18:15:00Z

## Context

[Treat empty and whitespace-only scripts as no-op success](20260703T000000Z_empty-and-whitespace-scripts-are-no-op-success.md) made a run whose valid input produces zero concrete cases a no-op success with exit code `0`.
That ADR deferred the opposite policy to a future option, because some CI workflows want a run that tested nothing to fail.

Issue #285 reports that workflow in practice: CI parses the `--format=json` document with `jq` only to detect a zero-case run, since the exit code cannot say it.
A selection that silently matches nothing, such as a test file emptied by mistake, otherwise passes CI.

## Decision

`reportage run` accepts `--fail-on-no-cases`.
When it is given and the run is a no-op, the reportage process exits with code `2` instead of `0`.

- The default is unchanged: without the flag, a zero-case run is still a no-op success.
- The flag changes how the run is judged, not what it did. The run stays a no-op: nothing is executed, the human output still prints the `NO-OP` line, and `result.json` still records `noop: true`.
- `result.json` and the `--format=json` document record the judgement through the existing fields: top-level `status` is `error`, and `processExitCode` is `2`.
- `summary` stays zeroed, including `errors`, and `diagnostics[]` stays empty: both describe cases and files, and a no-op has none. A consumer detects the rejection from `status` or `processExitCode`, not from `summary.errors`. The human summary line likewise stays `0 passed, 0 failed`.
- The human-readable output adds one `error:` line on stderr naming the flag. `--format=json` prints nothing beyond its single document.
- A run that has at least one case is unaffected, whatever its outcome.

Exit code `2` reuses "the selected input could not be treated as valid test input" from [Exit Codes](../reference/exit-codes.md): with the flag, an input that yields no cases is not usable test input.

## Alternatives Considered

### A key in `reportage.kdl`

A config key would let a project decide once.
It was not selected because explicit-script runs (`reportage a.repor`) read no config file and could not opt in, and because a flag and a key together would need a precedence rule.
CI already chooses its own invocation, so a flag is where the decision is made.

### A dedicated exit code

A new code, such as `5`, would let a shell caller tell this case apart without reading the document.
It was not selected because it grows the exit-code table, which is meant to stay small and stable, for a condition that fits the existing "not valid test input" category.

### Exit code `1`

It was not selected because exit code `1` means an assertion did not hold, and the exit-code policy keeps assertion failures apart from input problems.

### A diagnostic entry in `diagnostics[]`

A `diagnostics[]` entry with its own code would name the cause in the document.
It was not selected for now because every entry requires an `origin`, either a source file or a test, and a zero-case run has neither: it can come from several empty files at once.
Adding a run-level origin is a schema change of its own.
`noop: true` in `result.json` together with `status: "error"` already identifies the cause.

## Consequences

### Positive Consequences

- CI can detect a zero-case run from the exit code alone, without parsing JSON.
- The default no-op policy and its rationale stay intact for everyone who does not opt in.
- No schema field is added: consumers already read `status` and `processExitCode`.

### Negative Consequences

- Exit code `2` alone does not say whether the input was broken or merely empty. A caller that must tell them apart reads `noop` in `result.json`, or the stderr line.
- The `--format=json` document does not carry `noop`, so its consumers identify the case only from `status: "error"` with empty `tests` and empty `diagnostics`.

### Neutral Consequences

- The no-op ADR's deferred "strict mode or `--fail-on-empty`" alternative is taken up here under the name `--fail-on-no-cases`, because what it checks is the number of concrete cases, not whether a file is empty.
