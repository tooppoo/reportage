# Configuration

This document describes the current v0 configuration specification for reportage.

The configuration format is KDL v2. The default config file is `reportage.kdl`.

## Loading

v0 behavior:

- by default, read `./reportage.kdl`;
- support `--config <path>` for explicit config selection;
- do not perform upward directory discovery in v0.

## Root and version

A config document must use `reportage` as its root node.

```kdl
reportage {
  config {
    version 1
  }
}
```

Rules:

- `config` is required;
- `version` is required;
- `version` must be an integer;
- v0 supports version `1`;
- unsupported versions are config errors.

## Commands

Commands are registered under `reportage.commands`.

```kdl
reportage {
  config {
    version 1
  }

  commands {
    command "rellog" {
      exec "target/debug/rellog"
    }
  }
}
```

Rules:

- `commands` is optional;
- `command` may appear multiple times;
- each `command` node requires exactly one string argument;
- command ids must be unique;
- command ids follow the same validity rules as a shim file name: non-empty, no `/`, not `.` or `..`, no NUL byte;
- each command requires one `exec` node in v0;
- `exec` requires exactly one string argument;
- `exec` is a path-like value (relative, no absolute paths, no dot segments);
- unknown nodes inside `commands` or inside a `command` block are config errors, not silently ignored.

The command id is the name used in `$` shell steps. For each concrete case, the runner generates a case-local PATH shim with that name in a fresh `<workspace>/bin` directory and prepends it to the action shell's `PATH`. The configured `exec` value is the executable target used by that shim. See [Shims](shims.md) for the PATH overlay shim model.

### `exec` path resolution

`exec` is a path relative to the config file's directory, never to the process's current working directory.

Resolution happens at run setup, after config parsing: `exec` is joined onto the config file's directory and turned into an absolute path via lexical absolutization (no filesystem access, comparable to Rust's `std::path::absolute`). This means:

- resolution does not require the target executable to already exist at config-load time (it commonly does not — e.g. a not-yet-built `target/debug/myapp`);
- resolution does not follow symlinks in the path; the resulting absolute path is not canonicalized.

The absolute path produced by this resolution becomes the shim's executable invocation target (see [Shims](shims.md) — Executable invocation targets).

### v0 scope

- v0's `commands.command.exec` is a single program path with no fixed arguments. Interpreter-plus-script invocations (e.g. `ruby tool.rb`) and a config syntax for fixed arguments are shim concepts (see [Shims](shims.md)) but are not exposed through `reportage.kdl` in v0; both are separate, not-yet-decided follow-ups.
- explicit script mode (`reportage <script>...`) never reads a config file, so it never registers commands. Config-driven command registration requires `--config <path>` or the default config mode (`reportage` with no script arguments). Explicit script mode is not planned to gain a separate command-registration option.

## Workspace

The optional `reportage.workspace` block declares initial files and directories for every concrete case in a config-driven run.

```kdl
reportage {
  config {
    version 1
  }
  workspace {
    copy "scripts/generate_data.py"
    copy "models"
    copy "public/data" to="expected"
    symlink "node_modules"
  }
  tests {
    path "tests/cli/*.repor"
  }
}
```

Each `copy` or `symlink` takes one string argument naming an existing source relative to the config file's directory. The optional string property `to` names a destination relative to the concrete case workspace. Omitting `to` preserves the source's relative path. Parent directories are created as needed.

- Paths must be non-empty and relative, with no `.`, `..` or NUL characters. Sources are literal paths. No glob expansion is performed.
- There may be one workspace block, with no arguments or properties of its own. Unknown nodes and properties, duplicate `to` properties, extra arguments, wrong types and nested blocks are config errors.
- Destinations cannot be identical or ancestors of one another, regardless of placement order. Separate placements may share parent directories. When registered commands are configured, the runner reserves the workspace's `bin` directory for its shims.
- Source resolution and placement failures are case-level runtime errors. Invalid placement declarations and destination conflicts are config errors.

### Copy and symlink

`copy` independently copies ordinary files (including binary files) and recursively copies directories with their nine ordinary POSIX permission bits. Executable files remain executable. Symlinks in the source path or tree and special files are rejected. Directory permissions are applied after copying their contents. Changes or deletions to the copies do not affect the source or another case's copies.

`symlink` installs a symbolic link to a regular file or directory. The canonical source must remain within the config directory at resolution time. An existing source symlink can be used if it resolves to an eligible target inside that boundary. The source is shared across cases, so writes through a link change the source and can be observed in subsequent cases.

Use symlinks for dependencies or large data that the test treats as read-only. Reportage permits writes through shared links. The runner does not enforce read-only access or monitor changes to the source.

The runner completes the placements before the first checkpoint and before any `before_each` steps. It cleans up the workspace according to the [execution model](execution-model.md#workspace-lifecycle), removing the links themselves. The configuration is supported on Unix. Prepare the sources before running the suite and keep their directory layout stable during placement. Arbitrary SUT filesystem operations retain their existing OS permissions.

Explicit script mode never loads the workspace block.

## Tests

Test discovery is configured under `reportage.tests`.

```kdl
reportage {
  config {
    version 1
  }

  tests {
    path "e2e/**/*.repor"
  }
}
```

Rules:

- `tests` is required unless test files are provided explicitly by CLI arguments;
- `path` may appear multiple times;
- each `path` node requires exactly one string argument;
- each `path` value is a glob pattern;
- each `path` value is also a path-like value;
- each pattern must match at least one file;
- matched files are deduplicated and sorted before execution.

See [Path matching](path-matching.md).

## Coverage

Coverage collection is configured under `reportage.coverage`.

```kdl
reportage {
  config {
    version 1
  }

  coverage {
    collect #false
  }

  tests {
    path "e2e/**/*.repor"
  }
}
```

Rules:

- `coverage` is optional; when it is absent, collection is on;
- `coverage` must have a block, which may contain at most one `collect` node;
- `collect` requires exactly one unnamed boolean argument, `#true` or `#false`;
- unknown nodes inside `coverage` are config errors, not silently ignored;
- the `--no-coverage` flag turns collection off even when the config says `collect #true`.

Collection means every action gets a fresh `REPORTAGE_COVERAGE_DIR` and the files written there are recorded in the run bundle. See [Execution model — Coverage directory](execution-model.md#coverage-directory) and [Artifacts — Coverage artifacts](artifacts.md#coverage-artifacts).

## Timeouts

Action and run execution deadlines are configured under `reportage.timeouts`.

```kdl
reportage {
  config {
    version 1
  }

  timeouts {
    action "60s"
    run "300s"
  }

  tests {
    path "e2e/**/*.repor"
  }
}
```

Rules:

- `timeouts` is optional; when absent, `action` defaults to `"60s"` and `run` defaults to unlimited (`#null`);
- `timeouts` must have a block with no arguments or properties, containing at most one `action` node and at most one `run` node;
- `action` and `run` each require exactly one unnamed argument: either `#null` (unlimited) or a positive integer duration string ending in `s` or `ms` (for example `"30s"` or `"250ms"`, with no sign, decimal point, whitespace, compound units, or zero value);
- unknown nodes, properties, or child blocks inside `timeouts` are config errors;
- CLI `--action-timeout <DURATION|none>` and `--run-timeout <DURATION|none>` override the corresponding `timeouts` entries (`none` disables the limit). Explicit script mode reads no config file and uses the built-in defaults unless overridden by CLI flags.

See [Execution model — Action and run deadlines](execution-model.md#action-and-run-deadlines).

## Complete example

```kdl
reportage {
  config {
    version 1
  }

  commands {
    command "rellog" {
      exec "target/debug/rellog"
    }
  }

  tests {
    path "e2e/**/*.repor"
    path "tests/e2e/**/*.repor"
  }
}
```

## Validation errors

Invalid configuration fails before test execution starts: reportage prints one `error:` line to stderr and exits with code `2`, without running any action or writing a run bundle.
See [Exit Codes](exit-codes.md).

Typical config errors include:

- a config file that cannot be read (for example, a missing `reportage.kdl` or `--config` path);
- invalid KDL;
- missing `reportage.config.version`;
- unsupported config version;
- duplicate command id;
- invalid command id (empty, contains `/`, `.`, `..`, or a NUL byte);
- missing command `exec`;
- more than one `exec` node in a `command` block;
- non-string `command` id or `exec` argument;
- unknown node inside `commands` or inside a `command` block;
- `coverage` without a block, more than one `collect` node, a `collect` value that is not a single boolean, or an unknown node inside `coverage`;
- `timeouts` without a block, duplicate `action` or `run` nodes, a timeout value that is neither `#null` nor a valid `<positive_integer>s|ms` string, or an unknown node inside `timeouts`;
- invalid workspace block, path or overlapping destination (including a reserved shim directory);
- absolute path-like value;
- dot segment in a path-like value;
- `tests.path` pattern that matches no files;
- a command `exec` target that does not resolve to a usable executable path (for example, a non-UTF-8 path).
