---
type: roadmap
status: active
owner: Repository owner
summary: The order of Descant's phases and features, and what each one waits on; scope and exit criteria are in the product PRD.
---

# Roadmap

Order and dependencies only. What each phase must achieve is in the product PRD's
[roadmap](product/prd.md#10-roadmap); whether work is done is in each feature's work items.

| Order | Phase / feature | Serves | Waits on |
|---|---|---|---|
| 1 | Phase 0: FEAT-001 Qualification (closed) | D-001 | — |
| 2 | Phase 1: FEAT-002 Conversation (closed: the daemon, workers of the three agents, scores, the CLI and the view) | G-001, G-002, G-003, G-008 | FEAT-001 |
| 3 | Phase 1: FEAT-003 Attended sessions (closed: the Human's own pi, Claude Code and Codex sessions attend teams, are woken by mail, and are set up and removed by `descant setup`) | G-001 | FEAT-002 |
| 4 | Phase 2: FEAT-004 Accountable work (closed: assignments, writers in copies of their own under leases, verification and acceptance, role cards, mail kinds, held workers) | G-004, G-005 | Phase 1's exit |
| 5 | Phase 3: Attention, including permission prompts of attended sessions in the waiting view | G-006 | Phase 2's exit |
| 6 | Phase 4: Isolation and surfaces | G-007 | Phase 3's exit; Q-003, Q-004 and Q-006 in the product PRD |

Phases 1 and 2 are complete; the last exit suite, covering FEAT-002 to FEAT-004 with the real
agents, passed on Linux ([record](research/exit-suite-feat-004-2026-12-14.md)). Phase 3 is shaped
after the owner has run the real Codex writer test on macOS (a known gap of the
[architecture](architecture/overview.md#known-gaps)): if it fails there, a Codex writer on macOS
needs `permissions = "allow"`, and `start` says so.

## Unscheduled

- Close the [known gaps](architecture/overview.md#known-gaps) of the architecture.
- Scan the daemon's log for mail bodies and worker credentials in a test (INV-006).
