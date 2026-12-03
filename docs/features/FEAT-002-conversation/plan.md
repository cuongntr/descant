---
type: plan
status: draft
owner: Repository owner
summary: Phase 1 in fifteen work packages, ordered so a Claude Code worker answers mail end to end by the seventh.
feature: FEAT-002
---

# FEAT-002 — Conversation — Plan

[Brief](brief.md) · [Design](design.md). WP-001 to WP-007 build the thinnest slice that runs
end to end: the Human sends mail to a started Claude Code worker, which answers through its
tools, and the mail is acknowledged only by the completed turn. Everything after widens it.

## Scope locked

**Delivers:** AC-001 to AC-019 of the brief; the first four early checks of D-001.

**Does not deliver:** waking an idle attended session (it follows the design's spike, as a
change to this plan); the fifth early check, the sandbox (Phase 4); anything in the brief's Out
list.

## Work packages

### WP-001 — Workspace and the verify command

- outcome: `cargo xtask verify` runs format, clippy with warnings as errors, the tests, and a dependency-direction check that fails when a crate depends against the arrows in the design
- acceptance: a deliberate wrong-direction dependency added in a test fixture makes the check fail; the empty workspace passes
- reads: design.md#workspace, design.md#functional-core-imperative-shell, ../../decisions/D-001-kernel-implementation-language.md
- depends: none
- risk: none

### WP-002 — Mail lifecycle and its store

- outcome: mail can be recorded, offered in a batch bound to a turn, acknowledged only through `CompletedTurn`, or returned to pending and marked redelivered, all persisted in SQLite and consistent after a kill at any step
- acceptance: AC-002 for send, offer and acknowledge driven directly against the store; AC-010's idempotent send; a compile-fail test showing an acknowledged mail cannot be produced without `CompletedTurn`
- reads: design.md#mail-lifecycle-and-the-turn-proof, design.md#data-model-and-migration, design.md#security
- depends: WP-001
- risk: schema

### WP-003 — Daemon and control channel

- outcome: `descant daemon` serves the control channel on its socket, is started on demand by any subcommand, refuses a second instance and a socket or state directory with wider permissions, and `descant health` reports it
- acceptance: AC-017 for the directory, database and socket; the generated schema check passes; a client with a different protocol version is refused and `health` names the mismatch
- reads: design.md#one-binary-several-roles, design.md#contracts, design.md#security
- depends: WP-002
- risk: contract

### WP-004 — Score format, check and shipped scores

- outcome: `descant score check` reports every finding of a score file with its line and the valid alternatives, and the four shipped scores pass it
- acceptance: AC-009; the four files under `scores/` check clean
- reads: design.md#scores, design.md#contracts
- depends: WP-001
- risk: contract

### WP-005 — Teams, enforcement and the team record

- outcome: the Human founds a team from a score through the CLI, and every request is authorized by `domain::authorize`, with refusals carrying a stable code and written to the team's record in the reply's transaction
- acceptance: AC-007 and AC-008 for the routes and start rights, exercised from the CLI as the Human; a protocol method without an `Action` does not compile
- reads: design.md#enforcement, design.md#participants-and-credentials, design.md#scores
- depends: WP-003, WP-004
- risk: auth

### WP-006 — Worker supervision with a Claude Code worker

- outcome: the daemon starts a Claude Code worker in its own process group, delivers pending mail as one batch, acknowledges it on the completed turn and returns it on any other end, and kills the group only after its identity check
- acceptance: AC-011 and AC-012 for Claude Code as a worker; AC-005 for Claude Code; a recorded worker found alive after a daemon kill is killed on restart and its turn returned
- reads: design.md#workers, design.md#delivery, design.md#mail-lifecycle-and-the-turn-proof, ../../research/turn-events-claude-code.md
- depends: WP-005
- risk: integration

### WP-007 — Agent tools over MCP

- outcome: `descant mcp` gives a coding agent the tools to see its team, send mail and start a worker its role may start, each call authorized as its participant; a Claude Code worker answers the Human's mail through them
- acceptance: the Human sends mail to a started Claude Code worker and receives its answer, with both mails acknowledged only by completed turns; a refused send returns its refusal code to the agent
- reads: design.md#participants-and-credentials, design.md#contracts, design.md#enforcement
- depends: WP-006
- risk: contract

### WP-008 — Attended Claude Code session

- outcome: an ordinary Claude Code session joins or founds a team through its hooks and tools, takes pending mail at its turn boundaries, and its mail is acknowledged on `Stop` with the matching `prompt_id`; a pending permission prompt shows as waiting on the Human
- acceptance: AC-001; AC-011 for attended Claude Code
- reads: design.md#delivery, design.md#participants-and-credentials, ../../research/turn-events-claude-code.md
- depends: WP-007
- risk: integration

### WP-009 — Codex, as worker and as attended session

- outcome: Codex takes part both ways: a worker over `app-server` and an attended session through its hooks, with mail acknowledged only on its completed turn
- acceptance: AC-005 and AC-011 for Codex, both modes; the Codex part of AC-003
- reads: design.md#delivery, design.md#workers, ../../research/turn-events-codex.md
- depends: WP-007
- risk: integration

### WP-010 — pi, as worker and as attended session, with its extension

- outcome: pi takes part both ways through a TypeScript extension built on types generated from the committed schema, attaching a run id so `agent_settled` acknowledges exactly the batch that run carried
- acceptance: AC-005 and AC-011 for pi, both modes; the pi part of AC-003; the extension fails to build when the schema changes without regenerating its types
- reads: design.md#delivery, design.md#contracts, ../../research/turn-events-pi.md, ../../decisions/D-001-kernel-implementation-language.md#early-checks
- depends: WP-007
- risk: contract

### WP-011 — Setup and removal

- outcome: `descant setup` lists every change it would make to each detected agent's configuration and makes it only when confirmed, backing each file up once; `descant remove` takes out exactly what setup added
- acceptance: AC-004; AC-015's setup text; AC-006 across the three agents once installed by setup
- reads: design.md#contracts, design.md#security, design.md#workers
- depends: WP-008, WP-009, WP-010
- risk: data

### WP-012 — Waiting view and terminal surface

- outcome: `descant status` and the live terminal view show teams, participants with their isolation level, mail, and every waiting item with its reason and acting party
- acceptance: AC-013; AC-015's views; AC-016
- reads: design.md#waiting-view, design.md#one-binary-several-roles
- depends: WP-006
- risk: none

### WP-013 — State upgrade safety

- outcome: a binary meeting a database of an older schema backs it up, shows the downgrade notice and migrates in one transaction; a newer database is refused before opening
- acceptance: AC-018, using a fixture database written at schema version 1 and a test-only version 2 migration
- reads: design.md#data-model-and-migration
- depends: WP-002
- risk: data

### WP-014 — Install and release artifacts

- outcome: tagged builds produce binaries for Linux x64, Linux arm64 and macOS arm64 that install with one command on a machine with no Rust toolchain, and the daemon refuses an agent version listed as breaking
- acceptance: AC-019, on clean containers for Linux and a clean macOS account; no package is published to a public registry by this package
- reads: design.md#one-binary-several-roles, ../../decisions/D-001-kernel-implementation-language.md#early-checks
- depends: WP-003
- risk: integration

### WP-015 — Phase 1 exit suite

- outcome: one command runs every acceptance criterion of the brief against the real agents, including the fault matrix with each agent in each mode, the run with network denied, the send-latency measurement and the log scan
- acceptance: AC-002, AC-003, AC-011, AC-012, AC-013, AC-014 and AC-017 pass in one run, whose output is recorded under `docs/research/`
- reads: brief.md#acceptance, ../../product/prd.md#fault-matrix, design.md#verification
- depends: WP-011, WP-012, WP-013, WP-014
- risk: none

## Risks

Delivery risks only; the design carries the technical ones.

| ID | Risk | Response |
|---|---|---|
| RISK-101 | Agent packages (WP-006 to WP-010) call model providers and cost money and time on every run | agent tests are behind a flag and use the cheapest model of each agent; unit tests run on recorded transcripts |
| RISK-102 | The spike finds no way to wake an idle attended Claude Code session | the plan does not depend on it; the result becomes a change to this plan or a stated limit in the PRD, decided by the owner |
