---
type: design
status: archived
owner: Repository owner
summary: One Rust binary, a pure domain core in an async shell over one SQLite store; workers of three agents, mail delivered at least once and acknowledged only through a completed-turn proof.
feature: FEAT-002
review: FAIL by Codex (GPT-6, fifth independent review) at b0cfbbe; findings fixed in 0996186, not reviewed again; accepted by the owner on 2026-12-03
---

# FEAT-002 — Conversation — Design

What and why: [brief.md](brief.md). Evidence about the coding agents: their turn signals
([pi](../../research/turn-events-pi.md), [Claude Code](../../research/turn-events-claude-code.md),
[Codex](../../research/turn-events-codex.md)) and how they are wired as workers
([spike](../../research/spike-attended-sessions.md)). Every agent behaviour this design relies
on was observed there; where it was not, the design says so.

## Decisions

### Structural proposals

Accepted by the owner and in force in [the register](../../decisions.md).

| Proposal | Decision | Rejected | Cost to change later |
|---|---|---|---|
| Structure (D-002) | a Cargo workspace whose `domain` crate is pure (no I/O, no async, no clock) and whose shell is async (Tokio); crate dependencies point one way and a check enforces it | one crate (fast to start, erodes into a tangle); an actor framework (more to learn, hides control flow) | high: every crate is shaped by it |
| Store (D-003) | one SQLite file per user (bundled `rusqlite`), WAL, one writer task, forward-only migrations embedded in the binary, a backup before each migration | an embedded key-value store such as `redb` (no SQL, hand-written indexes); one file per team (no cross-team queries) | high: data lives in it |
| Control channel (D-004) | JSON-RPC 2.0, one JSON object per line, over a per-user Unix domain socket with mode 0600; every call carries a participant credential | HTTP on localhost (a network listener, against REQ-039); gRPC (heavy build, poor fit for TypeScript) | high: every client speaks it |
| Agent tools (D-005) | the tools are defined once, in `crates/protocol`; `descant mcp` serves them to Claude Code and Codex, and Descant's pi extension registers the same definitions in pi | MCP for pi too (pi starts MCP servers only with extensions enabled, which would load the Human's own extensions into every pi worker); native tools written per agent (three definitions that drift, against REQ-006) | medium |
| Score format (D-006) | TOML, with a required `descant_score = 1` version key | YAML (indentation errors, weaker positions for findings); KDL (unfamiliar); JSON (no comments) | high: users write these files |
| Wire types (D-007) | Rust types are the source; a JSON Schema generated from them is committed; TypeScript types are generated from that schema; a check fails when the committed schema differs from the generated one | a hand-written schema with Rust and TypeScript both generated; generated Rust is awkward to read and to learn from | medium |
| Install channel (D-008) | release archives per platform on the repository's GitHub releases, with a shell installer, both produced by `cargo-dist`; the pi extension is compiled to JavaScript at build time and embedded in the binary, so installing needs no Node | an npm package with per-platform binaries (needs Node, against REQ-044 for Claude Code and Codex users); Homebrew only (macOS only) | medium |

### Changes to D-001, which is in force

The owner accepted two changes to
[D-001](../../decisions/D-001-kernel-implementation-language.md), now made there:

- "one wire schema from which both sides' types are generated" becomes "one committed schema,
  generated from the Rust types, from which the TypeScript types are generated" (D-007).
- The fifth early check, the in-process sandbox, moves from "the earliest work packages" to
  Phase 4 planning, where the `sandbox` level is built. Nothing in Phase 1 needs it.

### What a credential protects in Phase 1

Decided in the [brief](brief.md#decisions), decision 3: at level `none` a credential identifies
the caller of an ordinary tool call; it does not stop a worker that reads another participant's
credential file with its shell from acting as that participant. Accepted for Phase 1.

## Boundaries

**Owns:** the daemon and its store; the control channel and its client; the score format and its
check; the four shipped scores; the agent tools; one worker driver per coding agent (Rust) and
pi's extension (TypeScript); the terminal view; the health command; install artifacts.

**Touches, does not own:** each agent's process, only for workers Descant started. A worker is
launched so that it reads none of the Human's hooks, MCP servers or extensions.

**Leaves alone:** everything in the brief's Out list; the Human's coding-agent configuration.

## Approach

### One binary, several roles

Everything in Rust ships as one binary, `descant` (REQ-044). Its subcommands play every role:

| Subcommand | Runs as | Does |
|---|---|---|
| `descant daemon start`, `stop` | the Human | starts or stops the one long-lived process per user |
| `descant daemon run` | that process | owns the store, supervises workers, delivers mail, enforces scores |
| `descant mcp --credential-file <path>` | a child of a Claude Code or Codex worker, over stdio | the agent tools; forwards each call to the daemon |
| `descant score check`, `team found`, `send`, `inbox`, `start`, `stop`, `status`, `view`, `health` | the Human, or a script | the Human's participation and inspection |

**Only the Human starts the daemon:** `daemon start`, and `team found` when no daemon runs. No
other subcommand starts it. When it is down, a tool call returns `daemon_unreachable` and every
CLI command that needs it refuses with the same reason. Nothing is queued anywhere but the store,
so mail sent while the daemon is down is refused, never dropped (REQ-038). An exclusive `flock`
on a file in the state directory keeps one daemon per user: a user has one state directory
(`$XDG_STATE_HOME/descant`, else `~/.local/state/descant`). `DESCANT_STATE_DIR` selects another
one, which is another Descant with its own database and daemon; it exists for tests and
development. The state directory and every directory above it must be changeable by this user
or root alone (sticky directories such as `/tmp` excepted), or the daemon and every client
refuse it, so no other user can put a socket where a client will send a credential.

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
  protocol/                control-channel messages and the agent tool definitions (serde + schemars)
  client/                  the control-channel client: connect, version check, credential, calls
  agents/                  one module per coding agent: worker launch arguments, stream codecs,
                           event -> domain turn-event mapping, tested versions
  supervisor/              process groups, bounded writes, identity-checked kill, reaping
  daemon/                  Tokio shell: socket server, writer task, delivery scheduler
  mcp/                     the MCP server: tool definitions from protocol, calls through client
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
client      ->  protocol
mcp         ->  client, protocol
tui         ->  client, protocol, domain
daemon      ->  domain, score, store, protocol, agents, supervisor
cli         ->  daemon, client, mcp, tui, score, protocol, domain
supervisor  ->  (nothing in the workspace)
domain      ->  (nothing in the workspace, and no I/O crate)
```

A new coding agent is a new module in `agents`; nothing else changes (Q-006 in the product PRD).
FEAT-003 adds a crate for attended sessions beside `mcp`.

### Participants and addressing

The participants of a team are the Human and its workers. A worker is a participant with an
identity that outlives its process: stopping and starting it again keeps its id, its role and
its pending mail, and gives it a new process, a new credential and a fresh agent session.

A mail is addressed to a participant id, or to a role name, which resolves to that role's one
running or stopped instance and is refused as `ambiguous_recipient` when there are several.

**Mail to the Human is never acknowledged in this feature.** Only a completed turn acknowledges
mail (glossary, *Acknowledge*), and the Human has no turns until an attended session joins in
FEAT-003. `descant inbox` and the view show the Human's mail and change nothing; it stays
pending, and the waiting view lists it as waiting on the Human.

### Mail lifecycle

Delivery is **at least once**. A mail is recorded once, then:

```
recorded --offer(batch, turn)--> offered --turn completed--> acknowledged
   ^                                 |
   +---- turn ended unfinished ------+   (redelivered = true)
```

All pending mail for a worker is offered as **one batch bound to one open turn**; the turn's end
settles the whole batch. A worker has **at most one open turn**; the next batch waits for it to
end. Delivering a batch is three steps, each committed before the next starts:

1. **Offer.** One transaction opens a turn row (agent turn id still empty) and marks the batch
   offered in it.
2. **Write.** The batch is written to the worker's input, within the bounded wait.
3. **Bind.** The agent's own turn id, when it gives one, is stored on the turn: Codex's
   `turn.id` from the `turn/start` response; for Claude Code, the `result_index` its `result`
   will carry, which counts the prompts of one process from 0, an interrupted one included
   (recorded), so the batch written n-th to a process is bound to `n - 1`. pi gives none.

A completed signal settles the open turn only if it carries the bound id (Codex, Claude Code)
or, for pi, is the completion of the one open turn: a `result` with `subtype: success`,
`is_error: false` and `terminal_reason: completed`, or an `agent_settled`
with `aborted: false`; any other ends it unfinished. Phase 0 observed one `result` and one
`agent_settled` per prompt, and workers never receive a prompt while a turn is open, so pi's
pairing holds without an id; a Claude Code `result` with another index, a duplicate one
included, is stray, and one without an index is never a completion.

If `turn/start` returns an error or a response without a turn id, nothing is bound: the turn
ends unfinished, the batch is marked redelivered and the worker is stopped. A completion that
names no open turn (late, duplicated, or for a turn already ended) is written to the team record
and settles nothing; tests drive each of these through to the store.

Each worker's events are handled in order by one task, which commits the bind before it reads
the worker's next event, so a completion cannot be handled before its bind. A write that fails
(the pipe closed, or only part written) is treated like one that timed out. Whatever step a crash interrupts, the daemon kills the worker's process group
on restart (it is an orphan) and ends the open turn unfinished, so no later signal can be paired
with a stale batch. A turn ends:

| The open turn … | Ends as |
|---|---|
| gets the agent's completed signal with its own id | completed |
| gets an interrupted or failed signal | unfinished |
| belongs to a worker whose process exits | unfinished |
| is open when the daemon starts | unfinished |
| belongs to a worker whose input write did not finish within the bounded wait | unfinished, after the worker's process group is killed |

The last row is deliberate. A write that timed out may still be read later, and an agent that
reads it would run a turn Descant cannot pair with a batch; so the worker is killed, its batch
returns marked redelivered, and the waiting view shows it stopped and *not reading input*
(fault 4). Because delivery is at least once, a recipient can see a mail again after an
unfinished turn, marked as redelivered; mail it sent during that turn stays sent.

A running worker whose turns keep ending unfinished, as the agent reports them, is not offered
its batch again without pause (FEAT-002/WP-027; owner, 2026-12-08: pi at its provider's usage
limit failed 479 turns in 10 minutes). After the first such turn the batch is offered at once;
after the n-th in a row it waits 2^(n-1) seconds, up to 5 minutes; a completed turn ends the
count. Mail sent meanwhile joins the batch that waits. The count belongs to the worker's task,
so a start again begins it at nought. The waiting view shows the pending mail as to be offered,
by Descant, and the team's record holds each unfinished turn.

A send carries a client identifier, unique per sender. The same identifier with the same
recipient and body returns the first mail's id; with anything different it is refused as
`client_id_reused`.

### The turn proof

The guard has three layers:

- **Types, on the write path.** Every change to recorded mail or to turns leaves `domain` as a
  `domain::batch::Batch`: opening a turn together with the offer of the worker's pending mail;
  binding the agent's turn id; ending a turn together with every mail offered in it. A new
  mail's first row is `MailRow::recorded`, which the store's send writes with the sender and
  text. `Batch` and the changes in it have private fields, so no code outside `domain`
  can build one, and the store reads them through accessors. `CompletedTurn` has private fields
  and only `OpenTurn::settle(reported_end)` makes one, when the end says completed and names the
  open turn (its agent turn id when bound, none when not); any other matching end makes an
  `UnfinishedTurn`, and an end that does not match is `Stray` and hands the turn back. The only
  batch that acknowledges mail is `CompletedTurn::acknowledge(offered)`, which consumes the proof
  and checks that each mail was offered in that turn. `OpenTurn` is not `Clone`, and `settle` and
  `abandon` consume it.
- **The store's write rule.** Mail and turns are read from the store into plain values, which
  can be restored with any content, so the types alone do not stop a wrong value from being
  passed in. Each change therefore names the whole row it replaces, and the store applies a
  batch in **one transaction, all or nothing**, and only if: every row holds exactly the
  previous values its change names (a turn's row also its participant); a turn is opened only
  for a worker (the Human has none) and with every mail then pending for that worker offered in
  it; the worker has no other open turn afterwards; and no mail is left offered in a turn that
  is no longer open. A batch
  built from a value restored wrongly (a turn reopened after it ended, a binding dropped, a mail
  claimed offered, a recipient or redelivered mark changed) is refused and changes nothing. With
  the types, this is why no code outside `domain` can persist an acknowledged mail without a
  genuine `CompletedTurn` for the turn the store holds open (proposed invariant 1). Compile-fail
  tests show that building a proof, a batch or a change outside `domain`, or using a proof twice,
  does not compile, and that the store's reading does; the property tests run the write rule
  against a model store with forged restores.
- **Exhaustiveness.** Mail and turn states are enums; `clippy::wildcard_enum_match_arm` is denied
  in `domain`, so adding a state forces a decision in every function that matches on it.
- **One way to the database.** Only `store` depends on `rusqlite` (checked by
  `cargo xtask verify`), so no other crate can write mail state with SQL. The guarantee is
  against mistakes in Descant's own code paths, not against code that bypasses this structure.
- **Recorded transcripts, in `agents`.** The types guarantee acknowledgement *given a correct
  `ReportedEnd`*; any crate can build one, so the trusted boundary is each agent module's mapping
  from raw events to a `ReportedEnd`. Only the daemon's per-worker task calls `settle`, with the
  mapping's output. The mapping is tested against transcripts recorded from the real agent and
  against forged and mismatched events (a completion with another turn id, a `result` with an
  error subtype, a duplicate completion), kept as fixtures.

### Workers

`supervisor` starts each worker in its own process group with the arguments `agents` gives,
writes to its input only through a bounded queue with a timeout, records its pid with the
process start time and, on Linux, the boot id, since start times there count from each boot. A
worker recorded in another boot is not looked for; the three name one process unless the system
runs through all its pids within one tick of the start time's clock. Each worker starts in a new session (`setsid`), and every process of it
carries `DESCANT_WORKER=<scope>-<worker id>` in its environment, the scope being the first 16
hex digits of the SHA-256 of the state directory's path: worker ids are unique only within one
state directory, and the sweep kills any process of the user that carries the tag. After every stop, and at every daemon
start, `supervisor` lists the user's processes and kills each one whose environment carries a
recorded worker id, or whose session id is a recorded worker's session while that worker's
leader is still there (running, or not yet reaped) to prove the session is not a newer one under
a reused pid (`/proc` on Linux, `proc_listallpids`, `proc_pidinfo` and `KERN_PROCARGS2` on
macOS), one by one: it stops each of them first (`SIGSTOP`), listing again until it finds none
it has not stopped, then kills them all, so none starts another meanwhile and a leader stays
there to prove its session. A stop sweeps before it reaps the leader, so there the session always
counts; after a daemon kill, a worker whose leader is gone is found by its id alone. A process
whose environment cannot be read and that started after a worker is reported, not passed over.
A descendant that both starts its own session and clears its environment escapes; that is a
worker deliberately working around Descant, the case brief decision 3 accepts. On Linux it holds a `pidfd` from before reading the environment to the signal, so
a reused pid cannot be hit; on macOS it re-checks the process start time just before the signal,
and the remaining window is accepted and noted in the code. On daemon
start, a recorded worker whose pid and start time still match is an orphan from a killed daemon:
it is killed and its open turn ends unfinished. Phase 1 restarts nothing by itself; the waiting
view shows the worker stopped and who may start it again.

**Where and how a worker runs**, accepted by the owner on 2026-12-07. A team keeps the directory
it was founded in (`team.found` carries the CLI's working directory), and every worker of the
team runs there. A worker is started again, with its id, role and pending mail, by `start`
naming the stopped participant; whoever may stop it may start it again, and it counts once
against its role's limit, as it did while stopped. The daemon writes a batch with a bounded wait
of 5 seconds. A worker's process is recorded once it has started; a daemon killed between the
start and that record leaves a process no later sweep looks for (a window of one store write).
When the daemon stops it stops every worker, so the next start finds none of them running.

A worker has one lifecycle at a time. A start of a running worker leaves it running; a start of a
worker that is ending waits for its end to be recorded, then starts it afresh; a stop waits until
the worker's end is recorded; once the daemon begins to stop, no worker starts. A worker's end is
seen when its output closes or its leader ends, whichever comes first, since a process it left
behind may hold its output open. A worker counts as stopped once its leader is gone and its sweep
failed at most on processes it could not check: processes of the user that started after the
worker and whose environment it could not read (a process that is not dumpable forbids it, as a
browser's sandboxed processes do). They may be anyone's; they are named in the team's record and
left running. A worker whose leader still runs, or whose sweep failed otherwise (the processes
could not be listed, a process it knew to be the worker's could not be signalled), keeps its
process recorded, without a credential, and is swept again before it starts, which it refuses
while that sweep fails so, and at every daemon start.
At daemon start every worker's credential is cleared before any call is served, so none of an
earlier run is honoured, whatever point that run was killed at.

**The agent's version and session.** Before each worker starts, the daemon finds the agent on
its `PATH` as an absolute path (a relative entry counts from the daemon's directory; a file the
daemon may not run is passed over) and asks that file for its version (`claude --version`, in a
process group of its own, not reaped until done with and killed whole after 10 seconds; a failed
exit is no version), then runs the same file as the worker, so a version
installed while the daemon runs counts and the version checked is the version run. `agents` keeps each agent's tested versions and the versions known to
break Descant, each with its reason (REQ-041). At a breaking version, or one that cannot be read,
the worker does not start, and the reason is in the answer and the team's record; at a version
that is not listed the worker starts, and the warning is in the answer and in the record of its
start. When a worker's session starts it lists its tools: a worker that lists a sub-agent tool,
which its launch arguments should have kept out, is stopped at once, its open turn ends
unfinished, and `health` names it with the fix until a worker of that agent starts a session that
lists none; Claude Code lists its tools again with each turn, and only a new process's first list
clears it. Codex lists no built-in tools: its checks at start (the table below) stand for the list,
and a sub-agent item in one of its turns is handled as a listed sub-agent tool. A worker gets the daemon's environment without the variables a Claude Code session
sets for its own processes (`claude_code::SESSION_VARIABLES`, such as its session id and
messaging token), since the daemon may be started from one; the Human's own, such as
`CLAUDE_CONFIG_DIR` or a login token, are kept.

Rejected: a shim process per worker that keeps its pipes open across daemon restarts. It would
let workers survive a daemon crash but doubles the process tree to supervise. Revisit if the
exit suite shows restart cost matters.

How each agent runs as a worker, as observed:

| | Claude Code | Codex | pi |
|---|---|---|---|
| Process | `claude -p --input-format stream-json --output-format stream-json --verbose --no-session-persistence` | `codex app-server` on stdio, thread started `ephemeral` | `pi --mode rpc --no-session` |
| Keeps the Human's configuration out | `--setting-sources project --strict-mcp-config --settings '{"disableAllHooks": true}'`: user settings are not read and the project's hooks do not run (observed with a sentinel project hook) | `--disable hooks`; each MCP server named in the Human's `config.toml` or in the working directory's `.codex/config.toml` disabled before launch with `-c mcp_servers.<name>.enabled=false`; app tools off with `-c features.apps=false` (all observed); once its thread starts, the worker is asked `config/read` and `mcpServerStatus/list`: hooks, app tools and both sub-agent settings must read as launched, every server other than Descant's must be disabled with no tools, and Descant's must have the launch's command, arguments and environment and nothing else, or the worker is stopped (fails closed; Codex lists no built-in tools, so the settings stand for the list; observed in 0.163.0 that the server list includes disabled servers) | `--no-extensions` (which also turns off pi's built-in extensions, its MCP support among them) `--no-skills --no-prompt-templates --no-themes --no-mcp --no-approve --offline`, then `-e` with Descant's extension; `--tools` names pi's own tools and Descant's, so no setting of the Human's adds or removes one (observed in Phase 0, flags of 1.8.0) |
| Descant's tools | `--mcp-config` with, as JSON, one stdio server `descant` running the daemon's binary, by the path it had when the daemon started (an upgrade that replaces the file leaves that path to the new binary, whose protocol the client then checks), as `descant mcp --credential-file <path>` with `DESCANT_STATE_DIR` set, both paths absolute; allowed by the server's name, `--allowedTools mcp__descant` | `-c mcp_servers.descant.*` with `default_tools_approval_mode = "approve"` | registered by Descant's extension, which the daemon writes from its binary to `pi/descant-pi.js` in the state directory and loads with `-e`; it reads the worker's credential file named by `DESCANT_CREDENTIAL_FILE` and the state directory in `DESCANT_STATE_DIR` |
| Sub-agents closed | `--disallowedTools "Agent Task"`; the `init` tool list is checked | `-c agents.enabled=false -c features.multi_agent_v2=false`, which Codex's source names as the reliable setting (observed: no agent tool listed); the settings are checked at start as above, and an item of type `collabAgentToolCall` or `subAgentActivity` in a turn is a sub-agent used, which `health` reports | pi has none of its own |
| A batch is given as | a user message on stdin | `turn/start`, once `initialize`, `thread/start` and both checks are answered, and never while a turn is open (a `turn/start` then would steer the open turn) | `prompt` |
| The turn ends with | `result` with `subtype: success`, `is_error: false` and `terminal_reason: completed`, matched by `result_index` | `turn/completed` of the worker's own thread with `status: completed` and no `error`, matched by `turn.id`; one read before the `turn/start` answer is held until the bind | `agent_settled` with `aborted: false` after a run whose last assistant `message_end` stopped with `stop` (a run the provider failed also settles with `aborted: false`, its last stop `error`), for the one open turn: a batch is written only while no run is open, and the turn is bound to an id the daemon counts, as for Claude Code; a `prompt` answered with `success: false`, or with a disposition other than `started`, starts no turn |

**Permission prompts of a worker**, by the role's choice in the score (brief, decision 1):

| Agent | `refuse` (default) | `allow` |
|---|---|---|
| Claude Code | `--permission-prompts none`: whatever would prompt is denied at once and listed in the result | `--permission-mode bypassPermissions` |
| Codex | the `untrusted` approval policy with the `read-only` sandbox, so whatever is not a plain read asks; the daemon answers each approval with `decline` (`denied` for the older approval requests, no permission granted, an elicitation declined) and every other request of the worker's with a JSON-RPC error, so no turn waits on an answer | `approvalPolicy: never` with the `danger-full-access` sandbox; a request that comes anyway is answered as under `refuse` |
| pi | pi's default tools (`read`, `bash`, `edit`, `write`) and Descant's, given with `--tools` in place of the Human's selection; Descant's extension asks (`ctx.ui.confirm`) before each call of a tool other than `read`, `grep`, `find`, `ls` and Descant's own, and blocks the call unless confirmed; the daemon answers each such request with `confirmed: false` and every other dialog with `cancelled: true` (owner, 2026-12-08: a role that refuses must meet a refusal the record can hold, which a read-only tool set never produces) | the same tools, nothing asked |

Each refusal is written to the team record. Isolation level `none` is recorded and shown for
every worker (REQ-028).

### Credentials

Each participant has a credential: 32 random bytes, stored hashed in the database and in clear
only in a file of mode 0600 in the state directory. Every control call carries one; the daemon
resolves it to a participant before any check. A credential never appears in a process's
arguments or environment, which other users or processes can read more easily than a 0600 file.

| Participant | Credential file | Read by |
|---|---|---|
| the Human | `human.credential`, written at the first `daemon start` | the CLI and the view |
| a worker | `workers/<id>.credential`, written when it starts, deleted when it stops | `descant mcp --credential-file <path>` (Claude Code, Codex); Descant's pi extension, given the path in `DESCANT_CREDENTIAL_FILE` |

The Human is **one principal** and a participant in every team it founds, with a separate
participant id in each. A CLI call names its team (`--team`, which may be left out when exactly
one team is open); the daemon authorizes the pair (principal, team), and a call naming a team the
Human is not in is refused with `not_a_member`. A worker's credential belongs to one participant
of one team, so its calls carry no team.

### Agent tools

Defined once in `crates/protocol` and part of the committed schema. Each agent shows them under
its own prefix (Claude Code `mcp__descant__send`; Codex likewise; pi the extension's names).

| Tool | Parameters | Calls | Returns |
|---|---|---|---|
| `team` | none | `team.describe` | the caller's team, role, and the participants and roles it may message or start |
| `send` | `to` (a participant id or a role name), `body`, `client_id` | `send` | the mail id |
| `start` | `role` | `start` | the new participant's id |

Each tool is one call of the control channel with the worker's credential and no team, since a
worker is in exactly one; a parameter beyond those listed is refused before any call. The
committed schema carries the tools (`x-tools`: description, parameters, method) for the pi
extension. A tool answers with the method's result as JSON text; a refused or failed call is a
tool error whose text is `{"refusal": <code>, "message": ...}`, with the code the CLI gets, or
the message alone when the call failed otherwise. `descant mcp` keeps nothing between calls: for
each one it connects to the daemon, so a daemon that is down is `daemon_unreachable` whatever
became of the credential file, then reads the credential file, so a stopped worker's call is
`not_registered`. A daemon that takes the connection and closes it before
answering `hello` is `daemon_unreachable`, for every client; a call whose connection breaks
before its answer is too, with the advice that a `send` given again with its `client_id` is
recorded at most once.

Refusal codes, closed and never renamed: `daemon_unreachable`, `version_mismatch`,
`not_registered`, `not_a_member`, `unknown_recipient`, `ambiguous_recipient`, `unknown_role`,
`route_not_allowed`, `start_not_allowed`, `limit_reached`, `client_id_reused`. Adding one is a
contract change. A line that is not a call the daemon can serve (not JSON, not a request, a call
before `hello`, a method not served yet) is answered with JSON-RPC's own error code and no
refusal code: it is a fault of the client, not a decision about the caller.

### Enforcement

`domain::authorize` decides every request. Every protocol method maps to an `Action` in one
exhaustive match (`Call::action` in `protocol`, where catch-all arms are denied), so a method
cannot be added without an authorization decision (proposed invariant 3). The daemon resolves the
credential to the Human or a worker (no credential, or one that matches no one, is
`not_registered`), then:

- a method of the daemon itself (`daemon.status`, `daemon.stop`, `team.found`) is the Human's
  alone; a worker's credential is `not_registered` for it;
- a call in a team is placed in the team it names, or the caller's only team; a team the caller
  is not in, or no team named when the Human has several or none, is `not_a_member`;
- there, `authorize(score, members, actor, action)` decides it against the score the team was
  founded from. A recipient that is a role name is judged by the route before it is resolved,
  so a forbidden route is `route_not_allowed` even while nobody holds the role; a participant id
  is resolved first and judged by its role. A start beyond a role's `max_instances` or the
  team's `max_participants`, which counts the Human, is `limit_reached`.

Deciding and writing run on the writer's thread, one call at a time. A refusal within a team is
appended to the team's record before the reply is sent; one that never reached a team (no
credential, another team, a Human's method) has no record to go in and is only replied.

### Scores

A score declares roles, `may_message`, `may_start`, per-role `max_instances` and `permissions`
(`refuse` or `allow`), team `limits`, the role the founding participant takes, and per-role
`isolation` (only `none` in Phase 1). Which coding agent and model plays each role comes from the
Human's configuration file, `config.toml` in the configuration directory, not the score.
Its layout, accepted by the owner on 2026-12-07: a `[workers]` table sets the `agent` and
`model` of every role, and a `[workers.roles.<role>]` table sets either for one role name, in
any team. With no file, or a key left out, a worker runs Claude Code (`claude-code`) with the
agent's own default model. The Human may instead name a new worker's agent and model when
starting it, `descant start <role> --agent <agent> --model <model>` (FEAT-002/WP-026; owner,
2026-12-08), so one role can have workers on several agents, as AC-022's `council` does; a model
named alone is for the agent the file sets, and an agent named alone runs its own default
model. The worker keeps what was named for each start again, while a worker with nothing named
reads the file again at each of its starts. The participant's agent, which `status` and `view` show, is the one its latest start ran. A worker's start runs what the file sets: the agents
run on the Human's accounts. Unknown keys and agents are findings, reported as a score's are.
`score check` reports every finding at once with its line and the valid names; unknown keys,
including Phase 2's work rules, are findings.

The file's layout, accepted by the owner on 2026-12-05: top-level `descant_score`, `description`,
`founder`, a `[limits]` table (`max_participants`, default 8) and one `[roles.<name>]` table per
role, which lists the roles it `may_message` and `may_start` and sets `max_instances` (default
1), `permissions` (default `refuse`) and `isolation` (default `none`). A role name is lowercase
letters, digits and `-`, starting with a letter, so it never reads as a participant id. Work
rules will live in a `work` table, of the score or of a role; Phase 1 reports one as a finding
naming it. A role no participant can ever hold is a finding, of one of two kinds judged apart: no
chain of `may_start` from the founder reaches it (the fix is a route), or the shortest chain needs
more places than `max_participants` (the fix is the limit). The shipped scores are in `scores/` and embedded in the binary.

### Shipped scores

Accepted by the owner (brief, decision 4). "Messages" means may send mail to; each
route listed is allowed and every other is refused. Every team has at most 8 participants.

| Score | Founder takes | Roles | Messages | Starts |
|---|---|---|---|---|
| `slp` | supervisor | supervisor, lead, peer | supervisor ↔ lead; lead ↔ peer; peer ↔ peer | supervisor starts lead (at most 1); lead starts peer (at most 4) |
| `lead-peer` | lead | lead, peer | lead ↔ peer; peer ↔ peer | lead starts peer (at most 4) |
| `council` | chair | chair, member | chair ↔ member; member ↔ member | chair starts member (at most 5) |
| `advisor` | principal | principal, advisor | principal ↔ advisor | principal starts advisor (at most 1) |

### Control methods

| Method | Who may call it |
|---|---|
| `team.found`, `team.close`, `inbox`, `status`, `view`, `health` | the Human |
| `team.describe`, `send`, `start` | any participant, as its score allows |
| `stop`, and `start` of a stopped worker | the Human, or the participant that started the worker |

`team.found` takes the score's name and its text, which the team keeps and is decided by from
then on; the daemon checks it again. The team is named after the score, with `-2`, `-3`... when
that is taken, or as `--name` says; a team name follows the rule of a role name. A score with
findings or a name malformed or taken is answered with JSON-RPC's invalid-params code, a fault
of the call rather than a refusal. Until workers start (FEAT-002/WP-019), a start the score
allows is answered as a method not served yet.

`start` answers with the worker's id and, when there is one, a warning, such as an agent version
that is not among its tested ones. Its optional `agent` and `model` (WP-026) name a new worker's
agent and model; naming either is a fault of the call (invalid params) from a worker, in a start
again, with an agent Descant does not know, whose message lists the known ones, or with a model
`config.toml` would also refuse (empty, or starting with `-`, which the agent would read as an
option); `config.toml` is read only for what was not named. These faults
are decided after the score allows the start, and start nothing.

`team.describe` answers the caller's team, participant id and role, the participants it may
message (every member of a role its role may message, itself excepted), and the roles it may
message and start, under the score; a start may still meet a limit. `inbox` answers the mail
pending for the Human in every team, oldest first, each with its team, sender and text, read
through the index of pending mail; reading it changes nothing. A worker's credential is
`not_registered` for it, as for the Human's other methods.

`team.close` (FEAT-002/WP-014; owner, 2026-12-08) takes a team's name, always named. One
transaction on the writer's thread marks the team closed and writes it to the team's record;
then each of its workers is stopped, and the answer gives how many were and how many mails
stay unacknowledged. From the mark on, the team is in no principal's list of teams: a call
naming it, `team.close` again included, is `not_a_member` with a message saying it is closed;
a call naming no team chooses among open teams only; its workers' credentials go with their
stops, so their calls are `not_registered`. No new refusal code is added. A start already past
its decision when the mark is written cannot leave a worker running: recording a worker's
process is refused for a closed team, and the start stops the process. The team's record, mail
and participants are kept; its name stays taken. `inbox`, `status` and `health` leave closed
teams out, apart from one line each in `status`.

`status` (WP-014) answers, for each open team, its participants with role, kind, agent,
isolation level, state (running, stopped, or *unconfirmed*: a stop that failed with something
of the worker maybe still running) and starter; each mail not yet acknowledged with sender,
recipient, state and redelivered mark, without its text, except that of the mail to the Human,
which no turn acknowledges in Phase 1 and so accumulates, only the latest 20 are given, with
whether older is left out (`inbox` shows it all); the latest 20 refusals with their code; and
the [waiting view](#waiting-view) of those. Which workers run is read in the same step on the
writer's thread as the store, so a stop cannot fall between the two reads. `start` answers with the worker's isolation
level, and `descant start` states that level `none` prevents no write anywhere the Human can
write (AC-014).

`view` (FEAT-002/WP-018) answers what `status` answers and, for each open team in the order
they were founded, its latest 50 mails of any state (recorded, offered, acknowledged), newest
first, each with id, sender, recipient, state and redelivered mark, without its text, and
whether older mail exists. Given a team and a mail id (`{team, before}`), it answers only that
team's page: the 50 mails before that id, and whether older exists. The team is named as for
`team.close`, so an unknown or closed one is `not_a_member`; a team without a mail id, or a
mail id without a team, is answered with the invalid-params code. Each page is read through the
index of each team's mail, so its time grows with no team's history. The terminal view,
`descant view`, is its one caller: a read-only client that asks it once a second, there being
no subscription method, and pages back with it; it refuses to run without a terminal.

`health` answers the daemon's process, version and protocol, each open team with what is wrong with
it and the fix (in Phase 1: a kept score that no longer checks), and each agent with its
version and standing (tested, untested, breaking). An agent that is not installed is no problem;
one at a breaking version, whose version cannot be read, or whose last session listed a sub-agent
tool is. `descant health` adds what only the client
can see: a daemon that is down, speaks another protocol or sits in a state directory open to
others. It exits non-zero when anything is wrong.

### Waiting view

`domain::waiting(facts) -> Vec<WaitingItem>` maps every non-final state of a mail, turn or worker
to a reason and the party who must act, by exhaustive match (proposed invariant 7). A turn with
no event for 45 seconds is shown as *silent*, not as failed: time never acknowledges or
redelivers anything. `status` and `view` both render this list.

The facts are a team's open mail and its workers, read from the store, and, from the daemon's
memory, which workers' tasks run and how long each has gone without an event; the item names a
mail or a worker, and the party is a participant of the team or Descant itself:

| State | Reason | Acting party |
|---|---|---|
| mail recorded for the Human | unread: `descant inbox` shows it | the Human |
| mail recorded for a running worker with no open turn | to be offered | Descant |
| mail recorded for a running worker with an open turn | queued behind that turn | the worker |
| mail recorded for a stopped or unconfirmed worker | its recipient is stopped | the worker's starter, or the Human, who may start it again |
| mail offered in an open turn | in that turn | the worker |
| worker running with an open turn, an event within 45 s | working | the worker |
| worker running with an open turn, no event for 45 s | *silent* | its starter, or the Human, who may stop it |
| worker stopped with mail pending | stopped, and why (the process exited, *not reading input*, the daemon stopped, stopped by a participant, did not start) | its starter, or the Human, who may start it again |
| worker unconfirmed | its stop may have left processes | its starter, or the Human: a start again sweeps them first |

A running worker without an open turn, and a stopped one with no mail pending, wait on no one.
Fault 6 of the matrix does not arise in Phase 1: every prompt is refused at once, the refusal is
in the team's record and in `status`, and the turn goes on (owner, 2026-12-08). Why a worker
stopped is kept on its participant row from migration 2, so the view reads no history.

## Contracts

All are new; in Phase 1 every consumer ships in this repository, except the coding agents.

| Contract | Defined in | Consumers | Compatibility rule | Check |
|---|---|---|---|---|
| Control channel | `crates/protocol`, `schema/control.schema.json` | `client` (the CLI, the view, `mcp`), the pi extension | a client sends its protocol version on connect; Phase 1 requires an exact match and `health` reports a mismatch; the version rises with any method or field added, so a daemon older than its client refuses rather than drop what it does not know (2 since `view` and `start`'s `agent` and `model`, FEAT-002/WP-028); a stable external version is REQ-032, Phase 4 | regenerating the schema shows no diff; a pi-extension test against a real daemon |
| Agent tools | `crates/protocol`, [Agent tools](#agent-tools) | the three coding agents | names, parameters and refusal codes identical for every agent | brief, AC-005 |
| Score file | `crates/score`; `scores/` | score authors | `descant_score = 1`; a later format raises it and Phase 1 refuses it by name | `score check` on the shipped scores and on the finding fixtures |
| Human configuration | `crates/agents` (`config.toml` in `DESCANT_CONFIG_DIR`, else `$XDG_CONFIG_HOME/descant`, else `$HOME/.config/descant`) | the Human | unknown keys are findings | parse tests |
| State database | `crates/store` migrations | the daemon only | forward-only; a database newer than the binary is refused before opening | migration tests |

## Data model and migration

Tables: `human` (the Human's credential hash, one row), `team` (name, the score's name and
its text), `participant` (role, kind, agent, credential hash, unique, process id and start time,
isolation level), `mail` (sender, recipient, body, client id unique per sender, state,
redelivered), `turn` (participant, the agent's turn id, state), `delivery` (mail, turn, outcome),
`record` (append-only team record: refusals, starts, stops), `meta` (schema version). Mail bodies
are stored, never logged. The indexes the waiting view and status read cover open states only,
and each is read per recipient or with a limit, so the time does not grow with history
(REQ-036): the Human's mail, which stays recorded in Phase 1, is read latest first with a
limit, and a team's refusals through their own partial index; the indexes over all mail are the
unique sender and client identifier, which a send looks up, and each team's mail by id, which
`view` reads a page of at a time, latest first with a limit.

The first migration creates version 1. The second (WP-014; owner, 2026-12-08: a new migration
rather than an edit of the first, which release v0.0.0 holds) adds `team.closed_at`, the time
the team was closed, `participant.stopped_why`, why a worker last stopped, and a partial index
of each team's refusals, so `status` reads the latest without scanning the record. The third
(WP-026) adds `participant.chosen_agent` and `chosen_model`, the agent and model the Human named
at a worker's start, both NULL for a worker that follows `config.toml`, and a model only with an
agent. The fourth (WP-018) adds the index of each team's mail by id, so `view` reads a page of
it without scanning other teams' mail. Every later binary embeds all migrations; on start it
refuses a newer database, otherwise backs up the file, shows the downgrade notice and migrates
in one transaction. The newer-database check reads the version on a read-only connection
before the file is opened for writing, so the database and its WAL are left exactly as they
were; SQLite may create or update its shared-memory index (`-shm`) beside them, which holds no
data and which any later connection rebuilds. The owner accepted this guarantee on 2026-12-04,
over copying the file to check it. A file without a WAL, as every clean stop leaves it, holds
every commit in itself and is read as immutable, so nothing at all appears beside it.

Before an upgrade (FEAT-002/WP-003), `descant daemon start` reads the database's version
without changing it and shows the downgrade notice: the versions, that an older Descant refuses
the upgraded file, and that a copy is kept. Only then does it start the daemon; when it cannot
read the version, or the file is newer, it does not start it. The daemon, as
the only process with the state directory open, copies the database with what its WAL holds
(`VACUUM INTO`) to `descant.db.v<version>-<milliseconds>.bak` beside it, a new file of mode 0600
that never replaces another; a copy that cannot be made stops the start, with the file
unchanged. Then it writes the notice to its log, with where the copy is and how to put it back,
which `descant daemon start` passes on, without repeating the notice it showed. Only then do the migrations run, in one transaction. A
daemon started another way (`descant daemon run`) gives the notice in its log alone. In a build
with the `test-hooks` feature, a test-only migration, read from the file
`DESCANT_TEST_MIGRATION` names, stands for a later release's, and
`DESCANT_TEST_HOLD_MIGRATION` holds the daemon before it migrates (AC-017).

## Security

- The state directory is 0700; the database, socket and credential files 0600; the daemon
  refuses to start if they are wider (REQ-039).
- Credentials and mail bodies are separate types without `Display` or `Debug` output of their
  content, so they cannot be formatted into a log line (proposed invariant 6).
- The daemon opens no network socket and makes no outbound call (proposed invariant 5).
- `start` states that Descant runs workers as the user, that level `none` prevents nothing, and
  what a credential does not protect.

## Risks

| ID | Risk | Response |
|---|---|---|
| RISK-001 | The owner reviews Rust slowly while learning it, and agent-written code outpaces review | `domain` stays pure and small; packages touching the kernel's state machines get an independent review (D-001); each package's `reads` name the section that binds it |
| RISK-002 | An agent changes its signals or flags in a new version | `agents` checks each agent's version against its tested list (REQ-041); transcripts are re-recorded per new version; the exit suite reruns |
| RISK-003 | An agent version brings back a tool the launch settings closed | the worker's tool list is checked at every start and a worker with an unexpected sub-agent or MCP tool is stopped; `health` names it |
| RISK-004 | Tokio plus process supervision is the hardest Rust in the project | it lives only in `supervisor` and `daemon`; `supervisor` is the one crate allowed `unsafe`, for system calls, each block commented |

## Verification

- `cargo xtask verify`: format; clippy with warnings as errors, `pedantic`, and
  `wildcard_enum_match_arm` denied in `domain`; all tests; the generated-schema diff; the
  dependency-direction check; the pi extension (`adapters/pi`, Node 24): its types generated
  again from the committed schema and its bundle built again, failing when either differs from
  what is committed (D-001 early check 4), its type check, and its tests against a daemon of
  the tree under test; last, the network-denied run.
- Property tests on the mail lifecycle: any sequence of turn ends leaves every mail either
  acknowledged by a completed turn of the turn it was offered in, or pending.
- Compile-fail tests: code outside `domain` cannot construct `CompletedTurn`, a `Batch` or a
  change in one, nor use a proof twice.
- Crash tests: the daemon killed with SIGKILL after each step of send, offer and acknowledge.
- Agent tests run against the real agents behind a flag, since they call model providers; unit
  tests run on recorded transcripts. Claude Code's run when `DESCANT_REAL_CLAUDE_TOKEN_FILE`
  names a file holding a token from `claude setup-token`, given to the agent as
  `CLAUDE_CODE_OAUTH_TOKEN` with the user configuration in a temporary `CLAUDE_CONFIG_DIR`: a
  subscription login works, no API key is needed, and the Human's own configuration is neither
  read nor written. The daemon of those tests runs inside the test binary, so its workers run
  a `descant` binary the tests build from the tree under test, into a target directory of
  their own, as their MCP server. pi's run when `DESCANT_REAL_PI_AGENT_DIR` names a pi agent
  directory holding only a login; each test makes an agent directory of its own whose
  `auth.json` links to that login, so the Human's `~/.pi/agent` is neither read nor written.
- The exit suite, `cargo xtask exit` (WP-016), runs `verify` without the real agents' settings,
  then each package's tests with them, so every test against a real agent runs once, and
  writes `docs/research/exit-suite-feat-002-<date>.md`: the tree, the agents' versions, each
  criterion with the test targets that prove it, and each target's counts. A test against a real
  agent that fails is run once more, since the agents' answers vary from run to run; the
  record keeps the first failure, with its panic, beside the second result. AC-020 is the
  release workflow's install check on a tag, recorded in the same file.
- The network-denied run uses an unprivileged user and network namespace (`unshare -rn`) on
  Linux; where those are disabled the run is skipped and the skip is recorded, never passed.
  `cargo xtask offline` builds the test targets that prove AC-013's criteria (listed in
  `xtask/src/offline.rs`), then runs them whole inside `unshare -rnm`, after showing that
  only `lo` exists and that a connection to a public address fails. Since a user namespace
  shows `/` as owned by an unmapped user, which the state directory's check refuses, they run
  under a root of the namespace's own (a `tmpfs` holding the system directories and the
  workspace at their paths, and an empty `/tmp`), each in a nested user namespace where the
  user is themselves again, without the capabilities of the namespace's root. Where the
  namespace cannot be made, or the system is not Linux, the command prints
  `SKIPPED (not passed)` with the reason and exits 0.
- The exit suite measures send latency and the status and waiting-view latency at 100,000 mails.

## What changes in the living docs

- `docs/architecture/overview.md` is created: the one binary and its roles, who starts the
  daemon, the workspace and its dependency direction, the mail lifecycle and its delivery
  semantics, credentials, and how each agent runs as a worker.
- `docs/invariants.md` is created with these invariants, numbered there:
  1. mail is acknowledged only by a completed turn of the turn it was offered in (after a mail's
     first row, `MailRow::recorded`, the write path takes only a `Batch`, applied by the store's
     write rule; lifecycle property tests; transcript tests);
  2. every mail is committed before any delivery (scheduler reads committed rows only; crash tests);
  3. every control-channel method has an authorization decision (exhaustive match);
  4. crate dependencies point one way and `domain` has no I/O (`cargo xtask verify`);
  5. the daemon opens no network connection (network-namespace run);
  6. no mail body or credential is logged (types without content output; log scan in the exit suite);
  7. every non-final state has a reason and an acting party (exhaustive match, lint).
- Glossary: *Founder*; *Batch*; *Control channel*; *Health command*; *Redelivered*.
- `AGENTS.md`: the build, test and verify commands.
