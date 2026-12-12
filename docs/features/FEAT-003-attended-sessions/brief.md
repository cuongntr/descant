---
type: brief
status: archived
owner: Repository owner
summary: Phase 1 completion - the Human's own pi, Claude Code and Codex sessions join a team, receive and send mail, and are woken by replies; setup and removal install what that needs.
feature: FEAT-003
review: accepted by the owner on 2026-12-09
---

# FEAT-003 — Attended sessions

## Decisions

Decided by the owner on 2026-12-09.

1. **Codex's hook trust is bypassed, not recorded.** Codex runs a hook only after it is trusted
   ([spike](../../research/spike-attended-sessions.md#codex-from-its-source)). The Human's
   attended Codex session runs with `--dangerously-bypass-hook-trust`; setup writes nothing into
   Codex's hook trust (`hooks.state`). Chosen over recording the trust through Codex's
   app-server (`hooks/list`, then `config/batchWrite`), which was recommended, and over leaving
   it to Codex's own dialog. What follows from it, for the design to settle: the flag changes how
   the Human starts Codex and lifts the trust check for every hook of that session, not only
   Descant's; setup's text says so (AC-008); a Codex session started without the flag runs none
   of Descant's hooks, and is not woken by mail.
2. **This feature is shaped now**, FEAT-002 being closed: its design builds on the
   [architecture overview](../../architecture/overview.md), not on FEAT-002's archived design.
3. **AC-006 moves to Phase 3, and AC-008 states mail's reach**
   ([CHG-001](changes/CHG-001-wake-limit-simpler-setup-early-release.md)): permission prompts of
   attended sessions in the waiting view belong to Phase 3, Attention.

## Problem

FEAT-002 lets the Human talk to started workers from the terminal. The product's first journey,
"Start a first team", starts from the Human's own coding-agent session: the Human founds a team
there, starts workers, and their replies arrive in that session and wake it. Until that works,
the first claim of goal G-001 is unmet.

## Scope

**In:** REQ-001; REQ-004; REQ-003, REQ-013 and REQ-038 for attended sessions, and REQ-024 for mail to them of pi,
Claude Code and Codex; waking an idle attended session; registering an attended session as a
participant, as the [spike](../../research/spike-attended-sessions.md) showed it can be done for
each agent; founding a team from an attended session, through a tool FEAT-002's tool set does
not have yet; setup and removal of the hooks, MCP entry, extension and registration key.

**Out:** everything FEAT-002 delivers; everything in its Out list; permission prompts of attended
sessions in the waiting view (Phase 3).

## Acceptance

| ID | Proves | Check |
|---|---|---|
| AC-001 | REQ-001, G-001 | On a machine with no Paseo, a person typing in an attended Claude Code session completes "Start a first team" with the `lead-peer` score, including a worker's reply waking that session while it is idle; no command mentions a missing product. |
| AC-010 | REQ-008, REQ-009 | "Run a conversation-only team" with the Human's attended session as the `council` chair and members on the three agents. |
| AC-011 | REQ-005 | For each agent, `health` reports whether the Human's attended session can start sub-agents by the agent's own means, naming the agent when it can. |
| AC-012 | REQ-004 | Removal without confirmation changes no file and lists exactly what it would remove. |
| AC-002 | REQ-003 | An attended session of each agent, typed into through a terminal, exchanges mail with a worker of each other agent in both directions, and is woken by mail while idle. |
| AC-003 | REQ-004 | For each agent, setup without confirmation changes no file; setup then removal leaves each touched file equal to its backup, apart from keys the agent itself rewrote, which removal lists. |
| AC-004 | REQ-013 | For each agent, an attended turn interrupted by the person (Escape, or for Claude Code the next prompt), and the session closed mid-turn, leave the mail offered in that turn unacknowledged and redelivered with the mark. |
| AC-005 | REQ-038 | With the daemon stopped, an attended session of each agent starts and completes a turn as if Descant were absent; its tool call reports the team unreachable. |
| AC-007 | REQ-011, REQ-039 | A session without the registration key cannot register; one registered session cannot act as another through the tools. |
| AC-008 | REQ-028, REQ-039 | Setup's text states in plain words that Descant runs as the Human's user, that level `none` prevents nothing, which code setup installs into each agent and where, what a credential does not protect, and that mail to the Human's session is read by it as input and can lead it to act with the Human's rights and agent configuration, also in turns a wake starts with no person present, and that Descant does not filter mail. |
| AC-009 | REQ-013 | Mail to the Human that FEAT-002 left pending is taken by the Human's attended session in a turn and acknowledged only when that turn completes. |

## Route

- Triggers: changes contracts others consume (the agents' configuration files); touches a trust
  boundary (registration); spans two stacks.
- Documents: this brief; a design and a plan, shaped now that FEAT-002 is closed. The spike
  is done.
- Skipped: none.
