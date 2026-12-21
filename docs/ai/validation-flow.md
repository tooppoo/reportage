# AI validation flow

How to validate a `.repor` file after generating or editing it, using commands that exist in the current CLI.

## Run the script with `--format=json`

```sh
reportage <file.repor> --format=json
```

This is the same invocation `reportage references --format=json` advertises in its `validation.command` field — treat that field, not this document, as the source of truth if the two ever disagree, since it is generated from the running binary rather than hand-written.

`reportage check <file> --format=json` does not exist yet. Do not suggest running it; see [common mistakes](common-mistakes.md).

## Reading the JSON output, minimally

The document on stdout has these top-level fields: `schemaVersion`, `tool`, `status`, `processExitCode`, `artifactRoot`, `summary`, `diagnostics`, and `tests`. For a first pass:

- `status` is `"passed"`, `"failed"`, or `"error"` — not a boolean. `"failed"` means the script was valid and ran, but an assertion did not pass. `"error"` means the script or config could not be treated as valid input, or the runner hit an infrastructure failure before it could produce a pass/fail result.
- `processExitCode` is the reportage process's own exit code, separate from any exit code of the command a case ran. See [the exit code reference](../reference/exit-codes.md) for the full table and what each code means.
- `diagnostics` carries structured parse/validation/runtime errors, each with a stable `category` and `code`. Read [the parse diagnostics reference](../reference/diagnostics.md) for parser/validator codes and [the semantic and assertion diagnostics reference](../reference/semantic-diagnostics.md) for `semantic.*` / `assertion.*` / `step.*` codes before guessing at what a code means from its name alone.
- `tests` holds the per-case results; a failed assertion appears here, not as a `diagnostics` entry — do not conflate an assertion failure (the script was valid, the check did not pass) with a script/semantic error (the script itself was rejected).

The full contract for this document, including every field's exact shape, is [the JSON execution report contract](../../spec/output/json-report/README.md) and its schema at [`spec/output/json-report/schema.json`](../../spec/output/json-report/schema.json). Do not rely on this document's summary above for anything beyond a first read.

## Artifacts

Every run also writes an artifact bundle under `.reportage/`, described in [the artifacts reference](../reference/artifacts.md). Its manifest contract is [the run result artifact contract](../../spec/artifacts/run-result/README.md) and [`spec/artifacts/run-result/schema.json`](../../spec/artifacts/run-result/schema.json). Use the artifact bundle, not memory of the stdout JSON, when you need evidence from the run after the fact.

To trace what each expectation relied on, inspect the saved run instead of rerunning the script or parsing logs:

```sh
reportage evidence graph <artifactRoot> --case test-1
```

`<artifactRoot>` is the field of that name in the stdout JSON. From a failed `expectation` node, follow its `asserted_by` edge back to the evidence, and from there to the action that produced it. Exit code `0` means the inspection succeeded, not that the run passed. See [the evidence graph output contract](../../spec/output/evidence-graph/README.md).

To find what a passing case left unverified, print how it used the evidence it produced:

```sh
reportage evidence usage <artifactRoot> --case test-1
```

Each entry of `findings` names a stdout, stderr or exit code that no expectation compared. `--format human` lists only [the ones shown by default](../reference/artifacts.md#findings-shown-by-default), which are also what a run's `unchecked observations` warning counts. A finding is material for review, not an error: add an expectation only when the observation belongs to the behavior under test. See [the evidence usage output contract](../../spec/output/evidence-usage/README.md).
