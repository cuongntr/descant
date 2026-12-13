---
type: architecture
status: active
owner: Repository owner
summary: How Descant is built today - its binary, crates and their direction, the store, mail and turns, credentials, workers, and the Human's attended sessions.
---

# Architecture overview

Describes the system as it is. Terms are the [glossary](../product/glossary.md)'s; the
decisions behind the structure are in [the register](../decisions.md). The archived
[FEAT-002](../features/FEAT-002-conversation/design.md) and
[FEAT-003](../features/FEAT-003-attended-sessions/design.md) designs hold the reasoning and the
rejected alternatives in full; where they and this file differ, this file is current.

## One binary, several roles

Everything in Rust ships as one binary, `descant`, installed from the release archives with a
shell installer (D-008). Its subcommands play every role:

| Subcommand | Runs as | Does |
|---|---|---|
| `descant daemon start`, `stop` | the Human | starts or stops the one long-lived process per user |
| `descant daemon run` | that process | owns the store, supervises workers, delivers mail, enforces scores |
| `descant mcp --credential-file <path>` | a child of a Claude Code or Codex worker, over stdio | the agent tools; forwards each call to the daemon |
| `descant mcp --attended --state-dir <path>` | a child of the Human's own Claude Code or Codex session, over stdio | the attended tools, called as that session |
| `descant hook <agent> <event> --state-dir <path>` (hidden; `--wait` for Claude Code's waiter) | a hook of the Human's own Claude Code or Codex session | reports the session's turns, gives it its batch, waits to wake it |
| `descant pi-found --state-dir <path>` (hidden) | a child of Descant's extension in the Human's own pi session | the `found` tool, which the extension cannot carry out itself |
| `descant setup [--yes] [--remove] [--no-wait]` | the Human | lists, makes or takes out the entries in the Human's own agents' files that let their sessions attend |
| `descant score check`, `team found`, `team close`, `send`, `inbox`, `start`, `stop`, `status`, `view`, `health` | the Human, or a script | the Human's participation and inspection |

Only the Human starts the daemon: `daemon start`, `team found` when none runs, or the `found`
tool of an attended session, which is the Human's. When it is
down, a tool call is refused as `daemon_unreachable` and every CLI command that needs it refuses
too; nothing is queued anywhere but the store, so mail sent meanwhile is refused, never dropped.
One daemon runs per state directory (`$XDG_STATE_HOME/descant`, else `~/.local/state/descant`;
`DESCANT_STATE_DIR` selects another, for tests and development), held by an exclusive `flock`.
The state directory and every directory above it must be changeable by this user or root alone,
or the daemon and every client refuse it.

## Parts

Decisions are pure functions in `domain`; the shell reads facts from the store, asks `domain`
what to do, writes the result in one transaction, then performs the effects `domain` returns as
values (D-002).

| Part | Owns | Must not |
|---|---|---|
| `domain` | ids, the score model, routing and start rules, authorization, the mail and turn lifecycle and its proof types, refusal codes, the waiting-view projection | do I/O, run async code or read a clock; depend on any crate |
| `score` | parsing a score's TOML into `domain::Score`, with findings that carry line and valid names | |
| `store` | the SQLite file: schema, migrations, transactions, rows to and from `domain` types, the write rule | be bypassed: it is the only crate that may depend on `rusqlite` |
| `protocol` | the control channel's messages, the agent tool definitions, `PROTOCOL_VERSION`, the generated schema | |
| `client` | connecting to the daemon: version check, credential, calls | |
| `agents` | one module per coding agent: launch arguments, stream codecs, the mapping of events to a reported turn end, tested and breaking versions; the Human's `config.toml`; Claude Code's and Codex's hook input and output, and the batch's and the wake's marks | |
| `supervisor` | process groups, bounded writes to a worker's input, identity-checked kills, sweeps, reaping | depend on any workspace crate; it is the one crate allowed `unsafe`, for system calls |
| `daemon` | the Tokio shell: socket server, the writer task, one task per worker, delivery; attended sessions (`sessions`: registration, attendance, their turns, liveness) and waking them (`waking`) | decide a rule itself |
| `mcp` | the MCP server the Claude Code and Codex workers run, and its attended mode in the Human's own sessions | keep anything between calls |
| `attended` | the side of attended sessions that runs inside the agent: the hook command and its waiter; `descant setup` and its removal; what `health` says of the Human's own agents | |
| `tui` | `descant view`, a read-only client that asks `view` once a second | change state |
| `cli` | argument parsing and wiring only | |
| `adapters/pi` | Descant's extension for pi (TypeScript, on types generated from the schema), compiled and embedded in the binary; loaded into a pi worker, or, in its attended mode, into the Human's own pi session | |
| `scores/` | the shipped scores `slp`, `lead-peer`, `council` and `advisor`, embedded in the binary | |

Dependency direction, checked by `cargo xtask check-deps` (rules in `xtask/src/deps.rs`):

```
score, store, protocol, agents  ->  domain
client      ->  protocol
mcp         ->  client, protocol
attended    ->  client, protocol, agents
tui         ->  client, protocol, domain
daemon      ->  domain, score, store, protocol, agents, supervisor
cli         ->  daemon, client, mcp, tui, attended, score, protocol, domain
supervisor, domain  ->  nothing in the workspace
```

A new coding agent is a new module in `agents`.

## Boundaries and contracts

| Contract | Home | Consumers | Compatibility rule |
|---|---|---|---|
| Control channel: JSON-RPC 2.0, one object per line, over a per-user Unix socket of mode 0600 (D-004) | `crates/protocol`; `schema/control.schema.json`, generated from the Rust types and committed (D-007) | `client` (the CLI, the view, `mcp`, the hook command), the pi extension | a client sends its protocol version on connect and an exact match is required; the version rises with any method or field added |
| Agent tools (D-005): a worker's `team`, `send`, `start`; an attended session's `team`, `send`, `start`, `found {score, name?}`, `attend {team}` | `crates/protocol` (`Tool::WORKER`, `Tool::ATTENDED`), the schema's `x-tools` | the three coding agents | names, parameters and refusal codes identical for every agent |
| Hook command, `descant hook <agent> <event>`, reading the agent's hook input on stdin | `crates/attended`; the inputs in `crates/agents` | Claude Code and Codex | prints only what the agent is to be given, and exits 0 with nothing whenever Descant is absent or fails |
| The Human's agent files, as setup writes them ([Setup and removal](#setup-and-removal)) | `crates/attended` | the three coding agents | removal takes out exactly the entries that are Descant's, and lists every other difference from the backups |
| Refusal codes | `domain` | every client | closed and never renamed: `daemon_unreachable`, `version_mismatch`, `not_registered`, `not_a_member`, `unknown_recipient`, `ambiguous_recipient`, `unknown_role`, `route_not_allowed`, `start_not_allowed`, `limit_reached`, `client_id_reused`; adding one is a contract change |
| Score file (D-006) | `crates/score`; `scores/` | score authors | `descant_score = 1`; a later format raises it and is refused by name; unknown keys are findings |
| Human configuration, `config.toml` | `crates/agents`; in `DESCANT_CONFIG_DIR`, else `$XDG_CONFIG_HOME/descant`, else `~/.config/descant` | the Human | a `[workers]` table sets each role's `agent` and `model`, `[workers.roles.<role>]` one role's; unknown keys are findings |
| State database | `crates/store/src/migrations` | the daemon only | forward-only; a database newer than the binary is refused before it is opened for writing |

A line that is not a call the daemon can serve gets JSON-RPC's own error code and no refusal
code: it is a fault of the client, not a decision about the caller. A call with bad arguments
(a score with findings, an unknown agent named at a start) gets the invalid-params code.

### Authorization

A call carries either a participant's credential or, from an attended session, the session
(D-010): the registration key, the agent, and the agent's own session id or, for Claude Code's
MCP server, its parent `claude` process; for Codex also the `CODEX_HOME` and the `codex` its
hooks found. A call with neither, or both, is refused. The daemon resolves the caller to the
Human, a worker or a session, then `domain::authorize` decides it. Every protocol method maps to
an action in one exhaustive match, so a method cannot be added without a decision.

| Method | Who may call it |
|---|---|
| `daemon.status`, `daemon.stop`, `team.close`, `inbox`, `status`, `view`, `health` | the Human |
| `team.found` | the Human, or an attended session, which then attends the team |
| `team.describe`, `send`, `start` | any participant, as its team's score allows; an attended session as the Human's participant in the team it attends |
| `stop`, and `start` of a stopped worker | the Human (from the CLI, or the session attending the team), or the participant that started the worker |
| `session.register`, `session.end`, `session.turn_start`, `session.turn_end`, `session.wait`, `team.attend` | an attended session, about itself |
| `session.fault` | a holder of the registration key: a hook that cannot read its input cannot name its session |

The Human is one principal with a participant in each team it founds; a CLI call names its team,
or the only open one. A session acts only in the team it attends (D-009). A worker's credential
belongs to one participant of one team. A team keeps
the score text it was founded from and is decided by it. A refusal within a team is appended to
the team's record before the reply.

## Data and state

One SQLite file per user, `descant.db` in the state directory, WAL, written by one writer task
(D-003). Tables: `human`, `team`, `participant` (with `attended_by`, the session attending a
Human's participant), `mail`, `turn` (with the session a Human's turn was opened for),
`delivery`, `session` (attended sessions, open and ended), `record` (the append-only team
record) and `meta`. Mail bodies are stored, never logged. The indexes that
`status`, `inbox`, `view` and a send read are partial or per team, each read with a limit, so
their time does not grow with history.

Each binary embeds every migration (five so far). On start the daemon refuses a newer database;
before an upgrade it copies the database with its WAL to `descant.db.v<version>-<ms>.bak`
(mode 0600), gives the downgrade notice, and migrates in one transaction.

The state directory is 0700; the database, socket, credential files and the registration key
`attended.key` 0600. Each participant's
credential is 32 random bytes, hashed in the database and in clear only in its file
(`human.credential`; `workers/<id>.credential`, deleted when the worker stops), never in a
process's arguments or environment. At daemon start every worker credential is cleared before
any call is served. At level `none` a credential identifies the caller; it does not stop a
worker that reads another participant's file with its shell.

## Mail and turns

Delivery is at least once. A mail is recorded once, offered in a batch bound to one open turn of
its recipient, and acknowledged only when that turn completes; a turn that ends otherwise returns
its batch marked redelivered. A turn is a worker's, or the Human's participant's while a session
attends it ([Attended sessions](#attended-sessions)); each has at most one open turn.

Delivering a batch is three steps, each committed before the next: offer (open a turn, mark the
batch offered), write (to the worker's input within a 5-second bounded wait), bind (store the
agent's own turn id: Codex's `turn.id`, Claude Code's `result_index`, a count of the daemon's for
pi). Each worker's events are handled in order by one task. A turn ends:

| The open turn … | Ends as |
|---|---|
| gets the agent's completed signal for its own id | completed: its batch is acknowledged |
| gets an interrupted or failed signal | unfinished |
| belongs to a worker whose process exits | unfinished |
| is open when the daemon starts | unfinished |
| belongs to a worker whose input write did not finish in time | unfinished, after the worker's process group is killed (*not reading input*) |

A completion that names no open turn is written to the team's record and settles nothing.
After a worker's n-th unfinished turn in a row, n ≥ 2, its batch waits 2^(n-1) seconds, up to
5 minutes, before it is offered again; a completed turn ends the count. Mail to the Human is
acknowledged only by a completed turn of the session attending its team; while no session
attends, it waits, and `inbox` and the view show it and change nothing. A send with a client identifier already used by its sender
returns the first mail's id, or is refused as `client_id_reused` when anything differs.

The guard on acknowledgement has layers: the proof types in `domain` (`OpenTurn::settle` alone
makes a `CompletedTurn`, `CompletedTurn::acknowledge` alone makes the batch that acknowledges,
and no code outside `domain` can build a `Batch`); the store's write rule, which applies a batch
only when every row still holds the values its change names; exhaustive matches over mail and
turn states; and each agent module's mapping from raw events to a reported end, tested on
recorded transcripts. [Invariants](../invariants.md) INV-001 and INV-002 name their checks.

The waiting view, `domain::waiting`, maps every non-final state of a mail, turn or worker to a
reason and the party who must act; `status` and `view` render it. A turn with no event for 45
seconds is shown as *silent*; time never acknowledges or redelivers anything.

## Workers

A worker is a participant whose process Descant started; its id, role and pending mail outlive
the process, and `start` of a stopped worker gives it a new process, credential and agent session.
Every worker of a team runs in the directory the team was founded in. Its agent and model are
what the Human named at its first start (`descant start <role> --agent --model`), else what
`config.toml` sets for its role when it starts, else Claude Code with its default model.

`supervisor` starts each worker in its own session and process group, tagged in its environment
with `DESCANT_WORKER=<scope>-<id>`, and records its pid with the process start time (and, on
Linux, the boot id). After every stop and at every daemon start it sweeps: stops, then kills
every process of the user that carries a recorded worker's tag or session (`/proc` on Linux,
`libproc` on macOS, a `pidfd` on Linux against reused pids). A worker of a killed daemon is
killed at the next start and its open turn ends unfinished. Nothing restarts by itself.

Before each start the daemon finds the agent on its `PATH`, reads its version, and refuses a
version `agents` lists as breaking or cannot read, and warns at one not listed as tested. A worker
gets the daemon's environment without the variables a Claude Code session sets for its own
processes (`claude_code::SESSION_VARIABLES`).

How each agent runs as a worker:

| | Claude Code | Codex | pi |
|---|---|---|---|
| Process | `claude -p` with stream-json input and output, no session persistence | `codex app-server` on stdio, an ephemeral thread | `pi --mode rpc --no-session` |
| The Human's configuration kept out | user settings not read, hooks disabled, strict MCP config | hooks disabled, every MCP server of the Human's disabled, app tools off; the settings read back from the worker after start, which is stopped unless they read as launched | no extensions, skills, prompt templates, themes or MCP; `--tools` fixes the tool set |
| Descant's tools | `descant mcp` as its one MCP server | `descant mcp` as the MCP server `descant`, approved; when setup has added a `descant` server to the Human's `config.toml`, the launch enables it with its own command, and the check at start requires exactly that | Descant's extension, written from the binary to `pi/descant-pi.js` in the state directory and loaded with `-e` |
| Sub-agents | disallowed; the tool list is checked at start | disabled; a sub-agent item in a turn counts as one used | none |
| A turn completes with | `result`, success, matched by `result_index` | `turn/completed`, status completed, matched by `turn.id` | `agent_settled`, not aborted, after a last stop of `stop` |

A worker that lists or uses a sub-agent tool is stopped, and `health` names it with the fix.
Under a role's `permissions = "refuse"` (the default) every permission request of the worker is
refused at once and written to the team's record; under `allow` nothing is asked. Isolation level
`none`, the only one so far, prevents no write anywhere the Human can write, and `start` says so.

## Attended sessions

An attended session is a coding-agent session of the Human's own, of pi, Claude Code or Codex,
run with the entries [setup](#setup-and-removal) wrote into the agent's configuration. It takes
the Human's seat in the one team it attends (D-009): its tool calls are the Human's participant's
there, decided by the team's score as the CLI's are, and mail to the Human in that team is
delivered in its turns and acknowledged by them. The CLI goes on working beside it, as the same
participant.

**Identity** (D-010). Descant's hooks, its MCP server and its pi extension present the
registration key, `attended.key` in the state directory, read again at each call so that removal
revokes it, with the session as the agent names it: the session id in Claude Code's and Codex's
hook input, in Codex's `_meta` on each MCP call, and from pi's session manager; Claude Code gives
its MCP server no session id, so the server names its parent `claude` process, which the
session's hooks also run under, and the daemon maps one to the other. No tool has a parameter for
the identity. The key does not give the Human's daemon methods.

**Attending.** Any call that reaches the daemon with the key registers the session it names when
the daemon does not know it, so no call has to come first; a session first named by its process
alone gets its id at the next call that carries both. The session then attends at most one team:
the one its `found` founded (from a shipped score's name or a score file's absolute path, in the
session's directory, starting the daemon when none runs) or the one its `attend` named. `team`
from a session that attends nothing lists the Human's open teams; its `send` and `start` are
`not_a_member`. A session that founds or attends another team leaves the first; a session that
attends a team another session attends takes its place, and the other's later calls are
`not_a_member`, naming the team. Each change of attendance and the end of the open turn it
displaces are one transaction of the writer. A session stops attending at its end: Claude Code's
and Codex's `SessionEnd` hook, pi's `session_shutdown`, or, for Claude Code and pi, its process
found gone. A session started anew in the same process (Claude Code `/clear`, pi `/new`) attends
what its predecessor attended. Each change is written to the team's record.

**Turns.** Mail reaches an attended session only at the start of a turn, the one the person types
or one Descant wakes; a turn is opened only when mail is pending for the Human, with all of it, and
mail that arrives during a turn waits for its end.

| | Claude Code | Codex | pi |
|---|---|---|---|
| A turn starts | `UserPromptSubmit` hook, its `prompt_id` | `UserPromptSubmit` hook, its `turn_id` | the extension's `before_agent_start`, with a reference of its own per run |
| The batch is given as | the hook's `additionalContext` | the hook's `additionalContext` | a message the handler returns, added to the run |
| Completed | `Stop` hook with the same `prompt_id`, and the batch's mark in the session's transcript | `Stop` hook with the same `turn_id`, and the mark in the transcript | `agent_settled`, not aborted, after a last stop of `stop` |
| Unfinished | the next `UserPromptSubmit` (an interrupt gives no signal); `SessionEnd`; the process gone | `Interrupt` hook; `SessionEnd` | `agent_settled` aborted, or a last stop of `error`; `session_shutdown`; the process gone |

The batch's mark, `descant-batch:<turn>:<nonce>`, is what shows the model was given the batch: a
hook stopped or killed after the daemon answered leaves a turn whose batch the model never saw, so
the `Stop` hook reports completion only when the mark is in the transcript (`transcript_path`),
and otherwise the turn ends unfinished. pi needs no mark. Settling is the daemon's, as for
workers: an end that names no open turn is written to the team's record and settles nothing, and
a session's open turn ends unfinished at daemon start.

The hooks and the extension report every turn's start and end, with or without a batch, so the
daemon keeps, in memory, whether each session is busy, idle or unknown. Every session is unknown
when the daemon starts, and is never woken until it shows a turn (or, for pi, the extension
reports `ctx.isIdle()`).

**Waking.** While a session is idle and mail is pending for the Human in the team it attends,
the daemon wakes it for a turn; a busy session is never woken, and its turn's end starts the
wake.

- **Claude Code:** an asynchronous `Stop` hook with `asyncRewake`, the waiter
  (`descant hook claude-code Stop --wait`), starts at every turn's end and holds `session.wait`.
  Answered with a wake, it exits 2 with the wake's text, which Claude Code gives the session as a
  new turn. A session keeps one waiter; a newer one, the next prompt and the session's end release
  the older with no wake. The waiter's `timeout` is two hours, the longest observed to keep it
  alive: a session idle for longer, or busy since a turn the person interrupted (which gives no
  end), has no waiter, and its mail waits for the person's next prompt.
- **Codex:** the daemon runs `codex queue --thread <session id> --message <wake>` with the
  `CODEX_HOME` and the `codex` the session's hooks ran under. Codex starts the message as a turn
  when the session is next idle. Codex 0.163.0 holds a wake queued after the person interrupts a
  turn with Escape until the person's next prompt. At most one wake is queued per session until
  its next turn, and the command is never run twice for one wake: one that fails, or gives no
  answer within 10 seconds, may still have queued it, and the waiting view says so until the next
  turn.
- **pi:** the extension keeps `session.wait` open. Given a wake while pi is idle, it starts a run
  with `sendMessage(..., { triggerTurn: true })`; if pi has become busy meanwhile, it keeps the wake
  for its next `agent_settled`.

Every wake's text carries a mark, `descant-wake:<nonce>`. A turn is the person's when its start
carries no mark of a wake the daemon gave (for pi, when the extension did not start the run). The
daemon counts, per session and in memory, the wakes given since the person's last turn; at ten it
gives no more, and mail waits for the person's next prompt. A daemon start resets the count.

The waiting view gives the Human's mail in an attended team one of these reasons: in the session's
open turn; taken in a turn after the current one (busy); woken, taken in its next turn; woken,
unconfirmed, when `codex queue` failed; or not woken, taken at the person's next prompt, because
the waiter has ended, ten wakes were given without the person, or the session's state is unknown
since the daemon started.

**When the daemon is down.** Every hook, the server and the extension connect within one second
and take any failure as Descant absent: a hook prints nothing and exits 0, and the session goes
on as an ordinary one; a hook waits at most one second for each answer and three seconds in all.
A tool call answers `daemon_unreachable`, except `found`, which starts the daemon. While the
daemon is down the waiter calls again until its timeout. A hook or the extension that cannot
read its agent's input reports it with `session.fault`; the daemon keeps the latest per agent and
event until it stops, with the agent's version.

### Setup and removal

`descant setup` lists, for each agent it finds on `PATH` or by its home, every file it would
change and how, the backup it would make, and what setup means: Descant runs as the Human's user,
level `none` prevents nothing, which code goes into each agent and where, what the registration
key and credentials do not protect, that mail to the Human's session is input it may act on with
the Human's rights and agent configuration, also in turns a wake starts with no person present,
and that Codex runs the hooks only in sessions started with `--dangerously-bypass-hook-trust`,
which lifts its trust check for every hook of that session. It changes nothing. With `--yes` it
writes `attended.key` when absent, copies each file to `setup-backup/` in the state directory
before its first change, and adds:

| Agent | File (each agent's home variable respected) | Entries |
|---|---|---|
| Claude Code | user `settings.json` | hooks for `SessionStart`, `UserPromptSubmit`, `Stop` (twice: one synchronous, the waiter asynchronous with `asyncRewake` and a `timeout` of 7200 s), `SessionEnd`, each `<descant> hook claude-code <event> --state-dir <path>` |
| Claude Code | `~/.claude.json`, only through `claude mcp add --scope user` | the server `descant`: `<descant> mcp --attended --state-dir <path>` |
| Codex | `config.toml` | `[mcp_servers.descant]` with `command`, `args` and `default_tools_approval_mode = "approve"` |
| Codex | `hooks.json` | hooks for `SessionStart`, `UserPromptSubmit`, `Stop`, `Interrupt`, `SessionEnd`, each `<descant> hook codex <event> --state-dir <path>` |
| pi | `extensions/descant.js` in its agent directory | a loader (first line `// descant loader`) of `pi/descant-pi.js` in the state directory, which setup and each daemon start write from the binary |

An entry is Descant's when it has this form and names this state directory. Setup refuses an
agent whose files hold a `descant` server or loader not of this form, or Descant's entries naming
another state directory, and changes nothing for it. Each change is written to a new file renamed
into place, after reading the file again and refusing it if it changed since setup parsed it.
Setup and removal run one at a time, each holding an exclusive `flock` on a file of the state
directory for its whole run (`--no-wait` refuses instead of waiting); they warn while a process
of the agent runs, and are idempotent, so one stopped at any point finishes when run again. `descant setup --remove` lists Descant's entries and, with `--yes`, takes out
exactly those (the server through `claude mcp remove --scope user descant`), the key and the
loader, then lists every key that differs from the backups: the agent's own rewrites.

Workers run none of these entries (INV-008): Claude Code and pi workers read no user settings or
extensions, and a Codex worker runs with hooks disabled and its own `descant` server checked.

`descant health` says, for each of the Human's agents, from its home as setup finds it and so with
the daemon down, whether its setup is whole, absent or partial, and whether its attended sessions
can start sub-agents by the agent's own means: Claude Code unless its user settings deny the
`Agent` and `Task` tools, Codex unless its configuration turns both `agents.enabled` and
`features.multi_agent_v2` off, pi having none of its own. The sub-agent line is a report, not a
problem; a partial, unreadable or refused setup is a problem with its fix. The daemon's answer adds
each unreadable input reported with `session.fault`, as a problem naming the agent's version.

## How to verify a change

| Command | Covers |
|---|---|
| `cargo xtask verify` | format; clippy pedantic with warnings as errors; every test; the generated schema and the pi extension's types and bundle against what is committed; the extension's tests; the dependency direction; last, the network-denied run |
| `cargo xtask offline` | the store, daemon and CLI tests named in `xtask/src/offline.rs`, inside an unprivileged user, network and mount namespace with only `lo`; `SKIPPED (not passed)` where the system forbids one |
| `cargo xtask exit` | `verify`, then every test target once more with the real agents' settings, the real attended tests included; then builds this machine's release archive and installer with `dist build` and installs them on a clean `ubuntu:24.04` container (needs cargo-dist 0.34.0 and docker); then `upgrade-check`; a test against a real agent that fails runs again, three times at most, each run recorded; the record, under `docs/research/`, maps the acceptance criteria of FEAT-002, FEAT-003 and FEAT-004 to their targets |
| `cargo xtask upgrade-check` | release v0.0.2's archive for this machine, downloaded with `gh` and checked against its SHA-256, writes a team, a worker and a mail with a stand-in `pi`; this tree's binary must show the downgrade notice first, back up and migrate it and report the same team and mail; the release's binary must refuse the upgraded database and read the backup put in its place |
| the release workflow, on a version tag | the archives built by `cargo-dist`, installed with the shell installer on clean Linux containers (x64, arm64) and a clean macOS account before a draft release is made |

The tests against real agents run only when their settings name a login: they spend the agents'
quota. `DESCANT_REAL_CLAUDE_TOKEN_FILE` (a token from `claude setup-token`),
`DESCANT_REAL_CODEX_HOME` and `DESCANT_REAL_PI_AGENT_DIR` enable the workers' tests in
`crates/daemon/tests/real_*.rs` agent by agent. The real attended tests drive the Human's own
sessions in a pseudo-terminal, with agent homes of their own set up by `descant setup --yes`, and
compare the Human's own agent files before and after: `crates/cli/tests/real_attended_claude_code.rs`
needs the Claude Code setting, `real_attended.rs` all three.

## Known gaps

- A worker's process is recorded once it has started; a daemon killed between the start and that
  record leaves a process no later sweep looks for.
- On macOS a reused pid between the start-time check and the signal is possible; the window is
  noted in `supervisor`.
- A worker whose first start never succeeded keeps the agent it was added with in `status`.
- Recording a worker's process and its agent are two writes of the writer, not one transaction.
- An agent that writes its own file in the moment between setup's last read of it and setup's
  rename loses that write; setup's text says so. Two Descants of different state directories
  setting up one agent's home at the same moment are not kept apart.
- A Claude Code session idle for longer than its waiter's two hours is not woken; its mail waits
  for the person's next prompt.
