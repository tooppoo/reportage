# Exit Codes

This document defines the reportage CLI exit code policy and the exit codes introduced in v0.

Everything below "v0 Exit Code Table" through "Precedence" describes the default run behavior (`reportage <script>...` / `reportage --config <path>`): running `.repor` scripts and writing the `result.json` artifact. `reportage shim scaffold` is a separate subcommand with its own, narrower exit code table; see "`shim scaffold` exit codes" below.

## Policy

- Exit code `0` means success: every case in the run passed, or the run was a no-op because no cases were found in otherwise-valid selected input and `--fail-on-no-cases` was not given.
- Non-zero exit codes must be as specific and distinguishable as reasonably possible.
- Test assertion failure, parse/validation error, and execution/runtime error must not share the same exit code.
- Exit codes are process-level severity signals for CI and shell callers.
- The artifact manifest's `status` / `processExitCode` / `diagnostics` record run outcome categories for humans and tools reading reportage output.

## v0 Exit Code Table

| Code | Meaning |
|------|---------|
| `0`  | **Success** — all cases passed, or no cases were found in otherwise-valid selected input (unless `--fail-on-no-cases` is given). |
| `1`  | **Test/assertion failure** — the run completed but at least one assertion did not pass. |
| `2`  | **Script/config validation error** — the selected reportage scripts or configuration could not be treated as valid test input. Examples include read errors, parse errors, unsupported syntax, invalid config, a case with no assertion, an assertion with no preceding action, or an exit code outside `0..=255`. Also returned when `--fail-on-no-cases` is given and the selected input yields no cases. |
| `3`  | **Action execution/runtime error** — the runner could not execute an action, write required artifacts, run a side-effecting step such as `write`, or perform required runtime infrastructure work. This is distinct from a non-zero action exit code, which is a normal execution outcome. |
| `4`  | **CLI usage error** — clap rejected the invocation before any input was read: an unknown option, an unsupported `--format` value, an invalid `--action-timeout` or `--run-timeout` argument, or `--config` given together with explicit script paths (see [ADR: Reject combined config and scripts as a usage error](../adr/20261218T140000Z_reject-combined-config-and-scripts-as-usage-error.md)). No action runs and no run bundle is written. |
| `5`  | **Execution timeout** — at least one `$` action exceeded the effective action timeout (`runtime.action.timed_out`) or the run exceeded the effective run timeout (`runtime.run.timed_out`), and no higher-precedence error or external cancellation occurred. |
| `130` | **Cancelled by `SIGINT`** — the runner received `SIGINT`, terminated active runner-owned process groups, skipped remaining unstarted cases, and wrote partial artifacts before exiting (`128 + 2`). |
| `143` | **Cancelled by `SIGTERM`** — the runner received `SIGTERM`, terminated active runner-owned process groups, skipped remaining unstarted cases, and wrote partial artifacts before exiting (`128 + 15`). |

## Run outcome categories in the artifact manifest

The run outcome categories below are conceptual severity classes. The artifact manifest (`result.json`, see [Artifacts](artifacts.md)) records them as the combination of top-level `status` (`passed` / `failed` / `error` / `timed_out` / `cancelled`, not a boolean pass/fail field), `processExitCode`, and `diagnostics[]` category / code.

v0 outcome categories:

| Category | `status` | Exit code | Meaning |
|----------|----------|-----------|---------|
| `pass` | `passed` | `0` | All selected cases executed and passed, or the run was a no-op success with `noop: true` and `--fail-on-no-cases` was not given. |
| `test_failed` | `failed` | `1` | The selected scripts were valid and execution completed, but one or more assertions failed. |
| `timed_out` | `timed_out` | `5` | One or more actions or the overall run exceeded its configured timeout, with no script/runtime error or external signal cancellation. |
| `script_error` | `error` | `2` | One or more selected reportage script files could not be used as valid test definitions. Examples include read errors, parse errors, unsupported syntax, and invalid script structure. |
| `config_error` | `error` | `2` | The configuration itself cannot be read, is invalid or unsupported, or cannot be used for discovery. |
| `no_cases` | `error` | `2` | `--fail-on-no-cases` was given and the run was a no-op: valid selected input yielded zero concrete cases. The manifest keeps `noop: true`, a zeroed `summary`, and an empty `diagnostics[]`. |
| `runtime_error` | `error` | `3` | The runner failed due to infrastructure/runtime conditions such as shell spawn failure or required artifact write failure. |
| `cancelled` | `cancelled` | `130` / `143` | External `SIGINT` (`130`) or `SIGTERM` (`143`) interrupted the run; partial evidence and skipped cases were recorded before exit. |

`script_error` is intentionally broader than a parse error. Read errors and parse errors for selected reportage files both produce `status: "error"` and process exit code `2`.

Concrete causes must remain distinguishable in structured diagnostics: the manifest's `diagnostics[]` entries carry `category` (`parse` / `internal` for file-level errors) and stable `code` values, so the collapsed `status: "error"` never loses the failing layer.
The one exception is `no_cases`, which has no diagnostic because no source file or test exists to attribute it to: `noop: true` together with `status: "error"` identifies it instead. `no_cases` cannot coexist with another category, since a no-op run has neither file errors nor cases.

## Precedence

When a run contains multiple cases with different outcome types, the exit code reflects the highest-severity result, with external signal cancellation always taking top precedence:

```text
130 / 143 (external signal cancellation) > 3 (runtime error) > 2 (script/config error) > 5 (execution timeout) > 1 (assertion failure) > 0 (success)
```

For the run outcome category, use the corresponding highest-severity one. If multiple categories share exit code `2`, prefer the category that identifies the failing layer:

```text
cancelled > runtime_error > config_error > script_error > timed_out > test_failed > pass
```

This means `config_error` is used when discovery/configuration cannot produce a valid selected script set, while `script_error` is used when selected reportage script files themselves cannot be used as valid test definitions.

In v0, a `config_error` is detected before any script is selected, so the run stops before a run bundle exists: reportage prints one `error:` line to stderr, exits `2`, and writes no `result.json`.
The category therefore has no manifest representation yet; the process exit code and the stderr message are its only report.

## Notes

- Invalid workspace declarations and overlapping destinations are config errors (exit code `2`). Failure to materialize declared inputs is a case-level runtime error (exit code `3`, diagnostic `runtime.workspace.materialization_failed`), before any setup or body step runs. See [Workspace configuration](configuration.md#workspace).
- A non-zero exit code from an action (`$ false` exits with `1`) is not itself an error. It is captured as the action's result and evaluated by explicit `assert exit` assertions.
- Exit code `3` is reserved for infrastructure failures such as the POSIX shell not being found on `PATH`, or required artifact generation failing. It does not mean "the action exited non-zero".
- A config problem is exit code `2`, not `3`: a config file that cannot be read, a KDL parse error, an invalid structure or version, a forbidden path, and a command `exec` target that is not a usable executable path. The one config-time exception is failing to read the current working directory while making an `exec` path absolute, which is runtime infrastructure and exits `3`.
- A `write` step's runtime step error (create-only target already exists, a regular file blocking its parent path, or an OS-level I/O failure) is exit code `3`, not `1`. There is no expectation being compared against evidence, so it is never an assertion failure. See [Language semantics](semantics.md) — Write step.
- Empty and whitespace-only scripts are syntax-valid inputs. At execution time they produce a no-op success with exit code `0`, no command execution, and no assertion evaluation.
- `--fail-on-no-cases` makes a no-op run exit with code `2` instead. The run is still a no-op (`noop: true` in `result.json`); only its judgement changes, so `status` is `error` and `processExitCode` is `2`. See [ADR: Opt-in failure for zero-case runs](../adr/20261213T181500Z_opt-in-failure-for-zero-case-runs.md).

## `shim scaffold` exit codes

`reportage shim scaffold` (see [Shim scaffold](shim-scaffold.md)) never runs a `.repor` script, so the "Test/assertion failure" and run outcome categories above do not apply to it. It uses a smaller, independent table:

| Code | Meaning |
|------|---------|
| `0`  | **Success** — the template was rendered and written to `--out`. |
| `2`  | **Request validation error** — `--template`, `--entry-point`, or `--out` was missing, empty, or otherwise invalid (including an unknown template name), or `--out` conflicts with an existing directory or symlink, or an existing file without `--force`. Nothing is written to disk when this code is returned. |
| `3`  | **Runtime/infrastructure error** — creating `--out`'s parent directory, writing the rendered file, or setting its permissions failed at the OS level. |
| `4`  | **CLI usage error** — clap itself rejected the invocation (e.g. an unrecognized flag, or `shim` given without a further subcommand). Shared with every other malformed invocation of the `reportage` binary; see [`e2e/options/unknown-options.repor`](../../e2e/options/unknown-options.repor) for an example on the default run command. |

Code `2` here intentionally reuses the same number as the run command's "script/config validation error": both mean "the requested operation could not be treated as valid input," even though `shim scaffold` has no script or config file to speak of. Code `3` likewise reuses "runtime/infrastructure error" for the same reason the run command does: an OS-level failure while doing required I/O, not a normal outcome the caller is expected to branch on.

## `references` exit codes

`reportage references` is a side-effect-free tooling subcommand that only prints the reference URL index (see [`spec/output/references-index/`](../../spec/output/references-index/)).
It exits `0` after printing, or `4` when clap rejects the invocation (e.g. an unsupported `--format` value), the same CLI usage error code as everywhere else.

## `evidence` exit codes

`reportage evidence graph` (see [Evidence graph output](../../spec/output/evidence-graph/README.md)) and `reportage evidence usage` (see [Evidence usage output](../../spec/output/evidence-usage/README.md)) inspect a saved run without running anything.
The exit code describes the inspection. The outcome of the inspected run and any findings are in the printed document and never change the exit code.

| Code | Meaning |
|------|---------|
| `0`  | **Success** — the document was printed, whether the inspected run passed, failed, ended in an error, or recorded no cases. |
| `2`  | **Input validation error** — `result.json` is missing, unreadable, not a regular file, not valid JSON, of an unsupported `schemaVersion`, in violation of its schema, or inconsistent in its references, or `--case` names an id the run did not record. Nothing is printed to stdout. |
| `3`  | **Runtime/infrastructure error** — writing to stdout failed, so any output already received is incomplete. |
| `4`  | **CLI usage error** — clap rejected the invocation, e.g. a missing run directory. |

## `evidence verify` exit codes

The [verification report](../../spec/output/evidence-verify/README.md) describes the consistency of a stored canonical bundle independently of the original run's status.

| Code | Meaning |
| --- | --- |
| `0` | **Success** — all applicable checks completed successfully. |
| `2` | **Input validation error** — a manifest or canonical evidence inconsistency was found. |
| `3` | **Runtime/infrastructure error** — a check could not complete due to I/O, a resource limit or unsupported platform, or writing the report failed. |
| `4` | **CLI usage error** — clap rejected the invocation. |

A JSON report is printed to stdout on success and stderr on verification failure.

## Documentation generation exit codes

`reportage docs` and `reportage docs-reportage` (see [Documentation generation](docs-generation.md)) parse sources but never run them, so the run command's "Test/assertion failure" code does not apply.
They share one table, reusing the shared meanings of `2`, `3`, and `4`:

| Code | Meaning |
|------|---------|
| `0`  | **Success** — the documentation was generated and written under `--out-dir`. |
| `2`  | **Request / source validation error** — an invalid glob pattern, an absolute pattern or one escaping the working directory, a pattern with zero eligible matches, a non-UTF-8 source path, a source read or parse error, an `--index-file-name` that is not a single file name, or an existing `--out-dir` / generated document of the wrong filesystem type (regular file, directory, or symlink where the opposite is required). Nothing is written and no directory is created when this code is returned. |
| `3`  | **Filesystem / runtime infrastructure error** — an OS-level I/O error during glob traversal, output directory creation failure, or a temporary file create / write / close / replace failure. An existing generated document is left unchanged. |
| `4`  | **CLI usage error** — clap rejected the invocation: an unknown option, an unknown `--format` / `--layout` value, or a missing required pattern / `--out-dir`. |

A source read error is classified as `2`, matching the run command's treatment of a selected source that cannot be used as valid input.
Neither subcommand produces an execution report or artifact; error details are printed to stderr in a deterministic order, one `error:` line each.
The rationale for this classification is recorded in [ADR: Documentation Generation Command](../adr/20260723T070556Z_documentation-generation-command.md).
