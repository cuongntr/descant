---
type: change
status: archived
owner: Repository owner
summary: Codex does not take a changed tool list, so its attended sessions list the work tools always, amending AC-001 for them (decision 5 (a)).
feature: FEAT-004
---

# CHG-002 — Codex sessions list the work tools always

## Decisions needed from the owner

1. **Approve AC-001's amendment for Codex sessions.** The design's decision 5 already chose
   option (a) for an agent whose sessions cannot take a changed tool list. This file records
   what that changes, as the decision requires. WP-014 waits on this approval and nothing
   before it does.
2. **Accept the answer from the worker runs.** Codex's attended runs gave no answer, because its
   models were at capacity for the whole of each run (see "Why"). Recommended: accept the
   worker answer now, since attended sessions and workers use the same MCP client. WP-014
   repeats the attended check before it builds, and if Codex then re-lists its tools, this file
   is withdrawn and AC-001 holds as written. The alternative is to block WP-014 until an
   attended run answers.

## What changes

- **AC-001**, for Codex attended sessions only:
  - A Codex attended session lists the work tools from its start, whatever team it attends.
  - In a conversation-only team, or before it attends any team, each work tool call is refused
    `work_not_allowed`.
  - A Codex session still creates no repository, working copy, assignment or lease state in a
    conversation-only team.
  - Workers of every agent, and Claude Code's and pi's sessions, are unchanged: a score without
    work rules exposes no assignment tool to them.
- **WP-014**: its acceptance already covers both cases; Codex takes the amended one.

No REQ, decision or contract other than AC-001 changes.

## Why

[The spike of WP-001](../../../research/spike-role-cards-and-provider-failures.md) answers
Q-104:

| Agent | Answer |
|---|---|
| Claude Code 2.1.341 | yes: a worker and an attended session |
| pi 1.9.0 | yes: a worker and an attended session |
| Codex 0.163.0 | **no**, in workers; its attended runs gave no answer |

- **Codex workers.** Codex never asked for `tools/list` again after
  `notifications/tools/list_changed`, within the turn or once the next turn started. The new
  tool was absent.
- **Codex attended sessions.** Three runs, with `gpt-5.6-terra` twice and `gpt-5.6-luna` once,
  ended without a model answer. The screen showed "at capacity" each time. In each, the MCP
  server got `initialize` and one `tools/list`, and nothing more.

## Effect on work

- WP-014 builds Codex sessions under the amended AC-001 and first repeats the attended check.
- No other work item changes. Nothing already built is redone.

## Approval

- Approved by: the repository owner, on 2026-12-13, as recommended, both decisions
- Decision: approved
