---
type: design
status: draft
owner: Repository owner
summary: Assignments as a pure lifecycle whose transitions are written with their mail in one transaction; writers in clones Descant makes; Git through its own command; verification at the base's definition.
feature: FEAT-004
---

# FEAT-004 — Accountable work — Design

Builds on the [brief](brief.md) and its decisions, the [architecture overview](../../architecture/overview.md)
and the [spike on writers' working copies](../../research/spike-writers-in-worktrees.md).

## Decisions needed from the owner

Each has a row under "Proposed" in [the register](../../decisions.md); accepting this design
moves them to "In force".

1. **D-011, writers' working copies** (from the spike). A writer works in a clone of the team's
   repository made with `git clone --shared --separate-git-dir`, one per worker of a writing
   role, which starts in it; candidates are fetched into the team's repository under
   `refs/descant/`. Rejected: `git worktree`, in which Codex's sandbox cannot commit; Codex
   writers at `danger-full-access`. Costly to change later: every copy, ref and lease path
   follows from it.
2. **D-012, Git through its own command, in a new crate `repo`.** Descant runs `git` as a
   program, with fixed arguments and `-z` output, in a crate that depends on no workspace crate
   and is used by `daemon` alone. Rejected: `libgit2` (`git2`) and `gitoxide` (`gix`). Reasons:
   the product's REQ-017 asks for "Git's own comparison", which is the `git` the Human has; neither library
   makes shared clones with a separate Git directory as `git` does; no C dependency or large
   crate is added. Git 2.30 or later is required, checked like an agent's version.
3. **D-013, the verification file.** A repository names its verification in
   `.descant/verification.toml`, read at the assignment's base commit with `git show`: a
   `command`, an argument list run without a shell, and a `timeout_minutes`, default 60.
   Descant runs it in a verification copy of its own per team, at the candidate. A repository
   without the file has no verification, and a score that requires it then needs an override for
   every acceptance.
4. **D-014, work notices are mail.** Every assignment transition is a row of `assignment_event`,
   and the mail announcing it is an ordinary `mail` row that names that event, written in the
   same transaction; it is offered, delivered and acknowledged as any mail (principle 4, REQ-016).
   Rejected: a separate notice queue, which would need its own delivery and acknowledgement and
   could disagree with mail.

## Boundaries

**Owned here:** the work rules of a score; the assignment lifecycle and its authorization; leases,
scopes and the writer limit; writers' copies and the verification copy; reading candidates;
verification runs; the work tools and CLI commands; the waiting view for assignments and leases;
migration 6.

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
max_writers = 3                 # concurrent leases in the team; default 3, only with work rules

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
| `create` | create an assignment |
| `dispatch` | dispatch one to a participant, and reclaim a lease whose holder has stopped |
| `answer` | answer a question on an assignment |
| `decide` | accept, send back or abandon a handed-back assignment |
| `verify` | have Descant run the verification of a candidate |
| `write` | receive a writable dispatch: hold a lease, ask, and hand back |

A participant that holds a dispatched assignment may ask about it and hand it back; that needs no
right beyond being its assignee, and `write` for a writable one. A score with no `work` key in any
role is conversation-only: its team needs no repository, its roles see no work tool, and nothing
of this design runs for it (G-008). The checker gives findings, with lines, for: a right not in
the table; `require_verification` on a role without `decide`; `isolation` other than `none` on a
role without `write`; `max_writers` in a score without work rules; a score with rights but no
role that may `create`, `dispatch` or `decide`, or none that may `write`.

The Human's participant has the rights of the role it holds, whether it acts through the CLI or
an attended session. It never holds a lease: a role whose participant is the Human (the founder)
may not have `write` (brief, decision 6); the checker says so.

Shipped scores: `slp` gives the lead `create, dispatch, answer, decide, verify` and the peers
`write` at `worktree`, the supervisor nothing (REQ-008). The new `lead-reviewer`: the lead,
founded by the Human, `create, dispatch, answer`; peers `write` at `worktree`, up to four; a
reviewer, started by the lead, `verify, decide` with `require_verification`; the lead messages
everyone, peers and the reviewer the lead and each other. `lead-peer`, `council` and `advisor`
are unchanged.

### The team's repository

Founding a team whose score has work rules resolves the founder's working directory with
`git rev-parse --show-toplevel` and `--git-common-dir`, and records both; outside a repository
the found is refused as `not_a_repository`. Descant writes in that repository only refs under
`refs/descant/<team id>/` and the objects a fetch brings: never a branch, the index, the working
tree or the configuration (AC-008, AC-006).

### The assignment lifecycle

`domain::assignment` holds the states and transitions as pure functions, each taking the
assignment, the actor's participant and role, and the facts the shell read, and returning the
new state, the event to record and the notices to send, or a refusal.

```
created --dispatch--> dispatched --hand_back--> handed_back --decide(accept)--> accepted
   |                    ^   |                      |   |
   |                    |   +--ask/answer (stays)  |   +--decide(abandon)--> abandoned
   |                    +---decide(send_back)------+
   +--decide(abandon)--> abandoned          dispatched --reclaim--> created (lease superseded)
```

- **create**: an `outcome` text, a `base` commit (any revision Git resolves in the team's
  repository, recorded as its full id, kept reachable by `refs/descant/<team>/<a>/base`),
  `writable`, and for a writable one a `scope`: repository-relative paths, each a file or a
  directory, `.` for all, checked to be normal relative paths.
- **dispatch** to a participant: for a writable one, the participant's role must have `write`,
  and the lease is taken (below). An assignment is dispatched to one participant at a time.
- **ask** (assignee) and **answer** (`answer` right) leave the state as it is; each is an event
  and a notice.
- **hand_back** (assignee, live lease for a writable one): for a writable assignment, the
  candidate (below); for a read-only one, a text.
- **verify** (`verify` right) on a handed-back candidate queues a run; its result is an event
  with a notice to the requester.
- **decide** (`decide` right, on a handed-back assignment): `accept` names the candidate;
  `send_back` with a reason returns it to dispatched, the lease kept, the writer continuing on
  its branch; `abandon` with a reason ends it and releases the lease. `abandon` is also allowed on
  a created one.
- **reclaim** (`dispatch` right) of a dispatched assignment whose assignee is a worker that has
  stopped: the lease is superseded and the assignment returns to created, to be dispatched again.

Every transition is one store transaction: the assignment's new state, an `assignment_event` row
(actor, time, kind, details), the lease change, and the notice mails, each a `mail` row naming
the event (D-014). The notices go to: dispatch → assignee; ask → dispatcher; answer → assignee;
hand_back → the dispatcher and every live participant whose role may `decide`; verification
result → requester; decide → assignee and dispatcher; reclaim → old assignee and dispatcher.
Notices follow the work rules, not `may_message`: the score's rights already say who works with
whom. A notice's text states the event in a sentence and carries it as JSON, so an agent reads
both. A notice to the Human waits for an attended session as any mail does.

Git effects (preparing a copy, fetching a candidate) happen before the transaction and are safe
to repeat; the transaction is the only point at which the transition exists. A crash between
them leaves at most an unused ref, which the next attempt overwrites; crash points sit at each
step, as for mail (AC-003).

### Writers' copies and leases

A worker whose role has `write` starts in a copy of its own (D-011): `git clone --shared
--no-checkout --separate-git-dir <state>/copies/<team>/<participant>/git <repository>
<state>/copies/<team>/<participant>/tree`, then a detached checkout of the team repository's
`HEAD`. The copy is made at the worker's first start and kept across its restarts; its process
starts in `tree` (Q-102: the process and conversation stay across dispatches, as the spike
showed). A copy's `origin` is the team repository.

Dispatching a writable assignment, before the transaction: the writer's copy must be clean
(`git status --porcelain=v1 -z --untracked-files=all` empty), else `copy_dirty`; Descant fetches
the base from `origin` and checks out a new branch `descant/<team>/<assignment>` at it
(`git checkout -B`). The worker is not stopped; its next turn gets the dispatch notice, which
names its branch and scope.

A **lease** is (assignment, holder, scope, level, live | released | superseded). Taking one at
dispatch is refused when:

- a live lease's scope overlaps the new scope (one path equal to or inside the other, by path
  component): `scope_conflict`, naming the two paths and the other assignment;
- either the new writer's level or a live lease's level is `none`: `writer_limit`, naming the
  holder (brief, decision 4: a writer at `none` excludes every other);
- the team's live leases already number `max_writers`: `writer_limit`, naming the limit.

The checks and the insert are one transaction in the writer task, so two dispatches cannot both
pass. A lease is released by accept or abandon, kept by send back, and superseded by reclaim.

### Handback and candidates

`hand_back` on a writable assignment, before the transaction, in the writer's copy:

1. the copy is clean, else `copy_dirty`, naming up to ten paths;
2. `HEAD` is on `descant/<team>/<assignment>`, else `wrong_branch`;
3. the recorded base is an ancestor of `HEAD` (`git merge-base --is-ancestor`), else
   `not_descendant`; a `HEAD` equal to the base is refused as `no_change`;
4. a commit named in the call must equal `HEAD`, else `not_head`.

Then Descant fetches `HEAD` into the team repository as `refs/descant/<team>/<a>/<n>`, its n-th
candidate, and reads the changed paths there with `git diff --name-only -z --no-renames <base>
<candidate>`, so a rename counts as both paths (AC-004). The transaction records the candidate,
its paths, and for each path outside the lease's scope whether it is **contested**: inside the
scope of another live lease, or among the paths of another assignment's open candidate (handed
back, not yet decided). The handback notice lists the outside paths and which are contested
(REQ-022). A base Descant did not record cannot arise, since the base is the assignment's; a
writer that rewrote its branch onto another base fails step 3.

### Verification

`verify` queues a run of the candidate; one run per team at a time, in order. A run:

1. reads `.descant/verification.toml` at the assignment's **base** (`git show <base>:…`),
   never at the candidate (AC-005, D-013); without the file the run is recorded at once as
   `undefined`;
2. puts the team's verification copy (`<state>/copies/<team>/verify`, made as a writer's copy
   is) at the candidate, detached, and removes untracked files that Git does not ignore
   (`git clean -ffd`), keeping ignored build output between runs;
3. runs the command there as a supervised process group, with the daemon's environment less
   the agents' session variables, its output to `<state>/verification/<run>.log` (0600), never
   to the store or the daemon's log;
4. records `passed` (exit 0), `failed` (any other exit), or `untrustworthy`: killed at its
   timeout, ended by a signal, or found `running` when the daemon starts (AC-017).

The result is an event bound to the candidate's commit id; every view shows a result with the
commit it ran on, and acceptance looks only for a `passed` result of the accepted commit
(AC-005, AC-007). `descant verification log <run>` prints the log to the Human.

### Acceptance

`decide accept` names the candidate (its number; the call is refused as `not_latest` if it is not
the assignment's latest). It is refused as `override_needed`, listing what needs it, when the
candidate has contested paths, or the deciding role has `require_verification` and there is no
`passed` run of that commit; `override` with a reason accepts and records which of the two it
covered (REQ-019, REQ-022, decision 2). Acceptance writes the store only. The record shows base,
candidate, its paths, the verification results bound to it, who accepted, and any override
(G-004).

### Reclaim and the old holder

`reclaim` is refused as `holder_running` while the assignee's worker has a live process, by the
supervisor's own record; it needs the worker stopped (by `stop`, or found dead and swept). The
superseded lease stays in the record with its successor; the old holder's copy stays as it was.
When that participant starts again and hands back, the call is refused as `lease_superseded`,
naming the lease (AC-012). Reclaim never runs on time.

### Tools and commands

The work tools, in `protocol` (D-005), the same for the three agents: `create_assignment`,
`dispatch`, `ask`, `answer`, `hand_back`, `verify`, `decide`, `reclaim`, and
`assignments` (the caller's view of the team's assignments, or one with its history). A role
sees only the tools its rights and assignee status can use; a conversation-only team's
participants see none. The attended set gains the same. The CLI gains `descant assignment
create|dispatch|answer|decide|reclaim|verify|show|list` and `descant verification log`, for the
Human's participant.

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
| lease live, holder stopped | lease held by a stopped worker | the roles with `dispatch` |

Faults 1 to 5 reach these through the worker's state the view already has: a crashed or swept
worker is stopped; a worker that does not report a turn's end or stops reading shows its turn as
silent beside the assignment (AC-013).

### Where the code goes

| Crate | Gains |
|---|---|
| `domain` | `assignment` (states, transitions, authorization of work rights, scope overlap, contested paths), work refusal codes, the waiting rows |
| `score` | the work keys and their findings; `lead-reviewer` in `scores/` |
| `repo` (new, D-012) | `git` calls: version, toplevel, clone, fetch, checkout, status, merge-base, diff, show, clean; typed results, no workspace dependency |
| `store` | migration 6 and its reads and writes |
| `protocol` | the work methods and tools; `PROTOCOL_VERSION` rises |
| `agents` | the writer's launch per agent (below) |
| `daemon` | the work calls, copies, the verification queue and runs |
| `mcp`, `adapters/pi`, `cli`, `tui` | the tools, commands and views |

**A writer's launch.** A writer must commit in its copy without asking; nothing else changes:

| | Claude Code | Codex | pi |
|---|---|---|---|
| `permissions = "refuse"` (default) | `--permission-mode acceptEdits`, with `Bash(git add:*)`, `Bash(git commit:*)`, `Bash(git status:*)`, `Bash(git diff:*)`, `Bash(git log:*)` allowed; other prompts refused as now | sandbox `workspace-write` with the copy's Git directory as its one writable root, approval `never` | as now (pi has no permission system) |
| `permissions = "allow"` | as now | as now | as now |

## Contracts

| Contract | Change | Consumers | Compatible because | Proved by |
|---|---|---|---|---|
| Score file (D-006) | the `work`, `require_verification`, `isolation = "worktree"` keys and `max_writers` | score authors | `descant_score` stays 1: a Phase 1 score is valid and means what it meant; the keys were findings before | `score/findings` cases per key; every shipped score checks clean |
| Control channel | the work methods and their results; new refusal codes | `client`, the pi extension | `PROTOCOL_VERSION` rises and an exact match is required, as now | `protocol/wire`, `protocol/schema` (the committed schema is regenerated) |
| Agent tools (D-005) | the work tools | the three agents | added, none changed; identical across agents (REQ-006) | `protocol/tools`, the real tests per agent |
| Refusal codes | `not_a_repository`, `work_not_allowed`, `unknown_assignment`, `wrong_state`, `scope_conflict`, `writer_limit`, `copy_dirty`, `wrong_branch`, `not_descendant`, `no_change`, `not_head`, `not_latest`, `override_needed`, `holder_running`, `lease_superseded` | every client | added, none renamed | `domain` tests per code |
| The team's repository | refs under `refs/descant/<team>/` | the Human, the accepting role | Descant writes nothing else there and deletes nothing | AC-008 and AC-006 tests compare every branch, the index and the working tree before and after |
| `.descant/verification.toml` (D-013) | new | repository owners | new file; unknown keys make the run `undefined` with the finding in its log | `repo` and daemon tests |
| State database | migration 6 | the daemon | forward-only, with the backup and notice as now | `store/upgrade` from a version-5 database |

## Data model and migration

Migration 6, one transaction:

- `team` gains `repository` and `git_dir` (NULL for conversation-only teams).
- `participant` gains `copy` (its working copy's path, NULL for none).
- `assignment` (id, team, creator, outcome, base, writable, state, assignee, dispatcher,
  created_at, closed_at) with a partial index on open assignments per team.
- `scope_path` (assignment, path).
- `lease` (id, assignment, holder, level, state, taken_at, ended_at, superseded_by), with a
  partial unique index on the live lease of an assignment.
- `candidate` (id, assignment, n, commit, ref, handed_back_at) and `candidate_path` (candidate,
  path, outside, contested).
- `verification` (id, team, candidate, commit, state, exit_code, log, queued_at, started_at,
  ended_at), with a partial index on queued and running runs.
- `assignment_event` (id, assignment, actor, at, kind, details as JSON text).
- `mail` gains `event`, NULL for ordinary mail, referencing `assignment_event`.
- `decision` is an `assignment_event` kind with the candidate, verdict, reason and override.

Every read for `status`, `view` and the waiting view is per team, from partial indexes, with a
limit (AC-018). A version-5 database gains the columns as NULL and empty tables; no existing row
changes (AC-019).

## Security

- **Trust.** The verification command is the repository's code, run as the Human, as the Human
  runs it by hand; setup's and `team found`'s text say so for a team with work rules. Reading the
  definition at the base keeps a writer from choosing it; it does not make the command safe
  (brief, Out).
- **What the levels do not prevent.** `none` and `worktree` contain nothing: a writer can write
  anywhere its user can, the team's repository and other copies included; a lease and a scope
  prevent collisions between cooperating writers, and the checks at handback detect what a
  writer changed in its own copy, not elsewhere. Every view and `start` say this in those
  words (AC-010).
- **Codex's writable root.** The copy's Git directory is writable to a Codex writer: it can
  rewrite its own branch and refs, which handback's checks catch, not the team's.
- **No new credential**; work calls are authorized as today, each by `domain` (INV-003).
- **Output.** Verification logs may hold secrets the command prints; they are 0600 in the state
  directory and never copied to the store or a log (INV-006).

## Risks

| ID | Risk | Response |
|---|---|---|
| RISK-001 | A dispatch moves a writer's copy while its agent is in a turn, changing the files under it. | The copy must be clean, so no work is lost; the dispatch notice names the branch, and the writer's next turn starts there. A test dispatches to a writer in a turn and checks its handback. |
| RISK-002 | Codex's sandbox on macOS treats the separate Git directory differently than on Linux. | The real Codex writer test runs on macOS before the feature closes; if it fails there, a Codex writer on macOS needs `permissions = "allow"`, and `start` says so. |
| RISK-003 | The Human prunes objects a shared clone borrows. | Every base is kept by its `refs/descant/<team>/<a>/base` ref; candidates by theirs. A test gcs the repository with `--prune=now` and hands back. |
| RISK-004 | A verification command never ends or fills the disk. | Its timeout kills its process group, recorded as untrustworthy; the log is capped at 64 MiB, after which output is dropped and the run is untrustworthy. |
| RISK-005 | Agents differ in whether they commit when asked; a model hands back without committing. | `copy_dirty` names the paths, so the writer knows what to do; the tool's description says to commit first. The real tests ask for a commit in plain words, as FEAT-003's journeys name the send tool. |
| RISK-006 | Copies and the verification copy use disk (build output). | Removed when the team closes (brief, decision 5); `status` shows each copy's path. |

## Verification

| Check | Proves | Keeps |
|---|---|---|
| `domain` unit and property tests of every transition by every right, scope overlap, contested paths, override rules | AC-002, AC-007, AC-009 (refusals), AC-011, AC-014 | INV-003, INV-007 |
| `score/findings` cases for each work key; shipped scores check clean | AC-001 | |
| `repo` tests against real `git` in temporary repositories: clone, fetch, status, diff with renames, ancestry | AC-004 | |
| `store` crash tests at each step of dispatch, handback, verification and decision; upgrade from version 5 | AC-003, AC-019 | INV-002 |
| `daemon` tests with stand-in agents (as FEAT-002's): leases and limits, `none` exclusivity, copies untouched for the team's checkout, verification passed / failed / timeout / restart / definition at base, reclaim and `lease_superseded`, the waiting view under faults 1–5, rendering time at 100,000 mails and 5,000 assignments | AC-003 to AC-013, AC-017, AC-018 | INV-001, INV-002, INV-007 |
| `agents` launch tests of the writer's arguments per agent | the writer's launch | INV-008 |
| real tests (`DESCANT_REAL_*`): a writer of each agent commits and hands back; both journeys under `slp` and `lead-reviewer` with the three agents; a four-role score from a test fixture | AC-009, AC-013, AC-015, AC-016 | |
| the offline scenarios gain the delegate journey with stand-ins | REQ-027 | INV-005 |
| `xtask exit` gains FEAT-004's criteria | the exit | |

## What changes in the living docs

- **Overview:** the work parts (`repo`, the assignment lifecycle in `domain`), the dependency
  direction with `repo`, the work methods in the authorization table, the tables of migration 6,
  writers' copies and where a worker runs, verification, the waiting view's work rows, the
  shipped scores, the refusal codes, the writer's launch row in the workers' table, `none` and
  `worktree` stated as the levels that exist.
- **Invariants:** two new rows, numbered there: a work transition and its notices are one
  transaction (the crash tests), and Descant writes in the team's repository only refs under
  `refs/descant/` (the tests of the brief's AC-006 and AC-008); INV-007 extended to assignments
  and leases.
- **Glossary:** *Writer* (a participant holding a lease), *Working copy* (a copy Descant makes
  for a writer, or the verification copy), *Notice* (the mail announcing a work transition).
- **Decisions:** D-011 to D-014 in force.
- **AGENTS.md:** the real writer tests' settings if new ones are needed; `.descant/verification.toml`
  for this repository itself, so Descant verifies its own work.

## Open questions

None. Q-101 and Q-102 are answered by the [spike](../../research/spike-writers-in-worktrees.md).
