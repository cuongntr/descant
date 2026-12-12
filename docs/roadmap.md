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
| 4 | Phase 2: Accountable work (next) | G-004, G-005 | Phase 1's exit; Q-006 and Q-008 in the product PRD |
| 5 | Phase 3: Attention, including permission prompts of attended sessions in the waiting view | G-006 | Phase 2's exit |
| 6 | Phase 4: Isolation and surfaces | G-007 | Phase 3's exit; Q-003 and Q-004 in the product PRD |

Phase 1 is complete with FEAT-003: "Start a first team" begins in the Human's own coding-agent
session. Phase 2 is shaped next, once the owner answers Q-006 and Q-008.

## Unscheduled

- Record a worker's process and its agent in one transaction of the writer.
- Show, for a worker whose first start never succeeded, the agent it would run rather than the
  one it was added with.
- Scan the daemon's log for mail bodies and worker credentials in a test (INV-006).
