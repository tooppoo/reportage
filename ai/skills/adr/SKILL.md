---
name: adr
description: Decide whether an architecture decision record under docs/adr/ should be read or written, and how. ADRs are historical records, not current policy. Use only when about to read, cite, write, or update an ADR; ordinary implementation, fixes, refactoring, review, and .repor authoring do not need ADRs.
---

# adr

[The ADR guide](../../../docs/adr/README.md) owns the rules for this directory. Read it before acting on an ADR.

## Before reading one

ADRs record past decisions. They do not define current behavior or design policy.

- For current behavior, read `spec/` and `docs/reference/`. For design constraints, read `docs/design/`. For undecided work, read `docs/planning/`.
- Continue only if the user asked for an ADR, or you need the reason for a specific decision or the alternatives examined when reconsidering a design.
- Do not use an ADR alone to justify keeping compatibility, restoring something that was removed, or raising a review finding. Protecting current contracts and the approved change scope still applies.
- If a needed rule exists only in an ADR, report that gap. Do not silently follow it as policy.

## Before writing one

- Put the resulting contract or constraint in its owning document first. Use the ADR for background, alternatives, and trade-offs that the owning document does not carry.
- Keep undecided proposals in an issue or `docs/planning/`.
- Start from [the template](../../../docs/adr/TEMPLATE.md). Do not add a status field.
- If the decision changes an earlier one, link both ways as the guide describes, and leave the earlier text as it was.
