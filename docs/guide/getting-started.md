# Getting started

The core walkthrough works with 0.0.10 and 0.0.11. Sections marked 0.0.11 use additional features introduced in that version. It needs a POSIX shell and ordinary tools such as `cat` and `sed`. Start with a new directory so that all artifacts belong to your own runs.

## Install and find your version's documentation

On Linux or macOS, install the latest release:

```sh
curl -fsSL https://raw.githubusercontent.com/tooppoo/reportage/refs/heads/main/install.sh | sh
export PATH="$HOME/.local/bin:$PATH"
reportage --version
```

Homebrew users can install with `brew install tooppoo/tap-catalog/reportage`. Windows users can run reportage in WSL or a Linux environment.

The installer downloads a published release. To check what your installed binary supports, run:

```sh
reportage references
```

The reference index points to documents at that release's tag. This repository's main branch describes the development version. The [0.0.11 release notes](../../CHANGELOG.md#0011) cover evidence verification, human-readable evidence usage, unchecked-observation warnings, `ignore` entries and the config `workspace` block. Check the installed version's references and help for availability. If you build an unreleased checkout yourself, consult the documentation in that checkout.

## Write and run a test

Create a project directory:

```sh
mkdir reportage-demo
cd reportage-demo
```

Save [this scenario](../../examples/getting-started/hello.repor) as `hello.repor`.

<!-- BEGIN EXAMPLE: examples/getting-started/hello.repor -->
```reportage
case "greeting from a file" {
  write <"message.txt"> "Hello, reportage!\n"
  $ cat message.txt
  assert {
    exit 0
    stdout text equals "Hello, reportage!\n"
    stderr empty
  }
}
```
<!-- END EXAMPLE -->

The case writes an input file inside its isolated workspace, runs `cat`, then checks the process result, including the exact stdout text and empty stderr. Run it:

```sh
reportage hello.repor
```

The test passes with process exit code 0. The runner prints a summary and a `Results:` line containing the path to the run manifest. The input file created by `write` belongs to the temporary case workspace.

## Read the evidence

Every completed run that reaches artifact writing produces a bundle under `.reportage/runs/`. Open the `result.json` file from the `Results:` line. It contains case outcomes, assertion results, diagnostics and references to the captured evidence. Here the first case's first action records stdout and stderr in `test-1/action-1/stdout.bin` and `test-1/action-1/stderr.bin`, relative to that manifest.

For automation, run the same scenario with JSON output:

```sh
reportage hello.repor --format=json > report.json
cat report.json
```

This creates another run bundle. The JSON output includes `status`, `processExitCode` and `artifactRoot`, the directory containing that run's manifest. Copy the value of `artifactRoot` into the shell variable in the following commands (replace `<run-id>` with the actual run directory name).

```sh
run_dir='.reportage/runs/<run-id>'
cat "$run_dir/result.json"
cat "$run_dir/test-1/action-1/stdout.bin"
reportage evidence graph "$run_dir"
reportage evidence usage "$run_dir"
```

The graph traces recorded expectations back to their evidence. Usage shows which observations the expectations compared and, for passing cases, which they did not. Both commands inspect a saved run. Their process exit codes indicate whether inspection succeeded.

The [artifacts reference](../reference/artifacts.md) describes the bundle and the [JSON report contract](../../spec/output/json-report/README.md) defines the stdout representation.

### Review and verify evidence (0.0.11)

Use the same saved run directory to read evidence usage in a human-readable format and verify the bundle:

```sh
reportage evidence usage "$run_dir" --format human
reportage evidence verify "$run_dir" --format human
```

Verification checks the manifest, its record references, size and SHA-256 of the referenced raw evidence. Exit code 0 means the bundle is internally consistent, including when the original test failed. Inconsistencies return 2 and checks that could not complete return 3. See [Evidence verification](../../spec/output/evidence-verify/README.md) for the full contract.

In human-readable output, a successful run can warn on stderr about unasserted non-empty stdout or stderr that no binding captured, or an unasserted nonzero exit code. The warning leaves the run's exit code unchanged. If an observation is deliberately outside the behavior under test, an `ignore` entry records why it was left unasserted and omits it from that warning, such as `ignore stderr reason "the build prints progress to stderr"`. The case still needs an actual assertion. See the [runnable ignore example](../../examples/ignore-entry.repor) and the [evidence usage analysis](../reference/artifacts.md#evidence-usage-analysis).

The evidence commands in 0.0.11 require manifest schema version 4. Use 0.0.10 to inspect runs saved by 0.0.10. The JSON run report uses schema version 3 and evidence usage uses version 2. Consumers of these outputs should account for the new recorded ignore entries and reasons; see the [0.0.11 release notes](../../CHANGELOG.md#0011).

## Observe a failing test

Create a second script by changing only the expected stdout in the passing example.

```sh
sed 's/stdout text equals "Hello, reportage!/stdout text equals "Unexpected greeting!/' hello.repor > failing.repor
reportage failing.repor
printf 'reportage exit code: %s\n' "$?"
```

The action still exits successfully and produces the original greeting. The expectation fails, so reportage exits with code 1 and shows a diagnostic describing the mismatch. Its saved evidence lets you compare the expected and observed behavior after the run.

Run it with `--format=json` to get the failed case and diagnostic as structured data:

```sh
reportage failing.repor --format=json > failure.json
```

The process returns 1 and the report has `status: "failed"`. The captured evidence is still in its bundle. Input validation errors return 2, runtime/infrastructure errors return 3, and CLI usage errors return 4. Some errors occur before a bundle can be created. See [Exit codes](../reference/exit-codes.md) and [Diagnostics](../reference/semantic-diagnostics.md) for the precise contracts.

## Configure a suite

Save [this configuration](../../examples/getting-started/hello.kdl) as `reportage.kdl` beside `hello.repor`.

<!-- BEGIN EXAMPLE: examples/getting-started/hello.kdl -->
```kdl
reportage {
  config {
    version 1
  }
  tests {
    path "hello.repor"
  }
}
```
<!-- END EXAMPLE -->

Run the configured suite:

```sh
reportage
```

This selects `hello.repor`, so the intentionally failing script is excluded. Add more test paths or glob patterns as your suite grows. See [Configuration](../reference/configuration.md) for test discovery and registered commands, and [Path matching](../reference/path-matching.md) for pattern rules.

### Seed the workspace (0.0.11)

When multiple cases need existing project inputs, add a `workspace` block inside the `reportage` configuration. For a project that contains a `fixtures` directory and installed dependencies under `node_modules`, these entries would copy the fixtures into each case's `data` directory and share the dependencies.

This is a configuration fragment to add to an existing suite; it requires those project directories.

```text
workspace {
  copy "fixtures" to="data"
  symlink "node_modules"
}
```

Source paths are relative to the config file’s directory; destinations are relative to each case’s workspace. The runner completes placement before the first checkpoint, including before `before_each`. `copy` creates independent copies; use `symlink` for shared inputs that the test treats as read-only. Writes through a link affect the shared source. See [Workspace configuration](../reference/configuration.md#workspace) for path rules, conflicts and error handling.

## Continue learning

- [Runnable examples](../../examples/README.md) show setup, file assertions, bindings and more. Use the [before_each example](../../examples/before-each.repor) to learn how shared setup is replayed for each case.
- [Syntax](../reference/syntax.md) and [Semantics](../reference/semantics.md) define the language.
- [Why reportage?](why-reportage.md) explains which system boundaries suit these scenarios and how coverage integrates.

For AI-assisted authoring, use `reportage references --format=json` to discover version-matched references and the supported validation command. The [AI guide](../ai/README.md) gives the reading and validation workflow. When installing a release, follow the AI guide linked by that binary.
