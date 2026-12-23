# Self-testing

This document describes how reportage tests representative reportage CLI behavior with reportage scripts.

For the command-resolution model this layer depends on, see [Shims](../../reference/shims.md).
For how this layer relates to Rust tests, see [the testing overview](README.md).

## Goal

reportage aims to describe and run its own CLI-level E2E tests.

This is representative self-testing, not full self-hosting.

Self-tests verify user-visible CLI behavior while keeping lower-level validation in Rust tests:

- Rust unit tests verify parser, domain model, validation, and internal error classification; see [Rust unit / focused tests](rust-unit-tests.md).
- Rust integration tests bootstrap execution of self-test scripts and verify structural / boundary concerns that self-testing cannot express; see [Rust integration tests](rust-integration-tests.md).
- reportage self-tests describe representative CLI-level behavior.

## Target style

Self-tests should use the same command form that a user-facing E2E script would use.

Preferred:

```reportage
case "with --help" {
  $ reportage --help

  assert {
    exit 0
    stdout text contains "Usage: reportage [OPTIONS] [SUBCOMMAND]..."
  }
}
```

The `.repor` file should say which command is being tested. It should not expose where the harness found the executable.

## Command resolution

Self-testing uses same-name command interception, which is one application of the general PATH overlay shim model.

A Rust integration test harness for reportage self-testing may:

1. resolve the Cargo-built reportage executable;
2. create a POSIX shim named `reportage` in a runner-owned directory;
3. place that directory before the inherited `PATH`;
4. execute the self-test script normally;
5. let the POSIX shell resolve `reportage` through the shim.

In that model, the script remains:

```reportage
$ reportage --help
```

while the harness controls which executable invocation is used. Verifying that the harness itself resolves to the Cargo-built binary, rather than any ambient `reportage`, is a Rust integration test concern; see [Rust integration tests](rust-integration-tests.md).

For the general shim model, executable invocation targets, and shim invocation observability, see [Shims](../../reference/shims.md).

## Coverage

For reportage self-testing, the Rust harness can route `reportage` to the Cargo-built executable used under the coverage run.

For the general distinction between PATH overlay command resolution and runtime-specific coverage collection, see [Shims](../../reference/shims.md).

## Suites: `e2e/`, `examples/`, and syntax fixtures

reportage keeps several sets of `.repor` scripts, and they serve different readers.

- `e2e/` is a self-testing fixture. It is discovered by `reportage.kdl` (`tests.path = "e2e/**/*.repor"`). Its purpose is regression coverage for representative CLI-level behavior.
- `examples/` is a documentation-oriented sample set. It is discovered by `reportage.examples.kdl` (`tests.path = "examples/**/*.repor"`) and is meant to be read by users and AI assistants learning the syntax. Its purpose is to be a correct, runnable reference for the language, not primarily regression coverage.
- `tests/fixtures/syntax/valid` and `tests/fixtures/syntax/invalid` are syntax-acceptance fixtures, discovered by `reportage.fixtures.valid.kdl` and `reportage.fixtures.invalid.kdl`. Valid fixtures must parse without parse errors; their runtime and assertion outcomes are out of scope for the suite check. Every invalid fixture must produce a parse error.

All of these sets are executable: none is a dead document. Running `examples/**/*.repor` through reportage is itself a self-test that the documentation samples still parse and pass, even though the primary intent of `examples/` is readability rather than coverage of a specific CLI behavior.

Because `e2e/` and `examples/` are both executable, a representative case that is useful to read, such as a minimal passing case or a common assertion pattern, can be shared between the two: keep it under `examples/` for the documentation-oriented reading, and reference or mirror it under `e2e/` when it also needs to be part of the CI-run regression fixture. Prefer this reuse over hand-maintaining near-duplicate scripts in both directories.

## Executable guide examples

The README and user guides embed complete executable examples from files under [`examples/`](../../../examples/). The existing examples suite runs every `.repor` there; the [Getting started integration test](../../../crates/reportage-cli/tests/integration_test/getting_started.rs) additionally runs the tutorial from an empty directory, checks its reported result and captured bytes on success and failure, and loads its discovery configuration. Installation remains the responsibility of the installer smoke tests.

To add or change a published example:

1. Write the runnable `.repor` file under `examples/`. Include every setup step needed to execute it. The current examples configuration discovers it automatically.
2. Add an embedded-example region to the README or a Markdown file under `docs/guide/`, using the source's repository-relative path.

   ```text
   <!-- BEGIN EXAMPLE: examples/getting-started/hello.repor -->
   <!-- END EXAMPLE -->
   ```

3. Run `just guide-docs-gen` (requires Python 3) and `just examples-docs-gen` to refresh the guide regions and the top-level examples index. The guide check rejects unmarked `reportage`, `repor` and `kdl` fences. For an intentional partial fragment or non-executable pseudocode, use a plain text fence and state why it is incomplete.
4. Run `just check`. CI runs the examples through the real runner, compares the embedded regions with their sources and checks the Getting started workflow. The drift check is read-only and fails on differences. When adding configuration snippets, exercise the corresponding source configuration in an integration test, as the tutorial does with `examples/getting-started/hello.kdl`.

## Suite runner and coverage path

All four suites are run by the Rust integration test [`crates/reportage-cli/tests/self_test.rs`](../../../crates/reportage-cli/tests/self_test.rs), so they execute inside `cargo llvm-cov ... nextest` in CI and are part of coverage collection.

The runner materializes a `reportage` shim (see the shared harness in [`crates/reportage-cli/tests/support/mod.rs`](../../../crates/reportage-cli/tests/support/mod.rs)) and starts the outer suite invocation by command name through the PATH overlay: `std::process::Command::new("reportage")`, not a direct `cargo_bin` path. Inner `$ reportage ...` steps inside the scripts resolve to the same shim via the inherited PATH. The shim delegates every invocation to the cargo-built `reportage` binary, which is the executable the coverage run instruments.

The coverage claim here is limited to that shim-delegated cargo-built `reportage` binary. Arbitrary external subprocesses spawned by actions are not claimed as coverage targets; connecting other languages and runtimes is a future coverage-adapter responsibility.

`just test-fixtures-valid` and `just test-fixtures-invalid` are thin aliases for the corresponding integration tests in `self_test.rs`.

## Representative cases

reportage should contain at least two, and preferably three, representative self-tests under `e2e/`.

Useful cases include:

- a success path, such as `reportage --help`;
- a failure path, such as an unknown option and asserted diagnostics;
- an artifact or evidence-output path.

These self-tests should complement, not replace, Rust unit and integration tests.

## Artifact / evidence self-testing

[`e2e/artifacts/file-assertion-evidence.repor`](../../../e2e/artifacts/file-assertion-evidence.repor) is the representative artifact / evidence-output self-test. It:

1. runs a nested `reportage` invocation against a small inner script;
2. asserts the nested run's process-level behavior (`exit 0`);
3. asserts that the nested run's `result.json` artifact file exists, using `file <"path"> exists`;
4. asserts that `result.json` contains a stable marker, using `file <"path"> text contains "<text>"`.

The marker asserted (`"status": "passed"`) is a field name and enum-like value from the artifact schema, not a timestamp, absolute path, or platform-specific string, so it stays stable across runs and machines.

The nested invocation uses the hidden `--debug-run-id <id>` option so its artifact path is deterministic (`.reportage/runs/<id>/result.json`) instead of the normal millisecond-timestamp run directory. `--debug-run-id` is an internal self-testing / development affordance, not a public stable CLI option, see [Deferred topics](../../planning/TBD.md), "Self-test run ID control".

The self-test removes any previous `.reportage/runs/<id>` directory for its own fixed id before invoking the nested run, so repeated local runs do not collide with a stale directory from an earlier run. A fixed run id that does resolve to an existing run directory is a distinct, separately-tested runner behavior (the runner refuses to silently overwrite it); see the `for_fixed_run_rejects_existing_run_directory` unit test in [`crates/reportage-core/src/artifact.rs`](../../../crates/reportage-core/src/artifact.rs) and the `debug_run_id_does_not_silently_overwrite_existing_run_directory` integration test in [`output.rs`](../../../crates/reportage-cli/tests/integration_test/output.rs).
