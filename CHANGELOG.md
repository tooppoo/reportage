# CHANGELOG

## 0.0.11

<!-- rellog:body:start -->
### BREAKING CHANGES

- **The saved-run manifest and JSON output schemas have changed** to record deliberate omissions of process evidence. Update consumers of `result.json` from schemaVersion 3 to 4, `reportage run --format=json` from 2 to 3, and `reportage evidence usage` from 1 to 2. Each case in the run manifest and JSON report now includes an `ignores` array. Evidence usage findings for ignored observations carry `ignoredBy` and `reason`. The evidence commands require a v4 manifest, so use 0.0.10 to inspect runs saved by 0.0.10. ([#316](https://github.com/tooppoo/reportage/issues/316))

### Added

- **Unchecked observation warnings.** A successful run in human-readable format prints a warning on stderr when no expectation compares non-empty stdout or stderr that no binding captured, or a nonzero exit code. Run `reportage evidence usage <run-directory> --format human` to see the details by case and line. Warnings leave case results and the exit code unchanged. ([#315](https://github.com/tooppoo/reportage/issues/315))
- **`ignore` entries** let you document why a checkpoint's stdout, stderr or exit code is intentionally left unasserted. For example:

  ```repor
  case "build succeeds" {
    $ make build
    assert {
      exit 0
      ignore stderr reason "make prints progress to stderr"
    }
  }
  ```

  A reason is required and can be a string literal or a heredoc in a multiline assertion block. Ignored evidence is omitted from the unchecked observation warning and remains visible with its reason in the evidence usage output. Each case still needs an actual assertion. Ignoring the same observation twice or ignoring one that an expectation compares at the same checkpoint is a semantic error. ([#316](https://github.com/tooppoo/reportage/issues/316))
- **`reportage evidence verify <run-directory>`** checks a saved canonical evidence bundle without rerunning the scenario. It checks the manifest against the published schema, validates record references and outcomes, and checks the size and SHA-256 of referenced raw evidence files. JSON is the default output; use `--format human` for a summary. The exit code distinguishes successful verification (0), inconsistencies (2) and checks that could not complete (3), independently of the original run's outcome. Verification establishes the bundle's internal consistency. ([#319](https://github.com/tooppoo/reportage/issues/319))
- **Workspace inputs in `reportage.kdl`.** The optional `workspace` block prepares existing files and directories before each concrete case's first checkpoint, including before `before_each`:

  ```kdl
  workspace {
    copy "fixtures" to="data"
    symlink "node_modules"
  }
  ```

  Sources are relative to the config file's directory; destinations are relative to each case's workspace. `copy` creates independent copies and preserves ordinary POSIX permission bits. `symlink` shares the source across cases, so writes through a link affect the shared source. The runner detects invalid placement paths and conflicting destinations, and reports placement failures as case-level runtime errors. Available for config-driven runs on Unix. ([#333](https://github.com/tooppoo/reportage/issues/333))
<!-- rellog:body:end -->

## 0.0.10

<!-- rellog:body:start -->
### BREAKING CHANGE: content expectations have a new syntax

An expectation that compares content is now written `<subject> <representation> <operation>`. The previous forms are syntax errors (`parse.syntax`, exit code 2). There is no alias or deprecation period, so update your `.repor` files when you upgrade.

| 0.0.9 | 0.0.10 |
| --- | --- |
| `stdout contains "text"` | `stdout text contains "text"` |
| `stdout text_equals "text"` | `stdout text equals "text"` |
| `stdout contents_equals <"file">` | `stdout bytes equals <"file">` |

The same replacement applies to `stderr` and `file <"...">`. `dir <"..."> contains "name"` is unchanged, and so is what each comparison means.

The diagnostic codes follow the syntax. Update anything that matches them. `<subject>` is `stdout`, `stderr`, or `file`:

| 0.0.9 | 0.0.10 |
| --- | --- |
| `assertion.<subject>.contains.*` | `assertion.<subject>.text.contains.*` |
| `assertion.<subject>.text_equals.*` | `assertion.<subject>.text.equals.*` |
| `assertion.<subject>.contents_equals.*` | `assertion.<subject>.bytes.equals.*` |

`stdout text contains` and `stderr text contains` now also accept a heredoc literal, as `file` already did. ([#234](https://github.com/tooppoo/reportage/issues/234))

### Other breaking changes

- **`reportage docs` documents the product under test.** Its output shows the files to prepare, the commands to run, and the verified outcomes, without Reportage syntax. For the previous output, run `reportage docs-reportage`, which takes the same options. ([#257](https://github.com/tooppoo/reportage/issues/257))
- **`result.json` is schemaVersion 3.** Each test records its writes, bindings, actions, and assertions in order in `tests[].steps`, and each case also gets a `timeline.json`. The recorded commands and expectations are source text, so they contain any secret written there. `--format=json` stays at schemaVersion 2. ([#49](https://github.com/tooppoo/reportage/issues/49), [#50](https://github.com/tooppoo/reportage/issues/50))
- **An unusable config exits with code 2 instead of 3**, as the exit code reference already documented. ([#296](https://github.com/tooppoo/reportage/pull/296))
- **`--config` together with script paths exits with code 4 instead of 3**, like any other CLI usage error. ([#297](https://github.com/tooppoo/reportage/pull/297))

### Added

- **`reportage evidence graph` and `reportage evidence usage`** inspect a saved run without running it again. `graph` shows how each case's evidence was produced and used. `usage` lists the evidence that no expectation compared. Both print JSON. They cannot read runs saved by 0.0.9 or earlier. ([#303](https://github.com/tooppoo/reportage/issues/303), [#314](https://github.com/tooppoo/reportage/issues/314))
- **Raw coverage files are recorded per action.** A coverage tool or shim writes to `REPORTAGE_COVERAGE_DIR`, and reportage copies the files into the run bundle and lists them in `result.json`. This is on by default. Turn it off with `--no-coverage` or `coverage { collect #false }` in `reportage.kdl`. Shims scaffolded earlier keep their old output directory until you edit or regenerate them. ([#42](https://github.com/tooppoo/reportage/issues/42))
- **`--fail-on-no-cases`** makes a run that finds no cases exit with code 2. Without it, such a run still succeeds. ([#285](https://github.com/tooppoo/reportage/issues/285))

### Changed

- Human-readable output ends with the case counts and the path of `result.json`. ([#285](https://github.com/tooppoo/reportage/issues/285))
- ADRs are historical records. Current behavior is defined in `spec/` and `docs/reference/`. ([#298](https://github.com/tooppoo/reportage/issues/298))
<!-- rellog:body:end -->

## 0.0.9

### added

#### core / cli / tests / docs

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
`write` can fix the POSIX file mode of the file it creates.
`write <"bin/git"> mode=0o755 <content>` writes the file and sets its permission bits in one step, so a fake command fixture no longer needs a following `chmod` action. The mode is written as exactly three octal digits after `0o`, between the path and the content, and is accepted with every content form and in `before_each` as well as a case body. It is the target file's final permission bits regardless of the umask reportage runs under, it applies to the target file only and not to parent directories the step creates, and it does not relax create-only. `mode` defaults to `0o600`, so a file written without one is readable and writable by its owner only and never executable, regardless of umask. `mode = 0o755`, `0O755`, `0755`, `755`, `0o75`, `0o1000`, `0o888`, and symbolic chmod syntax are rejected before the script runs. Linux and macOS only.
<!-- rellog:body:end -->

Refs:
- https://github.com/tooppoo/reportage/issues/245
<!-- rellog:entry:end -->

## 0.0.8

### added

#### core / cli / docs

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
`before_each` accepts the same steps as a case body.
`$` actions, `assert` blocks, `let` bindings, and `write` steps are all allowed in setup, so shared setup that needs a command no longer has to be repeated in every case body. A setup action's exit status does not by itself fail the case, so verify it with an `assert` block later in `before_each`; a setup failure then fails only the concrete case being set up. The case body starts at its own checkpoint, so its first `exit` / `stdout` / `stderr` never describes a setup action. Note that a setup `assert` does not satisfy a case's own requirement to contain an `assert` block, and a case body cannot redeclare a setup binding's name.
<!-- rellog:body:end -->

Refs:
- https://github.com/tooppoo/reportage/issues/227
<!-- rellog:entry:end -->

### changed

#### core / cli / docs

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
remove the diagnostic codes that rejected steps inside `before_each`.
`parse.before_each.action_step`, `parse.before_each.assertion_block`, and `semantic.binding.before_each_forbidden` no longer exist. Shapes that stay invalid report ordinary step and binding codes instead: `parse.missing_assertion_block`, `semantic.binding.requires_action`, `semantic.binding.undefined`, and `semantic.binding.use_before_declaration`. The `before_each` write-step runtime failure and `parse.before_each.empty` messages are reworded, since setup is no longer write-only.
<!-- rellog:body:end -->

Refs:
- https://github.com/tooppoo/reportage/issues/227
<!-- rellog:entry:end -->

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
the JSON and artifact contracts carry a step origin, at `schemaVersion` 2.
Every `actions[]` and `assertions[]` entry, and every step-attributed diagnostic, now carries `step: { phase, index }`, naming the block it came from and its 0-based position within that block. `checkpoint: "initial"` on an assertion means the phase-entry checkpoint of that assertion's own phase, not that no action has run in the case. Both `result.json` and `--format=json` move to `schemaVersion` 2: `step` is a new required property on objects declared `additionalProperties: false`, so a document produced now does not validate against either published v1 schema.
<!-- rellog:body:end -->

Refs:
- https://github.com/tooppoo/reportage/issues/227
<!-- rellog:entry:end -->

## 0.0.7

### added

#### core

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
support `let` bindings.
user can capture stdout or stderr of an action and use on assertion
.
<!-- rellog:body:end -->
<!-- rellog:entry:end -->

#### core / docs

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
support interpolated text literals.
`&"..."` and `&` + heredoc embed case-local bindings via `&{name}`, while raw literals stay non-interpolating.
<!-- rellog:body:end -->

Refs:
- https://github.com/tooppoo/reportage/issues/71
<!-- rellog:entry:end -->

### fixed

#### core / cli

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
correct the `file <"path"> contains` wrong-kind suggestion.
it named only the string literal form, though the position also accepts a heredoc literal; the accepted forms are now declared by the position instead of derived from its diagnostic label.
<!-- rellog:body:end -->

Refs:
- https://github.com/tooppoo/reportage/issues/71
<!-- rellog:entry:end -->

## 0.0.6

### added

#### core / cli

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
`--index-file-name` option is supported for `reportage docs`.
User can specify filename for reportage document.
<!-- rellog:body:end -->
<!-- rellog:entry:end -->

### changed

#### cli

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
Add reference to examples on `reportage references`
<!-- rellog:body:end -->
<!-- rellog:entry:end -->

## 0.0.5

### changed

#### cli

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
Rename the reference discovery command `reportage docs` to `reportage references`, with the machine-readable contract moved to `spec/output/references-index/`. `docs` is reserved for a future documentation generation command and now fails as not implemented. No alias or deprecation period is provided.
<!-- rellog:body:end -->

Refs:
- https://github.com/tooppoo/reportage/issues/166
<!-- rellog:entry:end -->

### added

#### cli

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
Add the `reportage docs` documentation generation command: glob-selected `.repor` sources are parsed (never executed) and aggregated into a single plain text document at `<out-dir>/index.txt`, with `document file` / `document case` metadata, display fallbacks, deterministic ordering, and existing-output-preserving replacement. Replaces the reserved not-implemented `docs` stub.
<!-- rellog:body:end -->

Refs:
- https://github.com/tooppoo/reportage/issues/170
<!-- rellog:entry:end -->

#### core

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
support `before_each` block
<!-- rellog:body:end -->
<!-- rellog:entry:end -->

#### core / cli

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
support `document` block and `docs` command to generate documents following to the block.
<!-- rellog:body:end -->
<!-- rellog:entry:end -->

## 0.0.4

### changed

#### cli / docs

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
Add navigation to docs in `reportage docs`
<!-- rellog:body:end -->
<!-- rellog:entry:end -->

## 0.0.3

### added

#### core

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
`shim` support Rust as template
<!-- rellog:body:end -->
<!-- rellog:entry:end -->

#### cli

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
add `docs` subcommant.
it print references to documents.
it is expected to be read by not only human, but also AI sgent.
<!-- rellog:body:end -->
<!-- rellog:entry:end -->

## 0.0.2

### changed

#### tests / docs

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
Internal changes.

* artifact result.json を canonical manifest 化し schema・fixture で検証可能にする by @tooppoo in https://github.com/tooppoo/reportage/pull/150
* Semantic rule identity を型化し、registry cross-reference を検証可能にする (#146) by @tooppoo in https://github.com/tooppoo/reportage/pull/152
* replace by shared reusable workflow by @tooppoo in https://github.com/tooppoo/reportage/pull/153
<!-- rellog:body:end -->
<!-- rellog:entry:end -->

## 0.0.1

### added

#### core

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
add expectations
<!-- rellog:body:end -->
<!-- rellog:entry:end -->

## v0.0.0

### added

#### docs

<!-- rellog:entry:start -->
<!-- rellog:body:start -->
setup rellog changelog
<!-- rellog:body:end -->
<!-- rellog:entry:end -->
