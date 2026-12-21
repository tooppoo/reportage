
# `representation × operation` syntax for content expectations

- Created: 2026-12-21T06:35:58Z

## Context

The model already composed a text expectation from `subject × representation × operation`, but the syntax did not. Authors wrote `contains`, which did not say what domain the text was compared in, next to the compound keywords `text_equals` and `contents_equals`. Every further representation would have multiplied such keywords, and the parser had to translate each one back into the three axes.

`contents_equals` compares a subject's raw bytes with the content of a file. Its name described where the expected value came from, not the domain of the comparison.

The assumptions behind this decision: the project is at v0, an existing `.repor` file can be migrated by mechanical replacement, and saved run results must stay readable by `evidence graph`.

## Decision

A content expectation is written `<subject> <representation> <operation> <expected>`.

| Before | After |
| --- | --- |
| `<subject> contains <text>` | `<subject> text contains <text>` |
| `<subject> text_equals <text>` | `<subject> text equals <text>` |
| `<subject> contents_equals <file>` | `<subject> bytes equals <file>` |

`dir <path> contains <name>` is unchanged: it checks for a directory entry and compares no content.

- **`contents_equals` becomes `bytes equals`.** The operation keeps its semantics. The expected value is still a workspace path or a fixture reference.
- **The old forms are removed at once.** They are ordinary syntax errors (`parse.syntax`). There is no alias, deprecation period, or migration command.
- **Every subject accepts every form of expected text.** `stdout` and `stderr` `text contains` now accept heredoc literals. [Heredoc Literal and Text Value](20260706T104151Z_heredoc-literal-and-text-value.md) had deferred that; keeping the exception would have required a separate rule for one operation on two subjects.
- **Diagnostic codes and semantic rule IDs name the representation and the operation.** They become `assertion.<subject>.text.contains.*`, `assertion.<subject>.text.equals.*`, and `assertion.<subject>.bytes.equals.*`. Renaming a code is a breaking change under the [diagnostics policy](../reference/diagnostics.md). It is made here because the old codes repeat the removed keywords, and because authors must change the same assertions anyway.
- **The `kind` values in `result.json` and `--format=json` stay as they are**, for example `stdoutContains` and `fileContentsEquals`. No `schemaVersion` changes.

This changes the surface syntax and the codes chosen in [`contents_equals` Comparison Evaluation](20260707T012055Z_contents-equals-evaluation.md), [`text_equals` Evaluation](20260708T045332Z_text-equals-evaluation.md), and [`stdout` / `stderr` `text_equals` Evaluation](20260710T100918Z_output-text-equals-evaluation.md). The comparison semantics decided there are unchanged.

The resulting contract is in [the semantics reference](../reference/semantics.md) and [the semantic diagnostics reference](../reference/semantic-diagnostics.md), and the design constraint is in [the expectation model](../design/design-principles.md#expectation-model).

## Alternatives Considered

### Accept both syntaxes during a deprecation period

Two spellings of the same expectation would need two grammar paths, a warning channel that does not exist yet, and documentation for both. At v0 the cost of one mechanical replacement is lower.

### Keep `contents_equals`, or spell it `text equals <file>`

Keeping it would leave one compound keyword outside the model. Writing it as `text equals` with a file reference would let one operation take two kinds of expected value, so the expected side would no longer tell a reader which representation applies, and it would suggest a text requirement that the comparison does not have.

### Split `kind` into subject, representation, and operation fields

This would match the model, but it breaks both JSON contracts, and saved runs would become unreadable to `evidence graph`. The existing `kind` values already identify each combination without ambiguity, so the split would add no information.

### Keep the old diagnostic codes

This avoids one breaking change, but leaves codes such as `assertion.file.contents_equals.mismatch` that name syntax an author can no longer write.

## Consequences

### Positive Consequences

- A reader can tell the comparison domain from the assertion itself.
- A new representation adds one grammar rule that every subject shares, instead of one compound keyword per operation.
- A wrong-kind literal gets the same suggestion for every subject.

### Negative Consequences

- Every existing `.repor` file that compares content must be edited, and consumers that match the old diagnostic codes must be updated.
- The syntax error for an old form lists the grammar rules expected at that position. It does not name the replacement.

### Neutral Consequences

- The JSON `kind` values and the syntax use different words for `bytes equals` (`…ContentsEquals`).
