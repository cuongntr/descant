---
type: architecture
status: draft
owner: Repository owner
summary: How Descant is built today - one binary and its roles, the crates and their dependency direction, the store, the mail lifecycle, credentials, and how each coding agent runs as a worker.
---

# Architecture overview

## Decisions needed from the owner

1. **Make this file `active`:** it describes the code at the close of FEAT-002 (tag `v0.0.1`).

Describes the system as it is. Terms are the [glossary](../product/glossary.md)'s; the
decisions behind the structure are in [the register](../decisions.md). The archived
[FEAT-002 design](../features/FEAT-002-conversation/design.md) holds the reasoning and the
rejected alternatives in full; where it and this file differ, this file is current.

## One binary, several roles

Everything in Rust ships as one binary, `descant`, installed from the release archives with a
shell installer (D-008). Its subcommands play every role:

| Subcommand | Runs as | Does |
|---|---|---|
| `descant daemon start`, `stop` | the Human | starts or stops the one long-lived process per user |
| `descant daemon run` | that process | owns the store, supervises workers, delivers mail, enforces scores |
| `descant mcp --credential-file <path>` | a child of a Claude Code or Codex worker, over stdio | the agent tools; forwards each call to the daemon |
| `descant score check`, `team found`, `team close`, `send`, `inbox`, `start`, `stop`, `status`, `view`, `health` | the Human, or a script | the Human's participation and inspection |

Only the Human starts the daemon (`daemon start`, or `team found` when none runs). When it is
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
| `agents` | one module per coding agent: launch arguments, stream codecs, the mapping of events to a reported turn end, tested and breaking versions; the Human's `config.toml` | |
| `supervisor` | process groups, bounded writes to a worker's input, identity-checked kills, sweeps, reaping | depend on any workspace crate; it is the one crate allowed `unsafe`, for system calls |
| `daemon` | the Tokio shell: socket server, the writer task, one task per worker, delivery | decide a rule itself |
| `mcp` | the MCP server the Claude Code and Codex workers run | keep anything between calls |
| `tui` | `descant view`, a read-only client that asks `view` once a second | change state |
| `cli` | argument parsing and wiring only | |
| `adapters/pi` | Descant's extension for pi (TypeScript, on types generated from the schema), compiled and embedded in the binary | |
| `scores/` | the shipped scores `slp`, `lead-peer`, `council` and `advisor`, embedded in the binary | |

Dependency direction, checked by `cargo xtask check-deps` (rules in `xtask/src/deps.rs`):

```
score, store, protocol, agents  ->  domain
client      ->  protocol
mcp         ->  client, protocol
tui         ->  client, protocol, domain
daemon      ->  domain, score, store, protocol, agents, supervisor
cli         ->  daemon, client, mcp, tui, score, protocol, domain
supervisor, domain  ->  nothing in the workspace
```

A new coding agent is a new module in `agents`.

## Boundaries and contracts

| Contract | Home | Consumers | Compatibility rule |
|---|---|---|---|
| Control channel: JSON-RPC 2.0, one object per line, over a per-user Unix socket of mode 0600 (D-004) | `crates/protocol`; `schema/control.schema.json`, generated from the Rust types and committed (D-007) | `client` (the CLI, the view, `mcp`), the pi extension | a client sends its protocol version on connect and an exact match is required; the version rises with any method or field added |
| Agent tools `team`, `send`, `start` (D-005) | `crates/protocol`, the schema's `x-tools` | the three coding agents | names, parameters and refusal codes identical for every agent |
| Refusal codes | `domain` | every client | closed and never renamed: `daemon_unreachable`, `version_mismatch`, `not_registered`, `not_a_member`, `unknown_recipient`, `ambiguous_recipient`, `unknown_role`, `route_not_allowed`, `start_not_allowed`, `limit_reached`, `client_id_reused`; adding one is a contract change |
| Score file (D-006) | `crates/score`; `scores/` | score authors | `descant_score = 1`; a later format raises it and is refused by name; unknown keys are findings |
| Human configuration, `config.toml` | `crates/agents`; in `DESCANT_CONFIG_DIR`, else `$XDG_CONFIG_HOME/descant`, else `~/.config/descant` | the Human | a `[workers]` table sets each role's `agent` and `model`, `[workers.roles.<role>]` one role's; unknown keys are findings |
| State database | `crates/store/migrations` | the daemon only | forward-only; a database newer than the binary is refused before it is opened for writing |

A line that is not a call the daemon can serve gets JSON-RPC's own error code and no refusal
code: it is a fault of the client, not a decision about the caller. A call with bad arguments
(a score with findings, an unknown agent named at a start) gets the invalid-params code.

### Authorization

The daemon resolves the credential on a call to the Human or a worker, then `domain::authorize`
decides it. Every protocol method maps to an action in one exhaustive match, so a method cannot
be added without a decision.

| Method | Who may call it |
|---|---|
| `daemon.status`, `daemon.stop`, `team.found`, `team.close`, `inbox`, `status`, `view`, `health` | the Human |
| `team.describe`, `send`, `start` | any participant, as its team's score allows |
| `stop`, and `start` of a stopped worker | the Human, or the participant that started the worker |

The Human is one principal with a participant in each team it founds; a CLI call names its team,
or the only open one. A worker's credential belongs to one participant of one team. A team keeps
the score text it was founded from and is decided by it. A refusal within a team is appended to
the team's record before the reply.

## Data and state

One SQLite file per user, `descant.db` in the state directory, WAL, written by one writer task
(D-003). Tables: `human`, `team`, `participant`, `mail`, `turn`, `delivery`, `record` (the
append-only team record) and `meta`. Mail bodies are stored, never logged. The indexes that
`status`, `inbox`, `view` and a send read are partial or per team, each read with a limit, so
their time does not grow with history.

Each binary embeds every migration (four so far). On start the daemon refuses a newer database;
before an upgrade it copies the database with its WAL to `descant.db.v<version>-<ms>.bak`
(mode 0600), gives the downgrade notice, and migrates in one transaction.

The state directory is 0700; the database, socket and credential files 0600. Each participant's
credential is 32 random bytes, hashed in the database and in clear only in its file
(`human.credential`; `workers/<id>.credential`, deleted when the worker stops), never in a
process's arguments or environment. At daemon start every worker credential is cleared before
any call is served. At level `none` a credential identifies the caller; it does not stop a
worker that reads another participant's file with its shell.

## Mail and turns

Delivery is at least once. A mail is recorded once, offered in a batch bound to one open turn of
its recipient, and acknowledged only when that turn completes; a turn that ends otherwise returns
its batch marked redelivered. A worker has at most one open turn.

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
never acknowledged: it has no turns until attended sessions exist (FEAT-003); `inbox` and the
view show it and change nothing. A send with a client identifier already used by its sender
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
| Descant's tools | `descant mcp` as its one MCP server | `descant mcp` as an MCP server, approved | Descant's extension, written from the binary to `pi/descant-pi.js` in the state directory and loaded with `-e` |
| Sub-agents | disallowed; the tool list is checked at start | disabled; a sub-agent item in a turn counts as one used | none |
| A turn completes with | `result`, success, matched by `result_index` | `turn/completed`, status completed, matched by `turn.id` | `agent_settled`, not aborted, after a last stop of `stop` |

A worker that lists or uses a sub-agent tool is stopped, and `health` names it with the fix.
Under a role's `permissions = "refuse"` (the default) every permission request of the worker is
refused at once and written to the team's record; under `allow` nothing is asked. Isolation level
`none`, the only one so far, prevents no write anywhere the Human can write, and `start` says so.

## How to verify a change

| Command | Covers |
|---|---|
| `cargo xtask verify` | format; clippy pedantic with warnings as errors; every test; the generated schema and the pi extension's types and bundle against what is committed; the extension's tests; the dependency direction; last, the network-denied run |
| `cargo xtask offline` | the store, daemon and CLI tests named in `xtask/src/offline.rs`, inside an unprivileged user, network and mount namespace with only `lo`; `SKIPPED (not passed)` where the system forbids one |
| `cargo xtask exit` | `verify`, then every package's tests with the real agents (the `DESCANT_REAL_*` settings), recorded under `docs/research/` |
| the release workflow, on a version tag | the archives built by `cargo-dist`, installed with the shell installer on clean Linux containers (x64, arm64) and a clean macOS account before a draft release is made |

The tests against real agents run only when their settings name a login: they spend the agents'
quota.

## Known gaps

- A worker's process is recorded once it has started; a daemon killed between the start and that
  record leaves a process no later sweep looks for.
- On macOS a reused pid between the start-time check and the signal is possible; the window is
  noted in `supervisor`.
- A worker whose first start never succeeded keeps the agent it was added with in `status`.
- Recording a worker's process and its agent are two writes of the writer, not one transaction.
