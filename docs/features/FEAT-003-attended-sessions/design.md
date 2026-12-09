---
type: design
status: draft
owner: Repository owner
summary: An attended session takes the Human's seat in one team, gets mail only at the start of its own turns through hooks or the pi extension, and is woken while idle; setup installs it.
feature: FEAT-003
---

# FEAT-003 — Attended sessions — Design

What and why: [brief.md](brief.md), whose two decisions bind this design. The system it builds
on: [architecture overview](../../architecture/overview.md). What each agent signals and accepts:
the [spike](../../research/spike-attended-sessions.md) and the turn-event notes
([Claude Code](../../research/turn-events-claude-code.md), [Codex](../../research/turn-events-codex.md),
[pi](../../research/turn-events-pi.md)). Where this design relies on behaviour nobody has
observed yet, it says so and [Open questions](#open-questions) names the check.

## Decisions needed from the owner

The owner agreed to decisions 1 to 4 on 2026-12-09, and chose to run the spike of decision 5
before the plan. This design is accepted, and D-009 and D-010 put in force, once the spike's
results are in it and it has passed its review.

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
   extensions folder that loads the extension the daemon writes from its binary, so an upgrade
   of Descant needs no new setup. Every file is backed up once before its first change.
5. **A short spike before the plan.** Five behaviours this design needs were not observed, or
   were observed on older versions ([Open questions](#open-questions)). Two of them decide
   whether a promise holds: whether Claude Code keeps a waiting `Stop` hook alive through a long
   idle, which is how an idle Claude Code session is woken; and whether
   `--dangerously-bypass-hook-trust` reaches the hooks Codex runs in its managed app-server,
   which brief decision 1 relies on. Recommended: run it with the three agents now (it spends a
   few turns of each one's quota), and accept this design subject to its result.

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
Descant set up. It is **registered** once one of Descant's hooks, its server or its extension
has presented the key with its session id; it then **attends** at most one team, which it
founded or named.

- The tool `found` founds a team from a shipped score's name or a score file's absolute path,
  in the session's working directory, exactly as `descant team found` does from that directory;
  the session then attends it.
- The tool `attend` names one of the Human's open teams; the session attends it.
- A session that founds or attends another team stops attending the first. A session that
  attends a team another session attends takes its place: the other one's open turn ends
  unfinished and its later calls are `not_a_member`, with a message naming the team. The newer
  session wins because the older one may be gone without having said so (a killed terminal).
- A session stops attending when it ends: Claude Code's `SessionEnd` hook, Codex's, pi's
  `session_shutdown`, or, for Claude Code and pi, the session's process found gone. A session
  started anew in the same process (Claude Code `/clear`, pi `/new`) attends what its
  predecessor attended, so a person who clears a conversation stays in the team. Codex runs
  sessions in a shared app-server that outlives them, so a Codex session has no process of its
  own to check: it stops attending at its `SessionEnd`, or when another session takes its place.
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
for the Human is not Descant's and is not recorded.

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

When mail is pending for the Human in a team a session attends, and that session has no open
turn, Descant wakes it for a turn:

- **Claude Code:** a second `Stop` hook entry, asynchronous with `asyncRewake`, starts with every
  turn's end and waits on the daemon. When mail is pending it exits with code 2, and its message,
  `Descant: new mail.`, starts a new turn, whose `UserPromptSubmit` gets the batch. Each session
  has one waiter that counts: a newer one ends the older one, so a mail wakes a session once.
  While the daemon is down the waiter retries; it ends at its timeout.
- **Codex:** the daemon runs `codex queue --thread <session id> --message "Descant: new mail."`,
  with the `CODEX_HOME` the session's hooks ran under and the `codex` its `PATH` finds. Codex
  starts the message as a new turn when the session is next idle, never inside a running turn. At
  most one wake is queued per session until its next `UserPromptSubmit`.
- **pi:** Descant's extension keeps a waiting call open to the daemon; when it returns and pi is
  idle, the extension starts a run with `sendMessage(..., { triggerTurn: true })`, and its
  `before_agent_start` gets the batch.

A wake that starts a turn with nothing left pending is harmless: the turn opens no batch.

### When the daemon is down

Every hook, the server and the extension connect with a timeout of one second and treat any
failure as Descant being absent: the hook prints nothing and exits 0, so the session goes on as
an ordinary one (REQ-038, AC-005), and a tool call answers `daemon_unreachable`. No hook writes
anything anywhere when the daemon is down. Mail sent meanwhile is refused by the tool, never
queued.

### Attention

A permission prompt open in an attended session is shown in the waiting view as waiting on the
Human (AC-006): Claude Code's `PermissionRequest` hook (immediate; its `Notification` comes six
seconds later), Codex's `PermissionRequest` hook, and for pi the extension's `ui_prompt_start`
for any extension's confirmation. It closes with the next hook event of that session (Claude
Code, Codex) or `ui_prompt_end` (pi). The daemon keeps this in memory only.

New items of the waiting view, beside FEAT-002's:

| State | Reason | Acting party |
|---|---|---|
| mail recorded for the Human, a session attends, no open turn | to be taken in the session's next turn; Descant has woken it | the Human |
| mail offered in an attended session's open turn | in that turn | the Human |
| an attended session waits on a permission prompt | its prompt is open | the Human |

With no session attending, mail to the Human waits as before: `descant inbox` shows it.

### Sub-agents of attended sessions

An attended session runs with the Human's own configuration, so its sub-agents are the Human's
to allow. `health` reports, per agent, whether an attended session can start them by the agent's
own means (AC-011, REQ-005): Claude Code can unless its user settings deny the `Agent` and `Task`
tools; Codex can unless `config/read` against the Human's `CODEX_HOME` shows `agents.enabled`
false and `features.multi_agent_v2` false; pi has no such means of its own. It is a report, not a
problem: `health` does not fail on it.

### Workers and setup

A Codex worker is started with every MCP server of the Human's disabled. Once setup has added an
`[mcp_servers.descant]`, that name is the worker's own server: the worker launch stops disabling
the name `descant`, sets it enabled, and its check at start still requires that server to hold
exactly the launch's command, arguments and environment. Setup's entry therefore holds only
`command`, `args` and `default_tools_approval_mode`, keys the launch sets as well. Claude Code
and pi workers already read none of the Human's user settings, user MCP servers or extensions.

### Setup and removal

`descant setup` lists, for each agent it finds (on `PATH`, or with its home present), every file
it would change and how, the backup it would make, and the statements AC-008 requires: Descant
runs as the Human's user; level `none` prevents nothing; which code goes into each agent and
where; what the registration key and credentials do not protect; and, for Codex, that its hooks
run only in sessions started with `--dangerously-bypass-hook-trust`, which lifts Codex's trust
check for every hook of that session. It changes nothing (AC-003, AC-012). With `--yes` it:

1. writes the registration key, `attended.key` (0600), to the state directory if it is absent;
2. copies each file it will change, the first time only, to `setup-backup/` in the state
   directory, and records in `setup.json` there every change it made;
3. makes the changes:

| Agent | File (each agent's home variable respected) | Change |
|---|---|---|
| Claude Code | `settings.json` in its user configuration | hook entries for `SessionStart`, `UserPromptSubmit`, `Stop` (one synchronous, one asynchronous with `asyncRewake`), `PermissionRequest`, `SessionEnd`, each running `<descant> hook claude-code <event>` by absolute path |
| Claude Code | `~/.claude.json`, through `claude mcp add --scope user` | the server `descant`: `<descant> mcp --attended` |
| Codex | `config.toml` | `[mcp_servers.descant]` with `command`, `args = ["mcp", "--attended"]`, `default_tools_approval_mode = "approve"` |
| Codex | `hooks.json` | hook entries for `SessionStart`, `UserPromptSubmit`, `Stop`, `Interrupt`, `PermissionRequest`, `SessionEnd`, running `<descant> hook codex <event>` |
| pi | `extensions/descant.js` in its agent directory | a loader of `pi/descant-pi.js` in the state directory |

`descant setup --remove` lists what `setup.json` records and changes nothing; with `--yes` it
takes out exactly those entries (`claude mcp remove --scope user descant` for the server), the
key and the loader, then compares each file with its backup and lists every key that differs:
the agent's own rewrites, such as Claude Code's counters in `~/.claude.json` (AC-003). Setup run
twice changes nothing the second time.

### Where the code goes

| Part | Change |
|---|---|
| `domain` | a turn for the Human's participant while attended; authorization of a session's calls as the Human's participant, and of `found` and `attend`; the new waiting items |
| `store` | the `session` table, attendance and a turn's session; the write rule opens a turn for a worker or an attended Human's participant |
| `protocol` | the session methods, the session principal, the attended tool set; protocol 3 |
| `agents` | per agent, the hook input and output (Claude Code, Codex) and the sub-agent report; Codex's worker launch as above |
| new crate `attended` | the hook command (`descant hook <agent> <event>`) and setup and removal; it depends on `client`, `protocol` and `agents` |
| `mcp` | the attended mode: the key, and the session from Codex's `_meta` or Claude Code's parent process |
| `daemon` | a `sessions` module: registration, attendance, delivery and settling for sessions, waiters, Codex's wake, liveness of sessions' processes |
| `adapters/pi` | the attended mode of the extension: the key, the session id, `before_agent_start`, `agent_settled`, the waiting call, `ui_prompt_*` |
| `cli` | `descant hook`, `descant setup`, and `mcp --attended` wiring |

`xtask/src/deps.rs` gains `attended -> client, protocol, agents` and `cli -> attended`.

## Contracts

| Contract | Change | Consumers | Compatibility | Check |
|---|---|---|---|---|
| Control channel | protocol 3: `session.register`, `session.turn_start`, `session.turn_end`, `session.wait`, `session.attention`, `session.end`, `team.found` and `team.attend` from a session; a call may carry a session (the key, the agent, and its session id or, for Claude Code's server, its parent process) instead of a credential | the hook command, `descant mcp --attended`, the pi extension | exact version match, as now; FEAT-002's methods unchanged | the committed schema; tests of each method's authorization |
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

## Risks

| ID | Risk | Response |
|---|---|---|
| RISK-001 | Claude Code ends a waiting `Stop` hook at its timeout, so an idle session stops being woken after it | the spike measures the longest wait; if it is bounded, the waiting view says the session was not woken and the Human's next prompt takes the mail; the promise in AC-001 is then revised with the owner |
| RISK-002 | `--dangerously-bypass-hook-trust` does not reach hooks run by Codex's managed app-server | the spike checks it; if it fails, brief decision 1 goes back to the owner, with recording trust through Codex's app-server as the alternative |
| RISK-003 | An agent version changes its hook input, its transcript or its extension events | hook inputs and transcripts are recorded fixtures per tested version (REQ-041); a hook that cannot read its input exits 0 and `health` reports it |
| RISK-004 | Setup corrupts a file the agent rewrites while it runs (`~/.claude.json`) | that file is changed only through `claude mcp add` and `remove`; the others are parsed and written with their formatting kept, and setup refuses a file it cannot parse |
| RISK-005 | The batch's mark is not written to an agent's transcript, so no attended turn ever completes | the spike checks both transcripts; if one lacks it, that agent's turn completes on `Stop` alone, with the hook's own write as the step, and the gap is stated |

## Verification

- **Without the real agents** (in `verify`): the hook command on recorded hook inputs of each
  agent, against a daemon of the tree under test; every session method's authorization; a
  session's turn interrupted at each point (next prompt, `Interrupt`, aborted run, session end,
  process gone, daemon restart, a missing mark), each leaving the mail unacknowledged and
  redelivered (AC-004 in part, AC-009); takeover and leaving; the waiting items (AC-006 in part);
  setup and removal on copies of each agent's files, dry runs changing nothing (AC-003, AC-012);
  a Codex worker started with setup's server present; a hook with the daemon down (AC-005 in
  part). The domain's property and compile-fail tests extended to the Human's turns (INV-001).
- **With the real agents**, behind the `DESCANT_REAL_*` settings, each attended session driven in
  a pseudo-terminal like a person, with the agent's home in a temporary directory set up by
  `descant setup --yes`: AC-001, AC-002, AC-004, AC-005, AC-006, AC-010, AC-011. The Human's own
  agent files are compared before and after.
- `cargo xtask exit` gains these criteria and the setup check on a clean container for AC-008's
  text.
- Invariants kept: INV-001 to INV-008; INV-003 covers the new methods; INV-008 holds for workers
  with setup applied.

## What changes in the living docs

- `docs/architecture/overview.md`: attended sessions (attending, their turns and the batch's mark,
  waking, the hook command, the attended tool set), setup and removal, the `attended` crate in the
  dependency direction, migration 5.
- `docs/invariants.md`: INV-001's checks cover the Human's turns; a new invariant: Descant's hooks,
  server and extension leave an attended session working as an ordinary one when the daemon is
  down (checked by AC-005's tests).
- `docs/decisions.md`: D-009 and D-010 in force.
- Glossary: *Attend*, *Registration key*, *Wake*.
- `AGENTS.md`: `descant setup` in the commands; the real attended tests' settings.

## Open questions

All answered by the spike of decision 5, before the plan.

| ID | Question | Who answers | Blocks |
|---|---|---|---|
| Q-101 | Does Claude Code 2.1.339 keep an asynchronous `Stop` hook with `asyncRewake` alive through an idle of an hour or more, given a long `timeout`, and wake the session when it exits 2? | the spike | waking Claude Code |
| Q-102 | Do hooks in Codex's user `hooks.json` run, untrusted, in an interactive Codex 0.163.0 session started with `--dangerously-bypass-hook-trust`, when the session runs on the managed app-server? | the spike | brief decision 1 |
| Q-103 | Is a hook's `additionalContext` written to the session's transcript in Claude Code and in Codex, so the batch's mark can be found? | the spike | completion of attended turns |
| Q-104 | In Claude Code 2.1.339, are the hooks and the MCP server still children of the same `claude` process, and does `/clear` keep that process? | the spike | Claude Code's server identity |
| Q-105 | In pi 1.8.0, does a message returned from `before_agent_start` reach the model in that run, and does `sendMessage` with `triggerTurn` start a run while idle? | the spike | pi's delivery and wake |
