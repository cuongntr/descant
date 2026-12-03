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

None yet.

## Proposed

Awaiting the owner. Work must not rely on these.

| ID | Proposal | Waiting on | Detail |
|---|---|---|---|
| D-001 | Rust for the kernel, TypeScript for the in-agent adapters, one wire schema from which both sides' types are generated | the owner's fluency answer and a five-day validation spike | [long form](decisions/D-001-kernel-implementation-language.md) |
