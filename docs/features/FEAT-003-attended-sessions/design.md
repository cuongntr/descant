---
type: design
status: archived
owner: Repository owner
summary: An attended session takes the Human's seat in one team, gets mail only at the start of its own turns through hooks or the pi extension, and is woken while idle; setup installs it.
feature: FEAT-003
review: FAIL by Codex (GPT-6, third independent review) at 439416c; findings fixed in d41c46d, not reviewed again; accepted by the owner on 2026-12-09; changed by CHG-001
---

# FEAT-003 — Attended sessions — Design

What and why: [brief.md](brief.md), whose two decisions bind this design. The system it builds
on: [architecture overview](../../architecture/overview.md). What each agent signals and accepts:
the [spike](../../research/spike-attended-sessions.md) and the turn-event notes
([Claude Code](../../research/turn-events-claude-code.md), [Codex](../../research/turn-events-codex.md),
[pi](../../research/turn-events-pi.md)), and the [spike on attended delivery](../../research/spike-attended-delivery.md),
which observed at the tested versions every behaviour this design relies on.

## Decisions

Decided by the owner on 2026-12-09: decisions 1 to 4 as recommended, the spike of decision 5
before the plan, and decisions 6 and 7, which came from the design's independent reviews, as
recommended. [CHG-001](changes/CHG-001-wake-limit-simpler-setup-early-release.md), approved by
the owner after an architect's review, added decision 8, simplified setup, made setup warn
rather than refuse while an agent runs, and moved permission prompts to Phase 3. With this
design accepted, D-009 and D-010 are in force, and D-004, INV-008 and the product PRD's journey
"Start a first team" read as decisions 6 and 7 word them.

1. **An attended session takes the Human's seat in a team (proposed D-009).** The Human already
   has one participant in each team it founds. A session that founds or attends a team acts as
   that participant: its tool calls are the Human's, and mail to the Human in that team is
   delivered in the session's turns and acknowledged by them (AC-009). One session attends a
   team at a time; a session attends one team at a time. The rejected option is a participant
   of its own for each session, with a role: the Human would then hold two seats in one team,
   scores would need a role for sessions, and mail to the Human would still never be
   acknowledged. Cost to change later: high, since the store, authorization and the waiting
   view are shaped by it.
2. **Mail reaches an attended session only at the start of a turn.** A turn of the session
   starts when the person types, or when Descant wakes it; the batch is attached then, and the
   turn's end settles it, as for a worker. Mail that arrives during a turn waits for the turn's
   end, then wakes the session for a new turn. Rejected: also giving mail at a turn's end with
   Claude Code's and Codex's `Stop` hook answered `block`, which continues the same turn. It
   would deliver sooner, but a turn would then hold several batches, which the domain's proof
   does not allow (one batch per turn, INV-001), and every `block` needs its own guard against
   repeating forever (spike, point 7). Cost to change later: medium; `block` can be added under
   its own design.
3. **An attended session is identified by a registration key and the agent's own session id
   (proposed D-010).** Setup writes a random key, readable by the Human alone, into the state
   directory. Descant's hooks, its MCP server and its pi extension present the key with the
   session id the agent gives them: Claude Code's and Codex's hook input, Codex's `_meta` on
   each MCP call, pi's session manager. Claude Code gives its MCP server no session id, so
   Descant's server there names its parent process, the `claude` process its session's hooks
   also run under, and the daemon maps that process to the session. The model never chooses the
   id: no tool has a parameter for it (AC-007). Rejected: a credential per session written to a
   file by the first hook, which Claude Code's MCP server still could not find without the
   same mapping by process. Cost to change later: medium.
4. **What setup writes into each agent's files.** Claude Code: Descant's hooks in its user
   `settings.json`, and its MCP server added with the agent's own `claude mcp add --scope user`,
   which writes `~/.claude.json`. Codex: an MCP server `[mcp_servers.descant]` in `config.toml`,
   approved without asking, and Descant's hooks in `hooks.json`; per brief decision 1 nothing is
   written into its hook trust, and setup's text tells the Human to start Codex with
   `--dangerously-bypass-hook-trust` (setup edits no shell file). pi: one file in its
   extensions folder that loads the extension setup and each daemon start write from the binary,
   so pi has the tools from the first session and an upgrade of Descant needs no new setup. Every file is backed up once before its first change.
5. **The spike, run on 2026-12-09** ([note](../../research/spike-attended-delivery.md)): every
   behaviour this design relies on was observed at the tested versions, among them a Claude Code
   session woken after an idle of an hour and Codex running untrusted hooks with
   `--dangerously-bypass-hook-trust`. Nothing left to decide.
6. **A Claude Code session is woken only within two hours of its last turn's end.** Claude Code
   wakes an idle session only through a waiting hook started at a turn's end, and that hook ends
   at its `timeout`: with a `timeout` of two hours a wake after 3746 s of idle was observed; a
   wake later than that, and a longer `timeout`, were not. Past it, or after a
   turn the person interrupted (which gives Claude Code no turn end), mail waits for the
   person's next prompt, and the waiting view says *not woken*. Codex and pi have no such limit.
   Rejected: a waiter that wakes the session every two hours to renew itself, which spends a turn
   of the Human's quota each time; and a longer `timeout` taken on trust, unobserved.
   Recommended: accept the bound for now, and raise it in a later package once a longer timeout
   is observed. This narrows the product PRD's journey "Start a first team" ("replies wake
   it"); the owner decides it, and on acceptance the journey gains: *a Claude Code session is
   woken within the hours after its last turn that the tested version allows; later mail waits
   for the person's next prompt.* AC-001 still holds, since its wake comes soon after the
   session's last turn.
7. **Two rules in force change with this design.** D-004 says every control-channel call carries
   a participant's credential; a call of an attended session carries the registration key and the
   session's id instead (decision 3), so D-004 becomes: *"... with, on every call, a participant's
   credential or, for an attended session, the registration key and the session's agent id or,
   for Claude Code's MCP server, which is given none, its parent process"* (the case decision 3
   describes).
   The invariant INV-008 says the Human's agent configuration is left unchanged; setup changes it on purpose,
   so its rule becomes: *"A worker runs none of the Human's hooks, MCP servers, extensions or
   settings, Descant's attended entries included; the Human's agent configuration changes only by
   the entries setup lists, which removal takes out."* Worker isolation is unchanged: Claude Code
   and pi workers read no user settings or extensions, and a Codex worker runs with hooks
   disabled and checks its one MCP server (below). Both are written into the register and the
   invariants when the owner accepts this design.
8. **A session is woken at most ten times in a row without the person (CHG-001).** An attended
   session acts as the Human in its team, with the Human's own agent configuration, and a wake
   starts its turn with no person present; a worker's reply wakes it, its reply wakes the worker,
   and nothing else ends the exchange while the person is away. A turn the person started resets
   the count. Past ten, mail waits for the person's next prompt. Rejected: no limit, which spends
   the Human's quota unwatched; a limit per score, which no score needs yet. Cost to change
   later: low, a number.

## Boundaries

**Owns:** attending (founding or attending a team from a session, leaving it); the registration
key; Descant's hooks for Claude Code and Codex and the hook command that runs them; the attended
mode of `descant mcp` and of Descant's pi extension; delivery to and waking of attended sessions;
the attended items of the waiting view; `descant setup`; the sub-agent report for attended
sessions in `health`.

**Touches, does not own:** the Human's agent files that setup lists (above), only through setup
and removal; the Human's agent sessions, only through the hooks, server and extension setup
installed; Codex's queue of messages for a session, through `codex queue`.

**Leaves alone:** workers, apart from one change to how a Codex worker treats an MCP server named
`descant` ([Workers](#workers-and-setup)); the Human's shell files; Codex's hook trust; every
agent file setup did not list.

## Approach

### Attending

An attended session is a coding-agent session of the Human's, of pi, Claude Code or Codex, with
Descant set up. It is **registered** by the first call of Descant's hooks, its server or its
extension that reaches the daemon with the key: every such call registers the session it names
when the daemon does not know it yet, so no single call has to come first. A call names its
session as the agent lets it: by session id (hooks, Codex's `_meta`, pi), or by the `claude`
process for Claude Code's server. A Claude Code session first named by its process alone (the
server's `found`, when no hook reached a daemon before it) is registered by that process, and
gets its session id at its next hook, which carries both; until then the daemon knows it as
that process's session, which is all its server's calls need. The session then **attends** at
most one team, which it founded or named. A test founds a team from a Claude Code session whose
hooks all ran before any daemon existed.

- The tool `found` founds a team from a shipped score's name or a score file's absolute path,
  in the session's working directory, exactly as `descant team found` does from that directory,
  including starting the daemon when none runs: a session is the Human, and founding is how the
  Human first starts it (the overview's "Only the Human starts the daemon"). The session then
  attends it. `found` is the only attended call that starts the daemon; every other one, the
  hooks included, finds it absent and acts as below.
- The tool `attend` names one of the Human's open teams; the session attends it.
- A session that founds or attends another team stops attending the first. A session that
  attends a team another session attends takes its place: the other one's open turn ends
  unfinished and its later calls are `not_a_member`, with a message naming the team. The change
  of attendance and the end of the displaced session's turn are one transaction on the writer's
  thread, so no completion of that turn can be settled after it. The same holds for a session
  that founds or attends another team: leaving the first, ending its open turn there, and
  attending the second are one transaction. The newer
  session wins because the older one may be gone without having said so (a killed terminal).
- A session stops attending when it ends: Claude Code's `SessionEnd` hook, Codex's, pi's
  `session_shutdown`, or, for Claude Code and pi, the session's process found gone. A session
  started anew in the same process (Claude Code `/clear`, pi `/new`) attends what its
  predecessor attended, so a person who clears a conversation stays in the team. A Codex
  session's hooks have run under the interactive `codex` process (spike, 2026-12-09) and under
  a shared app-server that outlives the session (spike, 2026-12-03), so its process is not
  relied on: it stops attending at its `SessionEnd`, or when another session takes its place.
- Each of these is written to the team's record.

While a session attends a team, its calls act as the Human's participant there: `team`, `send`
and `start` are decided by the team's score as they are for the Human from the CLI. The CLI keeps
working beside the session; it is the same participant.

The tools of an attended session are `team`, `send`, `start`, `found` and `attend`, the same set
on all three agents. A worker's set stays `team`, `send`, `start`. `team` from a session that
attends nothing answers the Human's open teams, so the model can choose one. A session that
attends nothing gets `not_a_member` for `send` and `start`.

### Turns of an attended session

The domain's turn proof is unchanged in kind: a turn is opened together with the offer of every
mail pending for its participant, bound to the agent's own turn reference, and only its
completion acknowledges the batch. What changes is who may have a turn: a worker, or the
Human's participant in a team while a session attends it. A turn of the Human's participant
belongs to the session it was opened for; when that session stops attending, the turn ends
unfinished.

| | Claude Code | Codex | pi |
|---|---|---|---|
| A turn starts | `UserPromptSubmit` hook, with a new `prompt_id` | `UserPromptSubmit` hook, with `turn_id` | `before_agent_start`, in Descant's extension; the extension gives each run its own reference |
| The batch is given as | the hook's `additionalContext` | the hook's `additionalContext` | a message the handler returns, which pi adds to the run |
| Completed | `Stop` hook with the same `prompt_id`, and the batch's mark in the session's transcript | `Stop` hook with the same `turn_id`, and the mark in the transcript | `agent_settled` with `aborted: false` after a last stop of `stop` |
| Unfinished | the next `UserPromptSubmit` (an interrupt gives no signal); `SessionEnd`; the process gone | `Interrupt` hook with the `turn_id`; `SessionEnd` | `agent_settled` with `aborted: true`, or a last stop of `error`; `session_shutdown`; the process gone |

A turn is opened only when there is mail to offer: a turn the person starts with nothing pending
for the Human holds no batch and is not recorded as a turn.

**Busy or idle.** Every turn of an attended session is seen, whether or not it holds a batch: the
hooks and the extension report each turn's start and end to the daemon, which keeps for each
session whether it is *busy* (a turn started and has not ended), *idle*, or *unknown*, in
memory. Waking and the waiting view read this, never the existence of an open batch. A Claude
Code turn that the person interrupts gives no end (turn-events note), so the session stays busy
until its next prompt or its end; the waiting view says so (below).

Every session is *unknown* when the daemon starts, since a turn may have started or ended while
it was down, and an unknown session is never woken. It becomes busy or idle at its next turn
start or end, or, for pi, when Descant's extension calls again and reports `ctx.isIdle()`. A
Claude Code waiter that reconnects after a restart does not make its session idle: a turn may
have started since the waiter did. So mail that arrives after a restart, for a Claude Code or
Codex session idle all the while, waits for the person's next prompt; the waiting view says *not
woken: the session's state is unknown since the daemon started*. A test restarts the daemon
during a live turn of each agent, sends mail, and checks no wake comes before that turn's end.

**The batch's mark.** Giving a hook's output to the agent is the delivery's write step, and the
daemon cannot see whether it happened: a hook stopped by its timeout, or killed after the daemon
answered, leaves a turn bound to its `prompt_id` that the model never saw, and its `Stop` would
then acknowledge mail nobody read. So each batch carries a mark, `descant-batch:<turn>:<nonce>`,
and the `Stop` hook reports completion only when the mark is in the session's transcript
(`transcript_path` in the hook's input); otherwise it reports the turn unfinished. pi needs no
mark: its handler's result is added in the same process before the run starts, or the run does
not start.

**Settling** is the daemon's, as for workers: an end that names the open turn settles it, one
that names no open turn (late, repeated, from before a daemon restart) is written to the team's
record and settles nothing. At daemon start an open turn of a session ends unfinished, as a
worker's does; the session's own later `Stop` is then such a stray end.

### Waking

When mail is pending for the Human in a team a session attends, and that session is idle,
Descant wakes it for a turn. A wake is never given to a busy session; mail that arrives while it
is busy waits for the turn's end, which makes the session idle and starts the wake then:

- **Claude Code:** a second `Stop` hook entry, asynchronous with `asyncRewake` and a `timeout`
  of two hours (the longest observed to keep a waiter alive is 3746 s), starts with every turn's end and holds a waiting call to the daemon. The daemon
  answers it *wake* only while the session is idle with mail pending; the waiter then exits
  with code 2, and its message starts a new turn, whose `UserPromptSubmit` gets the batch
  (observed after an idle of an hour). Claude Code shows the message to the model as a `Stop`
  hook's feedback, so it reads as one: `Descant: new mail for you; it is attached to this
  turn.` The daemon keeps one waiter per session: a newer one releases the older one with *no
  wake* (it exits 0), as does the session's next `UserPromptSubmit` and its end, since a waiter
  outlives `/clear`; so a mail wakes a session once. While the daemon is down the waiter retries
  its call. **A session left idle for longer than the timeout is not woken** (decision 6): the
  waiter has ended, nothing in Claude Code starts another until a turn ends, and a waiter that
  woke the session to renew itself would spend a turn of the Human's quota every two hours. The
  daemon knows the waiter has ended when its call closes, and the waiting view says so.
- **Codex:** the daemon runs `codex queue --thread <session id> --message "Descant: new mail."`,
  with the `CODEX_HOME` the session's hooks ran under and the `codex` its `PATH` finds. Codex
  starts the message as a new turn when the session is next idle, never inside a running turn;
  after the person interrupts a turn with Escape, Codex 0.163.0 holds it until their next prompt
  (seen in WP-013's test on 2026-12-11), so the mail of that turn waits for that prompt, as it
  does for Claude Code, and the waiting view says *woken; taken in the session's next turn*. At
  most one wake is queued per session until its next `UserPromptSubmit`. The daemon notes the
  wake as queued before it runs the command, in memory, and never runs it twice for one wake:
  a command that exits non-zero, or gives no answer within 10 seconds, may still have queued the
  message, so it is not run again. The waiting view then says *woken, unconfirmed: `codex
  queue` failed*, with its message, until the session's next turn, which shows whether the wake
  arrived. A daemon killed around the command loses the note and the session's
  state with it, so the session is unknown (above) and no second wake is queued for it until it
  shows a turn; a wake that Codex had already taken starts a turn that holds the batch, or
  nothing if the mail was taken meanwhile. Tests kill the daemon just before and just after the
  command.
- **pi:** Descant's extension keeps a waiting call open to the daemon, which the daemon answers
  *wake* only while the session is idle with mail pending. If pi has become busy meanwhile
  (`ctx.isIdle()` false), the extension keeps the wake and gives it at its next `agent_settled`;
  otherwise it starts a run with `sendMessage(..., { triggerTurn: true })`, and its
  `before_agent_start` gets the batch. After either it opens a new waiting call.

A wake that starts a turn with nothing left pending is harmless: the turn opens no batch. A test
sends mail during a turn that started with none, for each agent, and checks the wake comes at
that turn's end and not before.

**Wakes without the person** (decision 8). Every wake's text carries its own mark,
`descant-wake:<nonce>`: the Claude Code waiter's message, the `codex queue` message, and the
message pi's extension sends. The daemon counts, per session and in memory, the wakes it has
given since the last turn the person started, counting a wake when it gives it, whether or not
its turn follows (a failed `codex queue`, a pi wake held until the next settle). A turn is the
person's when its start carries no mark of a wake the daemon gave: the `prompt` of Claude Code's
and Codex's `UserPromptSubmit`, which holds the wake's text (spike, points 1 and 2), or, for pi,
whether the run was started by the extension's own `sendMessage`, which it reports with the
turn's start. Only a person's turn resets the count, so the order of a wake and a person's
prompt does not matter. At ten the daemon gives no more wakes to that session; mail waits for
the person's next prompt, and the waiting view says *not woken: ten wakes in a row without the
person*. A daemon start resets the count, as the session is then unknown and not woken until it
shows a turn. Tests exchange mail between an attended session and a worker that always replies
and check the tenth wake is the last, and give a person's prompt between a wake and its turn,
and after a failed or held wake, and check the count resets once.

### When the daemon is down

Every hook, the server and the extension connect with a timeout of one second and treat any
failure as Descant being absent: the hook prints nothing and exits 0, so the session goes on as
an ordinary one (REQ-038, AC-005), and a tool call answers `daemon_unreachable`. A hook waits at
most one second for each answer and three seconds in all, connecting included, so no daemon,
however stuck, holds a session longer; a turn whose answer came too late is not lost, since its
mark is then not in the transcript. No hook writes
anything anywhere when the daemon is down. Mail sent meanwhile is refused by the tool, never
queued.

### The waiting view

Permission prompts of attended sessions are not in this feature: they move to Phase 3, Attention
(CHG-001). New items of the waiting view, beside FEAT-002's:

| State | Reason | Acting party |
|---|---|---|
| mail recorded for the Human, a session attends, the session idle with a wake given | woken; taken in its next turn | the Human |
| mail recorded for the Human, a session attends, the session busy | taken in a turn after the current one | the Human |
| mail recorded for the Human, a Claude Code session attends, no waiter left (idle past its timeout, or busy since a turn with no end) | not woken: taken at the person's next prompt | the Human |
| mail offered in an attended session's open turn | in that turn | the Human |
| mail recorded for the Human, a session attends, ten wakes given without the person | not woken: taken at the person's next prompt | the Human |
| mail recorded for the Human, a session attends, the session unknown since the daemon started | not woken: the session's state is unknown | the Human |

With no session attending, mail to the Human waits as before: `descant inbox` shows it.

### Sub-agents of attended sessions

An attended session runs with the Human's own configuration, so its sub-agents are the Human's
to allow. `health` reports, per agent, whether an attended session can start them by the agent's
own means (AC-011, REQ-005): Claude Code can unless its user settings deny the `Agent` and `Task`
tools; Codex can unless `config/read` against the Human's `CODEX_HOME` shows `agents.enabled`
false and `features.multi_agent_v2` false; pi has no such means of its own. It is a report, not a
problem: `health` does not fail on it. `descant health` finds this, and whether each agent's setup
is whole, absent or partial, itself, from the agents' homes as setup finds them in its own
environment, so it says them with the daemon down; the daemon's answer adds `faults`, the latest
unreadable input of each agent and event since it started, each with the agent's version.

### Workers and setup

A Codex worker is started with every MCP server of the Human's disabled. Once setup has added an
`[mcp_servers.descant]`, that name is the worker's own server: the worker launch stops disabling
the name `descant`, sets it enabled, and its check at start still requires that server to hold
exactly the launch's command, arguments and environment. Setup's entry therefore holds only
`command`, `args` and `default_tools_approval_mode`, keys the launch sets as well. Claude Code
and pi workers already read none of the Human's user settings, user MCP servers or extensions.

### Setup and removal

**What is Descant's.** Every entry setup writes names its state directory explicitly
(`--state-dir <path>` in each hook's and the server's arguments, the path in the loader), so a
session always reaches the Descant that set it up. An entry is Descant's when it has Descant's
form and names this state directory: a hook whose command is `<descant> hook <agent> <event>
--state-dir <this>`, an MCP server named `descant` whose command is a `descant` binary with the
arguments `mcp --attended --state-dir <this>`, and a loader whose first line is `// descant
loader` and which names this state directory. Setup adds only such entries and removal takes out
every one of them. Only a Descant with this state directory writes an entry naming it, so one
found before setup is left from an earlier setup whose removal did not finish, and is Descant's
to remove; removal lists it as present in the backup (AC-003). If an agent's file holds a `descant` MCP server or a
`descant.js` that is not of this form, or Descant's entries naming another state directory
(a second Descant, `DESCANT_STATE_DIR`, for tests and development), setup refuses that agent,
naming the entry, and changes nothing for it. Two Descants setting up one agent's home at the
same moment are not guarded against: only tests and development run a second one.

**One caller at a time.** Setup and removal hold an exclusive lock on `setup.lock` in the state
directory for their whole run, so two of them never change the same backups at
once; a second one waits for the first, or with `--no-wait` refuses. No other record is kept:
each backup in `setup-backup/` is named after the file it copies, and is written and synced
before that file's first change, so the backups are the list of files setup changed, whatever
point it was stopped at.

`descant setup` lists, for each agent it finds (on `PATH`, or with its home present), every file
it would change and how, the backup it would make, and the statements AC-008 requires: Descant
runs as the Human's user; level `none` prevents nothing; which code goes into each agent and
where; what the registration key and credentials do not protect; and, for Codex, that its hooks
run only in sessions started with `--dangerously-bypass-hook-trust`, which lifts Codex's trust
check for every hook of that session. It changes nothing (AC-003, AC-012). With `--yes` it:

1. writes the registration key, `attended.key` (0600), to the state directory if it is absent;
2. copies each file it will change, the first time only, to `setup-backup/` in the state
   directory, written to a new file, synced and renamed into place before the file's first
   change;
3. makes the changes one at a time, each written to a new file that replaces the old by rename
   (or, for `~/.claude.json`, through `claude mcp add`, Claude Code's own writer). Agents
   rewrite their own files while they run (Codex wrote `config.toml` during the spike), and no
   file lock is shared with them, so just before each rename setup reads the file again and, if
   it changed since setup parsed it, refuses that file and says to run setup again. What this
   leaves is a write in the moment between that read and the rename, stated in setup's text and
   accepted. A test writes the file between setup's first read and its final one, and the file is
   refused. Setup and removal **warn while a process of the agent runs for the Human** (found as
   the daemon finds workers' processes), naming the processes, and say that sessions started
   before setup run none of its entries until they are started again. Every change is idempotent: adding an entry that is there, or taking out one that is
   not, does nothing. So setup or removal interrupted at any point, then run again, finishes the
   work, and `health` reports an agent whose setup is partial: some of its entries present and
   not others.

| Agent | File (each agent's home variable respected) | Change |
|---|---|---|
| Claude Code | `settings.json` in its user configuration | hook entries for `SessionStart`, `UserPromptSubmit`, `Stop` (one synchronous, one asynchronous with `asyncRewake`), `SessionEnd`, each running `<descant> hook claude-code <event> --state-dir <path>` by absolute path, the asynchronous `Stop`, the waiter, with `--wait` after its event |
| Claude Code | `~/.claude.json`, through `claude mcp add --scope user` | the server `descant`: `<descant> mcp --attended --state-dir <path>` |
| Codex | `config.toml` | `[mcp_servers.descant]` with `command`, `args = ["mcp", "--attended", "--state-dir", "<path>"]`, `default_tools_approval_mode = "approve"` |
| Codex | `hooks.json` | hook entries for `SessionStart`, `UserPromptSubmit`, `Stop`, `Interrupt`, `SessionEnd`, running `<descant> hook codex <event> --state-dir <path>` |
| pi | `extensions/descant.js` in its agent directory | a loader of `pi/descant-pi.js` in the state directory, which setup writes from its binary as well, so pi has Descant's tools before any daemon has run; each daemon start writes it again, so an upgrade needs no new setup |

`descant setup --remove` lists the entries that are Descant's, as above, in each agent's files,
and changes nothing; with `--yes` it takes out exactly those (`claude mcp remove --scope user
descant` for the server), the key and the loader, then compares each file with its backup and lists every key that differs:
the agent's own rewrites, such as Claude Code's counters in `~/.claude.json` (AC-003). Setup run
twice changes nothing the second time. Tests interrupt setup and removal after each change and
run them again.

### Where the code goes

| Part | Change |
|---|---|
| `domain` | a turn for the Human's participant while attended; authorization of a session's calls as the Human's participant, and of `found` and `attend`; the new waiting items |
| `store` | the `session` table, attendance and a turn's session; the write rule opens a turn for a worker or an attended Human's participant |
| `protocol` | the session methods, the session principal, the attended tool set; protocol 3, then 4 |
| `agents` | per agent, the hook input and output (Claude Code, Codex) and the sub-agent report; Codex's worker launch as above |
| new crate `attended` | the hook command (`descant hook <agent> <event>`) and setup and removal; it depends on `client`, `protocol` and `agents` |
| `mcp` | the attended mode: the key, and the session from Codex's `_meta` or Claude Code's parent process |
| `daemon` | a `sessions` module: registration, attendance, delivery and settling for sessions, waiters, Codex's wake, liveness of sessions' processes |
| `adapters/pi` | the attended mode of the extension: the key, the session id, `before_agent_start`, `agent_settled`, the waiting call |
| `cli` | `descant hook`, `descant setup`, `mcp --attended` wiring, and the hidden `descant pi-found`, through which pi's extension founds a team: the score is read and the daemon started by the binary, as for the other agents' server |

`xtask/src/deps.rs` gains `attended -> client, protocol, agents` and `cli -> attended`.

## Contracts

| Contract | Change | Consumers | Compatibility | Check |
|---|---|---|---|---|
| Control channel | protocol 3, released with the Claude Code slice (plan, WP-015), then protocol 4 (from WP-008, with the Codex session's `codex`; from WP-010, `session.wait`'s `idle`, pi's report of `ctx.isIdle()`) with `session.fault`, which only the key authorizes, and `health`'s new field `faults`: `session.register`, `session.turn_start`, `session.turn_end`, `session.wait`, `session.end`, `session.fault`, `team.found` and `team.attend` from a session; a call may carry a session (the key, the agent, and its session id or, for Claude Code's server, its parent process; for Codex, the `CODEX_HOME` and the `codex` its hooks' `PATH` finds, which the daemon runs `codex queue` with) instead of a credential | the hook command, `descant mcp --attended`, the pi extension | exact version match, as now; FEAT-002's methods unchanged | the committed schema; tests of each method's authorization |
| Agent tools | an attended set: `team`, `send`, `start`, `found {score, name?}`, `attend {team}`; the worker set unchanged | the three agents' attended sessions | the same names, parameters and refusal codes on all three (REQ-006); no new refusal code | AC-002 and AC-007 on each agent |
| The Human's agent files | written by setup, removed by removal, as listed above | the three agents | removal leaves each file equal to its backup apart from the agent's own rewrites, which it lists | AC-003 |
| Hook command | `descant hook <agent> <event>`, reading the agent's hook JSON on stdin | Claude Code, Codex | exits 0 with no output whenever Descant is absent or fails | tests on recorded hook inputs; AC-005 |
| State database | migration 5 | the daemon | forward-only, as now | migration tests |

## Data model and migration

Migration 5 adds:

- `session`: id, agent, the agent's session id, the process and its start time (Claude Code,
  pi), working directory, `CODEX_HOME` (Codex), when it registered, when and why it ended; one
  open session per agent and session id.
- `participant.attended_by`: the session attending a Human's participant, unique, NULL when none.
- `turn.session`: the session a Human's participant's turn was opened for, NULL for a worker's.

Nothing of FEAT-002's rows changes; a database of version 4 migrates with no session.

## Security

- The registration key lets a process register a session and act as the Human's participant in
  the team that session attends; it does not give the Human's daemon methods (`daemon.stop`,
  `team.close`, `status`). At level `none` any process of the Human's can read it, as it can the
  Human's credential: setup says so (AC-008). It is compared in constant time and read again at
  each registration, so removal revokes it.
- No credential or key appears in a hook's command line, an MCP server's arguments or an
  environment variable; each reads the key from its file.
- A session's identity comes from the agent, never from a tool's parameters (AC-007).
- `--dangerously-bypass-hook-trust` (brief decision 1) lifts Codex's trust check for every hook of
  a session started with it, including hooks other than Descant's; setup states this.
- Mail bodies stay out of logs; a hook prints a batch only to the agent.
- Mail is input to the Human's own session, which acts with the Human's rights in its team and
  with the Human's agent configuration (MCP servers, permission modes, credentials): a worker's
  mail can lead it to start workers, send mail as the Human, or use the Human's tools, also in a
  turn a wake starts with no person present. Descant does not filter mail. Setup states this
  (AC-008); decision 8 bounds the turns started without the person; the agent's own permission
  prompts still apply to its tools.

## Risks

| ID | Risk | Response |
|---|---|---|
| RISK-001 | A Claude Code session idle for longer than the waiter's timeout is no longer woken | decision 6: the bound is stated; the daemon sees the waiter's call close, the waiting view says *not woken*, and the person's next prompt takes the mail |
| RISK-002 | A later Codex version runs hooks elsewhere (the earlier spike saw a shared managed app-server; the 2026-12-09 spike saw the interactive process) or drops the flag | Codex sessions end by `SessionEnd` or by being replaced, which hold either way; the real attended tests run Codex with the flag at each tested version |
| RISK-003 | An agent version changes its hook input, its transcript or its extension events | hook inputs and transcripts are recorded fixtures per tested version (REQ-041); a hook, or the pi extension, that cannot read an input exits 0 (or carries on) and reports the failure to the daemon with `session.fault` when it can reach it; the daemon keeps the latest per agent and event, and `health` reports it as a problem with the agent's version and the fix |
| RISK-004 | Setup corrupts a file, or loses a change the agent makes to it while setup runs | `~/.claude.json` is changed only through `claude mcp add` and `remove`; the others are parsed and written with their formatting kept, and read again before each rename and refused when changed; a file that cannot be parsed is refused; a test writes the file between setup's read and its final read. Accepted by CHG-001: a write in the moment between the final read and the rename is lost (no lock is shared with the agents), and so are the changes of two Descants of different state directories setting up one agent's home at the same moment (only tests and development run a second one); setup's text states the first |
| RISK-005 | A later version writes `additionalContext` to its transcript differently, so no attended turn completes | the mark is searched for as text anywhere in the transcript, not in one field; recorded transcripts per tested version are fixtures of the `Stop` hook's check |

## Verification

- **Without the real agents** (in `verify`): the hook command on recorded hook inputs of each
  agent, against a daemon of the tree under test; every session method's authorization; a
  session's turn interrupted at each point (next prompt, `Interrupt`, aborted run, session end,
  process gone, daemon restart, a missing mark), each leaving the mail unacknowledged and
  redelivered (AC-004 in part, AC-009); takeover and leaving; the waiting items; the wake limit;
  setup and removal on copies of each agent's files, dry runs changing nothing (AC-003, AC-012);
  a Codex worker started with setup's server present; a hook with the daemon down (AC-005 in
  part). The domain's property and compile-fail tests extended to the Human's turns (INV-001).
- **With the real agents**, behind the `DESCANT_REAL_*` settings, each attended session driven in
  a pseudo-terminal like a person, with the agent's home in a temporary directory set up by
  `descant setup --yes`, AC-001 from a state directory with no daemon ever started: AC-001, AC-002, AC-004, AC-005, AC-010, AC-011. The Human's own
  agent files are compared before and after.
- `cargo xtask exit` gains these criteria and the setup check on a clean container for AC-008's
  text.
- Invariants kept: INV-001 to INV-007, and INV-008 as decision 7 words it; INV-003 covers the new
  methods; worker tests run with setup applied to the agents' homes, so a worker is shown to run
  none of Descant's attended entries.

## What changes in the living docs

- `docs/architecture/overview.md`: attended sessions (attending, their turns and the batch's mark,
  waking, the hook command, the attended tool set), setup and removal, the `attended` crate in the
  dependency direction, migration 5.
- `docs/invariants.md`: INV-008 as decision 7 words it; INV-001's checks cover the Human's turns; a new invariant: Descant's hooks,
  server and extension leave an attended session working as an ordinary one when the daemon is
  down (checked by AC-005's tests).
- `docs/decisions.md`: D-009 and D-010 in force; D-004 as decision 7 words it.
- `docs/product/prd.md`: the journey "Start a first team" as decision 6 words it, once the owner accepts it.
- Glossary: *Attend*, *Registration key*, *Wake*.
- `AGENTS.md`: `descant setup` in the commands; the real attended tests' settings.

## Open questions

All answered by the [spike](../../research/spike-attended-delivery.md) on 2026-12-09.

| ID | Question | Answer |
|---|---|---|
| Q-101 | Does Claude Code keep an asynchronous `Stop` hook with `asyncRewake` alive through a long idle, and wake the session when it exits 2? | yes, after 3746 s of idle |
| Q-102 | Do the hooks of Codex's user `hooks.json` run, untrusted, in a session started with `--dangerously-bypass-hook-trust`? | yes, all of them, and nothing is written into the hook trust |
| Q-103 | Is a hook's `additionalContext` written to the session's transcript, so the batch's mark can be found? | yes, in Claude Code and in Codex |
| Q-104 | Are Claude Code's hooks and MCP server children of one `claude` process, and does `/clear` keep it? | yes to both |
| Q-105 | Does pi give the model a message returned from `before_agent_start`, and start a run on `sendMessage` with `triggerTurn` while idle? | yes to both |
