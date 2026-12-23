# reportage

[![License](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://opensource.org/licenses/Apache-2.0)
[![CI](https://github.com/tooppoo/reportage/actions/workflows/ci.yml/badge.svg)](https://github.com/tooppoo/reportage/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/tooppoo/reportage/graph/badge.svg?token=qdk2zXMPED)](https://codecov.io/gh/tooppoo/reportage)
[![CodeQL](https://github.com/tooppoo/reportage/actions/workflows/github-code-scanning/codeql/badge.svg)](https://github.com/tooppoo/reportage/actions/workflows/github-code-scanning/codeql)

reportage is an **Evidence First** end-to-end scenario runner. It lets you describe observable behavior at a system boundary through shell actions and explicit expectations on exit codes, stdout, stderr, files and directories. Each concrete case runs in an isolated workspace. Completed runs retain a structured result, captured stdout and stderr, and collected coverage files.

The same scenarios work across language runtimes. Coverage-aware execution is available through PATH shims and runtime-specific adapters that connect existing coverage tools.

## Status

reportage is a released v0 tool under active development. The language, CLI and artifact contracts are still evolving. The [latest release](https://github.com/tooppoo/reportage/releases/latest) and this development branch can have different capabilities. The quick start below works with 0.0.10 and 0.0.11. The [Getting started guide](docs/guide/getting-started.md) also covers the evidence and workspace features introduced in 0.0.11.

Use `reportage --version` and `reportage references` to find documentation for an installed release. When building from this checkout, follow the references in this checkout.

## Quick start

Install on Linux or macOS (on Windows, use WSL or Linux-based CI):

```sh
curl -fsSL https://raw.githubusercontent.com/tooppoo/reportage/refs/heads/main/install.sh | sh
export PATH="$HOME/.local/bin:$PATH"
reportage --version
```

Homebrew users can also run `brew install tooppoo/tap-catalog/reportage`.

Create an empty project directory and save this scenario as `hello.repor`.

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

Run it from that directory:

```sh
reportage hello.repor
```

A successful run exits with code 0 and prints the path to its `result.json` manifest on the `Results:` line. Open that file to inspect the recorded assertions and the references to the raw stdout and stderr files. With 0.0.11, the saved bundle can also be checked with `reportage evidence verify`.

Continue with [Getting started](docs/guide/getting-started.md) to try a failing assertion, inspect the evidence bundle and configure a suite.

## Documentation

- [Getting started](docs/guide/getting-started.md) — install, write and run your first test, read results and configure a project.
- [Why reportage? / Why not reportage?](docs/guide/why-reportage.md) — when evidence-oriented E2E scenarios are useful.
- [Runnable examples](examples/README.md) — tested scenarios illustrating the language.
- [Reference](docs/reference/README.md) — syntax, semantics, configuration, exit codes, artifacts and shims.
- [AI guide](docs/ai/README.md) — version-aware reference discovery and validation for AI-authored scenarios.
- [Design and development](docs/README.md) — design principles, testing, and intentionally deferred topics.

For a deeper explanation of Evidence First and the limits of what a run establishes, see [Philosophy](docs/design/philosophy.md#observable-evidence-first).
