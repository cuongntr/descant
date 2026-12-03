---
type: brief
status: draft
owner: Repository owner
summary: Phase 1 of Descant - teams whose shape is a score, durable mail acknowledged only by completed turns, across pi, Claude Code and Codex, with no work ledger yet.
feature: FEAT-002
---

# FEAT-002 — Conversation

## Decisions needed from the owner

1. **What a started worker does when its coding agent would ask for permission, until the
   Human can answer from the terminal (REQ-026, Phase 3).**
   - (a) Refuse automatically, record the refusal, and let the agent carry on. Safe; a worker
     can then only do what its agent allows without asking.
   - (b) Allow everything. Honest at isolation level `none`, where the worker already has the
     Human's rights, and the most useful; but nothing stops a destructive command.
   - (c) Hold the prompt, show it in the waiting view, and add a terminal command to answer
     it. Pulls part of REQ-026 into Phase 1.

   Recommended: **(a) as the default, with a role in a score able to choose (b)**. It keeps
   Phase 1 small, and the score author decides per role where the risk is acceptable.
   Attended sessions are unaffected: the Human answers prompts in their own session.
2. **Accept the design's proposals** ([design.md](design.md), its own list of decisions).

## Problem

The product's first claim is that agents on different coding agents can work as one team whose
shape is a file, without any mail silently lost. Nothing exists yet. This feature delivers the
conversation layer that every later phase builds on: the daemon, the store, scores, mail, the
agent adapters, setup, and the terminal view. It serves G-001, G-002, G-003 and G-008.

## Scope

**In:** the Phase 1 row of the [product roadmap](../../product/prd.md#10-roadmap), that is
requirements REQ-001 to REQ-008, REQ-010 to REQ-014, REQ-024 for mail and workers,
requirement REQ-027, requirement REQ-028 for level `none` and requirement REQ-031, with the quality requirements REQ-036 to REQ-044 as they
apply to these; and the first four of the
[early checks](../../decisions/D-001-kernel-implementation-language.md#early-checks) in D-001.

**Out:**

- Assignments, work rules, leases, working copies and verification (Phase 2). A score that
  declares work rules is refused by the score check in this phase, naming the key.
- Stall rules and the Human's action list (Phase 3). The waiting view shows who must act; it
  offers no actions beyond starting and stopping workers.
- The `sandbox` level, separate role credentials, and the stable external read API (Phase 4).
  The fifth early check in D-001, the sandbox, waits for Phase 4 planning (see the design).
- Waking an *idle* attended session when mail arrives. Until the design's spike answers how,
  an attended session receives mail at its next turn boundary. A worker is always woken.
- Any graphical surface, any network listener, Windows.

## Acceptance

Each criterion proves a product requirement in a named scenario. The fault matrix is the
[product's](../../product/prd.md#fault-matrix).

| ID | Proves | Check |
|---|---|---|
| AC-001 | REQ-001, G-001 | On a machine with no Paseo, "Start a first team" completes from an attended Claude Code session with the `lead-peer` score; no command mentions a missing product. |
| AC-002 | REQ-002, REQ-037 | The daemon is killed with SIGKILL at each step of send, deliver and acknowledge; after restart, teams, participants and mail are reported as before, no mail is newly acknowledged, and the daemon answers within 10 seconds. |
| AC-003 | REQ-003 | One team with a pi, a Claude Code and a Codex member exchanges mail in both directions, once with each as a started worker and once with each as an attended session. |
| AC-004 | REQ-004 | Setup without confirmation changes no file; setup then removal leaves each touched file equal to its backup, apart from keys the agent itself rewrote, which removal lists. |
| AC-005 | REQ-005, REQ-043 | A started worker of each agent cannot start a sub-agent by the agent's own means; the health command exits non-zero and names the agent when that closure is missing. |
| AC-006 | REQ-006 | The tool names, parameters and refusal codes listed by each of the three agents for the same score and role are identical. |
| AC-007 | REQ-007, REQ-011 | A four-role score that ships in no release founds a team; a message and a start outside its routes are refused with the same code on all three agents, and both refusals appear in the team's record. |
| AC-008 | REQ-008 | `slp`, `lead-peer`, `council` and `advisor` each found a team with one command and their routes and start rights are enforced. |
| AC-009 | REQ-010 | A score with an undefined role in a route, an unknown key and an unreachable role yields three findings, each with its line and the valid alternatives; a score with a work-rules key yields a finding naming it. |
| AC-010 | REQ-012 | Mail sent to a stopped worker is delivered when it is started again; the same send repeated five times with one client identifier yields one mail. |
| AC-011 | REQ-013, G-003 | For each agent, interrupting a turn at each observable point leaves its mail unacknowledged and the next delivery marks it redelivered; across the fault matrix, no mail is acknowledged without a completed turn and none disappears. |
| AC-012 | REQ-014, REQ-036 | With a recipient whose process has stopped reading input, a send returns within 100 ms at the 95th percentile over 1,000 sends. |
| AC-013 | REQ-024 | For each fault in the matrix, the waiting view names the mail or worker, the reason and the party who must act within 60 seconds. |
| AC-014 | REQ-027, REQ-040 | With network access denied to the daemon, every Phase 1 scenario that does not itself call a model provider completes. |
| AC-015 | REQ-028 | Every view of a worker shows its isolation level; setup states in plain words that level `none` does not prevent writes anywhere the Human can write. |
| AC-016 | REQ-031 | AC-001, AC-003 and AC-007 can each be followed in the terminal view alone. |
| AC-017 | REQ-039 | The state directory, the database and the control socket are readable by the owning user only; no mail body or credential appears in any log after the whole suite runs. |
| AC-018 | REQ-042 | State written by the previous schema version migrates on first start after a backup; the downgrade notice is shown before migrating. |
| AC-019 | REQ-044, REQ-041 | On a clean Linux x64, Linux arm64 and macOS arm64 machine with no Rust toolchain, one command installs Descant; an agent version listed as breaking is refused with the reason. |

## What must keep working

The Human's own coding-agent configuration outside what setup lists, and their own sessions
when the daemon is down (REQ-038).

## Route

- Triggers: adds components and dependencies (the whole product); changes contracts others
  consume (score files, agent tools, the control channel, the agents' configuration files);
  touches a trust boundary (who may message or start whom; per-participant credentials);
  persists data with a schema; spans two stacks (Rust and TypeScript).
- Documents: this brief, [design.md](design.md), [plan.md](plan.md); one spike on waking an
  idle attended session, proposed in the design.
- Skipped: none.
