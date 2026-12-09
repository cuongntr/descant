---
type: plan
status: archived
owner: Repository owner
summary: Phase 1 core in twenty-eight work packages, ordered so a Claude Code worker answers the Human's mail end to end with WP-011, with release artifacts built early.
feature: FEAT-002
review: FAIL by Codex (GPT-6, fifth independent review) at b0cfbbe; findings fixed in 0996186, not reviewed again; accepted by the owner on 2026-12-03
---

# FEAT-002 — Conversation — Plan

[Brief](brief.md) · [Design](design.md). The owner's decisions are recorded in the
brief; nothing in this plan waits on another. WP-001 to WP-011 build the thinnest slice that runs end to end: the
Human sends mail to a started Claude Code worker, which answers through its tools; the Human's
mail is acknowledged only by the worker's completed turn, and the worker's answer waits in the
Human's inbox. Release artifacts are built in WP-005, early, so
cross-platform build problems surface before the agent work.

## Scope locked

**Delivers:** AC-001 to AC-025 of the brief, and D-001's early checks 1 to 4: check 1 closes in
the package that runs the real Codex as a worker (WP-023), the second agent supervised; check 2
in the mail package; check 3 in the release package; check 4 in the pi package.

**Does not deliver:** anything in the brief's Out list, including everything FEAT-003 delivers.

## Work packages

### WP-001 — Workspace and the verify command

- outcome: `cargo xtask verify` runs format, clippy with the design's lints, the tests, and a dependency-direction check that fails when a crate depends against the design's arrows
- acceptance: a fixture crate that depends against the arrows makes the check fail; the workspace of empty crates passes
- reads: design.md#workspace, design.md#functional-core-imperative-shell, design.md#verification
- depends: none
- risk: none

### WP-002 — Mail lifecycle in the domain

- outcome: `domain` models mail and turns so that a mail is offered as a batch bound to one open turn, acknowledged only through a `CompletedTurn` of that turn, or returned to pending with the redelivered mark, and, once recorded as `MailRow::recorded`, changes state only through a `Batch` that the store applies with its write rule
- acceptance: the lifecycle property tests; property tests that run the write rule on a model store with forged restores; compile-fail tests showing `CompletedTurn`, a `Batch` and its changes cannot be built outside `domain` while reading a `Batch` compiles (D-001 early check 2)
- reads: design.md#mail-lifecycle, design.md#the-turn-proof, design.md#participants-and-addressing
- depends: WP-001
- risk: contract

### WP-017 — The store

- outcome: SQLite persists teams, participants, mail, turns and the record, writing a new mail's first row from `MailRow::recorded` and every later mail and turn change only from `Batch` values, with the first migration
- acceptance: `cargo xtask check-deps` refuses `rusqlite` in any crate but `store`; each batch is applied by the design's write rule in one transaction (whole previous rows, turns only for workers and opened with all their pending mail, one open turn per worker, no mail left offered in an ended turn), and the forgeries of `crates/domain/tests/properties.rs` are refused against SQLite; AC-009's repeated send and reused identifier against the store; the offer and the bind each commit in one transaction, and a kill after the offer commit, after a failed write and after the bind each leaves a state from which the recovery rule ends the turn unfinished and marks the batch redelivered
- reads: design.md#data-model-and-migration, design.md#mail-lifecycle
- depends: WP-002
- risk: schema

### WP-003 — State upgrade safety

- outcome: a binary that meets an older database backs it up, shows the downgrade notice and migrates in one transaction, and refuses a newer database before opening it
- acceptance: AC-017, on a fixture database at version 1 and a test-only version 2 migration
- reads: design.md#data-model-and-migration
- depends: WP-017
- risk: data

### WP-004 — Daemon, control channel and client

- outcome: the daemon serves the control channel on its socket and is started only by the Human; `client` connects with a version check and a credential; one daemon per user (per state directory, which `DESCANT_STATE_DIR` selects for tests); the state directory, database and socket refuse wider permissions
- acceptance: AC-018's CLI part; the generated-schema check; a client with another protocol version is refused with `version_mismatch`; a second daemon refuses to start; wider permissions make it refuse to start; a kill and restart keeps what the store holds
- reads: design.md#one-binary-several-roles, design.md#contracts, design.md#security
- depends: WP-017
- risk: auth

### WP-005 — Release artifacts and installer

- outcome: a tagged build produces archives for Linux x64, Linux arm64 and macOS arm64 and a shell installer that installs one with one command
- acceptance: AC-020 with the binary of this point on clean Linux containers and a clean macOS account (D-001 early check 3); nothing is published beyond a draft release
- reads: design.md#structural-proposals, ../../decisions/D-001-kernel-implementation-language.md#early-checks
- depends: WP-004
- risk: integration

### WP-006 — Score format, check and shipped scores

- outcome: `descant score check` reports every finding of a score file with its line and the valid alternatives, and the four shipped scores pass it
- acceptance: AC-008; the four files under `scores/` check clean
- reads: design.md#scores, design.md#shipped-scores, design.md#contracts
- depends: WP-001
- risk: contract

### WP-007 — Credentials and enforcement

- outcome: every control call is resolved to a participant from its credential file and decided by `domain::authorize`; the Human founds a team from a score and receives the Human credential; refusals carry stable codes and are written to the team record with the reply
- acceptance: AC-006's and AC-007's routes and refusals from the CLI, start refusals included (allowed starts wait for the worker packages); a call with a missing or wrong credential gets `not_registered`; a protocol method without an `Action` does not compile; AC-016's file modes for the Human credential
- reads: design.md#credentials, design.md#enforcement, design.md#control-methods, design.md#participants-and-addressing, design.md#what-a-credential-protects-in-phase-1
- depends: WP-004, WP-006
- risk: auth

### WP-008 — Health command

- outcome: `descant health` reports the daemon's state, the protocol version and each team, exits non-zero with a fix when one is broken, and has a place for each agent's report
- acceptance: AC-004 for the daemon and teams, including a stopped daemon and a version mismatch
- reads: design.md#one-binary-several-roles, design.md#contracts
- depends: WP-004
- risk: none

### WP-009 — Process supervision

- outcome: `supervisor` starts a program in its own process group, writes to its input with a bounded wait, records its pid with its start time, kills the group only after that identity check, reaps it, and finds an orphan after a daemon kill
- acceptance: tests with a stand-in program that reads slowly, ignores input, forks children and exits mid-write: the bounded write times out, the whole group dies, a reused pid is never killed, an orphan is found and killed
- reads: design.md#workers, ../../decisions/D-001-kernel-implementation-language.md#early-checks
- depends: WP-001
- risk: integration

### WP-010 — Claude Code event mapping

- outcome: `agents` gives a Claude Code worker's launch command, with the agent and model the Human's `config.toml` names for the role and the design's arguments and permission behaviour but not yet Descant's tools (WP-011 adds them), writes a batch as one stream-json user message, and maps the worker's stream to the ends of its turns
- acceptance: the transcript tests for Claude Code, on streams recorded from the real agent (a completed turn, two turns in one process, an interrupted turn, a refused permission, the process ending mid-turn) and on forged events (a `result` with an error subtype, a duplicate completion, a completion with no turn open); the launch arguments for `refuse` and `allow`; `config.toml` read with its defaults, a per-role choice and its findings; an independent review of the Claude Code event mapping (D-001)
- reads: design.md#workers, design.md#the-turn-proof, design.md#scores, ../../research/turn-events-claude-code.md, ../../research/spike-attended-sessions.md
- depends: WP-002, WP-006
- risk: contract

### WP-019 — Worker runtime

- outcome: the daemon serves `start` and `stop` for workers, starting a Claude Code worker through `supervisor` with WP-010's command and its credential file, delivers pending mail as one batch (offer, write, bind, each committed before the next) and settles it on the mapped end of the turn; a worker that stops reading or exits is killed and its batch redelivered; at start the daemon kills the orphans of a killed daemon and ends their open turns unfinished
- acceptance: the daemon killed after the offer, after the write and after the acknowledgement of a worker's mail leaves the state AC-001 names; AC-009's delivery after a stop and a start again; AC-007's allowed starts; AC-010 for Claude Code, with a stand-in worker that replays WP-010's recorded streams; AC-011 for Claude Code
- reads: design.md#workers, design.md#mail-lifecycle, design.md#participants-and-addressing, design.md#credentials, design.md#control-methods
- depends: WP-007, WP-008, WP-009, WP-010
- risk: integration

### WP-020 — Claude Code worker against the real agent

- outcome: the real Claude Code runs as a worker under WP-019's runtime, its version is checked against its tested list at start and reported by `health`, and the settings that keep the Human's configuration and sub-agents out are shown to hold
- acceptance: AC-003 and AC-019 for Claude Code, with its `health` row; the Claude Code part of AC-024 and AC-025, its user configuration in a temporary `CLAUDE_CONFIG_DIR`; a Claude Code worker started by `start` completes a turn on the Human's mail, which is then acknowledged
- reads: design.md#workers, design.md#control-methods, design.md#verification, ../../research/turn-events-claude-code.md
- depends: WP-019
- risk: integration

### WP-011 — Agent tools over MCP

- outcome: `descant mcp` serves the tools `team`, `send` and `start` from `protocol`, each call authorized as the participant of its credential file; a Claude Code worker answers the Human's mail through them
- acceptance: AC-001 in full; the Human sends mail to a started Claude Code worker, which is acknowledged only by the worker's completed turn; the worker's answer appears in `descant inbox` and stays pending; AC-006's refusals returned to a Claude Code worker with the CLI's codes; AC-018's tool part; the Claude Code half of AC-005
- reads: design.md#agent-tools, design.md#credentials, design.md#enforcement
- depends: WP-019
- risk: auth

### WP-012 — Codex event mapping

- outcome: `agents` gives a Codex worker's launch command (`codex app-server` with the design's arguments, the Human's MCP servers named in its `config.toml` and the working directory's `.codex/config.toml` disabled, hooks, app tools and sub-agents off, Descant's tools as the `descant` MCP server), the agent and model the Human's `config.toml` names for the role, the JSON-RPC messages a worker is driven with (`initialize`, `thread/start` with the role's permission behaviour, `turn/start` carrying a batch, an approval answered `decline`), and maps the worker's messages to the `turn.id` a `turn/start` response binds, the ends of its turns, its approval requests and its listed tools
- acceptance: the transcript tests for Codex, on messages recorded from the real agent (a completed turn, two turns in one thread, an interrupted turn, a declined approval, the process ending mid-turn) and on forged messages (`turn/completed` with `interrupted` or `failed`, with another `turn.id`, duplicated, with no turn open; a `turn/start` error or a response without a turn id; lines that are not one JSON object); the launch arguments and `thread/start` parameters for `refuse` and `allow`; the Human's MCP servers found in both files; `config.toml` naming `codex` for a role; an independent review of the Codex event mapping (D-001)
- reads: design.md#workers, design.md#the-turn-proof, design.md#mail-lifecycle, design.md#agent-tools, ../../research/turn-events-codex.md, ../../research/spike-attended-sessions.md
- depends: WP-010, WP-011
- risk: contract

### WP-022 — Codex worker runtime

- outcome: the daemon runs a Codex worker under the same lifecycle as a Claude Code one: it starts the process with WP-012's command, completes the handshake before the first batch, delivers each batch with `turn/start` and binds the batch to the `turn.id` of its response, answers each approval request as the role's permission behaviour says and writes the refusal to the team record, stops a worker that lists a sub-agent tool or an MCP server other than Descant's, and checks the agent's version against its own lists
- acceptance: AC-010 and AC-011 for Codex, with a stand-in worker that replays WP-012's recorded messages; a `turn/start` that errs or returns no turn id ends the turn unfinished, marks the batch redelivered and stops the worker; the daemon killed after the offer, the write and the bind leaves the state AC-001 names, for a Codex worker; the Claude Code worker tests still pass unchanged
- reads: design.md#workers, design.md#mail-lifecycle, design.md#the-turn-proof, design.md#credentials
- depends: WP-012, WP-019
- risk: integration

### WP-023 — Codex worker against the real agent

- outcome: the real Codex runs as a worker under WP-022's runtime with Descant's tools, its version is reported by `health`, the settings that keep the Human's configuration, app tools and sub-agents out are shown to hold, and Codex and Claude Code workers exchange mail in one team
- acceptance: AC-003 and AC-019 for Codex, with its `health` row; the Codex part of AC-005, AC-006, AC-024 and AC-025; a Codex and a Claude Code worker exchanging mail both ways, each mail acknowledged only by its recipient's completed turn; D-001 early check 1 with two agents supervised; every key the Human had in `~/.codex/config.toml` keeping its value after each run, the one key added being Codex's trust entry for the team's directory under `allow` (AC-025), and no copy of its login made
- reads: design.md#workers, design.md#agent-tools, design.md#control-methods, design.md#verification, ../../research/turn-events-codex.md
- depends: WP-022, WP-020
- risk: integration

### WP-013 — pi worker and its extension

- outcome: pi takes part as a worker through Descant's TypeScript extension, built on types generated from the committed schema, which registers the agent tools, settles the one open turn on `agent_settled`, and applies the role's permission behaviour; the release embeds it
- acceptance: AC-010 and AC-011 for pi; AC-003, AC-019 and its `health` row for pi; pi and Claude Code workers exchanging mail both ways; the pi part of AC-005, AC-006, AC-024 and AC-025; an independent review of the pi event mapping (D-001); the extension fails to build when the schema changes without regenerating its types (D-001 early check 4); the release archive of WP-005 now contains the extension
- reads: design.md#workers, design.md#agent-tools, design.md#contracts, ../../research/turn-events-pi.md, ../../research/spike-attended-sessions.md
- depends: WP-011, WP-005
- risk: contract

### WP-014 — Status, the waiting view and closing a team

- outcome: `descant status` lists teams, participants with their isolation level, open mail with its state and redelivered mark, refusals, and every waiting item with its reason and acting party; `descant team close` (`team.close`, the Human only) stops a team's workers, after which the team takes no call, and `status` and `health` no longer report it as open, so a team whose kept score no longer checks can be put away
- acceptance: AC-012, with stand-in agents; AC-014 for `start` and `status`; AC-021; a closed team refuses every call within it (its workers' credentials `not_registered`, the Human's calls naming it `not_a_member`) and leaves `health` passing, its record and mail kept; a worker calling `team.close` is refused with `not_registered`; a database of version 1 migrates to the version that records a team's closing
- reads: design.md#waiting-view, design.md#one-binary-several-roles, design.md#control-methods, design.md#data-model-and-migration
- depends: WP-023, WP-013
- risk: data

### WP-024 — The journeys with all three agents

- outcome: the brief's journeys that Phase 1 reaches run end to end with real pi, Claude Code and Codex workers, each followed with `status`
- acceptance: AC-002 with all three agents in one team; AC-022; AC-023
- reads: brief.md#acceptance, design.md#shipped-scores, design.md#scores
- depends: WP-014, WP-026
- risk: none

### WP-018 — Terminal view

- outcome: `descant view` shows the same facts as `status`, updating live, with older mail by paging
- acceptance: AC-015; AC-014 for the view
- reads: design.md#waiting-view, design.md#one-binary-several-roles
- depends: WP-014
- risk: none

### WP-015 — Network-denied run

- outcome: one command runs the brief's offline scenarios with no network available to the daemon's process tree, and records a skip where the system forbids an unprivileged network namespace
- acceptance: AC-013
- reads: design.md#verification, design.md#security
- depends: WP-018
- risk: none

### WP-016 — Exit suite for this feature

- outcome: one command runs every acceptance criterion of the brief that a script can drive, against the real agents, and records its output under `docs/research/`
- acceptance: AC-001 to AC-019 and AC-021 to AC-025 pass together in one recorded run, as integration evidence for criteria their packages already met; AC-020 is run again with the final release artifacts, the pi extension embedded, on each of the three platforms
- reads: brief.md#acceptance, ../../product/prd.md#fault-matrix, design.md#verification
- depends: WP-003, WP-015, WP-018, WP-024
- risk: none

### WP-021 — A process being reaped reads as gone

- outcome: `supervisor` takes a process whose `/proc/<pid>/stat` reads state `Z` with session -1, as the kernel shows one while it is being reaped, as gone, as it already does for state `X`, instead of failing with "unexpected session"
- acceptance: a unit test of the stat parsing with that line answers gone; a session of -1 in any other state is still an error; `a_worker_that_keeps_starting_processes_is_stopped_whole` (found failing once on 2026-12-07, during WP-003's verification) passes repeatedly
- reads: design.md#workers
- depends: WP-009
- risk: integration

### WP-025 — A worker inherits nothing of a newer Claude Code session

- outcome: a worker started from a Claude Code 2.1.339 session does not inherit `CLAUDE_AGENT_SDK_VERSION`, `CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS` or `CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING`, which that version sets for the processes it runs and 2.1.337 did not
- acceptance: `a_worker_inherits_nothing_of_a_claude_code_session` passes when the tests run inside a Claude Code 2.1.339 session with no variable removed by hand (it failed there on 2026-12-08); `cargo xtask verify` passes without `env -u`
- reads: design.md#workers
- depends: WP-020
- risk: none

### WP-026 — The Human names a new worker's agent

- outcome: `descant start <role> --agent <agent> [--model <model>]` starts the worker on that agent and model instead of what `config.toml` sets for the role, and a start again of that worker keeps them; so one role can have workers on several agents, as AC-022's `council` needs (owner, 2026-12-08)
- acceptance: a start naming each agent launches that agent with that model, kept on the participant, with the agent shown by `status`; a start again keeps the choice while `config.toml` says otherwise; a worker without a choice still follows `config.toml` at each start; an unknown agent is a fault of the call naming the valid ones; a worker's start naming an agent, and a start again naming one, are refused as faults of the call; a database of the previous version upgrades
- reads: design.md#scores, design.md#control-methods, design.md#data-model-and-migration
- depends: WP-014
- risk: data

### WP-027 — A worker whose turns keep ending unfinished is offered its mail again after a pause

- outcome: after a turn its agent reports unfinished, the next batch to that worker is offered at once the first time, then after a pause that doubles from 2 seconds up to 5 minutes for each further unfinished turn in a row, and at once again after a completed turn; found on 2026-12-08, when pi at its provider's usage limit failed 479 turns in 10 minutes (owner, 2026-12-08)
- acceptance: a stand-in whose every turn fails is offered its batch a bounded number of times in a given time, and still again; a completed turn ends the pause; mail sent during a pause waits for it; the pause is a unit-tested function of the failures in a row; design 'Mail lifecycle' or 'Workers' states the rule
- reads: design.md#workers, design.md#waiting-view
- depends: WP-019
- risk: none

### WP-028 — Protocol 2, and `status` shows the agent a worker last ran

- outcome: the control channel's version is 2, since `view` and `start`'s `agent` and `model` were added, so a daemon older than its CLI refuses with `version_mismatch` instead of dropping `--agent`; and a worker's agent on its participant row is the one its latest start ran, so `status` and `view` show it after `config.toml` changed
- acceptance: a client and daemon of protocol 2 talk, a client of 1 is refused; the pi extension's generated version is 2; a worker started again after `config.toml` names another agent shows that agent in `status`
- reads: design.md#contracts, design.md#control-methods
- depends: WP-026, WP-018
- risk: contract

## Risks

Delivery risks only; the design carries the technical ones.

| ID | Risk | Response |
|---|---|---|
| RISK-101 | Agent packages call model providers and cost money and time on every run | agent tests are behind a flag and use each agent's cheapest model; unit tests run on recorded transcripts |
| RISK-102 | A macOS machine is needed for AC-020 and is not always at hand | the release package runs the macOS check on a hosted runner; a local run is recorded when available |
