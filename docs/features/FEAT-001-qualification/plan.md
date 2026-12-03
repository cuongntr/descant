---
type: plan
status: active
owner: Repository owner
summary: Phase 0 in four independent work packages - the kernel-language spike, and the turn-event qualification of pi, Claude Code and Codex.
feature: FEAT-001
---

# FEAT-001 — Qualification — Plan

[Brief](brief.md). The four packages are independent and may run in parallel.

## Scope locked

**Delivers:** REQ-101 to REQ-104; Phase 0's exit criteria in the product PRD.

**Does not deliver:** any design, adapter or kept code; any change to the product PRD (results
that call for one are reported to the owner).

## Work packages

### WP-001 — Run the kernel-language spike

- outcome: each of D-001's five spike checks is recorded as met, not met or not reached in `docs/research/spike-kernel-language.md`, with what the reversal rule gives
- acceptance: AC-001
- reads: ../../decisions/D-001-kernel-implementation-language.md#validation-spike, ../../product/prd.md#fault-matrix
- depends: none
- risk: none

### WP-002 — Record how pi reports turn events

- outcome: `docs/research/turn-events-pi.md` records turn start, turn end, interruption and a pending permission prompt for pi as an attended session and as a started worker, with a verdict on REQ-013
- acceptance: AC-002
- reads: ../../product/prd.md#mail, ../../product/prd.md#fault-matrix
- depends: none
- risk: integration

### WP-003 — Record how Claude Code reports turn events

- outcome: `docs/research/turn-events-claude-code.md` records the same four events for Claude Code in both modes, with a verdict on REQ-013
- acceptance: AC-003
- reads: ../../product/prd.md#mail, ../../product/prd.md#fault-matrix
- depends: none
- risk: integration

### WP-004 — Record how Codex reports turn events

- outcome: `docs/research/turn-events-codex.md` records the same four events for Codex in both modes, with a verdict on REQ-013
- acceptance: AC-004
- reads: ../../product/prd.md#mail, ../../product/prd.md#fault-matrix
- depends: none
- risk: integration

## Risks

| ID | Risk | Response |
|---|---|---|
| RISK-001 | An agent's signals change in a later version, so a recorded verdict goes stale. | Each note names the exact version observed; REQ-041's tested-versions list starts from these. |
| RISK-002 | Observing an agent needs hooks or extensions in the Human's own configuration. | Back up before, list every change in the note, revert after; never observe from the Human's working sessions. |
