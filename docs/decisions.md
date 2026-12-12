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
| D-001 | Rust for the kernel, TypeScript for the in-agent adapters, one committed wire schema generated from the Rust types and generating the TypeScript types | compiler-checked state machines and an in-process sandbox, the two things Descant must do better than existing tools; the owner chooses Rust for the long term | [long form](decisions/D-001-kernel-implementation-language.md) |
| D-002 | A Cargo workspace with a pure `domain` crate (no I/O, async or clock) and a Tokio shell; crate dependencies point one way, enforced by a check | rules testable without processes or clocks, and a structure that stays legible as it grows | [FEAT-002 design](features/FEAT-002-conversation/design.md#structural-proposals) |
| D-003 | One SQLite file per user, WAL, one writer task, forward-only embedded migrations with a backup before each | transactions and crash safety with no server, and SQL for the waiting view and status | [FEAT-002 design](features/FEAT-002-conversation/design.md#data-model-and-migration) |
| D-004 | Control channel: JSON-RPC 2.0, one object per line, over a per-user Unix socket (0600), with, on every call, a participant's credential or, for an attended session, the registration key and the session's agent id or, for Claude Code's MCP server, its parent process | local only (REQ-039), simple for Rust and TypeScript clients alike | [FEAT-002 design](features/FEAT-002-conversation/design.md#contracts); the attended case, [FEAT-003 design](features/FEAT-003-attended-sessions/design.md#decisions) |
| D-005 | The agent tools are defined once in `protocol`; `descant mcp` serves them to Claude Code and Codex and Descant's pi extension registers them in pi | one definition keeps the tools identical across agents (REQ-006) without loading the Human's pi extensions into workers | [FEAT-002 design](features/FEAT-002-conversation/design.md#structural-proposals) |
| D-006 | Score files are TOML with a required `descant_score = 1` version key | comments, clear errors with line numbers, familiar to Rust users | [FEAT-002 design](features/FEAT-002-conversation/design.md#scores) |
| D-007 | Wire types are written in Rust; a JSON Schema generated from them is committed and TypeScript types are generated from it | the Rust types stay the readable source; TypeScript cannot drift from them | [FEAT-002 design](features/FEAT-002-conversation/design.md#structural-proposals) |
| D-008 | Install from per-platform archives on the repository's GitHub releases with a shell installer, both built by `cargo-dist`; the pi extension is compiled and embedded in the binary | one-command install with no Rust toolchain and no Node (REQ-044) | [FEAT-002 design](features/FEAT-002-conversation/design.md#structural-proposals) |
| D-009 | An attended session takes the Human's seat in the one team it attends; one session attends a team at a time, the newest taking the place of an older one | the Human keeps one participant per team, mail to the Human is acknowledged by the session's turns, and scores need no role for sessions | [FEAT-003 design](features/FEAT-003-attended-sessions/design.md#decisions) |
| D-010 | An attended session is identified by a registration key in the state directory and the session id its agent gives Descant's hooks, server or extension (for Claude Code's MCP server, its parent process) | the model never chooses the identity, and the Human's credential is not given to sessions | [FEAT-003 design](features/FEAT-003-attended-sessions/design.md#decisions) |
| D-011 | A writer works in a clone of the team's repository made with `git clone --shared --separate-git-dir`, its Git directory in Descant's state directory, one per worker of a writing role, started in it; each candidate is fetched into the team's repository under `refs/descant/` | Codex's sandbox keeps every `.git` directory read-only, so it cannot commit in a `git worktree`; a worker kept in its own copy keeps its conversation across dispatches | [spike](research/spike-writers-in-worktrees.md#what-follows) |
| D-012 | Git through its own `git` command, version 2.32 or later, called with fixed arguments in a crate `repo` that depends on no workspace crate and is used by `daemon` alone | REQ-017 asks for Git's own comparison; no library makes shared clones with a separate Git directory; no C or large dependency | [FEAT-004 design](features/FEAT-004-accountable-work/design.md#decisions) |
| D-013 | A repository names its verification in `.descant/verification.toml` (`command`, `timeout_minutes`), read at the assignment's base and run by Descant in a verification copy of its own per team | the verification belongs to the repository, and a candidate cannot change what verifies it | [FEAT-004 design](features/FEAT-004-accountable-work/design.md#verification) |
| D-014 | Every assignment transition is an `assignment_event` row, and the mail announcing it an ordinary `mail` row naming that event, sent by the participant that acted, written in the same transaction and delivered and acknowledged as any mail | one delivery path: the ledger and the conversation cannot disagree (principle 4, REQ-016) | [FEAT-004 design](features/FEAT-004-accountable-work/design.md#the-assignment-lifecycle) |

## Proposed

Awaiting the owner. Work must not rely on these.

| ID | Decision | Reason | Detail |
|---|---|---|---|
| D-015 | A participant's role card is added to its coding agent's own instructions, never replacing them: Claude Code's and pi's `--append-system-prompt` and Codex's `developerInstructions` for workers; for attended sessions, Descant's tool results and, where the agent shows them to its model, the MCP server's instructions | the agent keeps its own guidance on its tools; a card in the instructions stays in force for the whole conversation, unlike a first mail | [FEAT-004/CHG-001](features/FEAT-004-accountable-work/changes/CHG-001-role-cards-mail-kinds-failed-turns.md) |
