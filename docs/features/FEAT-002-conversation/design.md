---
type: design
status: draft
owner: Repository owner
summary: One Rust binary, a pure domain core in an async shell over one SQLite store; mail is acknowledged only through a completed-turn proof the compiler guards.
feature: FEAT-002
---

# FEAT-002 — Conversation — Design

What and why: [brief.md](brief.md). Evidence about the coding agents:
[pi](../../research/turn-events-pi.md), [Claude Code](../../research/turn-events-claude-code.md),
[Codex](../../research/turn-events-codex.md).

## Decisions needed from the owner

Each row below is under "Proposed" in [the register](../../decisions.md). Accepting this design
moves them to "In force".

| Proposal | Decision | Rejected | Cost to change later |
|---|---|---|---|
| Structure (D-002) | a Cargo workspace whose `domain` crate is pure (no I/O, no async, no clock) and whose shell is async (Tokio); crate dependencies point one way and a check enforces it | one crate (fast to start, erodes into a tangle); an actor framework (more to learn, hides control flow) | high: every crate is shaped by it |
| Store (D-003) | one SQLite file per user (bundled `rusqlite`), WAL, one writer task, forward-only migrations embedded in the binary, backup before each migration | an embedded key-value store such as `redb` (no SQL, hand-written indexes); one file per team (no cross-team queries) | high: data lives in it |
| Control channel (D-004) | JSON-RPC 2.0, one JSON object per line, over a per-user Unix domain socket with mode 0600; every call carries a per-participant credential | HTTP on localhost (a network listener, against REQ-039); gRPC (heavy build, poor fit for TypeScript adapters) | high: every adapter speaks it |
| Agent tools (D-005) | one MCP server, the `descant mcp` subcommand, gives every agent the same tools; each agent's own hooks or extension carries only turn events and delivery | native tools per agent (three implementations that drift, against REQ-006) | medium |
| Score format (D-006) | TOML, with a required `descant_score = 1` version key | YAML (indentation errors, weaker positions for findings); KDL (unfamiliar); JSON (no comments) | high: users write these files |
| Wire types (D-007) | Rust types are the source; a JSON Schema is generated from them and committed; the TypeScript types are generated from that schema. A check fails when the committed schema differs from the generated one | schema written by hand with Rust and TypeScript both generated (what D-001 literally says; generated Rust from JSON Schema is awkward to read and to learn from) | medium |

The proposal D-007 reads D-001's "one wire schema from which both sides' types are generated" as "one
committed schema, generated from Rust, from which TypeScript is generated". Say if you want the
literal reading instead.

Two further decisions, not structural:

1. **Spike on waking an idle attended session** (timebox one day). Phase 0 showed how each agent
   ends a turn, not how something outside can start one in a session a person is using. pi's
   extension can send a message from inside; Codex has a shared app-server and `codex queue`;
   for Claude Code no mechanism was observed. Pass condition: for each agent, a message from a
   separate process starts a turn in an idle attended session, or the note records that none
   exists. Until then the design delivers to attended sessions at turn boundaries only.
   Recommended: approve; run it in parallel with the first work packages.
2. **D-001's fifth early check (the sandbox) moves to Phase 4 planning.** Nothing in Phase 1
   needs it, and building it now is work against a requirement two phases away. The other four
   early checks are work packages here. Recommended: approve.

## Boundaries

**Owns:** the daemon and its store; the control channel; the score format and its check; the
four shipped scores; the MCP tool server; one adapter per coding agent (kernel side in Rust,
pi's extension in TypeScript); setup and removal of what Descant adds to each agent's
configuration; the terminal view; the health command; install artifacts.

**Touches, does not own:** each coding agent's configuration files, only through setup and only
with a listed, backed-up, reversible change; each agent's process, only for workers Descant
started.

**Leaves alone:** assignments and everything else in the Out list of the brief; the Human's own
sessions beyond the hooks or extension setup installed.

## Approach

### One binary, several roles

Everything in Rust ships as one binary, `descant` (REQ-044). Its subcommands play every role:

| Subcommand | Runs as | Does |
|---|---|---|
| `descant daemon` | the one long-lived process per user | owns the store, supervises workers, delivers mail, enforces scores |
| `descant mcp` | a child of each coding agent, started over stdio | the agent's tools; forwards each call to the daemon |
| `descant hook <agent> <event>` | a short-lived child of Claude Code or Codex | forwards one hook event to the daemon and prints the hook's answer |
| `descant setup`, `remove` | the Human | changes agent configuration (dry run unless confirmed) |
| `descant score check`, `team found`, `send`, `start`, `stop`, `status`, `health` | the Human, or a script | the Human's participation and inspection |

Any subcommand that needs the daemon starts it if its socket is absent. An exclusive `flock` on a
file in the state directory keeps one daemon per user.

### Functional core, imperative shell

The rule that keeps this extensible over years, and readable while the owner learns Rust:
**decisions are pure functions in `domain`; the shell only moves data in and out.** A handler in
the daemon reads facts from the store, asks `domain` what to do, writes the result in one
transaction, then performs the effects (`domain` returns them as values). Every rule of the
product can then be tested without a process, a socket or a clock, and the async code stays
thin and boring.

### Workspace

```
Cargo.toml                 workspace; shared lints (clippy pedantic, deny unsafe outside supervisor)
crates/
  domain/                  pure: ids, score model, routing and start rules, mail lifecycle,
                           turn proofs, refusal codes, the waiting-view projection
  score/                   TOML -> domain::Score, with findings that carry line and alternatives
  store/                   SQLite: schema, migrations, transactions; maps rows <-> domain types
  protocol/                wire types for the control channel and MCP tool schemas (serde + schemars)
  agents/                  one module per coding agent: launch arguments, stream codecs,
                           hook payloads -> domain turn events; the AgentDriver trait
  supervisor/              process groups, bounded writes, identity-checked kill, reaping
  daemon/                  Tokio shell: socket server, writer task, delivery scheduler
  tui/                     the terminal view (ratatui), a read-only client of the daemon
  cli/                     the `descant` binary: argument parsing and wiring only
adapters/pi/               TypeScript extension for pi, on generated types; its own tests
scores/                    slp.toml, lead-peer.toml, council.toml, advisor.toml (embedded)
schema/                    control.schema.json, generated and committed (D-007)
xtask/                     `cargo xtask verify`: fmt, clippy, tests, schema and dependency checks
```

Dependency direction, enforced by `cargo xtask verify` (proposed invariant 4):

```
score, store, protocol, agents  ->  domain
daemon      ->  domain, score, store, protocol, agents, supervisor
tui         ->  domain, protocol
cli         ->  daemon, tui, score, protocol, domain
supervisor  ->  (nothing in the workspace)
domain      ->  (nothing in the workspace, and no I/O crate)
```

 Nothing depends on `daemon` or `cli`. A new coding agent is a new
module in `agents` plus its setup entry; nothing else changes (Q-006 in the product PRD).

### Mail lifecycle and the turn proof

A mail is recorded once and then moves through:

```
recorded --offer(turn)--> offered --completed(turn)--> acknowledged
                             \--ended-unfinished(turn)--> recorded, redelivered = true
```

Pending mail for a recipient is offered as **one batch bound to one turn**. The turn's outcome
settles the whole batch.

The guard has two layers:

- **In `domain::turn`, by the compiler.** `Mail::acknowledge` takes a `CompletedTurn`, a type
  with private fields whose only constructor is `OpenTurn::settle(reported_end)`. `settle`
  returns `CompletedTurn` only when the reported end says completed and its turn id equals the
  open turn's; every other end (interrupted, failed, worker exit, a turn found open after a
  daemon restart) becomes an `UnfinishedTurn`, which can only return mail to pending. No other
  function produces an acknowledged mail (proposed invariant 1). States are enums matched exhaustively, so a
  new state cannot be added without deciding what every function does with it.
- **In `agents`, by tests against recorded transcripts.** Each agent module turns that agent's
  raw events into a `ReportedEnd`, following the Phase 0 notes: Claude Code `result` with
  `subtype: success`, or `Stop` with the `prompt_id` of the open turn; Codex `turn/completed`
  with `status: completed`, or `Stop` with the open `turn_id`; pi `agent_settled` with
  `aborted: false` for the run Descant started. Every other event maps to an unfinished end.
  The mapping is tested against transcripts recorded from the real agents, kept as fixtures.

### Delivery

| Recipient | How a batch is given | How Descant knows the turn ended |
|---|---|---|
| Claude Code worker | a user message on `stream-json` stdin | `result` (`success` or not), matched by `result_index` |
| Codex worker | `turn/start` on its `app-server` | `turn/completed` with `status`, matched by `turn.id` |
| pi worker | `prompt` over `--mode rpc` | `agent_settled`, run id attached by the extension |
| attended Claude Code | `additionalContext` from the `UserPromptSubmit` hook; and the `Stop` hook returning `block` with the batch when mail is pending | `Stop` with the same `prompt_id` |
| attended Codex | the same two hooks | `Stop` or `Interrupt` with the same `turn_id` |
| attended pi | the extension sends a user message when the run settles and mail is pending | `agent_settled` |

A worker is woken whenever it is idle and mail is pending. An attended session takes mail when
the Human starts a turn or when a turn ends (the `Stop` path); waking it while idle waits for the
spike. A sent mail is committed before anything is written to a process (proposed invariant 2), so a send
returns in the time of one transaction whatever the recipient is doing (REQ-014).

### Workers

`supervisor` starts each worker in its own process group with the agent's arguments from
`agents`, writes to its stdin only through a bounded queue with a timeout, records its pid with
the process start time, and kills the group only after checking that pair still matches. On
daemon start, a recorded worker whose pid and start time still match is an orphan from a killed
daemon: it is killed and its open turn becomes `UnfinishedTurn`. Phase 1 restarts nothing by
itself; the waiting view says the worker stopped and who may start it again.

Rejected: a small shim process per worker that keeps its pipes open across daemon restarts. It
would let workers survive a daemon crash, but doubles the process tree to supervise. Revisit if
the fault matrix shows restart cost matters.

Worker launch arguments close the agent's own sub-agent facilities (REQ-005): Claude Code with
the agent tools disallowed through `--settings`; Codex with its multi-agent feature disabled;
pi with `--no-extensions` plus Descant's own. Each worker gets the permission behaviour its role
declares (brief decision 1), and its isolation level is recorded and shown (REQ-028).

### Participants and credentials

The daemon issues each participant a random credential. A worker receives it in its
environment, and so does the `descant mcp` child its agent starts. An attended session has no
such environment, so its first contact through a hook or the extension registers the session
(agent, session id, the agent's process id), and the MCP child of that same agent process is
matched to it by its parent process id. Every control call carries the credential; the daemon
resolves it to a participant before any check (REQ-011).

### Enforcement

One function in `domain`, `authorize(score, team, actor, action) -> Result<(), Refusal>`, decides
every request. Every protocol method maps to an `Action` in one exhaustive match, so a new
method cannot be added without an authorization decision (proposed invariant 3). Refusals carry a code from a
closed enum (`route_not_allowed`, `start_not_allowed`, `limit_reached`, `not_a_member`,
`unknown_role`, …), whose serialized names never change, and each refusal is written to the
team's record in the same transaction as the reply.

### Scores

A score declares roles, `may_message`, `may_start`, per-role `max_instances`, team `limits`,
the role the founding participant takes, and per-role `isolation` (only `none` in Phase 1) and
permission behaviour. Which coding agent and model plays each role comes from the Human's
configuration file, not the score. `score check` reports every finding at once with its line and
the valid names; unknown keys, including Phase 2's work rules, are findings.

### Waiting view

`domain::waiting(facts) -> Vec<WaitingItem>` maps every non-final state of a mail or worker to a
reason and the party who must act, by exhaustive match (proposed invariant 7). A turn that has produced no
event for 45 seconds is shown as *silent*, not as failed: nothing is acknowledged or redelivered
because of time. The terminal view and `status` both render this list.

## Contracts

Every contract below is new; there are no consumers outside this repository in Phase 1.

| Contract | Defined in | Consumers | Compatibility rule | Check |
|---|---|---|---|---|
| Control channel | `crates/protocol`, `schema/control.schema.json` | `mcp`, `hook`, the CLI, the terminal view, the pi extension | the client sends its protocol version on connect; Phase 1 requires an exact match and the health command reports a mismatch. A stable external version is REQ-032, Phase 4 | schema regeneration shows no diff; a pi-extension test against a real daemon |
| Agent tools | `crates/protocol` (MCP tool schemas) | the three coding agents | names, parameters and refusal codes identical for every agent | each agent lists the tools and the lists are compared (brief, AC-006) |
| Score file | `crates/score`; shipped examples in `scores/` | score authors | `descant_score = 1`; a later format raises the number and Phase 1 refuses it by name | `score check` on every shipped score and on the finding fixtures |
| Human configuration | `crates/cli` (`~/.config/descant/config.toml`: role to agent and model) | the Human | unknown keys are findings | parse tests |
| Agent configuration written by setup | `crates/agents`, one module per agent | Claude Code, Codex, pi | every key setup adds is listed in its dry run and removed by `remove` | AC-004 |
| State database | `crates/store` migrations | the daemon only | forward-only; a database newer than the binary is refused before opening | migration tests on a fixture of each previous version |

## Data model and migration

Tables: `team`, `participant` (role, kind worker or attended, agent, credential hash, pid and
start time for workers, isolation level), `mail` (sender, recipient, body, client id unique per
sender, state, redelivered), `delivery` (mail, turn id, outcome), `turn` (participant, agent turn
id, state), `record` (append-only team record: refusals, starts, stops), `meta` (schema
version). Mail bodies are stored, never logged (REQ-039). The waiting view and status read
indexes on open states only, so their cost does not grow with history (REQ-036).

The first migration creates version 1. Each later binary embeds every migration; on start it
backs up the file, shows the downgrade notice, then migrates inside one transaction.

## Security

- The state directory is 0700, the database and socket 0600; the daemon refuses to start if
  they are wider (REQ-039).
- Credentials are random, stored hashed, given to a worker through its environment only, never
  logged. Mail bodies and credentials are separate types without `Display`, so they cannot be
  formatted into a log line by accident (proposed invariant 6).
- The daemon opens no network socket and makes no outbound call (proposed invariant 5).
- Setup states that Descant runs as the user and that level `none` prevents nothing.

## Risks

| ID | Risk | Response |
|---|---|---|
| RISK-001 | The owner reviews Rust slowly while learning it, and agent-written code outpaces review | `domain` stays pure and small; kernel state-machine packages get an independent review (D-001); each package's `reads` name the section that binds it |
| RISK-002 | An agent changes its turn signals in a new version | `agents` checks the agent version against a tested list (REQ-041); the Phase 0 notes name the version each mapping was observed on; the exit suite reruns per agent |
| RISK-003 | Matching an attended session's MCP child to its hooks by parent process id fails for some launch path | the registration records both ids and the health command reports a session whose tools are not linked; the fallback is a one-time `descant join` the Human runs in that session |
| RISK-004 | Claude Code's `Stop`-hook `block` path does not start a new matching turn as assumed | the spike checks it alongside waking; until confirmed, attended Claude Code takes mail only at `UserPromptSubmit` |
| RISK-005 | Codex project hooks need folder trust and per-hook hash trust in the Human's configuration | setup writes those entries, lists them in the dry run and removes them; workers rely on the app-server alone and need no hooks |
| RISK-006 | Tokio plus process supervision is the hardest Rust in the project | it lives only in `supervisor` and `daemon`; `supervisor` is the one crate allowed `unsafe`, for the system calls, each block commented |

## Verification

- `cargo xtask verify`: format, clippy with warnings as errors, all tests, the generated-schema
  diff, the dependency-direction check, and the pi extension's tests.
- Property tests on the mail lifecycle (any sequence of turn outcomes leaves every mail either
  acknowledged by a completed turn or pending).
- Crash tests: a child daemon killed with SIGKILL at each step (AC-002).
- Agent tests run against the real agents named in the Phase 0 notes, behind a flag, since they
  call model providers.
- The exit suite in the plan's last package runs every acceptance criterion of the brief.

## What changes in the living docs

- `docs/architecture/overview.md` is created: the one binary and its roles, the workspace and its
  dependency direction, the mail lifecycle, and where each agent's adapter lives.
- `docs/invariants.md` is created with these invariants, numbered there:
  1. mail is acknowledged only by a completed turn of the turn it was offered in
  (`CompletedTurn` constructible only by `OpenTurn::settle`; lifecycle property tests; each
  agent's mapping tested against recorded transcripts);
  2. every mail is committed before any delivery (test that the scheduler only reads
  committed rows; crash tests);
  3. every control-channel method has an authorization decision (exhaustive match);
  4. crate dependencies point one way and `domain` has no I/O (`cargo xtask verify`);
  5. the daemon opens no network connection (test under a network namespace);
  6. no mail body or credential is logged (types without `Display`; log scan in the exit suite);
  7. every non-final state has a reason and an acting party (exhaustive match).
- Glossary: *Founder* (the participant that founds a team, and the role it takes); *Batch* (the
  mail offered in one turn); *Control channel*; *Health command*.
- `docs/decisions.md`: D-002 to D-007 in force.
- `AGENTS.md`: the build, test and verify commands.

## Open questions

| ID | Question | Who answers | Blocks |
|---|---|---|---|
| Q-101 | How can a separate process start a turn in an idle attended session of each agent? | the spike | waking idle attended sessions; nothing in the plan |
