---
type: design
status: draft
owner: Repository owner
summary: One Rust binary, a pure domain core in an async shell over one SQLite store; mail is delivered at least once and acknowledged only through a completed-turn proof.
feature: FEAT-002
---

# FEAT-002 — Conversation — Design

What and why: [brief.md](brief.md). Evidence about the coding agents:
[pi](../../research/turn-events-pi.md), [Claude Code](../../research/turn-events-claude-code.md),
[Codex](../../research/turn-events-codex.md). Where this design relies on agent behaviour those
notes did not observe, it says so and the [spike](#spike-attended-sessions-and-agent-wiring)
confirms it before any package builds on it.

## Decisions needed from the owner

### Structural proposals

Each is under "Proposed" in [the register](../../decisions.md); accepting this design moves them
to "In force".

| Proposal | Decision | Rejected | Cost to change later |
|---|---|---|---|
| Structure (D-002) | a Cargo workspace whose `domain` crate is pure (no I/O, no async, no clock) and whose shell is async (Tokio); crate dependencies point one way and a check enforces it | one crate (fast to start, erodes into a tangle); an actor framework (more to learn, hides control flow) | high: every crate is shaped by it |
| Store (D-003) | one SQLite file per user (bundled `rusqlite`), WAL, one writer task, forward-only migrations embedded in the binary, a backup before each migration | an embedded key-value store such as `redb` (no SQL, hand-written indexes); one file per team (no cross-team queries) | high: data lives in it |
| Control channel (D-004) | JSON-RPC 2.0, one JSON object per line, over a per-user Unix domain socket with mode 0600; every call carries a participant credential | HTTP on localhost (a network listener, against REQ-039); gRPC (heavy build, poor fit for TypeScript) | high: every adapter speaks it |
| Agent tools (D-005) | one MCP server, the `descant mcp` subcommand, gives every agent the same tools; each agent's own hooks or extension carry only turn events and delivery | native tools per agent (three implementations that drift, against REQ-006) | medium |
| Score format (D-006) | TOML, with a required `descant_score = 1` version key | YAML (indentation errors, weaker positions for findings); KDL (unfamiliar); JSON (no comments) | high: users write these files |
| Wire types (D-007) | Rust types are the source; a JSON Schema generated from them is committed; TypeScript types are generated from that schema; a check fails when the committed schema differs from the generated one | a hand-written schema with Rust and TypeScript both generated, which is what D-001 literally says; generated Rust is awkward to read and to learn from | medium |
| Install channel (D-008) | release archives per platform on the repository's GitHub releases, with a shell installer, both produced by `cargo-dist`; the pi extension is compiled to JavaScript at build time and embedded in the binary, so installing needs no Node | an npm package with per-platform binaries (needs Node, against REQ-044 for Claude Code and Codex users); Homebrew only (macOS only) | medium |

The proposal D-007 reads D-001's "one wire schema from which both sides' types are generated" as
"one committed schema, generated from Rust, from which TypeScript is generated". Say if you want
the literal reading instead.

### Other decisions

1. **What a credential protects in Phase 1.** At isolation level `none` every worker runs as the
   Human's operating-system user, so it can read any file and any process environment the
   Human can, including other participants' credentials and the Human's own. A credential can
   therefore *identify* who makes a call through the tools, so scores are enforced against what
   agents do through Descant (REQ-011), but it cannot *contain* a worker that deliberately reads
   files with its shell. This is the product's stated non-goal ("security guarantees against a
   hostile worker at the `none` and `worktree` levels"); separation comes with `sandbox` (REQ-029)
   and separate credentials (REQ-030, Q-008). Recommended: accept, and say so in setup's text.
2. **A one-day spike before the attended-session packages**, defined
   [below](#spike-attended-sessions-and-agent-wiring). It gates the attended-session packages (WP-012 to WP-014)
   and the worker closure flags. Recommended: approve.
3. **D-001's fifth early check (the sandbox) moves to Phase 4 planning.** Nothing in Phase 1
   needs it. Recommended: approve.

## Boundaries

**Owns:** the daemon and its store; the control channel; the score format and its check; the
four shipped scores; the MCP tool server; one adapter per coding agent (kernel side in Rust,
pi's extension in TypeScript); setup and removal of what Descant adds to each agent's
configuration; the terminal view; the health command; install artifacts.

**Touches, does not own:** each coding agent's configuration files, only through setup and only
with a listed, backed-up, reversible change; each agent's process, only for workers Descant
started.

**Leaves alone:** everything in the brief's Out list; the Human's own sessions beyond the hooks,
MCP entry and extension that setup installs.

## Approach

### One binary, several roles

Everything in Rust ships as one binary, `descant` (REQ-044). Its subcommands play every role:

| Subcommand | Runs as | Does |
|---|---|---|
| `descant daemon start`, `stop` | the Human | starts or stops the one long-lived process per user |
| `descant daemon run` | that process | owns the store, supervises workers, delivers mail, enforces scores |
| `descant mcp` | a child of a coding agent, over stdio | the agent's tools; forwards each call to the daemon |
| `descant hook <agent> <event>` | a short-lived child of Claude Code or Codex | forwards one hook event to the daemon and prints the hook's answer |
| `descant setup`, `remove` | the Human | changes agent configuration; a dry run unless confirmed |
| `descant score check`, `team found`, `send`, `start`, `stop`, `status`, `view`, `health` | the Human, or a script | the Human's participation and inspection |

**Only the Human starts the daemon:** `daemon start`, and `team found` when no daemon runs. Hooks,
the MCP server and every other subcommand never start it. When the daemon is down they **fail
open**: a hook exits 0 with no answer, so the Human's session carries on as an ordinary session;
a tool call returns `daemon_unreachable`; `send` from the CLI refuses. Nothing is queued
anywhere but the store, so mail sent while the daemon is down is refused, never dropped
(REQ-038). An exclusive `flock` on a file in the state directory keeps one daemon per user.

### Functional core, imperative shell

The rule that keeps this extensible over years, and readable while the owner learns Rust:
**decisions are pure functions in `domain`; the shell only moves data in and out.** A handler in
the daemon reads facts from the store, asks `domain` what to do, writes the result in one
transaction, then performs the effects, which `domain` returns as values. Every rule of the
product can then be tested without a process, a socket or a clock, and the async code stays
thin.

### Workspace

```
Cargo.toml                 workspace; shared lints (see Verification)
crates/
  domain/                  pure: ids, score model, routing and start rules, mail lifecycle,
                           turn settlement, refusal codes, the waiting-view projection
  score/                   TOML -> domain::Score, with findings that carry line and alternatives
  store/                   SQLite: schema, migrations, transactions; rows <-> domain types
  protocol/                control-channel types and the MCP tool definitions (serde + schemars)
  agents/                  one module per coding agent: launch arguments, stream codecs, hook
                           payloads -> domain turn events, setup entries, tested versions
  supervisor/              process groups, bounded writes, identity-checked kill, reaping
  daemon/                  Tokio shell: socket server, writer task, delivery scheduler
  tui/                     the terminal view (ratatui), a read-only client of the daemon
  cli/                     the `descant` binary: argument parsing and wiring only
adapters/pi/               TypeScript extension for pi, on generated types; its own tests
scores/                    slp.toml, lead-peer.toml, council.toml, advisor.toml (embedded)
schema/                    control.schema.json, generated and committed (D-007)
xtask/                     `cargo xtask verify` and the other repository tasks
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

A new coding agent is a new module in `agents` with its setup entry and tested versions; nothing
else changes (Q-006 in the product PRD).

### Mail lifecycle

Delivery is **at least once**. A mail is recorded once, then:

```
recorded --offer(batch, turn)--> offered --turn completed--> acknowledged
   ^                                 |
   +---- turn ended unfinished ------+   (redelivered = true)
   +---- offer not taken ------------+   (redelivered unchanged)
```

Pending mail for a recipient is offered as **one batch bound to one open turn**; the turn's end
settles the whole batch. The rules for when a turn ends, which the research notes support:

| The open turn … | Ends as | Evidence |
|---|---|---|
| gets the agent's completed signal with its own id | completed | all three notes |
| gets an interrupted or failed signal | unfinished | all three notes |
| belongs to a worker whose process exits | unfinished | supervisor observes the exit |
| is open when the daemon starts | unfinished | the store |
| (attended Claude Code) is followed by `UserPromptSubmit` with a new `prompt_id` | unfinished | the note: an interrupted attended turn sends nothing, and the next sign is the next prompt |

A batch whose write to a worker's input does not finish within the bounded wait was never taken:
its mail returns to `recorded` without the redelivered mark, and the worker is shown as *not
reading input* (fault 4). Because delivery is at least once, a recipient can see a mail again
after an unfinished turn, marked as redelivered; mail it sent during that turn stays sent. The
redelivered mark is how an agent knows it may have answered already.

### The turn proof

The guard has three layers, and the design does not claim more than they give:

- **Types, in `domain::turn`.** `CompletedTurn` has private fields; its only constructor is
  `OpenTurn::settle(reported_end)`, which returns it only when the reported end says completed
  and carries the open turn's id. Every other end becomes `UnfinishedTurn`.
  `Mail::acknowledge(completed)` checks that the turn is the one the mail was offered in and
  returns an `Acknowledgement`. The store's only function that writes the acknowledged state
  takes an `Acknowledgement`. When the store loads rows it restores the persisted state through
  `Mail::restore`, which can reproduce a state but cannot change one, so no path through the
  public API turns an offered mail into an acknowledged one without a completed turn
  (proposed invariant 1). The turn-id comparisons are runtime checks with tests, not types.
- **Exhaustiveness.** Mail and turn states are enums; `clippy::wildcard_enum_match_arm` is denied
  in `domain`, so adding a state forces a decision in every function that matches on it.
- **Recorded transcripts, in `agents`.** Each agent module maps that agent's raw events to a
  `ReportedEnd` as its research note describes, and the mapping is tested against transcripts
  recorded from the real agent and kept as fixtures.

### Delivery

| Recipient | How a batch is given | How the turn ends | Observed? |
|---|---|---|---|
| Claude Code worker | a user message on `stream-json` stdin | `result`, matched by `result_index` | yes |
| Codex worker | `turn/start` on its `app-server` | `turn/completed` with `status`, matched by `turn.id` | yes |
| pi worker | `prompt` over `--mode rpc` | `agent_settled`, with a run id the extension attaches | events yes; the run id is Descant's own |
| attended Claude Code | context added by the `UserPromptSubmit` hook; the `Stop` hook continuing the session with the batch | `Stop` with the open `prompt_id`; a new `prompt_id` ends it unfinished | **no: the spike** |
| attended Codex | the same two hooks | `Stop` or `Interrupt` with the open `turn_id` | turn ends yes; delivery **no: the spike** |
| attended pi | the extension sends a user message | `agent_settled` | events yes; sending **no: the spike** |

A worker is woken whenever it is idle and mail is pending. An attended session takes mail at its
turn boundaries, by whichever paths the spike confirms; waking it while idle is part of the same
spike. A sent mail is committed before anything is written to any process (proposed invariant 2),
so a send returns in the time of one transaction whatever the recipient is doing (REQ-014).

### Spike: attended sessions and agent wiring

Timebox one working day, run before WP-011 to WP-014 (it is WP-010). Each condition is met or not met
for each named agent; the note goes to `docs/research/`.

1. **Wake while idle.** A separate process starts a turn in an idle attended session (Claude
   Code, Codex, pi).
2. **Deliver at a boundary.** `UserPromptSubmit` added context reaches the model (Claude Code,
   Codex); the `Stop` hook's `block` continues the session with given text, and the note records
   whether the continuation keeps the same `prompt_id` or `turn_id` and whether `Stop` fires
   again; the pi extension's message starts a run.
3. **Identity of an attended session.** A hook process and the MCP server process of one session
   can both find that session's agent process by walking up their ancestors, and the agent passes
   the configured environment to its MCP server (all three).
4. **pi and MCP.** pi loads an MCP server from its configuration and gives its tools to the model.
5. **Closing sub-agents.** The launch arguments the design names close each agent's own
   sub-agent facility for a worker (Claude Code, Codex; pi with `--no-extensions`).
6. **Codex hook trust.** The trust entry Codex writes for a hook can be computed by setup, or a
   documented command produces it.

**What a result changes:** a condition not met for an agent is written into this design as that
agent's limit, and if it touches a product requirement (waking, in brief decision 2), the owner
decides through a change before the attended package of that agent starts.

### Participants and credentials

Each participant has a credential: 32 random bytes, stored hashed, shown only to that
participant. Every control call carries one; the daemon resolves it to a participant before any
check.

| Participant | Gets its credential | From where |
|---|---|---|
| the Human | at `team found` or `daemon start` | a file in the state directory, mode 0600, read by the CLI and the view |
| a worker | when Descant starts it | the per-worker MCP configuration Descant passes on its command line (Claude Code `--mcp-config`, Codex `-c mcp_servers.descant.env`, pi's own configuration in the worker's directory), never by inheritance |
| an attended session | at registration | the daemon's answer to the session's first hook or extension call |

**Registering an attended session.** Setup writes a *registration key* (random, per user, mode
0600) into the hook, MCP and extension configuration it installs. A session's first hook call
presents the key, the agent's session id and the agent's process id, which the hook finds by
walking up its ancestors (spike condition 3). The daemon answers with the session's credential.
The MCP server of the same agent process presents the key and the same agent process id and
receives the same credential. Without the key nothing registers. A session only becomes a team
member when the Human founds a team from it or adds it; registering alone grants nothing.

What this does and does not protect is owner decision 1: it stops a participant from acting as
another through Descant's tools; it does not stop a worker with a shell from reading the key or
a credential from disk or from `/proc`.

### Agent tools

One MCP server, identical for every agent (REQ-006). The tool definitions live in
`crates/protocol` and are part of the committed schema.

| Tool | Parameters | Returns |
|---|---|---|
| `team` | none | the caller's team, role, and the participants and roles it may message or start |
| `send` | `to` (a participant id or a role name), `body`, `client_id` | the mail id; a repeat with the same `client_id` returns the first mail's id |
| `start` | `role` | the new participant's id |

Refusal codes, closed and never renamed: `daemon_unreachable`, `version_mismatch`,
`not_registered`, `not_a_member`, `unknown_recipient`, `unknown_role`, `route_not_allowed`,
`start_not_allowed`, `limit_reached`. Adding one is a contract change.

### Enforcement

One function, `domain::authorize(score, team, actor, action) -> Result<(), Refusal>`, decides
every request. Every protocol method maps to an `Action` in one exhaustive match, so a method
cannot be added without an authorization decision (proposed invariant 3). Each refusal is written
to the team's record in the same transaction as the reply.

### Workers

`supervisor` starts each worker in its own process group with the arguments `agents` gives,
writes to its input only through a bounded queue with a timeout, records its pid with the
process start time, and kills the group only after checking that pair still matches. On daemon
start, a recorded worker whose pid and start time still match is an orphan from a killed daemon:
it is killed and its open turn ends unfinished. Phase 1 restarts nothing by itself; the waiting
view shows the worker stopped and who may start it again.

Rejected: a shim process per worker that keeps its pipes open across daemon restarts. It would
let workers survive a daemon crash but doubles the process tree to supervise. Revisit if the
exit suite shows restart cost matters.

**Permission prompts of a worker**, by the role's choice in the score (brief decision 1):

| Agent | `refuse` (default) | `allow` |
|---|---|---|
| Claude Code | `--permission-prompts none`: anything that would prompt is denied at once and the agent continues | `--permission-mode bypassPermissions` |
| Codex | the daemon answers each `requestApproval` with `decline` at once | `approvalPolicy: never` with the `danger-full-access` sandbox |
| pi | pi never asks; Descant's extension blocks `bash`, `write` and `edit` in `tool_call` | the extension blocks nothing |

Each refusal is written to the team record. Isolation level `none` is recorded and shown for
every worker (REQ-028). Sub-agent closure per agent is spike condition 5.

### Scores

A score declares roles, `may_message`, `may_start`, per-role `max_instances` and `permissions`
(`refuse` or `allow`), team `limits`, the role the founding participant takes, and per-role
`isolation` (only `none` in Phase 1). Which coding agent and model plays each role comes from the
Human's configuration file, `config.toml` in the configuration directory, not the score.
`score check` reports every finding at once with its line and the valid names; unknown keys,
including Phase 2's work rules, are findings.

### Waiting view

`domain::waiting(facts) -> Vec<WaitingItem>` maps every non-final state of a mail, turn or worker
to a reason and the party who must act, by exhaustive match (proposed invariant 7). A turn with
no event for 45 seconds is shown as *silent*, not as failed: time never acknowledges or
redelivers anything. A permission prompt reported by an attended session's hook or extension is
shown as waiting on the Human. `status` and `view` both render this list.

## Contracts

All are new; in Phase 1 every consumer ships in this repository, except the coding agents.

| Contract | Defined in | Consumers | Compatibility rule | Check |
|---|---|---|---|---|
| Control channel | `crates/protocol`, `schema/control.schema.json` | `mcp`, `hook`, the CLI, the view, the pi extension | a client sends its protocol version on connect; Phase 1 requires an exact match and `health` reports a mismatch; a stable external version is REQ-032, Phase 4 | regenerating the schema shows no diff; a pi-extension test against a real daemon |
| Agent tools | `crates/protocol`, [Agent tools](#agent-tools) | the three coding agents | names, parameters and refusal codes identical for every agent | each agent lists its tools and the lists are compared (brief, AC-006) |
| Score file | `crates/score`; `scores/` | score authors | `descant_score = 1`; a later format raises it and Phase 1 refuses it by name | `score check` on the shipped scores and on the finding fixtures |
| Human configuration | `crates/cli` | the Human | unknown keys are findings | parse tests |
| Agent configuration written by setup | `crates/agents`, one module per agent | Claude Code, Codex, pi | every key setup adds is in its dry run and removed by `remove` | brief, AC-004 |
| State database | `crates/store` migrations | the daemon only | forward-only; a database newer than the binary is refused before opening | migration tests |

## Data model and migration

Tables: `team`, `participant` (role, kind, agent, credential hash, process id and start time,
isolation level), `mail` (sender, recipient, body, client id unique per sender, state,
redelivered), `turn` (participant, the agent's turn id, state), `delivery` (mail, turn, outcome),
`record` (append-only team record: refusals, starts, stops), `meta` (schema version). Mail bodies
are stored, never logged. Indexes cover open states only, so the waiting view and status do not
grow with history (REQ-036).

The first migration creates version 1. Every later binary embeds all migrations; on start it
refuses a newer database, otherwise backs up the file, shows the downgrade notice and migrates
in one transaction.

## Security

- The state directory is 0700, the database, socket, Human credential and registration key 0600;
  the daemon refuses to start if they are wider (REQ-039).
- Credentials and mail bodies are separate types without `Display` or `Debug` output of their
  content, so they cannot be formatted into a log line (proposed invariant 6).
- The daemon opens no network socket and makes no outbound call (proposed invariant 5).
- Setup states that Descant runs as the user, that level `none` prevents nothing, and what a
  credential does not protect (owner decision 1).

## Risks

| ID | Risk | Response |
|---|---|---|
| RISK-001 | The owner reviews Rust slowly while learning it, and agent-written code outpaces review | `domain` stays pure and small; packages touching the kernel's state machines get an independent review (D-001); each package's `reads` name the section that binds it |
| RISK-002 | An agent changes its turn signals in a new version | `agents` checks each agent's version against its tested list (REQ-041); transcripts are re-recorded per new version; the exit suite reruns |
| RISK-003 | A spike condition fails for an agent | the result becomes that agent's stated limit here, or a product change the owner decides; no package builds on an unconfirmed path |
| RISK-004 | Codex project hooks need folder trust and per-hook hash trust in the Human's configuration | setup writes, lists and removes those entries (spike condition 6); Codex workers use the app-server alone and need no hooks |
| RISK-005 | Tokio plus process supervision is the hardest Rust in the project | it lives only in `supervisor` and `daemon`; `supervisor` is the one crate allowed `unsafe`, for system calls, each block commented |

## Verification

- `cargo xtask verify`: format; clippy with warnings as errors, `pedantic`, and
  `wildcard_enum_match_arm` denied in `domain`; all tests; the generated-schema diff; the
  dependency-direction check; the pi extension's tests.
- Property tests on the mail lifecycle: any sequence of turn ends leaves every mail either
  acknowledged by a completed turn of the turn it was offered in, or pending.
- Crash tests: a daemon child killed with SIGKILL at each step of send, offer and acknowledge.
- Agent tests run against the real agents behind a flag, since they call model providers; unit
  tests run on recorded transcripts.
- The network-denied run uses an unprivileged user and network namespace (`unshare -rn`) on
  Linux; where those are disabled the run is skipped and the skip is recorded, never passed.
- The exit suite measures send latency and the status and waiting-view latency at 100,000 mails.

## What changes in the living docs

- `docs/architecture/overview.md` is created: the one binary and its roles, who starts the
  daemon, the workspace and its dependency direction, the mail lifecycle and its delivery
  semantics, credentials and registration, and where each agent's adapter lives.
- `docs/invariants.md` is created with these invariants, numbered there:
  1. mail is acknowledged only by a completed turn of the turn it was offered in (the
     `CompletedTurn` and `Acknowledgement` types; lifecycle property tests; transcript tests);
  2. every mail is committed before any delivery (scheduler reads committed rows only; crash tests);
  3. every control-channel method has an authorization decision (exhaustive match);
  4. crate dependencies point one way and `domain` has no I/O (`cargo xtask verify`);
  5. the daemon opens no network connection (network-namespace run);
  6. no mail body or credential is logged (types without content output; log scan in the exit suite);
  7. every non-final state has a reason and an acting party (exhaustive match, lint).
- Glossary: *Founder*; *Batch*; *Control channel*; *Health command*; *Registration key*;
  *Redelivered*.
- `docs/decisions.md`: D-002 to D-008 in force.
- `docs/product/prd.md`: whatever the spike makes the owner change about waking (brief decision 2).
- `AGENTS.md`: the build, test and verify commands.

## Open questions

| ID | Question | Who answers | Blocks |
|---|---|---|---|
| Q-101 | Which attended-session mechanisms work for each agent (the six spike conditions)? | the spike | WP-011 to WP-014 |
