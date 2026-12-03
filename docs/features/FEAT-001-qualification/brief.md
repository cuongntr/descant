---
type: brief
status: draft
owner: Repository owner
summary: Phase 0 of Descant - settle the kernel language by the D-001 spike and record how pi, Claude Code and Codex report the turn events REQ-013 depends on, before any design is written.
feature: FEAT-001
---

# FEAT-001 — Qualification

## Decisions needed from the owner

1. **Accept this brief.** It is the whole of Phase 0 in the [product PRD](../../product/prd.md#10-roadmap).
   The owner has already settled that the spike runs before any design, within five days.

## Problem

Two unknowns can change the product's structure, and nothing should be designed until both are
answered:

- **The kernel language.** D-001 proposes Rust, to be confirmed or reversed by a five-day spike.
  Every later design depends on it.
- **Whether each coding agent reports a turn's end in a way Descant can rely on.** REQ-013
  acknowledges mail only when the recipient's turn completes. If an agent cannot tell a completed
  turn from an interrupted one, G-003 cannot be met for that agent, and the PRD must move it out
  of Phase 1.

Serves G-003 directly, and every goal indirectly through D-001.

## Scope

**In:**

- The spike exactly as D-001 defines it: its five checks, its timebox and its reversal rule.
- For each of pi, Claude Code and Codex, both as an attended session and as a worker started by a
  throwaway program: how it reports turn start, turn end, an interrupted or cancelled turn, and a
  pending permission prompt.
- One research note per package under `docs/research/`, with what was observed.

**Out:**

- Any code that is kept. Spike code is thrown away; only the notes remain.
- Adapter design, the wire schema, or a choice of how Descant will listen for these signals.
- Coding agents beyond the three (PRD Q-006) and Windows (PRD Q-003).
- Changing the PRD. A result that calls for a PRD change is reported to the owner, who makes it.

## Requirements

| ID | Requirement | Acceptance |
|---|---|---|
| REQ-101 | The D-001 spike is run within its timebox and its result recorded. | AC-001: a research note records each of D-001's five checks as met, not met or not reached, with what was observed, and states what the reversal rule gives. |
| REQ-102 | How pi reports the four turn events is recorded from the real agent. | AC-002: a research note records, for each event in both modes, the signal observed, the agent version, and the steps that produced it, and states whether REQ-013 can rely on its turn-end signal. |
| REQ-103 | The same for Claude Code. | AC-003: as AC-002, for Claude Code. |
| REQ-104 | The same for Codex. | AC-004: as AC-002, for Codex. |

## What must keep working

The Human's own coding-agent configuration. Any change made to observe an agent is backed up
first, listed in the note, and reverted afterwards.

## Route

- Triggers: two structural unknowns (the kernel language; whether REQ-013 is achievable for each
  agent) whose answers decide the first design.
- Documents: this brief; a plan; one research note per package, written when it runs.
- Skipped: a design, because nothing is built to keep; a feature PRD, because the product PRD
  already holds the requirements these packages test.
