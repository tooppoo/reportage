# Runner Timeout, External Cancellation, and POSIX Process-Group Supervision

- Created: 2026-12-30T11:22:38Z

## Context

`reportage` executes each `$` action through a POSIX shell (`sh -c`). Relying on synchronous `std::process::Command::output()` left three structural hazards for end-to-end suites and CI execution:

1. **Unbounded hangs from direct commands or pipe-inheriting descendants.** A stuck command — or a background child process that inherited the action shell's `stdout` or `stderr` descriptor without closing it — blocked `Command::output()` indefinitely until an external CI runner killed `reportage` with `SIGKILL`, losing all captured output and leaving no `result.json` manifest.
2. **Orphaned descendant processes across cases and after run exit.** Signalling only the direct `sh` PID leaves child processes running, while killing the entire process group unconditionally on normal action return breaks legitimate multi-step scenarios that start a workspace-local background daemon (with `stdout` and `stderr` closed) in one step and query it in subsequent steps.
3. **Ambiguous exit codes and synthetic `-1` process statuses.** Folding execution timeouts into exit code `3` (infrastructure error) or `1` (assertion failure) prevents callers from distinguishing sluggish/hung targets from runner defects or assertion mismatches. Furthermore, mapping `ExitStatus::code() == None` (signal death) to `-1` fabricated a nonexistent POSIX exit status and obscured whether a target crashed from a signal or was terminated by the runner.

At the same time, related design threads around retryable probe assertions, conditional case skipping (`require`), and lifecycle `preconditions` / `postconditions` needed explicit contract boundaries so base process supervision would neither prematurely commit to probe DSL syntax nor paint future lifecycle features into a corner.

## Decision

Introduce runner-owned action and run timeout policies, async-signal-safe `SIGINT` / `SIGTERM` cancellation, POSIX process-group supervision, partial evidence persistence, and explicit timeout/cancellation/skip outcome schemas:

1. **Configuration and CLI timeout surface (no `.repor` DSL syntax).**
   - Define two timeout levels: `action` (every `$` step in `before_each` and `case`, default `60s`) and `run` (the suite execution phase across concrete cases, default unlimited).
   - Expose `timeouts { action "..."; run "..." }` in `reportage.kdl` (accepting `#null` or strict `<positive_integer>s` / `<positive_integer>ms` strings; invalid values exit `2`) and `--action-timeout <DURATION|none>` / `--run-timeout <DURATION|none>` on the CLI (invalid values exit `4`), with precedence `CLI > reportage.kdl > default`. See [Configuration — Timeouts](../reference/configuration.md#timeouts).
   - Compose active deadlines monotonically as `min(action_deadline, run_deadline)`. Expiry of `action_deadline` stops only the active case (`timed_out`) while subsequent cases still run; expiry of `run_deadline` marks the active case `timed_out` and remaining unstarted cases `skipped` with `skipReason: { "kind": "run_timed_out" }`.

2. **POSIX process-group supervision and ownership boundary.**
   - Spawn each action shell in a fresh process group (`setpgid(0, 0)`) with `stdin` set to `/dev/null` and supervise `stdout`, `stderr`, and a cancellation wakeup self-pipe with non-blocking `poll()`.
   - Consider an action complete only when the direct `sh` process has exited **and** both `stdout` and `stderr` pipes reach EOF. Perform a final non-blocking pipe drain and `try_wait` immediately before sending `SIGTERM` at deadline expiry so an already-completed action is not misclassified; once `SIGTERM` is sent, `timed_out` or `cancelled` is never overwritten even if the target traps `SIGTERM` and exits `0`.
   - Do **not** signal `-pgid` upon normal action completion so stdio-closed background processes may persist across steps, but track surviving runner-created `pgid`s in a `ProcessGroupRegistry` and terminate any remaining live groups in parallel when the `reportage` run exits. External services and processes detached via `setsid` are explicitly outside runner ownership.
   - Terminate interrupted process groups with a bounded sequence: `SIGTERM` to `-pgid`, `2s` grace window, `SIGKILL` to `-pgid` (escalating immediately on a second `SIGINT` or `SIGTERM`), and a `1s` bounded reap window. If a process still cannot be reaped (such as uninterruptible kernel sleep), close pipe descriptors without hanging, record `cleanup: "unreaped"`, and emit `runtime.action.termination_incomplete`. See [Execution model — Process supervision, timeouts, and cancellation](../reference/execution-model.md#process-supervision-timeouts-and-cancellation).

3. **Exit codes, nullable `exitCode`, partial evidence, and atomic manifest write.**
   - Assign exit code `5` to execution timeouts and `130` / `143` to external `SIGINT` / `SIGTERM` cancellation, with precedence `130/143 (cancelled) > 3 (runtime error) > 2 (script/config error) > 5 (timeout) > 1 (assertion failure) > 0 (passed)`. See [Exit codes](../reference/exit-codes.md).
   - Remove the `-1` sentinel: `actions[].exitCode` and `ExitExpectation.actual` are `0..=255 | null`. Spontaneous signal termination of the action shell records `exitCode: null` and `termination.reason: "signal"`, failing `exit <n>` assertions with `actual: null`.
   - Record every spawned action in `actions[]` with its partial `stdout.bin` / `stderr.bin`, `termination`, and (in `result.json` v5, omitted from `--format=json` v4) `coverageCollection` (`complete` | `partial` | `uncollected` | `disabled`). Persist raw evidence and per-case `timeline.json` (v2) before writing `result.json` atomically via temporary file, `sync_all`, and rename.
   - Omit `<action-id>/exit` evidence nodes in `evidence graph` (v2) and `exitCode` observation entries in `evidence usage` (v3) when `actions[].exitCode` is `null`, and omit `findings` whenever a case status is not `passed`. See [Artifacts](../reference/artifacts.md) and [`spec/artifacts/run-result/README.md`](../../spec/artifacts/run-result/README.md).

4. **Deferred probe assertions and lifecycle boundaries.**
   - Defer retryable probe assertions (`?` / `!` / `within_seconds`) and probe-attempt artifacts out of this change while keeping the deadline-composing supervisor reusable; share the tagged `skipReason` representation with future conditional skip mechanisms; and establish that external `SIGINT` / `SIGTERM` skips future `postconditions` to guarantee partial evidence persistence before CI `SIGKILL`, as recorded in [`docs/planning/TBD.md`](../planning/TBD.md#retryable-probe-assertions-and-lifecycle-teardown-boundaries).

## Alternatives Considered

### Kill `-pgid` unconditionally after every normal action

Killing the entire process group as soon as `sh` exits guarantees no background descendants survive between steps, but prevents `.repor` scenarios from starting a local server or helper daemon in `before_each` or an early step (with `stdout` and `stderr` redirected) and interacting with it in later steps. Keeping normal completion non-destructive once stdio pipes close — while sweeping surviving runner-created `pgid`s in parallel at run exit — supports local background daemons without leaking runner-spawned groups past the `reportage` invocation.

### Fold timeouts into exit code `3` or `1`

Reusing exit code `3` conflates a target or scenario exceeding its time budget with runner infrastructure failures (such as failing to write artifacts or spawn `/bin/sh`), whereas reusing exit code `1` makes an uncompleted case indistinguishable from a completed case whose assertion evaluated to false. A dedicated exit code `5` and `timed_out` status preserve distinct machine-readable severity signals while ordering below script/runtime defects (`2`, `3`) and above assertion mismatches (`1`).

### Keep `-1` as a sentinel for signal-terminated actions

Using `-1` in `actions[].exitCode` and `ExitExpectation.actual` conflated "no POSIX exit code existed because the process died from a signal or timed out" with an impossible numeric exit code, forcing consumers and `evidence graph` / `evidence usage` to special-case negative integers. Representing missing exit codes as `null` aligns the JSON contract with POSIX wait semantics and prevents `evidence graph` and `evidence usage` from fabricating exit-code observations that never occurred.

### Reserve time for future `postconditions` on external `SIGINT` / `SIGTERM`

When CI systems cancel a job, they typically send `SIGTERM` (or `SIGINT`) followed within a few seconds by `SIGKILL`. Running arbitrary user teardown commands during external cancellation risks exhausting that window before `result.json` is written, destroying the partial evidence needed to diagnose why the job hung. Allowing bounded teardown on runner-managed timeouts while prioritizing immediate process-group termination and atomic `result.json` persistence on external signals preserves partial evidence under CI cancellation.

### Bundle retryable probe DSL syntax (`?` / `!`) into initial process supervision

Adding new `.repor` grammar and retry loop artifacts alongside process-group supervision, signal handling, and v5 manifest schema changes couples stable runtime infrastructure to undecided language surface area. Delivering the deadline-composing process supervisor and partial evidence model first provides the runtime foundation without locking in premature DSL syntax.

## Consequences

### Positive Consequences

- Hung commands and pipe-holding background descendants no longer stall `reportage` indefinitely; partial `stdout.bin` / `stderr.bin` and an atomic `result.json` survive both timeouts and external `SIGINT` / `SIGTERM`.
- Callers, CI pipelines, and `reportage evidence verify` / `graph` / `usage` can distinguish `passed` (`0`), `failed` (`1`), `error` (`2` / `3`), `timed_out` (`5`), and `cancelled` (`130` / `143`), as well as `skipped` cases with structured `skipReason`.
- Signal-killed targets fail `exit <n>` assertions cleanly with `actual: null` instead of synthetic `-1` values.

### Negative Consequences

- Five JSON contract schema versions advance (`result.json` `4 -> 5`, `--format=json` `3 -> 4`, `timeline.json` `1 -> 2`, `evidence graph` `1 -> 2`, `evidence usage` `2 -> 3`), requiring downstream consumers of those v0-experimental contracts to accept nullable `exitCode` and the new status/summary fields.
- Process-group supervision relies on POSIX `setpgid`, `killpg`, `poll`, and `sigaction`, reinforcing the Unix-only execution boundary of v0.

### Neutral Consequences

- Processes that explicitly call `setsid` to enter an independent session remain outside `-pgid` signalling by design, matching standard POSIX process-group ownership semantics.
