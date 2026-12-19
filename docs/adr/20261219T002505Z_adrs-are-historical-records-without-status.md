# ADRs Are Historical Records Without Status

- Created: 2026-12-19T00:25:05Z

## Context

Until now, an ADR marked `Accepted` was defined as current project policy. That made the ADR directory a second authority beside `spec/`, `docs/reference/`, and `docs/design/`, and the maintainer documentation sent readers through it before changing anything.

The directory had grown to 79 records. Three problems followed from its structure:

- Anyone who treated accepted records as policy had to reconcile dozens of point-in-time documents, some of which describe behavior that has since changed. An AI agent reading them as instructions could preserve or restore something that was deliberately removed.
- Statuses were not maintained. Nine records were still `Proposed` long after the pull requests that implemented them were merged. A record whose validation policy alone had been replaced was marked `Superseded` as a whole, and needed a note saying that the rest still applied.
- Some current constraints were stated only in ADRs, so a reader could not know them without reading the history.

These are risks read from how the documents were arranged. No concrete incident caused by them was recorded.

Issue [#298](https://github.com/tooppoo/reportage/issues/298) proposed the change.

## Decision

Keep ADRs in this repository as historical material, remove their authority over current behavior and design, and stop tracking their status. [The ADR guide](README.md) states the resulting rules: when to read a record, when to write one, and how a later decision is linked.

Existing records were changed only as far as the new rules require:

- `Status` lines were removed, and replaced records link to their successors under `## Subsequent Decisions`. Notes about later changes that had been written into old records moved there too.
- The nine records that were still `Proposed` say so, with the pull request that added them. Removing the marker must not make them look approved.
- The two `Rejected` records say that the option in their title was not adopted.
- Current constraints found only in ADRs were checked against the implementation and moved to the documents that own them.

## Alternatives Considered

### Keep the statuses and maintain them better

The statuses had already drifted, and one status per record cannot express a partial change. Keeping them correct costs work on every decision, and answers a question the current documents already answer.

### Move ADRs to a separate repository

This would keep them out of the way of repository searches. It would also break relative links from code and documents, and separate a decision from the history of the code it explains. Defining their role does not need the move.

### Delete ADRs and rely on issues, pull requests, and Git history

Rejected alternatives and accepted trade-offs would become hard to find. That is the part that cannot be recovered from the current specification.

## Consequences

### Positive Consequences

- Current behavior and constraints have one set of owners, and ordinary work does not need the decision history.
- Nothing has to be updated in an old record except a link to a later one.

### Negative Consequences

- A record does not say at the top whether it still holds. A reader who opens one through a search has to know its role and check the current documents.
- A constraint recorded only in an ADR has no effect. Authors have to put it in the owning document as well.

### Neutral Consequences

- Code comments and reference documents may keep links to ADRs as background.

## Conditions for Reconsideration

Reconsider if agents or contributors repeatedly lose decisions that the current documents should have carried, or repeatedly act on outdated records despite these rules.
