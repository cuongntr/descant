---
type: plan
status: archived
owner: Repository owner
summary: Attended sessions in fourteen work packages, ordered so a Claude Code session founds a team, gets a worker's reply and is woken by it end to end with WP-007 and is released with WP-015, before Codex and pi follow.
feature: FEAT-003
review: FAIL by Codex (GPT-6) seven times, findings fixed each time; then CHG-001 after an architect's review, whose targeted review FAILed and was fixed, two findings accepted as CHG-001 states; made active by the owner's approval of the architect's recommendation on 2026-12-09
---

# FEAT-003 — Attended sessions — Plan

[Brief](brief.md) · [Design](design.md) · [CHG-001](changes/CHG-001-wake-limit-simpler-setup-early-release.md).
The owner's decisions are in them; nothing in this plan waits on another.

The first seven packages, WP-001 to WP-007, build the thinnest slice that runs end to end with
one agent: after `descant setup --yes`, an ordinary Claude Code session founds a team, starts a
worker, and the worker's reply wakes the session and is acknowledged only by its completed turn.
The release package, WP-015, ships that slice so the owner uses it before Codex and pi reuse it
(WP-008 to WP-010); the sub-agent report and health (WP-012) and the real journeys with the
three agents (WP-013, WP-014) close the feature. CHG-001 dropped WP-011.

The control channel is at protocol 3 from WP-002, released with WP-015. The first package
after that release that adds a method or a field raises it to 4, which then holds until the feature ships.
Every package that changes the channel updates the committed schema and regenerates the pi
extension's types and bundle in the same change, so `cargo xtask verify` holds at each package's
end, and is labelled `contract`.

The living docs are changed at the feature's close, as
the design's [list](design.md#what-changes-in-the-living-docs) says; WP-014's acceptance
includes it.

## Scope locked

**Delivers:** AC-001 to AC-012 of the brief, AC-006 excepted (moved to Phase 3 by CHG-001); the wake limit (design, decision 8); D-009 and D-010; D-004 and INV-008 as the design's
decision 7 words them.

**Does not deliver:** anything in the brief's Out list; `block` delivery at a turn's end
(design, decision 2); a Claude Code wake later than the waiter's observed timeout (decision 6).

## Work packages

### WP-001 — The Human's turns in the domain and the store

- outcome: a turn can be opened for the Human's participant of a team while a session attends it, bound to that session, and acknowledges its batch only by its completion, as a worker's does; the store holds sessions and attendance (migration 5)
- acceptance: the lifecycle property tests and the write rule's model-store tests cover the Human's turns, including a turn whose session stopped attending; the write rule refuses a turn for a Human's participant no session attends; compile-fail tests unchanged and passing; a database of version 4 migrates with no session, and its upgrade test passes
- reads: design.md#turns-of-an-attended-session, design.md#data-model-and-migration, ../../architecture/overview.md#mail-and-turns
- depends: none
- risk: schema, data

### WP-002 — Sessions register and attend over the control channel

- outcome: protocol 3: a call may carry a session (the registration key, the agent and its session id, or for Claude Code's server its parent process) instead of a credential; `session.register`, `session.end`, and `team.found` and `team.attend` from a session; a session's calls are authorized as the Human's participant of the team it attends; takeover, leaving and the session's end as the design says
- acceptance: a call with no key, a wrong key, or a key removed since is `not_registered`; one session cannot act as another (AC-007); a session that attends nothing gets `not_a_member` for `send` and `start`; a newer session takes an older one's place and the older one's open turn ends unfinished; a Claude Code or pi session started anew in the same process keeps its attendance; each is in the team's record; a takeover changes attendance and ends the displaced session's turn in one transaction, and so does a session moving from one team to another with a turn open in the first, each tested with the daemon killed around it and with a completion of that turn racing it (the completion settles nothing); the committed schema at protocol 3, with the pi extension's generated types and bundle rebuilt from it (`cargo xtask verify` fails on a stale bundle), and the existing pi worker tests passing against the protocol-3 daemon
- reads: design.md#attending, design.md#security, design.md#contracts, ../../decisions.md
- depends: WP-001
- risk: auth, contract

### WP-003 — Claude Code sessions get mail at the start of their turns

- outcome: `descant hook claude-code <event>` (crate `attended`) reports a Claude Code session's turns to the daemon: `UserPromptSubmit` opens a turn with the pending batch and gives it as `additionalContext` with its mark; `Stop` completes it only when the mark is in the transcript; the next prompt, `SessionEnd` or the process gone end it unfinished; the daemon keeps each session busy, idle or unknown; any failure to reach the daemon prints nothing and exits 0
- acceptance: on recorded hook inputs against a daemon of the tree: a completed turn acknowledges its batch; a turn interrupted (next prompt), a session ended, a missing mark, and a daemon restart each leave the mail unacknowledged and redelivered (AC-004 for Claude Code, without the real agent); mail the Human had pending before attending is taken in the session's turn (AC-009); with the daemon stopped every hook exits 0 with no output within its timeout (AC-005 in part); `cargo xtask check-deps` holds the new arrows
- reads: design.md#turns-of-an-attended-session, design.md#when-the-daemon-is-down, design.md#where-the-code-goes, ../../research/spike-attended-delivery.md#result
- depends: WP-002
- risk: contract, integration

### WP-004 — The attended tools through `descant mcp --attended`

- outcome: `descant mcp --attended` serves the attended tool set `team`, `send`, `start`, `found`, `attend`, naming its session by Claude Code's parent process or Codex's `_meta`; `found` starts the daemon when none runs and is the only attended call that does
- acceptance: the same tool names, parameters and refusal codes for Claude Code's and Codex's identification (REQ-006); `team` from a session attending nothing lists the Human's open teams; `found` with no daemon running founds the team in the session's working directory and the session attends it, for a Claude Code session whose hooks all ran before any daemon existed (registered by its process, given its session id at its next hook) and for a Codex session; every other tool with no daemon answers `daemon_unreachable`; a server call with the key whose parent is a live process of the agent it names registers that session (first-call registration), while one with no key or a wrong key, or whose parent is not a live process of that agent, is `not_registered`; a worker's server, from the same tree, lists exactly `team`, `send` and `start`, and so does a pi worker with the extension rebuilt from the changed schema, checked against a list written in the test
- reads: design.md#attending, design.md#contracts, design.md#when-the-daemon-is-down
- depends: WP-003
- risk: auth, contract

### WP-005 — An idle Claude Code session is woken by mail

- outcome: the asynchronous `Stop` waiter holds `session.wait`; the daemon answers it *wake* only while the session is idle with mail pending and fewer than ten wakes were given since the person's last turn, keeps one waiter per session, releases older ones, and releases a waiter at its session's next prompt and its end; the waiting view shows the attended items of the design, *not woken* included
- acceptance: mail sent while the session is idle wakes it once, and the wake turn takes the batch; mail sent during a turn that started with none wakes the session at that turn's end and not before; after `/clear` the earlier session's waiter wakes nothing; after a daemon restart no wake comes until the session shows a turn, and the view says why; a waiter's call closing makes the view say *not woken*; with a worker that always replies, the tenth wake is the last until the person's next prompt, and the view says why; a person's prompt between a wake and its turn resets the count once, and the wake's own turn does not
- reads: design.md#waking, design.md#the-waiting-view
- depends: WP-003
- risk: contract, integration

### WP-006 — Setup and removal for Claude Code

- outcome: `descant setup` lists what it would change and the statements AC-008 requires, changing nothing; with `--yes` it writes the registration key, backs up each file once, and adds Descant's hooks to Claude Code's user `settings.json` and its server through `claude mcp add --scope user`, each naming its state directory; `descant setup --remove` lists, and with `--yes` takes out, every entry of Descant's naming that state directory; both warn while a Claude Code process of the Human's runs
- acceptance: AC-012 and AC-003 for Claude Code on a temporary configuration directory; setup's text holds each statement of AC-008; setup twice changes nothing the second time; setup and removal each interrupted after each change, and between a backup and its file's change, and run again finish the work; an entry naming this state directory found before setup is removed and listed; two started together run one after the other; a `descant` server not of Descant's form, or Descant's entries naming another state directory, make setup refuse the agent; `settings.json` written between setup's first and final read is refused; a Claude Code worker started with setup applied runs none of the entries (INV-008)
- reads: design.md#setup-and-removal, design.md#security, ../../research/turn-events-claude-code.md#changes-to-the-humans-agent-home
- depends: WP-003, WP-004
- risk: data, contract

### WP-007 — The first journey with a real Claude Code session

- outcome: a test behind the `DESCANT_REAL_CLAUDE_TOKEN_FILE` setting drives an interactive Claude Code in a pseudo-terminal like a person, with its configuration in a temporary directory set up by `descant setup --yes` and no daemon ever started: the session founds a `lead-peer` team, starts a worker, and the worker's reply wakes the idle session and is acknowledged by its completed turn
- acceptance: AC-001; AC-004 for Claude Code (an interrupt by the next prompt, the session closed mid-turn); AC-005 for Claude Code; the Human's own Claude Code files are byte for byte unchanged
- reads: design.md#verification, ../../research/spike-attended-delivery.md
- depends: WP-005, WP-006
- risk: integration

### WP-008 — Codex sessions get mail and are woken

- outcome: `descant hook codex <event>` does for a Codex session what WP-003 and WP-005 do for Claude Code, with `Interrupt` ending a turn unfinished; the daemon wakes an idle Codex session with `codex queue` run once per wake, never again for the same wake, and the waiting view says *woken, unconfirmed* when it failed
- acceptance: on recorded Codex hook inputs: completed, interrupted, ended and missing-mark turns as in WP-003; mail during a turn wakes at its end; the wake limit as in WP-005, including a person's prompt after a failed `codex queue`; a failing or slow `codex queue` (a stand-in on `PATH`) is run once and the view says so; the daemon killed just before and just after running it queues no second wake for that session; the daemon restarted during a live turn, then mail sent, gives no wake before that turn's end, and the view says the session's state is unknown
- reads: design.md#turns-of-an-attended-session, design.md#waking, ../../research/spike-attended-delivery.md#result
- depends: WP-005, WP-015
- risk: contract, integration

### WP-009 — Setup and removal for Codex, and Codex workers beside it

- outcome: setup and removal handle Codex: `[mcp_servers.descant]` in `config.toml`, Descant's hooks in `hooks.json`, and the statement that hooks run only in sessions started with `--dangerously-bypass-hook-trust`; a Codex worker takes setup's `descant` server as its own, enabled, and still checks it holds exactly the launch's command, arguments and environment
- acceptance: AC-003 and AC-012 for Codex, including a removal that lists the keys Codex rewrote itself (`[tui]`); the interruption, refusal and changed-file cases of WP-006 for Codex's two files; a Codex worker started with setup applied passes its start checks and runs none of Descant's attended hooks (INV-008)
- reads: design.md#setup-and-removal, design.md#workers-and-setup
- depends: WP-006, WP-008
- risk: data, contract

### WP-010 — pi sessions: the extension's attended mode and its setup

- outcome: Descant's pi extension, with no worker credential, runs attended: it registers with the key and pi's session id, gives the batch from `before_agent_start`, settles on `agent_settled`, holds the waiting call and keeps a wake for a busy pi until its next settle; setup writes `pi/descant-pi.js` from the binary and the loader `extensions/descant.js`, and each daemon start writes the bundle again
- acceptance: the extension's tests against a daemon of the tree: completed, aborted, provider-failed and shut-down runs as in WP-003; a wake while busy is given at the next settle; the wake limit as in WP-005, including a person's run while a wake is held for the next settle; the daemon restarted during a live turn, then mail sent, gives no wake before that turn's end; AC-003 and AC-012 for pi, with the cases of WP-006 for the loader; a registration with no key or a wrong key refused; with no daemon ever started, a pi session started after setup has the attended tools and `found` founds a team; the extension's tests assert each mode's exact tool set, `team`, `send` and `start` for a worker and the attended set otherwise, against a list written in the test; the existing worker tests pass
- reads: design.md#turns-of-an-attended-session, design.md#waking, design.md#setup-and-removal, design.md#attending, ../../research/turn-events-pi.md#what-the-design-must-account-for
- depends: WP-005, WP-006, WP-015
- risk: contract, integration, data, auth

### WP-012 — `health` reports attended sessions' sub-agents, partial setups and unreadable inputs

- outcome: `health` reports, per agent, whether an attended session can start sub-agents by the agent's own means, an agent whose setup is partial, and the latest input a hook or the pi extension could not read, which they report with `session.fault`; the report of sub-agents does not make `health` fail
- acceptance: AC-011 on temporary agent homes: Claude Code with and without `Agent` and `Task` denied, Codex with and without sub-agents off, pi with none; a partial setup is named with its fix and fails `health`; a hook of each agent given an input it cannot read exits 0 with no output, and `health` then fails naming the agent, the event and the version, as does the pi extension given an event it cannot read; the `health` answer's new fields and `session.fault` are in the committed schema, at protocol 4 unless an earlier package after WP-015 raised it, and the CLI, the pi extension's generated types and its bundle are updated with them
- reads: design.md#sub-agents-of-attended-sessions, design.md#setup-and-removal, design.md#contracts
- depends: WP-009, WP-010
- risk: contract

### WP-013 — The journeys with real sessions of the three agents

- outcome: tests behind the three `DESCANT_REAL_*` settings drive an interactive session of each agent in a pseudo-terminal, each set up by `descant setup --yes` in temporary homes (Codex started with `--dangerously-bypass-hook-trust`)
- acceptance: AC-002 (each attended session exchanges mail with a worker of each other agent and is woken while idle); AC-004 and AC-005 for Codex and pi; AC-010 (the Human's session as `council` chair, members on the three agents); AC-009 with a real session; the Human's own agent files unchanged
- reads: design.md#verification, ../../research/spike-attended-delivery.md
- depends: WP-007, WP-009, WP-012
- risk: integration

### WP-014 — Exit suite for this feature

- outcome: `cargo xtask exit` runs FEAT-003's criteria with the real agents together with FEAT-002's, and records them under `docs/research/`
- acceptance: AC-001 to AC-012 but AC-006 pass together in one recorded run with FEAT-002's criteria; AC-008's text is checked from a release built on a clean container; the feature is then closed with every change the design's "What changes in the living docs" lists made in the architecture overview, the invariants, the glossary and `AGENTS.md`
- reads: design.md#verification, ../FEAT-002-conversation/design.md#verification
- depends: WP-012, WP-013
- risk: none

### WP-015 — Release with Claude Code attended sessions

- outcome: a Descant release, built by the release workflow from the tree where WP-007 passed, installs on a clean container and gives an ordinary Claude Code session the first journey; its notes say Codex and pi sessions are not attended yet
- acceptance: FEAT-002's exit suite and WP-007's journey pass on the released tree, recorded under `docs/research/`; the install check passes on a clean Linux and macOS runner; AC-008's text for Claude Code read from the installed binary
- reads: ../../../AGENTS.md, ../../research/exit-suite-feat-002-2026-12-09.md
- depends: WP-007
- risk: irreversible
