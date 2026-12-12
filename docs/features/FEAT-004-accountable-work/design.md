---
type: design
status: active
owner: Repository owner
review: PASS WITH FIXES by a Claude Sonnet 5.5 sub-agent at 1fa3049 (round 2), fixes applied; accepted by the owner on 2026-12-12
summary: Assignments as a pure lifecycle whose transitions are written with their mail in one transaction; writers in clones Descant makes; Git through its own command; verification at the base's definition.
feature: FEAT-004
---

# FEAT-004 — Accountable work — Design

Builds on the [brief](brief.md) and its decisions, the [architecture overview](../../architecture/overview.md)
and the [spike on writers' working copies](../../research/spike-writers-in-worktrees.md).

## Decisions

Decided by the owner on 2026-12-12: D-011 to D-014 are in force in [the
register](../../decisions.md), and decision 5 is (a).

1. **D-011, writers' working copies** (from the spike). A writer works in a clone of the team's
   repository made with `git clone --shared --separate-git-dir`, one per worker of a writing
   role, which starts in it; candidates are fetched into the team's repository under
   `refs/descant/`. Rejected: `git worktree`, in which Codex's sandbox cannot commit; Codex
   writers at `danger-full-access`. Costly to change later: every copy, ref and lease path
   follows from it.
2. **D-012, Git through its own command, in a new crate `repo`.** Descant runs `git` as a
   program, with fixed arguments, `-z` output and hardened settings ([Security](#security)), in a
   crate that depends on no workspace crate and is used by `daemon` alone. Rejected: `libgit2`
   (`git2`) and `gitoxide` (`gix`). Reasons: the product's REQ-017 asks for "Git's own
   comparison", which is the `git` the Human has; neither library makes shared clones with a
   separate Git directory as `git` does; no C dependency or large crate is added. Git 2.32 or
   later is required (the first with `GIT_CONFIG_GLOBAL`), checked like an agent's version.
3. **D-013, the verification file.** A repository names its verification in
   `.descant/verification.toml`, read at the assignment's base commit: `command`, an argument
   list run without a shell; `timeout_minutes`, default 60; `keep_ignored`, default false.
   Descant runs it in a verification copy of its own per team, at the candidate, with every
   untracked file removed first, ignored ones too unless `keep_ignored` is true. Keeping them
   saves rebuilding, at the cost that a stale artifact can pass a failing candidate; a run says
   which it did. A repository without the file has no verification, and a score that requires
   it then needs an override for every acceptance.
4. **D-014, work notices are mail.** Every assignment transition is a row of `assignment_event`,
   and each mail announcing it is a `mail` row that names that event, written in the same
   transaction and offered, delivered and acknowledged as any mail (principle 4, REQ-016). A
   notice's sender is the participant that acted; a verification's result, which Descant
   produces, is sent from the participant that asked for the run to itself, its text saying it
   is Descant's. Rejected: a separate notice queue, which would need its own delivery and
   acknowledgement and could disagree with mail.

5. **Work tools in attended sessions, if their agents cannot change a tool list (Q-104).** A
   session's tools are listed when its agent starts it, before it attends any team. If a spike
   shows an agent takes a later change to its tool list, a session lists the work tools only
   while it attends a team with work rules, and the brief's AC-001 holds as written. If not,
   the owner chooses for that agent: (a) its sessions list the work tools always, and are
   refused `work_not_allowed` in a conversation-only team, which changes AC-001 for attended
   sessions (recommended, and chosen: the Human coordinates from the session they work in); or
   (b) its sessions get no work tools, and the Human coordinates through the CLI. When the spike
   answers no for an agent, a change file in this feature's `changes/` records AC-001's
   amendment for that agent's sessions. Either way the exit's
   journeys pass: under `lead-reviewer` the Human's lead acts through the session or the CLI.

## Boundaries

**Owned here:** the work rules of a score; the assignment lifecycle and its authorization; leases,
scopes and the writer limit; writers' copies and the verification copy; reading candidates;
verification runs; the work tools and CLI commands; the waiting view for assignments and leases;
closing a team with work; migration 6.

**Relied on, unchanged:** mail, turns, batches and acknowledgement (INV-001, INV-002); workers'
supervision and sweeps; attended sessions in the Human's seat (D-009); the control channel and
its authorization (D-004).

**Not here:** stall rules, re-waking and escalation (Phase 3); permission prompts in the waiting
view (Phase 3); `sandbox` and per-role credentials (Phase 4); merging, pushing and deleting
branches.

## Approach

### Work rules in a score

A score's roles gain three keys and its limits one; the `work` finding of Phase 1 goes, and a
`stall` key in a role is a finding naming Phase 3.

```toml
[limits]
max_writers = 3                 # live leases in the team; default 3, only with work rules

[roles.lead]
work = ["create", "dispatch", "answer", "decide", "verify"]

[roles.peer]
work = ["write"]
isolation = "worktree"          # `none` (the default) or `worktree`

[roles.reviewer]
work = ["verify", "decide"]
require_verification = true     # its acceptances need a passed verification, else an override
```

| Right | Lets a participant of the role |
|---|---|
| `create` | create an assignment, and abandon one it created that is not handed back |
| `dispatch` | dispatch one to a participant, and reclaim a lease whose holder has stopped |
| `answer` | answer a question on an assignment |
| `decide` | accept, send back or abandon a handed-back assignment, and abandon a dispatched one |
| `verify` | have Descant run the verification of a candidate |
| `write` | receive a writable dispatch: hold a lease, ask, and hand back |

A participant that holds a dispatched assignment may ask about it and hand it back; that needs no
right beyond being its assignee, and `write` for a writable one. A score with no `work` key in any
role is conversation-only: its team needs no repository, its roles see no work tool, and nothing
of this design runs for it (G-008).

The checker gives findings, with lines, for: a right not in the table; `require_verification` on
a role without `decide`; `isolation` other than `none` on a role without `write`; `max_writers`
in a score without work rules; a score with rights but no role that may `create`, `dispatch`,
`answer`, `decide` or `write`; `write` on the founder's role, which is the Human's (brief,
decision 6).

The Human's participant has the rights of the role it holds, whether it acts through the CLI or
an attended session, and never holds a lease.

**Notices and the score's routes.** Notices follow the work rights, not `may_message`: who works
with whom on an assignment is what the rights say, and REQ-011's routes govern `send`. A role
with `write` thus reaches the dispatcher and the deciders with its questions and handbacks even
where `may_message` would not let it. The checker states it once per score, as a note rather
than a finding, when a notice route is not also a `may_message` route.

Shipped scores: `slp` gives the lead `create, dispatch, answer, decide, verify` and the peers
`write` at `worktree`, the supervisor nothing (REQ-008). The new `lead-reviewer`: the lead,
founded by the Human, `create, dispatch, answer`; peers `write` at `worktree`, up to four; a
reviewer, started by the lead, `verify, decide` with `require_verification`; the lead messages
everyone, peers and the reviewer the lead and each other. `lead-peer`, `council` and `advisor`
are unchanged.

### The team's repository

Founding a team whose score has work rules resolves the founder's working directory with
`git rev-parse --show-toplevel` and `--git-common-dir`, and records both; outside a repository
the found is refused as `not_a_repository`. In that repository Descant creates refs under
`refs/descant/<team id>/` and the objects a fetch brings, and nothing else: no branch, index,
working-tree, configuration or `FETCH_HEAD` change, no `gc` or maintenance
([Security](#security) gives the flags; AC-006, AC-008).

### The assignment lifecycle

`domain::assignment` holds the states and transitions as pure functions, each taking the
assignment, the actor's participant and role, and the facts the shell read, and returning the
new state, the event to record and the notices to send, or a refusal.

```
created --dispatch--> dispatched --hand_back--> handed_back --decide(accept)--> accepted
   |                   ^  |  |                       |
   |                   |  |  +--ask / answer (stays) +--decide(abandon)--> abandoned
   |                   |  +--abandon--> abandoned    |
   |                   +-------decide(send_back)-----+
   +--abandon--> abandoned          dispatched --reclaim--> created (lease superseded)
```

- **create**: an `outcome` text, a `base` commit (any revision Git resolves in the team's
  repository, recorded as its full id and kept reachable by `refs/descant/<team>/<a>/base`),
  `writable`, and for a writable one a `scope`: repository-relative paths, each a file or a
  directory, `.` for all, checked to be normal relative paths.
- **dispatch** to a participant (below for a writable one). An assignment has one assignee at a
  time.
- **ask** (assignee) and **answer** (`answer` right) leave the state as it is; each is an event
  and a notice.
- **hand_back** (assignee, live lease for a writable one): a candidate for a writable one
  (below); a text for a read-only one.
- **verify** (`verify` right) on a handed-back candidate queues a run; its result is an event
  with a notice to the requester.
- **decide** (`decide` right, on a handed-back assignment): `accept` names the candidate;
  `send_back` with a reason returns it to dispatched, lease kept, the writer continuing on its
  branch; `abandon` with a reason ends it and releases the lease.
- **abandon** of a created or dispatched assignment, with a reason, by its creator or a `decide`
  role: ends it and releases any lease; a later handback is refused as `wrong_state`.
- **reclaim** (`dispatch` right) of a dispatched assignment whose assignee is a stopped worker:
  the lease is superseded and the assignment returns to created, to be dispatched again.

Every transition is one store transaction in the writer task: the assignment's state, checked
there against what the call read (the store's write rule, as for mail), an `assignment_event` row
(actor, time, kind, details), the lease change, and the notices. Each notice is a `mail` row with
`event` set, sent by the actor, its client identifier `notice:<event>:<recipient>`; its
recipients are folded so that a participant gets one notice per event, and the actor none but
for a verification's result (D-014); a unique index on (`event`, `recipient`) makes a repeated
transaction unable to write a second. Notices go to: dispatch → assignee; ask → dispatcher and the live participants whose
role may `answer`; answer → assignee; hand_back → dispatcher and the live participants whose
role may `decide`; verification result → requester; decide → assignee and dispatcher;
abandon and reclaim → assignee and dispatcher. A notice's body is built in `domain` from the
event: a sentence and the event as JSON, the asker's or answerer's text included, stored as mail
text, which no log shows (INV-006). A notice to the Human waits for an attended session as any
mail does.

### Writers' copies and leases

A worker whose role has `write` starts in a copy of its own (D-011): at its first start, `git
clone --shared --no-checkout --separate-git-dir <state>/copies/<team>/<participant>/git
<repository> <state>/copies/<team>/<participant>/tree`, then a detached checkout of the team
repository's `HEAD`. The copy is kept across the worker's restarts, and its process starts in
`tree` (Q-102: the process and its conversation stay across dispatches). The copy reads the
team's objects through Git's alternates, so the base needs no fetch.

A **lease** is (assignment, holder, scope, level, state: preparing, live, released, superseded).
A participant holds at most one lease that is preparing or live, so a copy carries at most one
assignment. A writer whose candidate waits for a decision keeps its lease (send back would
return to it), so it takes no other writable assignment meanwhile; the waiting view shows it
idle behind the `decide` roles. A writable dispatch:

1. **Takes the lease as preparing**, in one transaction that checks and refuses when:
   - the assignee already holds a preparing or live lease: `writer_busy`;
   - a preparing or live lease's scope overlaps the new scope (one path equal to or inside the
     other, by component): `scope_conflict`, naming the two paths and the other assignment;
   - the new lease or one preparing or live is at level `none`: `writer_limit`, naming the
     holder (brief, decision 4);
   - the team's preparing and live leases number `max_writers`: `writer_limit`, naming the limit.
   Nothing outside the store has changed when any of these refuses (AC-009).
2. **Prepares the copy**, in the daemon's one queue for that copy, through which every Git call
   on it goes, one at a time. A copy whose worker holds no lease is Descant's: whatever is
   uncommitted in it (`git status --porcelain=v1 -z --untracked-files=all`) is discarded with
   `git reset --hard` and `git clean -ffdx`, and the discarded paths are recorded in the
   dispatch's event; then `git checkout -B descant/<team>/<assignment> <base>`. Any failure of
   this step releases the lease in a transaction with an event naming the cause, and the
   dispatch is refused as `copy_unusable` with it.
3. **Makes the lease live** and the assignment dispatched, with the notice, in one transaction
   that checks the lease is still preparing.

A crash before step 3 leaves a preparing lease: at daemon start each is released with an event,
and the stale index guard file a killed Git leaves in a copy whose worker is not running is removed; the next dispatch
resets the copy whatever state the crash left it in. The
worker is not stopped; its next turn gets the dispatch notice, which names its branch and scope.
A lease is released by accept or abandon, kept by send back, superseded by reclaim.

### Handback and candidates

`hand_back` on a writable assignment, in the copy's queue:

1. the copy is clean, else `copy_dirty`, naming up to ten paths;
2. `HEAD` is the branch `descant/<team>/<assignment>`, else `wrong_branch`;
3. `HEAD` resolves to one commit id, read once (`git rev-parse --verify HEAD^{commit}`), which a
   commit named in the call must equal, else `not_head`;
4. the recorded base is an ancestor of it (`git merge-base --is-ancestor`), else
   `not_descendant`: this is the refusal for a base Descant did not record, as when a writer
   rebased its branch onto another commit (AC-004); a commit equal to the base, or to the
   assignment's previous candidate, is refused as `no_change`.

Then Descant fetches that commit id into the team repository as
`refs/descant/<team>/<a>/<commit id>`: a ref named by its content, which a retry writes again
unchanged. The transaction checks the assignment is still dispatched with this lease live,
numbers the candidate, records it with its paths, and writes the handback event and notices.
The changed paths are read in the team repository with `git diff --name-only -z --no-renames
<base> <candidate>`, so a rename counts as both paths (AC-004); each path outside the lease's
scope is marked **contested** when it is inside the scope of another preparing or live lease, or
among the paths of another assignment's open candidate (handed back, not yet decided). The
handback notice lists the outside paths and which are contested (REQ-022).

### Verification

`verify` queues a run of the candidate; one run per team at a time, in order; queued runs survive
a restart. A run:

1. reads `.descant/verification.toml` at the assignment's **base** (`git show <base>:…` in the
   team repository), never at the candidate (AC-005, D-013); without the file, or with one that
   does not parse, the run is recorded at once as `undefined`, with the reason;
2. puts the team's verification copy (`<state>/copies/<team>/verify`, made as a writer's copy
   is) at the candidate, detached, and removes untracked files: `git clean -ffdx`, or `-ffd`
   when `keep_ignored` is true, which the run records;
3. runs the command there through `supervisor`, in its own process group tagged
   `DESCANT_VERIFICATION=<scope>-<run>` as workers are tagged, with the daemon's environment
   less the agents' session variables, its output to `<state>/verification/<run>.log` (0600,
   capped at 64 MiB), never to the store or the daemon's log;
4. records `passed` (exit 0), `failed` (any other exit), or `untrustworthy`: killed at its
   timeout, ended by a signal, its log over the cap, or found `running` when the daemon starts.

At daemon start, before any queued run starts, the sweep kills every process carrying a
verification tag, as it does for workers, and each run found `running` is recorded
untrustworthy (AC-017). The result is an event bound to the candidate's commit id; every view
shows a result with that commit, and acceptance looks only for a `passed` run of the accepted
commit (AC-005, AC-007). `descant verification log <run>` prints the log to the Human.

### Acceptance

`decide accept` names the candidate by number, refused as `not_latest` when it is not the
assignment's latest. It is refused as `override_needed`, listing what needs it, when the
candidate has contested paths, or the deciding role has `require_verification` and there is no
`passed` run of that commit; with `override` and a reason it accepts, recording which of the two
the override covered (REQ-019, REQ-022, brief decision 2). Acceptance writes the store only. The
record shows base, candidate, its paths, the verification results bound to it, who accepted, and
any override (G-004).

### Reclaim and the old holder

`reclaim` is decided in its transaction from the store: the assignee must be a worker with no
process and no credential recorded. `start` writes a worker's credential before it spawns the
process (as it does today), so a worker being started is not stopped; otherwise the refusal is
`holder_running`. The superseded lease stays in the record with its successor; the old holder's
copy stays as it was. When that participant starts again and hands back, the call is refused as
`lease_superseded`, naming the lease (AC-012). Reclaim never runs on time.

### Closing a team with work

`team close` of a team with work, in one transaction: every assignment not accepted or abandoned
is abandoned with the reason "team closed" (an event each, no notices: the team is closed), every
preparing or live lease released, every queued run cancelled; then the running run, if any, is
killed and recorded untrustworthy. After the transaction, Descant removes
`<state>/copies/<team>/` with a removal that follows no symbolic link. At daemon start, the
copies of closed teams still present are removed, so a crash between the two finishes the
removal. Branches, refs and verification logs stay (brief, decision 5).

### Tools and commands

The work tools, in `protocol` (D-005), the same for the three agents: `create_assignment`,
`dispatch`, `ask`, `answer`, `hand_back`, `verify`, `decide`, `abandon`, `reclaim`, and
`assignments` (the caller's view of the team's assignments, or one with its history).

- **Workers.** A worker's tools are fixed at its launch from its role: the work tools its rights
  and its being a possible assignee can use, none for a role without rights. `descant mcp`
  takes the set as an argument and the pi extension as configuration, both written by the
  daemon at launch.
- **Attended sessions.** A session's tools are listed when its agent starts it, before it
  attends any team, so they depend on the team only as decision 5 settles (Q-104). The CLI gains `descant assignment
  create|dispatch|answer|decide|abandon|reclaim|verify|show|list` and `descant verification
  log`, for the Human's participant; with them the Human coordinates from a terminal whatever
  the session can list.

### The waiting view

`domain::waiting` gains assignments and leases, each non-final state with its reason and party:

| State | Reason | Who must act |
|---|---|---|
| created | not dispatched | the roles with `dispatch` |
| dispatched, writer running | being worked on | the assignee |
| dispatched, a question unanswered | asked | the roles with `answer` |
| dispatched, writer stopped | holder stopped | the roles with `dispatch`, to reclaim |
| handed back, verification queued or running | verifying | Descant |
| handed back | to be decided | the roles with `decide` |
| lease preparing | dispatching | Descant |
| lease live, holder stopped | lease held by a stopped worker | the roles with `dispatch` |

Faults 1 to 5 reach these through the worker's state the view already has: a crashed or swept
worker is stopped; a worker that does not report a turn's end or stops reading shows its turn as
silent beside the assignment (AC-013).

### Where the code goes

| Crate | Gains |
|---|---|
| `domain` | `assignment` (states, transitions, authorization of work rights, scope overlap, contested paths, notice recipients and bodies), work refusal codes, the waiting rows |
| `score` | the work keys, their findings and the routing note; `lead-reviewer` in `scores/` |
| `repo` (new, D-012) | `git` calls with the hardened settings: version, toplevel, clone, checkout, status, rev-parse, merge-base, fetch, diff, show, clean; typed results; no workspace dependency |
| `store` | migration 6 and its reads and writes |
| `protocol` | the work methods and tools; `PROTOCOL_VERSION` rises |
| `agents` | the writer's launch per agent (below) and the tool set per launch |
| `supervisor` | the verification tag in the sweep |
| `daemon` | the work calls, copies and their queues, the verification queue and runs, closing |
| `mcp`, `adapters/pi`, `cli`, `tui` | the tools, commands and views |
| `xtask` | `repo` in the dependency rules (`xtask/src/deps.rs`: `repo` → nothing; `daemon` → `repo`); FEAT-004's criteria in `exit` |

**A writer's launch.** A writer must commit in its copy without asking; nothing else changes:

| | Claude Code | Codex | pi |
|---|---|---|---|
| `permissions = "refuse"` (default) | `--permission-mode acceptEdits`, with `Bash(git add:*)`, `Bash(git commit:*)`, `Bash(git status:*)`, `Bash(git diff:*)`, `Bash(git log:*)` allowed; other prompts refused as now | sandbox `workspace-write` with the copy's Git directory as its one writable root, approval `never` | as now (pi has no permission system) |
| `permissions = "allow"` | as now | as now | as now |

## Contracts

| Contract | Change | Consumers | Compatible because | Proved by |
|---|---|---|---|---|
| Score file (D-006) | `work`, `require_verification`, `isolation = "worktree"`, `max_writers` | score authors | `descant_score` stays 1: a Phase 1 score is valid and means what it meant; the keys were findings before | `score/findings` cases per key; every shipped score checks clean |
| Control channel | the work methods and their results; new refusal codes | `client`, the pi extension | `PROTOCOL_VERSION` rises and an exact match is required, as now | `protocol/wire`, `protocol/schema` (the committed schema regenerated) |
| Agent tools (D-005) | the work tools; a worker's set chosen at launch | the three agents; `descant mcp`'s arguments; the pi extension's configuration; the schema's `x-tools` | added, none changed; identical across agents (REQ-006) | `protocol/tools`; launch tests per agent; the real tests |
| Refusal codes | `not_a_repository`, `work_not_allowed`, `unknown_assignment`, `wrong_state`, `writer_busy`, `scope_conflict`, `writer_limit`, `copy_unusable`, `copy_tampered`, `copy_dirty`, `wrong_branch`, `not_head`, `not_descendant`, `no_change`, `not_latest`, `override_needed`, `holder_running`, `lease_superseded` | every client | added, none renamed | `domain` tests per code |
| The team's repository | refs under `refs/descant/<team>/` | the Human, the accepting role | Descant writes nothing else there and deletes nothing | the AC-006 and AC-008 tests compare the repository's Git directory, apart from `objects/`, `refs/descant/` and `logs/refs/descant/`, and its working tree, before and after |
| `.descant/verification.toml` (D-013) | new | repository owners | new file; a file that does not parse makes the run `undefined` with the reason | daemon tests |
| State database | migration 6 | the daemon | forward-only, with the backup and notice as now | `store/upgrade` from a version-5 database |

## Data model and migration

Migration 6, one transaction:

- `team` gains `repository` and `git_dir` (NULL for conversation-only teams).
- `participant` gains `copy` (its working copy's path, NULL for none).
- `assignment` (id, team, creator, outcome, base, writable, state, assignee, dispatcher,
  created_at, closed_at), with a partial index on open assignments per team.
- `scope_path` (assignment, path).
- `lease` (id, assignment, holder, level, state, taken_at, ended_at, superseded_by), with partial
  unique indexes on the preparing or live lease of an assignment and of a holder.
- `candidate` (id, assignment, n, commit, ref, handed_back_at), unique (assignment, n), and
  `candidate_path` (candidate, path, outside, contested).
- `verification` (id, team, candidate, commit, state, exit_code, keep_ignored, log, queued_at,
  started_at, ended_at), with a partial index on queued and running runs.
- `assignment_event` (id, assignment, actor NULL for Descant, at, kind, details as JSON text).
- `mail` gains `event` (`ALTER TABLE … ADD COLUMN`, NULL, referencing `assignment_event`) and a
  partial unique index on (`event`, `recipient`) where `event` is set. Its other columns and
  constraints are unchanged: a notice has a sender and a client identifier like any mail, so no
  table is rebuilt and no consumer of mail's shape changes.

Every read for `status`, `view` and the waiting view is per team, from partial indexes, with a
limit (AC-018). A version-5 database gains the columns as NULL and empty tables; `store/upgrade`
migrates one with mail, turns and deliveries (AC-019).

## Security

- **Git on writer-controlled directories.** A writer can change its copy's Git directory (Codex
  through its writable root, the others through their shell), so its configuration, hooks,
  attributes and even the `.git` file in its tree are the writer's. Every `repo` call on a copy
  therefore:
  - names the Git directory and the working tree from the store, both as `--git-dir` and
    `--work-tree` and as `GIT_DIR` and `GIT_WORK_TREE`, never from the copy;
  - first reads the copy's own configuration (`git config --file <git dir>/config --list -z`)
    and refuses as `copy_tampered` when it has a key outside an allowlist (the `core.*` keys Git
    writes at clone: `repositoryformatversion`, `filemode`, `bare`, `logallrefupdates`,
    `symlinks`, `ignorecase`, `precomposeunicode`; `remote.origin.url` and
    `remote.origin.fetch`; `branch.*.remote`, `branch.*.merge`, `user.name`, `user.email`), or
    when `info/attributes` exists: no filter, driver, `core.worktree`, `extensions.*` key, and
    no other `remote.origin.*` key gets through, since `promisor`, `uploadpack`, `vcs` and
    `proxy` would let a lazy fetch run a program;
  - runs with no inherited `GIT_*` variable, then `GIT_CONFIG_NOSYSTEM=1`,
    `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_ATTR_NOSYSTEM=1`, `GIT_TERMINAL_PROMPT=0`,
    `GIT_NO_LAZY_FETCH=1` (Git 2.44 and later), and `-c core.fsmonitor=false -c
    core.hooksPath=/dev/null -c core.pager=cat -c diff.external= -c core.sshCommand=false -c
    core.alternateRefsCommand= -c core.attributesFile=/dev/null -c
    remote.origin.promisor=false`. An empty `diff.external` does not turn the external diff
    off (Git then fails, running nothing); `--no-ext-diff`, with `--no-textconv`, on every diff
    is what does, and `repo`'s one diff runs in the team repository, not in a copy.

  A repository whose object format is SHA-256 cannot be a team's repository in this phase:
  `git clone` writes `extensions.objectformat` in each copy, which the allowlist refuses.
  `team found` refuses it as `not_a_repository`, naming the object format, rather than letting
  every writable dispatch fail as `copy_tampered`.

  A fetch into the team repository runs in that repository, with its own configuration, the
  Human's, and adds `--no-write-fetch-head --no-tags --no-recurse-submodules -c gc.auto=0 -c
  maintenance.auto=false -c core.alternateRefsCommand=`. A test plants in a copy, one at a time,
  a hook, an fsmonitor, a pager, an external diff, an alias, a clean and a smudge filter with a
  `.gitattributes` selecting it, an `alternateRefsCommand`, a `core.worktree`, a promisor
  `remote.origin` with its own `uploadpack` or `vcs` and the copy's alternates removed, and a
  rewritten `.git` file, and checks that none runs or redirects any `repo` call. A writer that changes its
  configuration between the check and the call is RISK-007.
- **Trust.** The verification command is the repository's code, run as the Human, as the Human
  runs it by hand; setup's and `team found`'s text say so for a team with work rules. Reading the
  definition at the base keeps a writer from choosing it; it does not make the command safe
  (brief, Out).
- **What the levels do not prevent.** `none` and `worktree` contain nothing: a writer can write
  anywhere its user can, the team's repository and other copies included; a lease and a scope
  prevent collisions between cooperating writers, and the checks at handback detect what a
  writer changed in its own copy, not elsewhere. Every view and `start` say this in those words
  (AC-010).
- **No new credential**; work calls are authorized as today, each by `domain` (INV-003).
- **Output.** Verification logs may hold secrets the command prints; they are 0600 in the state
  directory and never copied to the store or a log (INV-006).

## Risks

| ID | Risk | Response |
|---|---|---|
| RISK-001 | A dispatch moves a writer's copy while its agent is in a turn, changing the files under it. | Only a clean copy with no lease moves, so no work is lost; the notice names the branch. A test dispatches to a writer in a turn and checks its handback. |
| RISK-002 | Codex's sandbox on macOS treats the separate Git directory differently than on Linux. | The real Codex writer test runs on macOS before the feature closes; if it fails there, a Codex writer on macOS needs `permissions = "allow"`, and `start` says so. |
| RISK-003 | The Human prunes objects a shared clone borrows. | Every base is kept by its `refs/descant/<team>/<a>/base` ref and candidates by theirs. A test gcs the repository with `--prune=now` and hands back. |
| RISK-004 | A verification command never ends or fills the disk. | Its timeout kills its process group and the log is capped; either records the run untrustworthy. |
| RISK-005 | A model hands back without committing. | `copy_dirty` names the paths; the tool's description says to commit first. The real tests ask for a commit in plain words, as FEAT-003's journeys name the send tool. |
| RISK-006 | Copies and the verification copy use disk. | Removed when the team closes; `status` shows each copy's path. |
| RISK-007 | A Codex writer rewrites its copy's configuration between Descant's check and its Git call. | The `-c` overrides and environment above stop, whatever the file says, a hook, an fsmonitor, a pager, an external diff, an alias, an `alternateRefsCommand`, a `core.worktree` and a lazy fetch; a test runs every call with the check skipped to show it. They cannot stop a clean or smudge filter: its name is the writer's to choose, so no fixed setting turns it off, and only the allowlist check refuses it, which a rewrite in that instant escapes. The writer can already run any program as the Human at `none` and `worktree` (Security, the levels), so this widens nothing a level promises; `sandbox` (Phase 4) closes it. |

## Verification

| Check | Proves | Keeps |
|---|---|---|
| `domain` unit and property tests of every transition by every right, scope overlap, contested paths, notice recipients, override rules | AC-002, AC-007, AC-009 (refusals), AC-011, AC-014 | INV-003, INV-007 |
| `score/findings` cases for each work key; shipped scores check clean | AC-001 | |
| `repo` tests against real `git` in temporary repositories: clone, checkout from alternates, status, diff with renames, ancestry, the planted configuration | AC-004 | |
| `store` crash tests at each step of dispatch (both transactions), handback, verification, decision and close; upgrade from version 5 | AC-003, AC-019 | INV-002 |
| `daemon` tests with stand-in agents (as FEAT-002's): leases and limits, `writer_busy`, `none` exclusivity, concurrent dispatches, the team's repository unchanged but `refs/descant/`, verification passed / failed / timeout / undefined / restart with an orphan / definition at base / `keep_ignored`, reclaim racing `start`, `lease_superseded`, close, the waiting view under faults 1–5, rendering time at 100,000 mails and 5,000 assignments | AC-003 to AC-013, AC-017, AC-018 | INV-001, INV-002, INV-007 |
| `agents` launch tests of the writer's arguments and tool set per agent | the writer's launch, AC-001 for workers | INV-008 |
| real tests (`DESCANT_REAL_*`): a writer of each agent commits and hands back; both journeys under `slp` and `lead-reviewer` with the three agents; a four-role score from a test fixture | AC-009, AC-013, AC-015, AC-016 | |
| the offline scenarios gain the delegate journey with stand-ins | REQ-027 | INV-005 |
| `xtask exit` gains FEAT-004's criteria | the exit | |

## What changes in the living docs

- **Overview:** the work parts (`repo`, the assignment lifecycle in `domain`), the dependency
  direction with `repo`, the work methods in the authorization table, the tables of migration 6,
  writers' copies and where a worker runs, verification and its sweep, closing a team with work,
  the waiting view's work rows, the shipped scores, the refusal codes, the writer's launch row in
  the workers' table, `none` and `worktree` stated as the levels that exist.
- **Invariants:** two new rows, numbered there: a work transition and its notices are one
  transaction (the crash tests), and Descant writes in the team's repository only refs under
  `refs/descant/` (the tests of the brief's AC-006 and AC-008); INV-007 extended to assignments
  and leases; INV-008 extended to Git calls on copies (the planted-configuration test).
- **Glossary:** *Writer* (a participant holding a lease), *Working copy* (a copy Descant makes
  for a writer, or the verification copy), *Notice* (the mail announcing a work transition).
- **Decisions:** D-011 to D-014 in force.
- **AGENTS.md:** `.descant/verification.toml` for this repository itself, so Descant verifies its
  own work.

## Open questions

| ID | Question | Who answers | Blocks |
|---|---|---|---|
| Q-104 | Does each coding agent's attended session take a change to its tool list after it started (MCP `notifications/tools/list_changed` for Claude Code and Codex, registering a tool later for pi's extension)? The owner's decision 5 says what follows from each answer. | a spike, first in the plan | the package that gives attended sessions the work tools |
