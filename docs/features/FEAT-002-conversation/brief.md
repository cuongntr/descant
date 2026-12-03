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
   - (a) **Refuse**: the prompt is denied at once, the refusal is recorded, the agent carries on.
     A worker can then only do what its agent allows without asking.
   - (b) **Allow**: nothing is asked. Honest at isolation level `none`, where the worker already
     has the Human's rights, and the most useful; nothing stops a destructive command.
   - (c) **Hold**: the prompt waits in the waiting view and a terminal command answers it. Pulls
     part of REQ-026 into Phase 1.

   The three agents differ: Claude Code and Codex ask, so Descant can refuse or allow; pi never
   asks, so (a) means Descant's own pi extension blocks the shell and file-writing tools. The
   design's [Workers section](design.md#workers) gives each agent's mechanism. Recommended:
   **(a) by default, with a role in a score able to choose (b)**. Attended sessions are
   unaffected: the Human answers prompts in their own session.
2. **Waking an idle attended session.** The product's "Start a first team" journey says replies
   wake the Human's session, and its exit is in Phase 1. Phase 0 did not show how to start a turn
   from outside in an attended session of any agent. The design runs a one-day spike first.
   - (a) Keep waking in Phase 1 for every agent; if the spike finds no way for an agent, the owner
     amends the journey for that agent through a change to the product PRD.
   - (b) Take waking out of Phase 1 now and deliver to attended sessions at turn boundaries only.

   Recommended: **(a)**. It keeps the product's promise unless the evidence rules it out.
3. **Accept the design's proposals** ([design.md](design.md), its own list).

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
- Any graphical surface, any network listener, Windows.

## Acceptance

Each criterion proves a product requirement in a named scenario. The fault matrix is the
[product's](../../product/prd.md#fault-matrix).

| ID | Proves | Check |
|---|---|---|
| AC-001 | REQ-001, G-001 | On a machine with no Paseo, a person typing in an attended Claude Code session completes "Start a first team" with the `lead-peer` score, including a worker's reply reaching that session; no command mentions a missing product. |
| AC-002 | REQ-002, REQ-037 | The daemon is killed with SIGKILL at each step of send, deliver and acknowledge; after restart, teams, participants and mail are reported as before, no mail is newly acknowledged, and the daemon answers within 10 seconds. |
| AC-003 | REQ-003 | One team with a pi, a Claude Code and a Codex member exchanges mail in both directions, once with each as a started worker and once with each as an attended session typed into through a terminal. |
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
| AC-014 | REQ-027, REQ-040 | With network access denied to the daemon, these complete: AC-002, AC-004's dry run, AC-007 and AC-008 driven from the CLI, AC-009, AC-010's repeated send, AC-017 and AC-021; and the daemon makes no connection attempt during the AC-003 run. |
| AC-015 | REQ-028 | Every view of a worker shows its isolation level; setup states in plain words that level `none` does not prevent writes anywhere the Human can write. |
| AC-016 | REQ-031 | During AC-001, AC-003 and AC-007 the terminal view shows, without any other command: each team; each participant with role, agent, worker or attended, isolation level and state; each mail with sender, recipient, state (recorded, offered, acknowledged) and the redelivered mark; each refusal with its code. |
| AC-017 | REQ-039 | The state directory, the database and the control socket are readable by the owning user only; no mail body or credential appears in any log after the whole suite runs. |
| AC-018 | REQ-042 | State written at schema version 1 migrates on first start after a backup to a test-only version 2; the downgrade notice is shown before migrating; a database newer than the binary is refused. No earlier release exists, so this proves the mechanism, not a real upgrade. |
| AC-019 | REQ-044 | On a clean Linux x64, Linux arm64 and macOS arm64 machine with no Rust toolchain and no Node, one command installs Descant. |
| AC-020 | REQ-041 | For each agent, a version listed as breaking is refused with the reason, and an untested newer version starts with a warning. |
| AC-021 | REQ-038 | With the daemon stopped, an attended session of each agent keeps working; its tool call reports the team unreachable; a send from the CLI is refused; after restart no such mail exists. |
| AC-022 | REQ-036 | With 100,000 recorded mails and the open items of AC-013, `status` and the waiting view render within 500 ms. |

## What must keep working

The Human's own coding-agent configuration outside what setup lists, and their own sessions
when the daemon is down (REQ-038).

## Route

- Triggers: adds components and dependencies (the whole product); changes contracts others
  consume (score files, agent tools, the control channel, the agents' configuration files);
  touches a trust boundary (who may message or start whom; per-participant credentials);
  persists data with a schema; spans two stacks (Rust and TypeScript).
- Documents: this brief, [design.md](design.md), [plan.md](plan.md); one spike on attended
  sessions and agent wiring, defined in the design.
- Skipped: none.
