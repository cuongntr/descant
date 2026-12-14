---
type: architecture
status: active
owner: Repository owner
summary: How Descant is built today - binary, crates, store, mail and turns, workers, attended sessions, and work with writers' copies and verification.
---

# Architecture overview

Describes the system as it is. Terms are the [glossary](../product/glossary.md)'s; the
decisions behind the structure are in [the register](../decisions.md). The
[FEAT-002](../features/FEAT-002-conversation/design.md),
[FEAT-003](../features/FEAT-003-attended-sessions/design.md) and
[FEAT-004](../features/FEAT-004-accountable-work/design.md) designs hold the reasoning and the
rejected alternatives in full; where they and this file differ, this file is current.

## One binary, several roles

Everything in Rust ships as one binary, `descant`, installed from the release archives with a
shell installer (D-008). Its subcommands play every role:

| Subcommand | Runs as | Does |
|---|---|---|
| `descant daemon start`, `stop` | the Human | starts or stops the one long-lived process per user |
| `descant daemon run` | that process | owns the store, supervises workers, delivers mail, enforces scores |
| `descant mcp --credential-file <path> --tools <names>` | a child of a Claude Code or Codex worker, over stdio | the agent tools the daemon chose from the worker's role; forwards each call to the daemon |
| `descant mcp --attended --state-dir <path>` | a child of the Human's own Claude Code or Codex session, over stdio | the attended tools, called as that session |
| `descant hook <agent> <event> --state-dir <path>` (hidden; `--wait` for Claude Code's waiter) | a hook of the Human's own Claude Code or Codex session | reports the session's turns, gives it its batch, waits to wake it |
| `descant pi-found --state-dir <path>` (hidden) | a child of Descant's extension in the Human's own pi session | the `found` tool, which the extension cannot carry out itself |
| `descant setup [--yes] [--remove] [--no-wait]` | the Human | lists, makes or takes out the entries in the Human's own agents' files that let their sessions attend |
| `descant score check`, `team found`, `team close`, `send`, `inbox`, `start`, `stop`, `retry`, `assignment create\|dispatch\|answer\|verify\|decide\|abandon\|reclaim\|list\|show`, `verification log`, `status`, `view`, `health` | the Human, or a script | the Human's participation, work and inspection |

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
| `domain` | ids, the score model, routing and start rules, authorization, the mail and turn lifecycle and its proof types, the assignment lifecycle (`assignment`: states, transitions, work rights, scope overlap, contested paths, notices and their bodies), role cards' team text (`card`), refusals, the waiting-view projection, the words of what each isolation level does not prevent | do I/O, run async code or read a clock; depend on any crate |
| `score` | parsing a score's TOML into `domain::Score`, its work rules and role cards included, with findings that carry line and valid names | read files: prompt files' texts are given to it |
| `store` | the SQLite file: schema, migrations, transactions, rows to and from `domain` types, the write rule | be bypassed: it is the only crate that may depend on `rusqlite` |
| `protocol` | the control channel's messages, the agent tool definitions, `PROTOCOL_VERSION`, the generated schema | |
| `client` | connecting to the daemon: version check, credential, calls; reading a score's prompt files (`prompts`), for the CLI, `descant mcp` and `descant pi-found` | |
| `agents` | one module per coding agent: launch arguments, stream codecs, the mapping of events to a reported turn end, tested and breaking versions; the Human's `config.toml`; Claude Code's and Codex's hook input and output, and the batch's and the wake's marks | |
| `supervisor` | process groups, bounded writes to a worker's input, identity-checked kills, sweeps of workers and of verification runs, reaping | depend on any workspace crate; it is the one crate allowed `unsafe`, for system calls |
| `repo` | Git through its own `git` command, 2.32 or later, with fixed arguments and hardened settings (D-012): version, toplevel, clone, checkout, status, rev-parse, merge-base, fetch, diff, show, clean; the check of a copy's configuration | depend on any workspace crate; be used by any crate but `daemon` |
| `daemon` | the Tokio shell: socket server, the writer task, one task per worker, delivery; attended sessions (`sessions`: registration, attendance, their turns, liveness) and waking them (`waking`); the work calls and closing a team with work (`work`), writers' copies and their queues (`copies`), the verification queue and its runs (`verification`) | decide a rule itself |
| `mcp` | the MCP server the Claude Code and Codex workers run, and its attended mode in the Human's own sessions | keep anything between calls |
| `attended` | the side of attended sessions that runs inside the agent: the hook command and its waiter; `descant setup` and its removal; what `health` says of the Human's own agents | |
| `tui` | `descant view`, a read-only client that asks `view` once a second | change state |
| `cli` | argument parsing and wiring only | |
| `adapters/pi` | Descant's extension for pi (TypeScript, on types generated from the schema), compiled and embedded in the binary; loaded into a pi worker, or, in its attended mode, into the Human's own pi session | |
| `scores/` | the shipped scores `slp`, `lead-peer`, `council`, `advisor` and `lead-reviewer`, with their role cards in `scores/cards/`, embedded in the binary | |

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
| Control channel: JSON-RPC 2.0, one object per line, over a per-user Unix socket of mode 0600 (D-004) | `crates/protocol`; `schema/control.schema.json`, generated from the Rust types and committed (D-007) | `client` (the CLI, the view, `mcp`, the hook command), the pi extension | a client sends its protocol version on connect and an exact match is required; the version rises with any method or field added |
| Agent tools (D-005): `team`, `send`, `start`, `retry`; the work tools `create_assignment`, `dispatch`, `ask`, `answer`, `hand_back`, `verify`, `decide`, `abandon`, `reclaim`, `assignments`; an attended session's also `found {score, name?}` and `attend {team}`. A worker lists those its role can use, fixed at its launch; an attended session as [Attended sessions](#attended-sessions) says | `crates/protocol` (`Tool::WORKER`, `Tool::ATTENDED`), the schema's `x-tools` | the three coding agents | names, parameters and refusal codes identical for every agent |
| Hook command, `descant hook <agent> <event>`, reading the agent's hook input on stdin | `crates/attended`; the inputs in `crates/agents` | Claude Code and Codex | prints only what the agent is to be given, and exits 0 with nothing whenever Descant is absent or fails |
| The Human's agent files, as setup writes them ([Setup and removal](#setup-and-removal)) | `crates/attended` | the three coding agents | removal takes out exactly the entries that are Descant's, and lists every other difference from the backups |
| Refusal codes | `crates/protocol` (`Refusal`), from `domain`'s refusals | every client | closed and never renamed: `daemon_unreachable`, `version_mismatch`, `not_registered`, `not_a_member`, `unknown_recipient`, `ambiguous_recipient`, `unknown_role`, `route_not_allowed`, `start_not_allowed`, `limit_reached`, `client_id_reused`, `kind_reserved`, `unknown_mail`, `not_held`, `retries_exhausted`, and for work `not_a_repository`, `work_not_allowed`, `unknown_assignment`, `wrong_state`, `writer_busy`, `scope_conflict`, `writer_limit`, `copy_unusable`, `copy_tampered`, `copy_dirty`, `wrong_branch`, `not_head`, `not_descendant`, `no_change`, `not_latest`, `override_needed`, `holder_running`, `lease_superseded`; adding one is a contract change |
| Score file (D-006) | `crates/score`; `scores/` | score authors | `descant_score = 1`; a later format raises it and is refused by name; unknown keys are findings. Beside routes and limits a score may give a `description` and a `prompt` or `prompt_file` at the top and per role, and work rules: per role `work` (rights), `isolation` (`none` or `worktree`) and `require_verification`, and `max_writers` in `[limits]`; a `stall` key is a finding naming Phase 3 |
| A repository's verification, `.descant/verification.toml` (D-013) | `crates/daemon` (`verification`) | repository owners | `command` (an argument list, run without a shell), `timeout_minutes` (default 60), `keep_ignored` (default false), no other key; read at the assignment's base; a file that does not parse makes a run `undefined` with the reason |
| The team's repository | `crates/repo`, `crates/daemon` | the Human, the accepting role | Descant writes there only refs under `refs/descant/<team>/` and the objects a fetch brings (INV-011), and deletes nothing, also after the team closes |
| Human configuration, `config.toml` | `crates/agents`; in `DESCANT_CONFIG_DIR`, else `$XDG_CONFIG_HOME/descant`, else `~/.config/descant` | the Human | a `[workers]` table sets each role's `agent` and `model`, `[workers.roles.<role>]` one role's; unknown keys are findings |
| State database | `crates/store/src/migrations` | the daemon only | forward-only; a database newer than the binary is refused before it is opened for writing; `xtask upgrade-check` migrates one written by the last release's binary |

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
| `daemon.status`, `daemon.stop`, `team.close`, `inbox`, `status`, `view`, `health`, `verification.log` | the Human |
| `team.found` | the Human, or an attended session, which then attends the team |
| `team.describe`, `send`, `start` | any participant, as its team's score allows; an attended session as the Human's participant in the team it attends |
| `stop`, `retry`, and `start` of a stopped worker | the Human (from the CLI, or the session attending the team), or the participant that started the worker; after three retries without a completed turn, `retry` the Human alone |
| `create_assignment`, `dispatch`, `answer`, `verify`, `decide`, `abandon`, `reclaim` | a participant of a team with work rules whose role has the right the transition needs ([Work](#work)); `abandon` also the assignment's creator; an attended session as the Human's participant |
| `ask`, `hand_back` | the assignment's assignee; for a writable one, with its lease live |
| `assignments` | any participant of a team with work rules |
| `session.register`, `session.end`, `session.turn_start`, `session.turn_end`, `session.wait`, `team.attend` | an attended session, about itself |
| `session.fault` | a holder of the registration key: a hook that cannot read its input cannot name its session |

The Human is one principal with a participant in each team it founds; a CLI call names its team,
or the only open one. A session acts only in the team it attends (D-009). A worker's credential
belongs to one participant of one team. A team keeps the score text it was founded from and is
decided by it. A refusal within a team is appended to the team's record before the reply.

`domain::authorize` decides a work call's caller and team; the work right, the assignee and the
assignment's state are decided with the transition, in `domain::assignment`. Every work call in
a conversation-only team, or from a session that attends no team (unless a newer session took
its place there, which is `not_a_member`), is refused `work_not_allowed` before its recipient or
assignment is looked at.

## Data and state

One SQLite file per user, `descant.db` in the state directory, WAL, written by one writer task
(D-003). Tables: `human`, `team` (with the cards it was founded with, `prompts`, and for a team
with work rules its `repository` and `git_dir`), `participant` (with `attended_by`, the session
attending a Human's participant; `copy`, a writer's working copy; `held` and `retries`, a held
worker's), `mail` (with `kind`, `reply_to`, and `event`, the assignment event a notice
announces, unique per recipient), `turn` (with the session a Human's turn was opened for),
`delivery`, `session` (attended sessions, open and ended), `record` (the append-only team
record) and `meta`; for work, `assignment`, `scope_path`, `lease`, `candidate` and
`candidate_path`, `verification` (runs, with their commit and requester) and `assignment_event`
(append-only, enforced by triggers). Mail bodies are stored, never logged. The indexes that
`status`, `inbox`, `view` and a send read are partial or per team, each read with a limit, so
their time does not grow with history.

Each binary embeds every migration (seven so far). On start the daemon refuses a newer database;
before an upgrade it copies the database with its WAL to `descant.db.v<version>-<ms>.bak`
(mode 0600), gives the downgrade notice, and migrates in one transaction.

The state directory is 0700; the database, socket, credential files, role-card files
(`workers/<id>.card`, while the worker runs), verification logs (`verification/<run>.log`) and
the registration key `attended.key` 0600. Writers' copies and each team's verification copy are
under `copies/<team>/`. Each participant's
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
returns the first mail's id, or is refused as `client_id_reused` when anything differs, its kind
and reply included.

**Kinds and replies.** A mail may carry a kind, `task`, `handback`, `rework`, `ask` or `note`,
and the mail it replies to; both are shown in its batch, `inbox`, `status` and `view`, and left
out when unset. In a team with work rules, read from the score the daemon keeps for it, `task`,
`handback` and `rework` come only from work notices and `send` refuses them as
`kind_reserved`; `alert` is Descant's alone and refused everywhere. A `reply_to` must name a mail
of the same team that the sender sent or received, else `unknown_mail`, the same whether that
mail is missing or not the sender's to see.

**Held workers.** A turn the worker's agent reports failed because of its provider or the
network, or one the agent refuses to start for that reason, counts towards a hold; each agent
module classifies only the signals recorded for its agent as `provider`, and a token or usage
limit is `other`. An interruption, a stop, a crash, a restart or an `other` failure neither
counts nor ends the row; a completed turn ends it. At the second in a row the worker is held
(`participant.held`): no mail is offered to it and its batch stays pending. The turn's end, the
hold, its record and one `alert` mail per recipient are one transaction. The alert is sent from
the held worker, since a mail needs a sender, and every view renders it as Descant's; it goes to
the participant that started the worker, to the Human too when that is a worker not running,
and to the dispatcher of an assignment the worker holds, and gives the agent's error as a JSON
string cut to 300 characters. An agent that signals within a turn that it waits on its provider
(Claude Code's `api_retry`, pi's `auto_retry_start`, Codex's error with `willRetry`) gives one
alert per turn and holds nothing. `retry` ends the hold and offers the batch again, marked
redelivered; it is counted in `participant.retries` until the next completed turn, and after
three only the Human may retry. A hold outlives a daemon restart and a `stop` and `start`. The
agent's error text is carried like mail text and never logged.

The guard on acknowledgement has layers: the proof types in `domain` (`OpenTurn::settle` alone
makes a `CompletedTurn`, `CompletedTurn::acknowledge` alone makes the batch that acknowledges,
and no code outside `domain` can build a `Batch`); the store's write rule, which applies a batch
only when every row still holds the values its change names; exhaustive matches over mail and
turn states; and each agent module's mapping from raw events to a reported end, tested on
recorded transcripts. [Invariants](../invariants.md) INV-001 and INV-002 name their checks.

The waiting view, `domain::waiting`, maps every non-final state of a mail, turn or worker, and
of an assignment or lease ([Work](#work)), to a reason and the party who must act; `status` and
`view` render it. A held worker waits *held after failed turns*, with its retries, on the
participant that started it, or the Human when that is a worker not running. A turn with no
event for 45 seconds is shown as *silent*; time never acknowledges or redelivers anything.

## Workers

A worker is a participant whose process Descant started; its id, role and pending mail outlive
the process, and `start` of a stopped worker gives it a new process, credential and agent session.
A worker runs in the directory the team was founded in, and a writer, a worker whose role has
`write`, in its own working copy ([Work](#work)). Its agent and model are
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
| Descant's tools, those its role can use | `descant mcp --tools` as its one MCP server | `descant mcp` as the MCP server `descant`, approved; when setup has added a `descant` server to the Human's `config.toml`, the launch enables it with its own command, and the check at start requires exactly that | Descant's extension, written from the binary to `pi/descant-pi.js` in the state directory and loaded with `-e` |
| Role card (D-015), added to the agent's own instructions | `--append-system-prompt-file`, the 0600 card file | `developerInstructions` in `thread/start`, on its input; `baseInstructions` unset | `--append-system-prompt` naming the 0600 card file |
| A writer, under `permissions = "refuse"` | `--permission-mode acceptEdits`, with `Bash(git add:*)`, `Bash(git commit:*)`, `Bash(git status:*)`, `Bash(git diff:*)` and `Bash(git log:*)` allowed | sandbox `workspace-write` with the copy's Git directory its one writable root, no network, neither `/tmp` nor `$TMPDIR` writable, approval `never`; the thread starts only when `thread/start` reports that sandbox exactly | `DESCANT_WRITER=1` in its environment: the extension runs `edit`, `write` and a `bash` call that is one plain `git add`, `commit`, `status`, `diff` or `log` without asking |
| Sub-agents | disallowed; the tool list is checked at start | disabled; a sub-agent item in a turn counts as one used | none |
| A turn completes with | `result`, success, matched by `result_index` | `turn/completed`, status completed, matched by `turn.id` | `agent_settled`, not aborted, after a last stop of `stop` |

A worker that lists or uses a sub-agent tool is stopped, and `health` names it with the fix.
Under a role's `permissions = "refuse"` (the default) every permission request of the worker is
refused at once and written to the team's record; under `allow` nothing is asked, for writers as
for others. A writer's launch narrows its asking, not what it can reach: `edit` and `write` are
not bound to the copy. A plain Git command, for pi's extension, is `git` first, then one of the
five subcommands, then plain or quoted words: a shell operator, redirect, glob, `$`, backtick,
backslash or control character, a word before `git`, Git's own options before the subcommand,
and `-c`, `-C`, `--git-dir`, `--work-tree`, `--output`, `--exec-path`, `--namespace`,
`--config-env` or `--super-prefix` after it, refuse it; the dispatch notice and a writing role's
card tell the writer to run each Git command alone, from its copy's directory.

The isolation levels that exist are `none` and `worktree`, and neither contains anything: a
worker can write anywhere its user can, the team's repository and other copies included. `none`
lets one writer at a time run in the team, `worktree` several within disjoint scopes. `start`,
`status` and `view` say what each level does not prevent in `domain`'s one sentence per level,
and no product text calls either containment.

## Work

A team whose score gives any role a `work` right works in one Git repository, the one the
founder's working directory is in: `team found` records its top directory and Git directory
from `git rev-parse`, and refuses as `not_a_repository` outside a repository or in one whose
object format is SHA-256. A score with no work right is conversation-only: its team needs no
repository, its roles list no work tool, and nothing in this section runs for it. Descant runs
Git only through `repo` (D-012); `health` names a missing Git, or one older than 2.32, while an
open team has work rules, and a team whose repository's directories are gone.

**Rights.** A role's `work` lists what its participants may do:

| Right | Lets a participant of the role |
|---|---|
| `create` | create an assignment, and abandon one it created that is not handed back |
| `dispatch` | dispatch one to a participant whose role has a work right, and reclaim a lease whose holder has stopped |
| `answer` | answer a question on an assignment |
| `decide` | accept, send back or abandon a handed-back assignment, and abandon a dispatched one |
| `verify` | have Descant run the verification of a candidate |
| `write` | receive a writable dispatch: hold a lease, and work in a copy of its own |

An assignee asks about its assignment and hands it back with no right beyond being its assignee.
The Human's participant has the rights of the founder's role, whether through the CLI or an
attended session, and never holds a lease: the checker refuses `write` on the founder's role.
`require_verification` on a role with `decide` makes its acceptances need a passed run of the
accepted commit, else an override. Shipped: under `slp` the Lead has every right but `write`, each
Peer `write` at `worktree`, the Supervisor none; under `lead-reviewer` the Human's lead may
`create`, `dispatch` and `answer`, up to four peers `write` at `worktree`, and a reviewer the lead
starts may `verify` and `decide` with `require_verification`; both allow three writers.
`lead-peer`, `council` and `advisor` are conversation-only.

**The lifecycle.** An assignment has an outcome, a base commit (kept reachable by
`refs/descant/<team>/<assignment>/base`), whether it is writable, and for a writable one a scope
of repository-relative paths, `.` for all. It moves:

```
created --dispatch--> dispatched --hand_back--> handed_back --decide accept--> accepted
dispatched --ask / answer--> dispatched           handed_back --decide send_back--> dispatched
created, dispatched, handed_back --abandon--> abandoned      dispatched --reclaim--> created
```

Each transition is a pure function of `domain::assignment`, and is written in one transaction of
the writer (D-014, INV-010): the state, checked against what the call read as the write rule
checks mail; an `assignment_event` with its actor, time, kind and details; the lease's change;
and the notices. A notice is a `mail` row naming the event, sent by the actor, with the client
identifier `notice:<event>:<recipient>`, delivered and acknowledged as any mail; each recipient
gets one per event and the actor none. Dispatch notifies the assignee; ask, the dispatcher and
the live participants who may `answer`; answer, the assignee; handback, the dispatcher and the
live participants who may `decide`; decide, abandon and reclaim, the assignee and the
dispatcher; a verification's result, the participant that asked for it, from itself. Notices
follow the work rights, not `may_message`, and the checker notes where the two differ. A
notice's kind is `task` for a dispatch, `rework` for a send back, `handback`, `ask`, else `note`;
an answer replies to the ask notice its answerer received, a decision to the handback notice its
decider received.

**Leases and writers' copies.** A writer starts, at its first start, in a copy of its own
(D-011): `git clone --shared --no-checkout --separate-git-dir` into
`copies/<team>/<participant>/git` with its tree in `.../tree`, then a detached checkout of the
repository's `HEAD`. The copy reads the team's objects through Git's alternates, is kept across
the worker's restarts, and counts as made only once its checkout succeeded. Every Git call on a
copy goes through that copy's one queue. A lease is (assignment, holder, scope, level, state:
preparing, live, released, superseded); a participant holds at most one preparing or live
lease. A writable dispatch:

1. takes the lease as preparing, refused, with nothing outside the store changed, as
   `writer_busy` when the assignee holds one, `scope_conflict` when the scope overlaps a holding
   lease's (one path equal to or inside the other, by component), and `writer_limit` when either
   lease is at `none` or the team holds `max_writers` (default 3);
2. prepares the copy: whatever is uncommitted is discarded and named in the dispatch's event,
   then `git checkout -B descant/<team>/<assignment> <base>`; a failure releases the lease and
   refuses the dispatch as `copy_unusable`, or `copy_tampered`;
3. makes the lease live and the assignment dispatched, with the notice, refused as
   `wrong_state` if the assignment moved meanwhile.

At daemon start every preparing lease is released with an event, and the index guard file a
killed Git left in a stopped holder's copy is removed. A lease is released by acceptance or
abandonment, kept by a send back, and superseded by a reclaim. The dispatch notice names the
branch and the scope, and says that `assignments` gives the outcome.

**Handback.** A writable handback names a commit and is refused as `copy_dirty` (naming the
first ten paths), `wrong_branch`, `not_head` (the commit is not the copy's `HEAD`),
`not_descendant` (the recorded base is not its ancestor, as after a rebase) or `no_change`
(the base, or the previous candidate). Descant fetches the commit into the team's repository as
`refs/descant/<team>/<assignment>/<commit id>`, numbers the candidate, and records its paths from
`git diff --name-only -z --no-renames <base> <candidate>` in the team's repository, so a rename
counts as both paths. A path outside the lease's scope is *contested* when it is inside another
holding lease's scope or among the paths of another assignment's candidate not yet decided; the
handback notice lists both. A read-only handback carries a text instead.

**Verification.** `verify` queues a run of a candidate; a team's runs go one at a time, in
order, and queued runs survive a restart. A run reads `.descant/verification.toml` at the
assignment's base, never at the candidate (D-013), and without a definition that parses is
recorded `undefined` with the reason. It puts the team's verification copy, `copies/<team>/verify`,
at the candidate, detached, removes untracked files (`git clean -ffdx`, or `-ffd` with
`keep_ignored`, which the run records), and runs the command there through `supervisor` in its
own process group, tagged `DESCANT_VERIFICATION=<scope>-<run>`, its output to
`verification/<run>.log`, capped at 64 MiB. It is `passed` on exit 0 and `failed` on any other
exit; it is `untrustworthy` when killed at its timeout, ended by a signal, over the cap, left
with output held open by an escaped process, not carried out by Descant, or found `running` at
daemon start, whose sweep kills every tagged process before a queued run starts. A result is
bound to the commit it ran on, and every view shows it with that commit. `descant verification
log` asks the daemon for a run's result and commit, then reads the log from the state directory:
a log's text never crosses the control channel.

**Acceptance.** `decide accept` names the latest candidate by number, else `not_latest`. It is
refused as `override_needed`, naming what needs one, when the candidate has contested paths or
the deciding role requires verification and no `passed` run of that commit exists; with
`override` and a reason it accepts and records what the override covered. Acceptance writes the
store only; the record shows the base, the candidate and its paths, the runs bound to it, who
accepted, any override, and whether a passed run covered it.

**Reclaim.** `reclaim` of a dispatched assignment is decided from the store: its assignee must be
a worker with no process and no credential recorded, else `holder_running`, which the Human's
participant and a worker still recorded after a failed stop also get. The superseded lease stays
in the record; when its old holder hands back, it is refused as `lease_superseded`. Nothing is
reclaimed on time.

**Closing a team with work.** `team close` abandons every open assignment with the reason "team
closed" (an event each, no notice), releases every holding lease, cancels queued runs and
records the running one untrustworthy, in one transaction; then it kills the running run and
removes `copies/<team>/` without following a symbolic link. A daemon start removes the copies of
closed teams still present, and leaves a copy whose worker the store records as running for a
later start. Branches, refs and verification logs stay.

**What waits.** Each non-final assignment and holding lease is in the waiting view, an
assignment's item naming its lease and a lease's its assignment; where the roles with a right
must act, the item gives the right and those roles.

| State | Reason | Who must act |
|---|---|---|
| created | not dispatched | the roles with `dispatch` |
| dispatched, writer running | being worked on | the assignee |
| dispatched, a question unanswered | asked | the roles with `answer` |
| dispatched, writer stopped | holder stopped | the roles with `dispatch`, to reclaim |
| handed back, a run queued or running | verifying | Descant |
| handed back | to be decided | the roles with `decide` |
| lease preparing | dispatching | Descant |
| lease live, holder stopped | lease held by a stopped worker | the roles with `dispatch` |

`status` and `view` give a team with work rules a `work` list: every open assignment, oldest
first, with its lease and the holder's level, its latest candidate (the counts of paths outside
its scope and contested, the first ten contested) and its latest run with its commit; `descant
view` draws at most 12 lines of it, and `descant assignment list --all` lists the final ones too.

**Git on a writer's copy.** A writer can change its copy's Git directory, so every `repo` call on
a copy names the Git directory and the tree from the store, in arguments and environment, and
first reads the copy's own configuration: a key outside those Git writes at clone
(`core.repositoryformatversion`, `filemode`, `bare`, `logallrefupdates`, `symlinks`,
`ignorecase`, `precomposeunicode`; `remote.origin.url` and `fetch`; `branch.*.remote` and
`merge`; `user.name` and `email`), or an `info/attributes` file, refuses the call as
`copy_tampered` (INV-008). Each call runs with no inherited `GIT_*` variable, with
`GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_ATTR_NOSYSTEM=1`,
`GIT_TERMINAL_PROMPT=0`, `GIT_NO_LAZY_FETCH=1`, and `-c` settings that turn off hooks, the
fsmonitor, the pager, alternate refs commands, the attributes file and a promisor remote; the
one diff runs in the team's repository with `--no-ext-diff --no-textconv`. A fetch into the
team's repository runs with the Human's configuration and `--no-write-fetch-head --no-tags
--no-recurse-submodules -c gc.auto=0 -c maintenance.auto=false`, so it writes nothing there but
refs under `refs/descant/` and objects (INV-011).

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

**Work tools and cards.** A session's tools are listed when its agent starts it, before it
attends any team. `session.register`, `team.attend` and `session.turn_start` answer `work`:
whether the team the session attends is open and has work rules. To Claude Code (the client
whose `initialize` names `claude-code`) `descant mcp --attended` lists the work tools while
`work` holds, asking the daemon at each `tools/list` and after each tool call, and sends
`notifications/tools/list_changed` when that changes; pi's extension registers them inactive
and turns them on or off with `setActiveTools` at the session's start, at each run's start and
after each of its tools. Codex takes no later change to its tool list, so a Codex session, and
any other client, lists the work tools always, and they are refused `work_not_allowed` outside a
team with work rules. A session another session replaced keeps its list until its next call;
with the daemon down the list stays as it was. A session gets the Human's role card in the
results of `found`, `attend` and `team`; pi's extension also adds it to the system prompt of
each run while the session attends. The MCP server's own `instructions` carry Descant's text,
not a team's.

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
neither level `none` nor `worktree` prevents anything, which code goes into each agent and where,
what the registration key and credentials do not protect, that mail to the Human's session is
input it may act on with the Human's rights and agent configuration, also in turns a wake starts
with no person present, that Codex runs the hooks only in sessions started with
`--dangerously-bypass-hook-trust`, which lifts its trust check for every hook of that session,
and that in a team with work rules verification runs the command the repository names, read at
each assignment's base, as the Human (`team found` says it too, for such a team). It changes
nothing. With `--yes` it writes `attended.key` when absent, copies each file to `setup-backup/`
in the state directory before its first change, and adds:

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
- A Codex writer has run only on Linux: on macOS its sandbox may treat the copy's separate Git
  directory differently (FEAT-004/RISK-002), and no run there has shown it yet.
- Scopes are compared by path component, case-sensitively: on a case-insensitive file system
  `Src` and `src` are not seen to overlap.
- pi's extension refuses `-c` and `-C` after a writer's Git subcommand, so `git diff -C` and
  `git log -c` are asked, and refused under `refuse`, though they write nothing.
- A writer that rewrites its copy's configuration between Descant's check and a Git call can
  select a clean or smudge filter, which no fixed setting turns off (FEAT-004/RISK-007); on Git
  before 2.44, the check alone stops a lazy fetch.
- The test that the team's repository changes only under `refs/descant/` does not cover a
  repository whose refs are in the reftable format.
- Codex 0.163.0 signals nothing on its first wait on a model at capacity, about six minutes, so
  no alert comes in that time.
