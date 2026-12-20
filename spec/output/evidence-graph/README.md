# Evidence graph output

This directory holds the external contract of `reportage evidence graph`, which prints the [evidence dependency map](../../../docs/reference/artifacts.md#evidence-dependency-map) of each case in a saved run.

```sh
reportage evidence graph <run-directory>
reportage evidence graph <run-directory> --case test-1
```

`<run-directory>` is the directory that contains `result.json`, such as `.reportage/runs/<run-id>`. It is always explicit: the command never picks the latest run. The directory may have been copied from another machine, because neither the original workspace nor the scripts are needed.

## Output

A successful inspection prints one JSON document to stdout and nothing to stderr. [`schema.json`](schema.json) defines its structure. JSON is the only format, so `--format json` may be omitted.

| Field | Content |
| --- | --- |
| `schemaVersion` | version of this document |
| `run` | `status`, `processExitCode` and `noop` of the inspected run, copied from `result.json` |
| `graphs` | one graph per case, in manifest order |

Each graph has its own `schemaVersion`. [The artifacts reference](../../../docs/reference/artifacts.md#graph-v1) defines the node kinds and relations.

The document has the same shape with and without `--case`:

| Invocation | `graphs` |
| --- | --- |
| without `--case` | every recorded case |
| `--case <id>` | exactly that case |
| without `--case`, on a run that recorded no cases | `[]` |

`--case` takes the `tests[].id` of `result.json`, which is also the `caseId` of a graph. It does not take a case name, because names need not be unique. Ids belong to one run: the same id in another run may be a different case.

An empty `graphs` has two causes, which `run` tells apart. `noop: true` means the input was valid but held no cases. `noop: false` with `status: "error"` means the scripts were rejected before any case ran; read `diagnostics` in `result.json` for the reason.

## Exit code

The exit code describes the inspection, not the inspected run. Inspecting a failed run exits `0`; read `run.status` and each graph's `status` for the outcome.

When the command refuses a bundle, stdout stays empty and stderr has one `error:` line. [Exit codes](../../../docs/reference/exit-codes.md#evidence-graph-exit-codes) lists the causes.

## What is checked

The whole manifest is checked before anything is printed, even with `--case`:

- its `schemaVersion` is the one this reportage writes;
- its structure follows [the run result contract](../../artifacts/run-result/README.md);
- case ids are unique;
- each reference the graph depends on names a record in the same case, and each action and assertion belongs to a recorded step;
- each `diagnosticRef` in a graph names a diagnostic in the manifest.

These checks cover what a graph is built from. They are not full schema validation: the format of digests and diagnostic codes, and the details of a failed comparison, are not checked. Validate `result.json` against [its schema](../../artifacts/run-result/schema.json) when you need that.

A manifest that fails a check is refused as a whole. The command never prints a partial graph or fills in a missing relation.

## What a graph cannot tell you

- **Evidence integrity.** The command opens only `result.json`. It does not check that evidence files exist, match their recorded digests, or are authentic.
- **Safe paths.** `artifactRef` is copied as recorded. Before opening one from an untrusted bundle, check that it stays inside the run directory.
- **Unrecorded relations.** The map holds only what reportage recorded. A missing edge does not show that a command left a file unread. See [the limits of the map](../../../docs/reference/artifacts.md#analysis-without-inference).

The output holds no captured stdout, stderr or coverage bytes. It does repeat commands and script source text, which may contain secrets, so treat it as carefully as `result.json`.
