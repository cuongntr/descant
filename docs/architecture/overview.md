---
type: architecture
status: active
owner: Repository owner
summary: How Descant is built today - binary, crates, contracts, store, mail and turns, workers, work with writers' copies and verification, attended sessions - at the level of its parts.
---

# Architecture overview

Describes the system as it is, at the level of its parts. Terms are the
[glossary](../product/glossary.md)'s; the decisions behind the structure are in
[the register](../decisions.md). Step-by-step flows, exact arguments and rejected alternatives
are in the code and in the archived designs of
[FEAT-002](../features/FEAT-002-conversation/design.md) (daemon, mail, workers),
[FEAT-003](../features/FEAT-003-attended-sessions/design.md) (attended sessions, setup) and
[FEAT-004](../features/FEAT-004-accountable-work/design.md) (work, Git, verification, role
cards, held workers); where they and this file differ, this file and the code are current.

## One binary, several roles

Everything in Rust ships as one binary, `descant`, installed from the release archives with a
shell installer (D-008). Its subcommands play every role:

| Subcommand | Runs as | Does |
|---|---|---|
| `daemon start`, `stop` | the Human | starts or stops the one long-lived process per user |
| `daemon run` | that process | owns the store, supervises workers, delivers mail, enforces scores |
| `mcp --credential-file <path> --tools <names>` | a child of a Claude Code or Codex worker | the agent tools of the worker's role, forwarded to the daemon |
| `mcp --attended --state-dir <path>` | a child of the Human's own Claude Code or Codex session | the attended tools, called as that session |
| `hook <agent> <event>` (hidden) | a hook of the Human's own Claude Code or Codex session | reports the session's turns, gives it its batch, waits to wake it |
| `pi-found` (hidden) | a child of Descant's extension in the Human's own pi session | the `found` tool, which the extension cannot carry out itself |
| `setup [--yes] [--remove]` | the Human | lists, makes or takes out the entries that let the Human's own sessions attend |
| `score check`, `team found\|close`, `send`, `inbox`, `start`, `stop`, `retry`, `assignment …`, `verification log`, `status`, `view`, `health` | the Human, or a script | the Human's participation, work and inspection |

Only the Human starts the daemon: `daemon start`, `team found` when none runs, or the `found`
tool of an attended session. While it is down, tool calls are refused as `daemon_unreachable`
and nothing is queued outside the store, so mail sent meanwhile is refused, never dropped. One
daemon runs per state directory (`$XDG_STATE_HOME/descant`, else `~/.local/state/descant`;
`DESCANT_STATE_DIR` selects another), held by an exclusive `flock`; a state directory that
another user could change is refused.

## Parts

Decisions are pure functions in `domain`; the shell reads facts from the store, asks `domain`
what to do, writes the result in one transaction, then performs the effects `domain` returns as
values (D-002).

| Part | Owns | Must not |
|---|---|---|
| `domain` | ids, the score model, routing and start rules, authorization, the mail and turn lifecycle and its proof types, the assignment lifecycle (`assignment`), role cards' team text (`card`), refusals, the waiting view, the words for what each isolation level does not prevent | do I/O, run async code or read a clock; depend on any crate |
| `score` | parsing a score's TOML into `domain::Score`, work rules and cards included, with findings that carry a line and the valid names | read files: prompt files' texts are given to it |
| `store` | the SQLite file: schema, migrations, transactions, the write rule | be bypassed: the only crate that may depend on `rusqlite` |
| `protocol` | the control channel's messages, the agent tools, `PROTOCOL_VERSION`, the generated schema | |
| `client` | connecting to the daemon (version check, credential, calls); reading a score's prompt files | |
| `agents` | one module per coding agent: launch arguments, stream codecs, the mapping of events to a turn's end, tested and breaking versions; the Human's `config.toml`; hook input and output | |
| `supervisor` | process groups, bounded writes to a worker's input, identity-checked kills, sweeps of workers and verification runs | depend on any workspace crate; it is the one crate allowed `unsafe` |
| `repo` | Git through its own `git` command with fixed arguments and hardened settings (D-012), and the check of a copy's configuration | depend on any workspace crate; be used by any crate but `daemon` |
| `daemon` | the Tokio shell: socket server, the writer task, one task per worker, delivery, attended sessions and waking, the work calls, writers' copies, the verification queue | decide a rule itself |
| `mcp` | the MCP server of workers and, in its attended mode, of the Human's own sessions | keep anything between calls |
| `attended` | what runs inside the Human's agent: the hook command and its waiter; `setup` and its removal; what `health` says of the Human's agents | |
| `tui` | `descant view`, a read-only client polling `view` once a second | change state |
| `cli` | argument parsing and wiring only | |
| `adapters/pi` | Descant's pi extension (TypeScript, on types generated from the schema), embedded in the binary; loaded into pi workers and, in attended mode, the Human's pi sessions | |
| `scores/` | the shipped scores `slp`, `lead-peer`, `lead-reviewer`, `council` and `advisor`, with their role cards in `scores/cards/`, embedded in the binary | |

Dependency direction, checked by `cargo xtask check-deps` (rules in `xtask/src/deps.rs`):

```
score, store, protocol, agents  ->  domain
client      ->  protocol
mcp         ->  client, protocol
attended    ->  client, protocol, agents
tui         ->  client, protocol, domain
daemon      ->  domain, score, store, protocol, agents, supervisor, repo
cli         ->  daemon, client, mcp, tui, attended, score, protocol, domain
supervisor, repo, domain  ->  nothing in the workspace
```

A new coding agent is a new module in `agents`.

## Boundaries and contracts

| Contract | Home | Consumers | Compatibility rule |
|---|---|---|---|
| Control channel: JSON-RPC 2.0, one object per line, over a per-user Unix socket of mode 0600 (D-004) | `crates/protocol`; `schema/control.schema.json`, generated and committed (D-007) | the CLI, the view, `mcp`, the hook command, the pi extension | exact protocol version match on connect; the version rises with any method or field added |
| Agent tools (D-005): `team`, `send`, `start`, `retry`; the work tools `create_assignment`, `dispatch`, `ask`, `answer`, `hand_back`, `verify`, `decide`, `abandon`, `reclaim`, `assignments`; for attended sessions also `found` and `attend` | `crates/protocol` (`Tool`), the schema's `x-tools` | the three coding agents | names, parameters and refusal codes identical for every agent; a worker lists those its role can use, fixed at launch |
| Refusal codes | `crates/protocol` (`Refusal`) | every client | closed and never renamed; adding one is a contract change |
| Hook command | `crates/attended`; inputs in `crates/agents` | Claude Code and Codex | prints only what the agent is to be given; exits 0 with nothing whenever Descant is absent or fails |
| The Human's agent files, as setup writes them | `crates/attended` | the three coding agents | removal takes out exactly Descant's entries and lists every other difference from the backups |
| Score file (D-006) | `crates/score`; `scores/` | score authors | `descant_score = 1`; unknown keys are findings; optional cards (`description`, `prompt`, `prompt_file`) and work rules (`work`, `isolation`, `require_verification`, `max_writers`); a `stall` key is a finding naming Phase 3 |
| A repository's verification, `.descant/verification.toml` (D-013) | `crates/daemon` (`verification`) | repository owners | `command` (argument list, no shell), `timeout_minutes` (default 60), `keep_ignored`; read at the assignment's base |
| The team's repository | `crates/repo`, `crates/daemon` | the Human, the accepting role | Descant writes only refs under `refs/descant/<team>/` and fetched objects (INV-011), and deletes nothing |
| Human configuration, `config.toml` | `crates/agents`; `DESCANT_CONFIG_DIR`, else `$XDG_CONFIG_HOME/descant` | the Human | `[workers]` sets each role's `agent` and `model`; unknown keys are findings |
| State database | `crates/store/src/migrations` | the daemon only | forward-only; a newer database is refused; `xtask upgrade-check` migrates one written by the last release |

A line that is not a call the daemon serves gets a JSON-RPC error code, not a refusal code; a
call with bad arguments gets the invalid-params code.

### Authorization

A call carries either a participant's credential or, from an attended session, the session's
identity (D-010). The daemon resolves the caller to the Human, a worker or a session, then
`domain::authorize` decides it; every protocol method maps to an action in one exhaustive match,
so a method cannot be added without a decision (INV-003). A refusal within a team is appended to
the team's record before the reply.

| Method | Who may call it |
|---|---|
| `daemon.*`, `team.close`, `inbox`, `status`, `view`, `health`, `verification.log` | the Human |
| `team.found` | the Human, or an attended session, which then attends the team |
| `team.describe`, `send`, `start` | any participant, as its team's score allows |
| `stop`, `retry`, `start` of a stopped worker | the Human, or the participant that started the worker; after three retries without a completed turn, `retry` the Human alone |
| the work methods | a participant whose role has the right the transition needs, decided with the transition in `domain::assignment`; `ask` and `hand_back` the assignee; refused `work_not_allowed` in a conversation-only team |
| `session.*`, `team.attend` | an attended session, about itself; `session.fault` any holder of the registration key, as a hook that cannot read its input cannot name its session |

The Human is one principal with a participant in each team it founds; an attended session acts
as that participant in the one team it attends (D-009). A worker's credential belongs to one
participant of one team. A team is decided by the score text it was founded from.

## Data and state

One SQLite file per user, `descant.db` in the state directory, WAL, one writer task (D-003).
Tables: `human`, `team` (with its cards, and for work its repository), `participant`, `mail`,
`turn`, `delivery`, `session`, `record` (the append-only team record) and `meta`; for work
`assignment`, `scope_path`, `lease`, `candidate`, `candidate_path`, `verification` and
`assignment_event` (append-only). Reads that views and sends make are indexed per team and
limited, so their time does not grow with history. Each binary embeds every migration; before
one it backs the database up (`descant.db.v<version>-<ms>.bak`) and gives the downgrade notice.

The state directory is 0700, and every secret or private file in it 0600: the database, the
socket, credentials (32 random bytes, hashed in the database, in clear only in their file, never
in arguments or environment), worker card files, verification logs and the registration key
`attended.key`. Writers' copies and each team's verification copy are under `copies/<team>/`.
At level `none` a credential identifies the caller; it does not stop a worker that reads another
participant's file with its shell. Mail bodies are stored, never logged (INV-006).

## Mail and turns

Delivery is at least once. A mail is recorded once, offered in a batch bound to one open turn of
its recipient, and acknowledged only when that turn completes (INV-001); a turn that ends
otherwise returns its batch marked redelivered. A worker's turn completes on its agent's own
signal for the turn's id; it ends unfinished on an interrupted or failed signal, on the
process's exit, on a write to its input that does not finish in 5 seconds (the process group is
then killed), or when the daemon starts with it open. After repeated unfinished turns a batch
waits, doubling up to 5 minutes, before it is offered again. Mail to the Human is acknowledged
only by a completed turn of the session attending its team; otherwise it waits, and `inbox` and
the view show it without changing it. A repeated send with the same client identifier returns
the first mail, or is refused `client_id_reused` when anything differs.

The guard on acknowledgement has layers: proof types in `domain` (only `OpenTurn::settle` makes a
`CompletedTurn`, and no code outside `domain` can build a `Batch`), the store's write rule,
exhaustive matches over states, and each agent module's mapping of raw events, tested on recorded
transcripts. [Invariants](../invariants.md) INV-001 and INV-002 name the checks.

**Kinds and replies.** A mail may carry a kind (`task`, `handback`, `rework`, `ask`, `note`) and
the mail it replies to, shown wherever the mail is. In a team with work rules the first three
come only from work notices; `alert` is Descant's alone. A reply must name a mail its sender
sent or received, else `unknown_mail`.

**Held workers.** A turn its agent reports failed because of the provider or the network counts
towards a hold; a completed turn ends the count, and anything else neither counts nor ends it.
At the second in a row the worker is held: no mail is offered to it, and one `alert` goes to the
participant that started it (the Human too when that one is not running) and to the dispatcher
of its assignment, in the same transaction as the hold (INV-010). An agent that signals within a
turn that it is waiting on its provider gives one alert per turn and holds nothing. `retry` ends
the hold and offers the batch again; after three retries without a completed turn only the
Human may retry. A hold survives restarts.

**Waiting view.** `domain::waiting` maps every non-final state of a mail, turn, worker,
assignment or lease to a reason and the party who must act (INV-007); `status` and `view` render
it. A turn with no event for 45 seconds is shown as *silent*; time never acknowledges or
redelivers anything.

## Workers

A worker is a participant whose process Descant started; its id, role and pending mail outlive
the process, and `start` of a stopped worker gives it a new process, credential and agent
session. It runs in the team's directory, or a writer in its own working copy. Its agent and
model are those named at its first start, else `config.toml`'s for its role, else Claude Code.
`supervisor` starts each in its own process group, tagged `DESCANT_WORKER=<scope>-<id>`, records
its pid with its start time, and after every stop and at every daemon start kills every process
carrying a recorded tag. Nothing restarts by itself. Before each start the daemon reads the
agent's version: a breaking one is refused, an untested one warned about.

| | Claude Code | Codex | pi |
|---|---|---|---|
| Process | `claude -p`, stream-json, no session persistence | `codex app-server`, an ephemeral thread | `pi --mode rpc --no-session` |
| The Human's configuration kept out (INV-008) | no user settings, hooks disabled, strict MCP config | hooks and the Human's MCP servers disabled, checked after start | no extensions, skills, templates or MCP; a fixed tool set |
| Descant's tools | `descant mcp` as its one MCP server | `descant mcp` as the server `descant` | Descant's extension, loaded with `-e` |
| Role card (D-015) | `--append-system-prompt-file` | `developerInstructions` | `--append-system-prompt` |
| A writer, under `permissions = "refuse"` | edits accepted, plain `git add\|commit\|status\|diff\|log` allowed | sandbox `workspace-write`, the copy's Git directory its one writable root, no network | edits and plain Git commands of those five run without asking |
| A turn completes with | `result` success, by `result_index` | `turn/completed`, by `turn.id` | `agent_settled`, not aborted |

Sub-agents are closed for every worker; one that lists or uses a sub-agent tool is stopped and
`health` names it. Under `permissions = "refuse"` (the default) every permission request is
refused at once and recorded; under `allow` nothing is asked. A writer's launch narrows what it
is asked about, not what it can reach.

The isolation levels that exist are `none` and `worktree`, and neither contains anything: a
worker can write anywhere its user can. `none` lets one writer at a time run in the team,
`worktree` several within disjoint scopes. Every view of a worker says what its level does not
prevent, in `domain`'s one sentence per level. Workers of one coding agent share its login
until separate role credentials (REQ-030, Phase 4).

## Work

A team whose score gives any role a `work` right works in the Git repository of its founder's
directory; `team found` refuses as `not_a_repository` outside one, or in a SHA-256 repository. A
score with no work right is conversation-only: no repository, no work tool, nothing below runs.
Descant calls Git only through `repo`, 2.32 or later (D-012).

**Rights.** A role's `work` lists what its participants may do: `create`, `dispatch` (and reclaim
a stopped holder's lease), `answer`, `decide` (accept, send back, abandon), `verify`, and `write`
(receive a writable dispatch, hold a lease, work in a copy of its own). Only a role with a right
receives assignments; an assignee asks and hands back with no further right. The Human's
participant has the founder's role's rights and never holds a lease. `require_verification` on
a deciding role makes an acceptance need a passed run of the accepted commit, else an override.
Shipped: in `slp` the Lead has every right but `write`, Peers `write` at `worktree`, the
Supervisor none; in `lead-reviewer` the Human's lead creates, dispatches and answers, peers
write, and a reviewer verifies and decides with `require_verification`. `lead-peer`, `council`
and `advisor` are conversation-only.

**Lifecycle.** An assignment has an outcome, a base commit (kept reachable under
`refs/descant/`), and, when writable, a scope of repository paths.

```
created --dispatch--> dispatched --hand_back--> handed_back --decide accept--> accepted
dispatched --ask / answer--> dispatched           handed_back --decide send_back--> dispatched
created, dispatched, handed_back --abandon--> abandoned      dispatched --reclaim--> created
```

Each transition is a pure function of `domain::assignment`, written in one transaction with its
`assignment_event`, its lease change and its notices (D-014, INV-010). A notice is an ordinary
mail naming the event, sent by the actor to the parties the transition concerns, with the kind
that fits it; notices follow work rights, not routes.

**Leases and copies.** A writer works in a copy of its own (D-011): a `git clone --shared` with
its Git directory under `copies/<team>/<participant>/`, kept across the worker's restarts; every
Git call on a copy goes through that copy's one queue. A participant holds at most one live
lease. A writable dispatch takes the lease, refused before anything changes as `writer_busy`,
`scope_conflict` (overlapping scopes, by path component) or `writer_limit` (`none`, or
`max_writers`, default 3); then discards whatever is uncommitted in the copy and checks out
`descant/<team>/<assignment>` at the base; then makes the lease live. A lease is released by
acceptance or abandonment, kept by a send back, superseded by a reclaim.

**Handback.** A writable handback names the commit at the copy's head on its branch, descending
from the base, with a clean tree. Descant fetches it into the team's repository as a candidate
under `refs/descant/`, and records its changed paths from Git's own comparison. A path outside
the scope is *contested* when another holding lease's scope or another open candidate has it.
A read-only handback carries a text.

**Verification.** `verify` queues a run of a candidate; a team's runs go one at a time and survive
a restart. A run reads `.descant/verification.toml` at the base, never at the candidate, cleans
the team's verification copy at the candidate, and runs the command there in its own tagged
process group, output to `verification/<run>.log` (capped at 64 MiB). Exit 0 is `passed`, any
other exit `failed`; a timeout, a signal, the cap, an escaped process or a run found running at
daemon start is `untrustworthy`; no definition is `undefined`. A result is bound to its commit
everywhere it is shown. A log's text never crosses the control channel.

**Acceptance and reclaim.** `decide accept` names the latest candidate; it needs an override with
a reason when paths are contested or required verification is missing. Acceptance changes only
the store (REQ-019): the accepted commit stays under `refs/descant/` for the accepting role to
integrate. `reclaim` is allowed only when the holder is a worker with no process recorded, else
`holder_running`; the old holder's later handback is refused `lease_superseded`. Nothing is
reclaimed on time.

**Closing a team with work** abandons its open assignments, releases its leases and ends its
runs in one transaction, then removes `copies/<team>/` without following symbolic links. Refs,
branches and logs stay.

**Git on a writer's copy.** A writer can change its copy's Git directory, so each call on a copy
first checks the copy's configuration against what Git writes at clone and refuses anything else
as `copy_tampered`; every call runs without the Human's or the system's Git configuration and
with hooks, the fsmonitor, pagers, external diffs and lazy fetch off (INV-008). A fetch into the
team's repository writes nothing there but refs under `refs/descant/` and objects (INV-011). The
exact settings are in `crates/repo`.

`status` and `view` give a team with work rules a `work` list: each open assignment with its
lease, latest candidate and latest run.

## Attended sessions

An attended session is a pi, Claude Code or Codex session of the Human's own, run with the
entries setup wrote. It takes the Human's seat in the one team it attends (D-009): its calls are
the Human's participant's, decided by the score, and mail to the Human there is delivered and
acknowledged in its turns. The CLI keeps working beside it, as the same participant.

**Identity** (D-010). Descant's hooks, MCP server and pi extension present the registration key,
read again at each call so that removal revokes it, with the session id the agent gives them;
Claude Code's MCP server, which gets no session id, names its parent `claude` process. No tool
has an identity parameter, so the model never chooses it.

**Attending.** A session attends at most one team: the one its `found` founded or its `attend`
named. Attending another team leaves the first; a newer session attending a team takes the place
of the older, whose later calls are `not_a_member`. A session stops attending at its end or when
its process is gone; `/clear` and pi's `/new` keep what was attended.

**Turns.** Mail reaches a session only at the start of a turn, the person's or one Descant wakes,
with all mail then pending; mail arriving during a turn waits for its end.

| | Claude Code | Codex | pi |
|---|---|---|---|
| Turn start, batch given | `UserPromptSubmit` hook, `additionalContext` | `UserPromptSubmit` hook, `additionalContext` | the extension's `before_agent_start` |
| Completed | `Stop` hook for that prompt, with the batch's mark in the transcript | `Stop` hook for that turn, with the mark in the transcript | `agent_settled`, not aborted |
| Waking an idle session | an asynchronous `Stop` hook (`asyncRewake`) waits up to two hours and exits with the wake | `codex queue` on the session's thread | the extension starts a run |

The batch's mark proves the model was given the batch; without it the turn ends unfinished. A
busy session is never woken. Every wake carries a mark, so the daemon tells the person's turns
from its own; after ten wakes without the person it wakes no more until the person's next
prompt. Each reason mail to the Human waits for is in the waiting view.

**Work tools and cards.** Claude Code and pi sessions list the work tools only while they attend
a team with work rules; Codex takes no later change to its tool list, so a Codex session lists
them always and is refused `work_not_allowed` outside such a team. A session gets the Human's
role card in the results of `found`, `attend` and `team`; pi's extension also adds it to each
run's system prompt.

**When the daemon is down** a hook prints nothing and exits 0 within three seconds, a tool call
answers `daemon_unreachable` (except `found`, which starts the daemon), and the session works as
an ordinary one (INV-009). A hook or extension that cannot read its agent's input reports it
with `session.fault`, which `health` shows.

**Setup and removal.** `descant setup` lists every file it would change in each agent it finds,
the backups, and what setup means for safety, and changes nothing; `--yes` writes the
registration key, backs each file up once to `setup-backup/`, and adds: for Claude Code, hooks in
its user `settings.json` and the MCP server `descant` through `claude mcp add`; for Codex, the
`descant` MCP server in `config.toml` and hooks in `hooks.json` (run only in sessions started with
`--dangerously-bypass-hook-trust`); for pi, a loader in its `extensions/`. An entry is Descant's
only in its exact form for this state directory; anything else is refused and left alone. Each
change is a re-read, a write and a rename, under a `flock`; `--remove` takes out exactly
Descant's entries and lists every other difference from the backups. Workers run none of these
entries (INV-008). `health` reports, per agent, whether setup is whole, absent or partial, and
whether its sessions can start sub-agents by the agent's own means.

## How to verify a change

| Command | Covers |
|---|---|
| `cargo xtask verify` | format; clippy pedantic as errors; every test; the generated schema and the pi bundle against what is committed; the extension's tests; the dependency direction; last, the network-denied run |
| `cargo xtask offline` | the scenario tests named in `xtask/src/offline.rs`, in a namespace with only `lo`; `SKIPPED` where the system forbids one |
| `cargo xtask exit` | `verify`, then every test target with the real agents, a release built with `dist` and installed on a clean `ubuntu:24.04` container, then `upgrade-check`; a failing real-agent test runs again up to three times; the record goes under `docs/research/` |
| `cargo xtask upgrade-check` | state written by release v0.0.2's own binary is migrated by this tree's, and the old binary refuses the result |
| the release workflow, on a version tag | `cargo-dist` archives installed on clean Linux (x64, arm64) and macOS before a draft release |

Tests against real agents run only when `DESCANT_REAL_CLAUDE_TOKEN_FILE`,
`DESCANT_REAL_CODEX_HOME` and `DESCANT_REAL_PI_AGENT_DIR` name a login: they spend quota. The
workers' are `crates/daemon/tests/real_*.rs`; the attended ones, in `crates/cli/tests/real_attended*.rs`,
drive real sessions in a pseudo-terminal and compare the Human's own agent files before and after.

## Known gaps

- A Codex writer has run only on Linux: on macOS its sandbox may treat the copy's separate Git
  directory differently, and no run there has shown it yet.
- A worker's process is recorded once it has started; a daemon killed between the start and that
  record leaves a process no later sweep looks for. Recording the process and its agent are two
  writes, not one transaction.
- On macOS a reused pid between the start-time check and the signal is possible.
- A worker whose first start never succeeded shows the agent it was added with in `status`.
- An agent that writes its own file between setup's last read and its rename loses that write;
  two Descants of different state directories setting up one agent's home at once are not kept
  apart.
- A Claude Code session idle for longer than two hours is not woken; its mail waits for the
  person's next prompt. Codex holds a wake queued after an Escape until the person's next prompt.
- Scopes are compared case-sensitively: on a case-insensitive file system `Src` and `src` are not
  seen to overlap.
- pi's extension refuses `-c` and `-C` after a writer's Git subcommand, so `git diff -C` and
  `git log -c` are asked, and refused under `refuse`.
- A writer that rewrites its copy's configuration between Descant's check and a Git call can
  select a clean or smudge filter; before Git 2.44 the check alone stops a lazy fetch.
- SHA-256 repositories are refused; repositories whose refs are in the reftable format are not
  covered by the test of INV-011.
- Codex 0.163.0 signals nothing during its first wait on a model at capacity, about six minutes,
  so no alert comes in that time.
- An acknowledged mail proves its turn completed, not that the agent acted on it: an agent that
  answers in prose instead of calling `send` is not detected.
