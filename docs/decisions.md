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

| ID | Proposal | Waiting on | Detail |
|---|---|---|---|
| D-002 | A Cargo workspace with a pure `domain` crate (no I/O, async or clock) and a Tokio shell; crate dependencies point one way, enforced by a check | acceptance of the FEAT-002 design | [design](features/FEAT-002-conversation/design.md#decisions-needed-from-the-owner) |
| D-003 | One SQLite file per user, WAL, one writer task, forward-only embedded migrations with a backup before each | acceptance of the FEAT-002 design | [design](features/FEAT-002-conversation/design.md#data-model-and-migration) |
| D-004 | Control channel: JSON-RPC 2.0, one object per line, over a per-user Unix socket (0600), with a per-participant credential on every call | acceptance of the FEAT-002 design | [design](features/FEAT-002-conversation/design.md#contracts) |
| D-005 | One MCP server (`descant mcp`) gives every coding agent the same tools; each agent's hooks or extension carry only turn events and delivery | acceptance of the FEAT-002 design | [design](features/FEAT-002-conversation/design.md#delivery) |
| D-006 | Score files are TOML with a required `descant_score = 1` version key | acceptance of the FEAT-002 design | [design](features/FEAT-002-conversation/design.md#scores) |
| D-007 | Wire types are written in Rust; a JSON Schema generated from them is committed and TypeScript types are generated from it | acceptance of the FEAT-002 design | [design](features/FEAT-002-conversation/design.md#decisions-needed-from-the-owner) |
| D-008 | Install from per-platform archives on the repository's GitHub releases with a shell installer, both built by `cargo-dist`; the pi extension is compiled and embedded in the binary | acceptance of the FEAT-002 design | [design](features/FEAT-002-conversation/design.md#structural-proposals) |
