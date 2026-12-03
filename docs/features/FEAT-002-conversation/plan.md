---
type: plan
status: draft
owner: Repository owner
summary: Phase 1 in eighteen work packages, ordered so a Claude Code worker answers mail end to end by the ninth, with a spike before any attended-session work.
feature: FEAT-002
---

# FEAT-002 — Conversation — Plan

[Brief](brief.md) · [Design](design.md). WP-001 to WP-009 build the thinnest slice that runs
end to end: the Human sends mail to a started Claude Code worker, which answers through its
tools, and each mail is acknowledged only by its completed turn. WP-010, the spike, can run in
parallel with them; no attended-session work starts before it.

## Scope locked

**Delivers:** AC-001 to AC-022 of the brief, and D-001's early checks 1 to 4: check 1 closes in
the Codex package, the second agent supervised; check 2 in the mail package; check 3 in the
release package; check 4 in the pi package.

**Does not deliver:** D-001's fifth early check, the sandbox (Phase 4); anything in the brief's
Out list; any agent path the spike does not confirm, which becomes a change to this plan.

## Work packages

### WP-001 — Workspace and the verify command

- outcome: `cargo xtask verify` runs format, clippy with the design's lints, the tests, and a dependency-direction check that fails when a crate depends against the design's arrows
- acceptance: a fixture crate that depends against the arrows makes the check fail; the workspace of empty crates passes
- reads: design.md#workspace, design.md#functional-core-imperative-shell, design.md#verification
- depends: none
- risk: none

### WP-002 — Mail lifecycle and its store

- outcome: mail is recorded, offered as a batch bound to an open turn, acknowledged only through a completed turn of that turn, or returned to pending with the redelivered mark, persisted in SQLite and consistent after a kill at any step
- acceptance: AC-002 driven directly against the store; AC-010's repeated send; the lifecycle property tests; a compile-fail test showing no public path makes an acknowledged mail without `CompletedTurn`
- reads: design.md#mail-lifecycle, design.md#the-turn-proof, design.md#data-model-and-migration, design.md#security
- depends: WP-001
- risk: schema

### WP-003 — State upgrade safety

- outcome: a binary that meets an older database backs it up, shows the downgrade notice and migrates in one transaction, and refuses a newer database before opening it
- acceptance: AC-018, on a fixture database at version 1 and a test-only version 2 migration
- reads: design.md#data-model-and-migration
- depends: WP-002
- risk: data

### WP-004 — Daemon and control channel

- outcome: the daemon serves the control channel on its socket, starts only through `daemon start` or `team found`, refuses a second instance and wider permissions, and every client fails open with `daemon_unreachable` when it is down
- acceptance: AC-017 for the directory, database and socket; AC-021's CLI part; the generated-schema check; a client with another protocol version is refused and `health` names the mismatch
- reads: design.md#one-binary-several-roles, design.md#contracts, design.md#security
- depends: WP-002
- risk: contract

### WP-005 — Score format, check and shipped scores

- outcome: `descant score check` reports every finding of a score file with its line and the valid alternatives, and the four shipped scores pass it
- acceptance: AC-009; the four files under `scores/` check clean
- reads: design.md#scores, design.md#contracts
- depends: WP-001
- risk: contract

### WP-006 — Identity and enforcement

- outcome: every control call is resolved to a participant from its credential and decided by `domain::authorize`; the Human founds a team from a score and holds a credential file; registration with the registration key works; refusals carry stable codes and are written to the team record with the reply
- acceptance: AC-008 and AC-007 driven from the CLI as the Human; a call without a valid credential gets `not_registered`; registration without the key fails; a protocol method without an `Action` does not compile
- reads: design.md#participants-and-credentials, design.md#enforcement, design.md#agent-tools, design.md#decisions-needed-from-the-owner
- depends: WP-004, WP-005
- risk: auth

### WP-007 — Process supervision

- outcome: `supervisor` starts a program in its own process group, writes to its input with a bounded wait, records its pid with its start time, kills the group only after that identity check, reaps it, and reports an orphan found after a daemon kill
- acceptance: tests with a stand-in program that reads slowly, ignores input, forks children and exits mid-write: the bounded write times out, the whole group dies, a reused pid is never killed, an orphan is found and killed
- reads: design.md#workers, ../../decisions/D-001-kernel-implementation-language.md#early-checks
- depends: WP-001
- risk: integration

### WP-008 — Claude Code worker

- outcome: the daemon starts a Claude Code worker for a role, with the agent and model from the Human's configuration and the role's permission behaviour, delivers pending mail as one batch, and settles the batch on the turn's end as the research note maps it
- acceptance: AC-011 and AC-012 for a Claude Code worker; AC-010's delivery after restart; the transcript tests for Claude Code
- reads: design.md#delivery, design.md#workers, design.md#mail-lifecycle, ../../research/turn-events-claude-code.md
- depends: WP-006, WP-007
- risk: integration

### WP-009 — Agent tools over MCP

- outcome: `descant mcp` gives an agent the tools `team`, `send` and `start`, each call authorized as its participant; a Claude Code worker answers the Human's mail through them
- acceptance: the Human sends mail to a started Claude Code worker and receives its answer, both acknowledged only by completed turns; AC-007's refusals returned to a Claude Code worker with the same codes as the CLI
- reads: design.md#agent-tools, design.md#participants-and-credentials, design.md#enforcement
- depends: WP-008
- risk: auth

### WP-010 — Spike: attended sessions and agent wiring

- outcome: a research note records, for each agent, met or not met for each of the design's six spike conditions, with what was observed and the agent version
- acceptance: the note covers all six conditions for every agent they name, and the design is updated with each agent's confirmed paths and limits
- reads: design.md#spike-attended-sessions-and-agent-wiring, ../../research/turn-events-claude-code.md, ../../research/turn-events-codex.md, ../../research/turn-events-pi.md
- depends: none
- risk: none

### WP-011 — Setup and removal, with Claude Code's entries

- outcome: `descant setup` lists every change it would make, makes it only when confirmed and backs each file up once; `descant remove` takes out exactly what setup added; Claude Code's hooks, MCP entry and registration key are the first entries
- acceptance: AC-004 for Claude Code; AC-015's setup text
- reads: design.md#contracts, design.md#participants-and-credentials, design.md#security
- depends: WP-006, WP-010
- risk: data

### WP-012 — Attended Claude Code session

- outcome: an ordinary Claude Code session registers through its hooks, founds or joins a team, takes mail by the paths the spike confirmed, and its mail is settled by `Stop` with its `prompt_id` or ended unfinished by a new `prompt_id`
- acceptance: AC-001; AC-011 and AC-021 for attended Claude Code
- reads: design.md#delivery, design.md#participants-and-credentials, design.md#mail-lifecycle, the spike note
- depends: WP-009, WP-011
- risk: integration

### WP-013 — Codex, as worker and as attended session

- outcome: Codex takes part both ways, a worker over `app-server` and an attended session through its hooks, with setup's Codex entries, and its mail settled only by its completed turn
- acceptance: AC-005, AC-007 and AC-011 for Codex in both modes; AC-004 and AC-021 for Codex; the Codex part of AC-003; D-001 early check 1 with two agents supervised
- reads: design.md#delivery, design.md#workers, ../../research/turn-events-codex.md, the spike note
- depends: WP-009, WP-011
- risk: integration

### WP-014 — pi, as worker and as attended session, with its extension

- outcome: pi takes part both ways through a TypeScript extension built on types generated from the committed schema, which attaches a run id so `agent_settled` settles exactly the batch that run carried, and applies the role's permission behaviour
- acceptance: AC-005, AC-007 and AC-011 for pi in both modes; AC-004 and AC-021 for pi; the pi part of AC-003; the extension fails to build when the schema changes without regenerating its types (D-001 early check 4)
- reads: design.md#delivery, design.md#workers, design.md#contracts, ../../research/turn-events-pi.md, the spike note
- depends: WP-009, WP-011
- risk: contract

### WP-015 — Agent version policy

- outcome: each agent module carries its tested versions; an untested newer version starts with a warning and a version listed as breaking is refused with the reason, at worker start and in `health`
- acceptance: AC-020; AC-005's health check for each agent
- reads: design.md#risks, design.md#workers
- depends: WP-008, WP-013, WP-014
- risk: none

### WP-016 — Waiting view and terminal surface

- outcome: `descant status` and `descant view` show teams, participants with their isolation level, mail with its state and redelivered mark, refusals, and every waiting item with its reason and acting party, including permission prompts reported by attended sessions
- acceptance: AC-013; AC-015's views; AC-016; AC-022
- reads: design.md#waiting-view, design.md#one-binary-several-roles
- depends: WP-012, WP-013, WP-014
- risk: none

### WP-017 — Release artifacts and installer

- outcome: a tagged build produces archives for Linux x64, Linux arm64 and macOS arm64 with the pi extension embedded, and a shell installer that installs them with one command
- acceptance: AC-019 on clean Linux containers and a clean macOS account; nothing is published by this package beyond a draft release
- reads: design.md#decisions-needed-from-the-owner, ../../decisions/D-001-kernel-implementation-language.md#early-checks
- depends: WP-004, WP-014
- risk: integration

### WP-018 — Phase 1 exit suite

- outcome: one command runs every acceptance criterion of the brief that a script can drive, against the real agents, and records its output under `docs/research/`
- acceptance: AC-002 to AC-018 and AC-020 to AC-022 pass in one recorded run; AC-001, AC-003's attended part and AC-019 are run by hand and recorded in the same note
- reads: brief.md#acceptance, ../../product/prd.md#fault-matrix, design.md#verification
- depends: WP-003, WP-015, WP-016, WP-017
- risk: none

## Risks

Delivery risks only; the design carries the technical ones.

| ID | Risk | Response |
|---|---|---|
| RISK-101 | Agent packages call model providers and cost money and time on every run | agent tests are behind a flag and use each agent's cheapest model; unit tests run on recorded transcripts |
| RISK-102 | The spike rules out waking for an agent | the owner decides through a change (brief decision 2); the packages before the attended ones do not depend on it |
