---
type: brief
status: draft
owner: Repository owner
summary: Phase 1 core - teams whose shape is a score, durable mail acknowledged only by completed turns, between the Human and started workers of pi, Claude Code and Codex.
feature: FEAT-002
---

# FEAT-002 — Conversation

## Decisions needed from the owner

1. **What a started worker does when its coding agent would ask for permission, until the
   Human can answer from the terminal (REQ-026, Phase 3).**
   - (a) **Refuse**: denied at once, recorded, and the agent carries on without it.
   - (b) **Allow**: nothing is asked. Honest at isolation level `none`, where the worker already
     has the Human's rights; nothing stops a destructive command.
   - (c) **Hold**: the prompt waits in the waiting view and a terminal command answers it. Pulls
     part of REQ-026 into Phase 1.

   (a) does not mean the same on every agent. Claude Code and Codex deny only what would have
   prompted, so a worker can still read, search and use Descant's tools. pi never asks, so
   Descant's pi extension must decide what to block; it blocks `bash`, `write` and `edit`, which
   makes a pi worker read-only. Recommended: **(a) by default, with a role in a score able to
   choose (b)**; a score that wants pi workers to change files sets (b) for those roles.
2. **Accept the design's proposals D-002 to D-008, and two changes to D-001, which is in
   force:** the wire-schema sentence read as D-007 states it, and D-001's fifth early check (the
   in-process sandbox) moved from the earliest work packages to Phase 4 planning. Both are in
   [design.md](design.md#changes-to-d-001-which-is-in-force).
3. **What a credential protects in Phase 1.** Every worker runs as the Human's user, so a worker
   that uses its shell to read another participant's credential file can act as that participant
   through Descant. Scores are then enforced against what agents do through their tools, not
   against a worker deliberately working around them. That is the product's non-goal for level
   `none`; the remedies are the `sandbox` level (REQ-029) and separate credentials
   (REQ-030, the product's question Q-008), both Phase 4. Recommended: **accept for Phase 1**, state it where workers are started,
   and keep Q-008 open. The alternative is to pull separate credentials into Phase 1, which
   needs a change to the product PRD.

No work package starts before these three are decided.

## Problem

The product's first claim is that agents on different coding agents can work as one team whose
shape is a file, without any mail silently lost. Nothing exists yet. This feature delivers the
core every later phase builds on: the daemon, the store, scores, mail, the started workers of
all three agents, their tools, and the terminal view. It serves G-001, G-002, G-003 and G-008.

The breadth is the requirement's: REQ-003 needs all three agents in one team, so delivering
one agent would not meet Phase 1. The plan still reaches one agent end to end first and adds the
other two after it.

Phase 1 is this feature plus [FEAT-003](../FEAT-003-attended-sessions/brief.md), which brings the
Human's own coding-agent sessions into a team and the setup that makes that possible. Phase 1's
exit is met when both are.

## Scope

**In:** of the Phase 1 row of the [product roadmap](../../product/prd.md#10-roadmap):
requirements REQ-002, REQ-003, REQ-005 to REQ-008, REQ-010 to REQ-014, REQ-024 for mail and
workers, REQ-027, REQ-028 for level `none` and REQ-031, for the Human and started workers;
the quality requirements REQ-036 to REQ-044 as they apply to these; and the first four
[early checks](../../decisions/D-001-kernel-implementation-language.md#early-checks) in D-001.

**Out:**

- Attended sessions, setup and removal: REQ-001, REQ-004, and REQ-003, REQ-024 and REQ-038 for
  attended sessions ([FEAT-003](../FEAT-003-attended-sessions/brief.md)).
- Assignments, work rules, leases, working copies and verification (Phase 2). A score that
  declares work rules is refused by the score check in this phase, naming the key.
- Stall rules and the Human's action list (Phase 3). The waiting view shows who must act; it
  offers no actions beyond starting and stopping workers.
- The `sandbox` level, separate role credentials, and the stable external read API (Phase 4).
  The fifth early check in D-001, the sandbox, waits for Phase 4 planning.
- Any graphical surface, any network listener, Windows.

## Acceptance

Each criterion proves a product requirement in a named scenario. The fault matrix is the
[product's](../../product/prd.md#fault-matrix). "From the CLI" means the Human, through the
`descant` command.

| ID | Proves | Check |
|---|---|---|
| AC-001 | REQ-002, REQ-037 | The daemon is killed with SIGKILL after each step of send, offer and acknowledge. After restart: every send whose reply reached the sender exists; a send killed before its reply either exists or does not, and if it exists it is pending; a mail is acknowledged only if its completed turn was recorded before the kill; every turn open at the kill is ended unfinished and its batch is marked redelivered; teams and participants are as before; the daemon answers within 10 seconds. |
| AC-002 | REQ-003 | One team with a pi, a Claude Code and a Codex worker exchanges mail in both directions between every pair; each worker's mail to the Human is shown by `descant inbox`. |
| AC-003 | REQ-005 | The tool list each agent reports for its worker contains no sub-agent tool of the agent's own; when one is present (forced in a test), `health` names the agent, exits non-zero and prints the fix. |
| AC-004 | REQ-043 | `health` names the daemon's state, each agent with its version and whether it is tested, untested or breaking, and each team; it exits non-zero and prints a fix when any of them is broken. |
| AC-005 | REQ-006 | For the same score and role, the Descant tools each agent reports have the same names after the agent's own prefix, the same parameters, and return the same refusal codes. |
| AC-006 | REQ-007, REQ-011 | A four-role score that ships in no release founds a team; a message and a start outside its routes are refused with the same code from the CLI and from a worker of each agent, and each refusal appears in the team's record. |
| AC-007 | REQ-008 | `slp`, `lead-peer`, `council` and `advisor` each found a team with one command; for each, one route and one start it allows succeed, one route and one start it forbids are refused, and a start beyond a limit it sets is refused with `limit_reached`. |
| AC-008 | REQ-010 | A score with an undefined role in a route, an unknown key and an unreachable role yields three findings, each with its line and the valid alternatives; a score with a work-rules key yields a finding naming it. |
| AC-009 | REQ-012 | Mail sent to a stopped worker is delivered when it is started again; a send repeated five times with one client identifier yields one mail; the same identifier with another body or recipient is refused. |
| AC-010 | REQ-013, G-003 | For each agent's worker, a turn ended by an interrupt before any output, during output, during a tool call, by the process being killed, and by the daemon being killed leaves its batch unacknowledged and marked redelivered at the next offer; across the fault matrix no mail is acknowledged without its completed turn and none disappears. |
| AC-011 | REQ-014, REQ-036 | With a worker that has stopped reading its input, a send returns within 100 ms at the 95th percentile over 1,000 sends. |
| AC-012 | REQ-024 | For each fault in the matrix as it applies to workers, the waiting view names the mail or worker, the reason and the party who must act within 60 seconds. |
| AC-013 | REQ-027, REQ-040 | With no network available to the daemon's process tree, AC-001, AC-006 and AC-007 from the CLI, AC-008, AC-009's repeated send, AC-016 and AC-018 complete. |
| AC-014 | REQ-028 | `start`, `status` and the terminal view show each worker's isolation level, and `start` states in plain words that level `none` does not prevent writes anywhere the Human can write. |
| AC-015 | REQ-031 | During AC-002 and AC-006 the terminal view shows, without any other command: each team; each participant with role, agent, isolation level and state; each mail with sender, recipient, state (recorded, offered, acknowledged) and the redelivered mark; each refusal with its code. |
| AC-016 | REQ-039 | The state directory, database, socket and every credential file are readable by the owning user only; no credential appears in any process's arguments; no worker is given the Human's credential; no mail body or credential appears in any log after the whole suite runs. |
| AC-017 | REQ-042 | State written at schema version 1 migrates on first start after a backup to a test-only version 2; the downgrade notice is shown before migrating; a database newer than the binary is refused. No earlier release exists, so this proves the mechanism, not a real upgrade. |
| AC-018 | REQ-038 | With the daemon stopped, a send from the CLI is refused as unreachable and a worker's tool call returns `daemon_unreachable`; after restart no such mail exists. |
| AC-019 | REQ-041 | For each agent, a version listed as breaking is refused at worker start with the reason, and an untested newer version starts with a warning. |
| AC-020 | REQ-044 | On a clean Linux x64, Linux arm64 and macOS arm64 machine with no Rust toolchain and no Node, one command installs Descant. |
| AC-021 | REQ-036 | With 100,000 recorded mails and the open items of AC-012, `status` and the waiting view render within 500 ms. |

## What must keep working

The Human's own coding-agent configuration and sessions: a worker Descant starts reads none of
the hooks, MCP servers or extensions the Human configured, and changes none of them.

## Route

- Triggers: adds components and dependencies (the whole product); changes contracts others
  consume (score files, agent tools, the control channel); touches a trust boundary (who may
  message or start whom; per-participant credentials); persists data with a schema; spans two
  stacks (Rust and TypeScript).
- Documents: this brief, [design.md](design.md), [plan.md](plan.md). The spike the first draft
  called for is done: [spike-attended-sessions.md](../../research/spike-attended-sessions.md).
- Skipped: none.
