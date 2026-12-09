---
type: brief
status: archived
owner: Repository owner
summary: Phase 1 core - teams whose shape is a score, durable mail acknowledged only by completed turns, between the Human and started workers of pi, Claude Code and Codex.
feature: FEAT-002
review: FAIL by Codex (GPT-6, fifth independent review) at b0cfbbe; findings fixed in 0996186, not reviewed again; accepted by the owner on 2026-12-03
---

# FEAT-002 — Conversation

## Decisions

Decided by the owner on 2026-12-03.

1. **A started worker's permission prompts are refused by default**, recorded, and the agent
   carries on; a role in a score may choose `allow` instead. Claude Code and Codex deny only what
   would have prompted. pi never asks, so a refusing pi worker is started with pi's own
   read-only tool set (`--tools read,grep,find,ls` plus Descant's tools) and no other extension,
   which pi documents as allowing no file modification; it stays read-only unless its role
   chooses `allow`. Answering prompts
   from the terminal stays in Phase 3 (REQ-026).
2. **The design's proposals D-002 to D-008 are in force**, with two changes to D-001: the wire
   schema is generated from the Rust types (D-007), and D-001's fifth early check, the
   in-process sandbox, waits for Phase 4 planning
   ([design](design.md#changes-to-d-001-which-is-in-force)).
3. **In Phase 1 a credential identifies; it does not contain.** Every worker runs as the Human's
   user, so a worker that reads another participant's credential file with its shell can act as
   that participant through Descant. This is accepted as the product's non-goal for level `none`
   and is stated where workers are started. The remedies, the `sandbox` level (REQ-029) and
   separate credentials (REQ-030, the product's question Q-008), stay in Phase 4, and that
   question stays open.

4. **The shape of the four shipped scores** (roles, routes, start rights, limits), which the
   product names but does not define, is the table in
   [Shipped scores](design.md#shipped-scores); AC-007 tests against it.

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
| AC-003 | REQ-005 | For each agent, a worker asked to start a sub-agent by the agent's own means starts none (no sub-agent event in its stream), and its reported tool list has no sub-agent tool; when one is present (forced in a test), `health` names the agent, exits non-zero and prints the fix. |
| AC-004 | REQ-043 | `health` names the daemon's state, each agent with its version and whether it is tested, untested or breaking, and each team; it exits non-zero and prints a fix when any of them is broken. |
| AC-005 | REQ-006 | For the same score and role, the Descant tools each agent reports have the same names after the agent's own prefix, the same parameters, and return the same refusal codes. |
| AC-006 | REQ-007, REQ-011 | A four-role score that ships in no release founds a team; a message and a start outside its routes are refused with the same code from the CLI and from a worker of each agent, and each refusal appears in the team's record. |
| AC-007 | REQ-008 | `slp`, `lead-peer`, `council` and `advisor` each found a team with one command; for each, every ordered pair of roles is tried for messaging and for starting, each outcome matches the design's table for that score, and a start beyond each limit it sets is refused with `limit_reached`. |
| AC-008 | REQ-010 | A score with an undefined role in a route, an unknown key and an unreachable role yields three findings, each with its line and the valid alternatives; a score with a work-rules key yields a finding naming it. |
| AC-009 | REQ-012 | Mail sent to a stopped worker is delivered when it is started again; a send repeated five times with one client identifier yields one mail; the same identifier with another body or recipient is refused. |
| AC-010 | REQ-013, G-003 | For each agent's worker, a turn ended by an interrupt before any output, during output, during a tool call, by the process being killed, and by the daemon being killed leaves its batch unacknowledged and marked redelivered at the next offer, as does a turn the agent reports failed or cancelled; across the fault matrix no mail is acknowledged without its completed turn and none disappears. |
| AC-011 | REQ-014, REQ-036 | In the operating envelope (10 open teams, 30 live workers), with a worker that has stopped reading its input, a send returns within 100 ms at the 95th percentile over 1,000 sends. |
| AC-012 | REQ-024 | For each fault in the matrix as it applies to workers, the waiting view names the mail or worker, the reason and the party who must act within 60 seconds. |
| AC-013 | REQ-027, REQ-040 | With no network available to the daemon's process tree, AC-001, AC-006 and AC-007 from the CLI, AC-008, AC-009's repeated send, AC-016 and AC-018 complete. |
| AC-014 | REQ-028 | `start`, `status` and the terminal view show each worker's isolation level, and `start` states in plain words that level `none` does not prevent writes anywhere the Human can write. |
| AC-015 | REQ-031 | During AC-002 and AC-006 the terminal view shows, without any other command: each team; each participant with role, agent, isolation level and state; each open mail and the latest 50 per team, with sender, recipient, state (recorded, offered, acknowledged) and the redelivered mark, and older mail by paging; each refusal with its code. |
| AC-016 | REQ-039 | The state directory, database, socket and every credential file are readable by the owning user only; no credential appears in any process's arguments; no worker is given the Human's credential; no mail body or credential appears in any log after the whole suite runs. |
| AC-017 | REQ-042 | State written at schema version 1 migrates on first start after a backup to a test-only version 2; the downgrade notice is shown before migrating; a database newer than the binary is refused. No earlier release exists, so this proves the mechanism, not a real upgrade. |
| AC-018 | REQ-038 | With the daemon stopped, a send from the CLI is refused as unreachable and a worker's tool call returns `daemon_unreachable`; after restart no such mail exists. |
| AC-019 | REQ-041 | For each agent, a version listed as breaking is refused at worker start with the reason, and an untested newer version starts with a warning. |
| AC-020 | REQ-044 | On a clean Linux x64, Linux arm64 and macOS arm64 machine with no Rust toolchain and no Node, one command installs Descant. |
| AC-021 | REQ-036, REQ-037 | In the operating envelope, with 100,000 recorded mails and the open items of AC-012, `status` and the waiting view render within 500 ms, and a restarted daemon answers within 10 seconds. |

| AC-022 | REQ-008, REQ-009 | "Run a conversation-only team" from a directory that is not a repository: the Human founds a `council` team from the CLI as chair, starts three members on three different agents, and sends them the decision; each member sends the chair its view and answers another member's conflicting view. No tool, view or message mentions assignments, leases or working copies, and afterwards the store holds no assignment or lease and no working copy was created. |
| AC-024 | REQ-011 | For each agent, a worker whose role refuses permissions is asked to create a file: no file appears, the refusal is in the team's record, and its turn completes; the same with a role that chooses `allow` creates the file. |
| AC-025 | REQ-005, REQ-039 | With a sentinel hook, MCP server and extension in each agent's user configuration and a sentinel hook in the working repository's project configuration, a turn of each agent's worker runs none of them, and every configuration file is unchanged afterwards. An agent's own state, which any run of the agent writes into a file it shares with configuration, may change; every key the Human had there keeps its value (owner, 2026-12-07: Claude Code's `.claude.json`; Codex's `config.toml`, where a thread started with a sandbox other than read-only adds `[projects."<directory>"] trust_level = "trusted"` for its directory, observed in 0.163.0 whichever way the sandbox is given). |
| AC-023 | REQ-010 | "Write a custom score", as far as Phase 1 reaches: the Human copies a shipped score and adds a `reviewer` role that may receive mail from the writing roles and may not message the outside; `score check` names a route to an undefined role with its line; after the fix the team founds and runs with no change to Descant. The journey's candidates and acceptance are work rules and wait for Phase 2. |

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
