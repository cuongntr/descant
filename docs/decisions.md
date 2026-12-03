---
type: decisions
status: active
owner: Repository owner
summary: The decisions in force for Descant and the proposals awaiting the owner, one row each, with the reason.
---

# Decisions

Structural and direction decisions only: choices that are expensive to reverse or that
constrain later work. Local implementation choices live in the code and its commit.

Numbers are given here and nowhere else. A row is replaced, not appended to, when the
decision changes; git keeps the old one.

## In force

| ID | Decision | Reason | Detail |
|---|---|---|---|
| D-001 | Rust for the kernel, TypeScript for the in-agent adapters, one wire schema from which both sides' types are generated | compiler-checked state machines and an in-process sandbox, the two things Descant must do better than existing tools; the owner chooses Rust for the long term | [long form](decisions/D-001-kernel-implementation-language.md) |

## Proposed

Awaiting the owner. Work must not rely on these.

None.
