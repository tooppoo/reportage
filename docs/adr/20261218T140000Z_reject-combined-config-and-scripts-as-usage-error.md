# Reject Combined Config and Scripts as a CLI Usage Error

- Created: 2026-12-18T14:00:00Z

This decision changes an earlier one: [Reject Combining --config with Explicit Script Arguments](20260628T000100Z_reject-combined-config-and-scripts.md).

## Context

[20260628T000100Z_reject-combined-config-and-scripts.md](20260628T000100Z_reject-combined-config-and-scripts.md) rejects `reportage --config <path> <script>...` in v0 and gives it exit code `3`.

Exit code `3` means "runtime/infrastructure error": the runner could not do required runtime work.
Combining `--config` with scripts is nothing of the kind. It is a wrong combination of command-line arguments, detected before any file is read.
Every other malformed invocation, such as an unknown option or an unsupported `--format` value, is rejected by clap with exit code `4`, "CLI usage error".
Keeping `3` made CI scripts treat a typo in the command line as an infrastructure failure, and left the run command with two codes for the same kind of mistake.

The rejection itself, and its reasoning, are unchanged. Only how the rejection is classified changes, so this ADR supersedes the earlier one instead of amending it.

## Decision

`reportage --config <path> <script>...` remains rejected in v0, for the reasons the superseded ADR records.

It is a CLI usage error with exit code `4`.
clap rejects it through `conflicts_with`, so the message, the usage hint on stderr, and the exit code are the same as for any other malformed invocation.
The argument order does not matter:

```text
$ reportage --config reportage.kdl a.repor
error: the argument '--config <CONFIG>' cannot be used with '[SCRIPTS]...'

Usage: reportage [OPTIONS] [SUBCOMMAND]...

For more information, try '--help'.
```

No config or script is read, no action runs, and no run bundle is written.
`reportage --help` states that `--config` cannot be combined with explicit script paths.

## Alternatives Considered

### Keep exit code `3`

Rejected. It contradicts the meaning of `3` in [Exit Codes](../reference/exit-codes.md), and a caller cannot tell a mistyped command line from a broken environment.

### Exit code `2` (script/config validation error)

Rejected. Code `2` means the selected script or config input is invalid, and here neither has been read.
The mistake is in the arguments themselves, which is what `4` already means for every other invocation error.

### Keep the hand-written error message and only change the code

Rejected. clap already detects argument conflicts and reports them in the shared usage-error format.
A custom check would duplicate that, and could drift from clap's message and exit code.

## Consequences

### Positive Consequences

- Every malformed invocation of the run command exits `4`, and `3` is left for runtime and infrastructure failures.
- `--help` documents the restriction, because it comes from the argument definitions.

### Negative Consequences

- This is a breaking change to the exit code: callers that checked for `3` must check for `4`.
- The error message changes from the earlier hand-written text, which suggested both valid forms, to clap's standard conflict message.

### Neutral Consequences

- The restriction may still be lifted in a future version once real use cases justify it, as the superseded ADR notes.
