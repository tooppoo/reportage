# Evidence verification output

`reportage evidence verify <run-directory>` checks the canonical bundle of a finished run against the [run-result contract](../../artifacts/run-result/README.md). It reads every case and every canonical raw evidence reference. Source files, fixtures, workspaces and adapters are unnecessary.

```sh
reportage evidence verify .reportage/runs/<run-id>
reportage evidence verify .reportage/runs/<run-id> --format json
reportage evidence verify .reportage/runs/<run-id> --format human
```

The command is read-only. JSON is the default and follows [schema version 1](schema.json). Successful output goes to stdout and unsuccessful output goes to stderr. The human format summarizes the same checks. The [exit code](../../../docs/reference/exit-codes.md#evidence-verify-exit-codes) describes the verification itself, independently of the saved run's judgement.

## Checks

| Kind | Scope |
| --- | --- |
| `manifest` | Open and read the canonical result.json as a regular file. |
| `schema` | Reject invalid or ambiguous JSON, unsupported versions and violations of the published JSON Schema and consumer shape. |
| `references` | Validate case-local record identities, step order, action/checkpoint joins, diagnostic attribution, expectation and binding references, and coverage settings. |
| `outcome` | Reconcile summary counts, run status, exit code and no-op state. Case and assertion status relations are checked with their records. |
| `graph` | Project every case through the graph consumer, accounting for all action and assertion records. |
| `layout` | Match every artifact reference to its case/action directory and stream or coverage path. Reject duplicate references and path traversal. |
| `raw_evidence` | Check existence, regular file type, byte size and streaming SHA-256 of each referenced file. |

Coverage collection off and absent coverage files in the manifest are valid. Failed, errored, timed-out, cancelled, skipped, partially executed and no-op runs may be internally consistent. The disposable timeline projection, extra unreferenced files and original source paths are outside the canonical verification scope.

The strict schema check uses the same JSON Schema validator as contract tests, with the published schema embedded at build time. This adds binary size but avoids maintaining an independent set of schema constraints in Rust. Graph and usage retain their consumer-model input checks.

## Result

The root has `schemaVersion`, `status` and `checks`. Each check gives its `kind`, `target`, `status` and stable machine-readable `reason`. Targets identify the manifest or a JSON Pointer into it, avoiding disclosure of arbitrary bundle-supplied paths or values.

| Status | Meaning |
| --- | --- |
| `verified` | The check completed successfully. |
| `inconsistent` | A contract violation or missing/altered canonical file was found. |
| `unavailable` | A limit, platform restriction or I/O error prevented checking. |
| `skipped` | A prerequisite failed, so this check was not performed. |

Overall status is `unavailable` if any check is unavailable, otherwise `inconsistent` if any check found a violation, otherwise `verified`. Inspect individual checks for known inconsistencies even when overall verification is unavailable. A schema failure skips dependent checks; an invalid artifact reference skips reading that file. A run with no references records successful layout and raw-evidence checks with reason `no_references`.

An inconsistent result requires a contract-conforming bundle or an intact copy of the original evidence. An unavailable result can be retried after resolving the reported I/O or platform limitation.

## Read boundary and limits

Verification is supported on Unix. The supplied run directory establishes the read boundary. Each relative path component is opened using its parent directory descriptor, with symlink following disabled; the final file descriptor is checked for regular file type before bytes are read. On Linux, an inode is first pinned without opening it for I/O, then a regular file is opened through the verifier’s own procfs descriptor. Linux therefore requires procfs. Other Unix platforms preflight the type and check the opened descriptor again, using nonblocking opens to avoid hanging on a FIFO. Absolute paths, empty components, dot and parent components, and paths outside the prescribed case/action layout are rejected. The manifest and raw evidence are read only through this boundary. The output includes neither raw bytes nor arbitrary manifest strings.

The read model assumes a completed bundle on an ordinary filesystem whose directory tree and file contents are stable during verification. Descriptor-relative opens protect against symlink replacement between a path check and open. Concurrent renames of already opened directories, concurrent writes, hard links, mounts, malicious filesystems and privileged modification of the verifier's environment are outside the guarantee. Use an isolated, stable copy for hostile bundles. Verification does not create a filesystem snapshot.

The manifest is limited to 64 MiB and JSON parsing has a nesting limit. Raw evidence is streamed in bounded buffers, reading at most its declared size plus one byte after checking the file size. The number of records and derived graph edges, total bytes to hash, schema validation cost and elapsed time can still consume significant resources. Apply process and filesystem resource limits when inspecting untrusted bundles.

## Assurance boundary

A matching digest establishes consistency between the saved manifest and the observed file bytes. Internal verification cannot establish authenticity of either if both were changed. It cannot establish the actual execution, completeness of recorded observations, validity of assertions or correctness of the tested specification. Signatures, external trust anchors, replay and repair are outside the command's scope.
