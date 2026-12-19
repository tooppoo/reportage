# Architecture Decision Records

This directory contains Architecture Decision Records (ADRs).

An ADR is historical material. It records what was decided at one point in time, why, and which alternatives and trade-offs were considered.

ADRs are not a source of current behavior or current design policy. Each kind of current knowledge has its own home:

| Question | Where the answer lives |
| --- | --- |
| What does reportage do, and which contracts are stable? | [`spec/`](../../spec/) and [`docs/reference/`](../reference/README.md) |
| Which design principles and constraints apply? | [`docs/design/`](../design/README.md) |
| What is deferred or undecided? | [`docs/planning/`](../planning/TBD.md) and issues |
| Why was a past decision made, and what was rejected? | ADRs |

If an ADR disagrees with a current document, the current document wins. If a current document disagrees with the implementation, report and resolve that disagreement; do not settle it by appealing to an ADR.

## When to Read an ADR

Do not read ADRs as part of ordinary work. Implementing, fixing, refactoring, reviewing, checking current behavior, and writing `.repor` files must all be possible without them.

Read one when there is a specific reason to:

* someone asked for it explicitly
* you are investigating why a particular decision was made
* you are reconsidering a design and need the alternatives and trade-offs already examined

An ADR alone is not a reason to keep backward compatibility, or to restore a removed feature or abstraction. Protecting current contracts and staying within an approved change scope still apply, and neither depends on an ADR.

If ordinary work turns out to need a fact that only an ADR states, that is a gap in the current documents. Confirm that the fact still holds, then add it to the document that owns it.

## When to Write an ADR

Write an ADR for a decision whose background cannot be recovered from the current specification, design documents, or code: the problem and constraints at the time, the serious alternatives and why they were not chosen, the trade-offs accepted, and the assumptions it rests on.

Do not write one for:

* a requirement or design constraint that must hold from now on; put it in `spec/`, `docs/reference/`, or `docs/design/`, and use an ADR only for the reasoning behind it
* a proposal that has not been decided; use an issue or [`docs/planning/`](../planning/TBD.md)
* implementation details, small refactorings, or typo fixes

A decision not to adopt an option may be recorded. State in the text that the option was not adopted.

## Later Decisions

ADRs have no status. Whether a record still matches current behavior is not tracked here; the current documents answer that.

When a new decision changes an earlier one:

1. write a new ADR that links to the earlier one and states what changes and how far the change reaches
2. append a link to the new ADR under `## Subsequent Decisions` at the end of the earlier one

```md
## Subsequent Decisions

- [Title of the later decision](YYYYMMDDTHHMMSSZ_later-decision.md) changes the validation policy.
```

Do not otherwise rewrite the earlier record. Its decision, rationale, alternatives, and consequences stay as they were written. Typo, formatting, and broken-link fixes are fine. Do not delete records.

## File Naming

ADR files are placed directly under `docs/adr/` and named:

```txt
YYYYMMDDTHHMMSSZ_short-kebab-case-title.md
```

* The timestamp is UTC (`date -u +"%Y%m%dT%H%M%SZ"`) and represents the same instant as the `Created` field.
* The slug is short, descriptive, lowercase kebab-case.
* Do not rename an ADR after it has been merged, because other ADRs, issues, or pull requests may link to it.

## Structure and Writing

Start from [TEMPLATE.md](./TEMPLATE.md). Every ADR contains at least `Context`, `Decision`, and `Consequences`. Add other sections, such as `Non-Goals` or `Conditions for Reconsideration`, only when they carry information.

ADRs are written in English. Each one should:

* state the actual decision directly, separately from its context
* explain why serious alternatives were rejected
* describe known trade-offs rather than hiding them
* name the criterion behind words such as "better", "cleaner", or "simpler"
* link to the documents that state the resulting contract or constraint, instead of being the only place that states it
* link to related ADRs, issues, or pull requests when they are relevant
