---
type: plan
status: draft
owner: Repository owner
summary: Accountable work in fifteen work packages, ordered so a read-only assignment runs end to end with WP-006 and a Claude Code writer hands back a commit with WP-007, before verification, parallel writers, the other agents and the real journeys.
feature: FEAT-004
---

# FEAT-004 — Accountable work — Plan

[Brief](brief.md) · [Design](design.md) · [Spike](../../research/spike-writers-in-worktrees.md).
The owner's decisions are in the brief and the design; D-011 to D-014 are in force.

The packages build from the inside out, then end to end as early as possible: the score's work
rules (WP-002), the pure lifecycle (WP-003), Git (WP-004) and the store (WP-005) come first and
can be built side by side; WP-006 then runs a read-only assignment from creation to acceptance
over the control channel with stand-in workers, and WP-007 adds a Claude Code writer that hands
back a commit at level `none`. Verification (WP-008), parallel writers (WP-009), reclaim, closing
and the waiting view (WP-010), the Codex and pi writers (WP-011), attended sessions (WP-012) and
the views (WP-013) follow; the real journeys (WP-014) and the exit (WP-015) close the feature. The spike
on tool lists, WP-001, can run at any time before WP-012.

The control channel's protocol version rises once, in WP-006, and holds until the feature
ships. Every package that changes the channel updates the committed schema and regenerates the
pi extension's types and bundle in the same change, so `cargo xtask verify` holds at each
package's end.

The living docs are changed at the feature's close, as the design's
[list](design.md#what-changes-in-the-living-docs) says; WP-015's acceptance includes it.

## Scope locked

**Delivers:** AC-001 to AC-019 of the brief; D-011 to D-014 as the design words them; the
design's decision 5 as the spike of WP-001 settles it.

**Does not deliver:** anything in the brief's Out list; stall rules or the Human's list of
decisions (Phase 3); `sandbox` (Phase 4).

## Work packages

### WP-001 — Spike: do attended sessions take a changed tool list

- outcome: a research note answers Q-104 for each of Claude Code, Codex and pi, from a real session of each that is told of a tool added after it started; where the answer is no, a change file in this feature's `changes/` records AC-001's amendment for that agent's sessions, as the design's decision 5 says
- acceptance: the note records, per agent and version, whether the added tool became callable in the same session without a restart, with the evidence; the change file exists for each agent that answered no, and none otherwise
- reads: design.md#decisions, design.md#tools-and-commands, brief.md#acceptance
- depends: none
- risk: none

### WP-002 — Work rules in scores

- outcome: a score may declare `work`, `require_verification`, `isolation = "worktree"` and `max_writers`, checked with the findings and the routing note the design lists; `slp` declares its work rules and the new `lead-reviewer` ships; the Phase 1 `work` finding is gone and a `stall` key is a finding naming Phase 3
- acceptance: AC-001 for the checker (a finding with its line for each case the design lists, the stall key included); every shipped score checks clean; `slp` and `lead-reviewer` give each role the rights the brief's decision 7 and REQ-008 state (the rights part of AC-014); a Phase 1 score parses to the same model as before
- reads: design.md#work-rules-in-a-score, brief.md#decisions, ../../product/prd.md
- depends: none
- risk: contract

### WP-003 — The assignment lifecycle in the domain

- outcome: `domain::assignment` decides every transition of the design's lifecycle for every right, with scope overlap, contested paths, notice recipients and bodies, override rules and the work refusal codes, and `domain::waiting` gives each non-final assignment and lease state its reason and party
- acceptance: AC-002 at the domain level (every transition attempted without its right is refused with its code; each allowed one yields its event); property tests of the lifecycle (no accepted assignment without a candidate, no two live leases with overlapping scopes, one live lease per holder, a superseded lease's holder refused); the rights of AC-014 for `slp` and `lead-reviewer`; the waiting rows of the design's table, with `clippy::wildcard_enum_match_arm` still denied (INV-007)
- reads: design.md#the-assignment-lifecycle, design.md#writers-copies-and-leases, design.md#acceptance, design.md#the-waiting-view, ../../architecture/overview.md#parts
- depends: WP-002
- risk: none

### WP-004 — Git through `repo`

- outcome: a new crate `repo` runs `git` (2.32 or later, else refused with the version found) for every call the design lists, with the Git directory and working tree from its caller, the copy configuration allowlist and the hardened settings; `xtask/src/deps.rs` admits it with `daemon` as its one user
- acceptance: tests against real `git` in temporary repositories: a shared clone with a separate Git directory, checkout of a base through the alternates, status, rev-parse, ancestry, a diff with a rename giving both paths, a fetch by commit id into `refs/descant/` that changes nothing else in the Git directory but `objects/` and that ref; the planted-configuration test of the design's Security section (a hook, an fsmonitor, a pager, an external diff, an alias, a clean and a smudge filter selected by `.gitattributes`, an `alternateRefsCommand`, a `core.worktree`, a rewritten `.git` file), none of which runs or redirects a call, and each refused as `copy_tampered` where the design says; `cargo xtask check-deps` passes
- reads: design.md#security, design.md#where-the-code-goes, ../../decisions.md
- depends: none
- risk: auth

### WP-005 — Migration 6 and the work tables

- outcome: the store holds teams' repositories, participants' copies, assignments, scopes, leases, candidates and their paths, verification runs and assignment events, and mail naming an event, with reads and writes for each and the store's write rule applied to work transitions
- acceptance: a version-5 database with mail, turns and deliveries migrates to version 6 after its backup, every existing row unchanged (AC-019 for the store); crash tests at each write of a transition with its notices (AC-003 for the store); the unique indexes refuse a second preparing or live lease for an assignment or a holder and a second notice for one event and recipient; reads for status and the waiting view are per team, from partial indexes, with a limit
- reads: design.md#data-model-and-migration, design.md#the-assignment-lifecycle, ../../architecture/overview.md#data-and-state
- depends: WP-003
- risk: schema, data

### WP-006 — Read-only assignments end to end

- outcome: protocol 5: the work methods and their refusal codes; a team whose score has work rules is founded only inside a Git repository and records it; `create_assignment`, `dispatch`, `ask`, `answer`, `hand_back` with a text, `decide`, `abandon` and `assignments` work for read-only assignments through the control channel, the workers' tools and `descant assignment`; every transition is written with its notices in one transaction and the notices are delivered and acknowledged as mail; a worker's tool set is chosen at launch from its role
- acceptance: AC-001 for workers and teams (a conversation-only score's workers list no work tool, and its team creates no repository, copy, assignment or lease state); AC-002 through the control channel and the record; AC-003 for create, dispatch, ask, answer, hand back and decide, the daemon killed at each step; AC-014 through the control channel under `slp` and `lead-reviewer`; founding outside a repository is `not_a_repository`; the committed schema at protocol 5 with the pi extension's types and bundle rebuilt
- reads: design.md#the-teams-repository, design.md#the-assignment-lifecycle, design.md#tools-and-commands, design.md#contracts, ../../architecture/overview.md#authorization
- depends: WP-003, WP-004, WP-005
- risk: contract, auth

### WP-007 — A Claude Code writer hands back a commit

- outcome: a worker of a writing role starts in a copy of its own; a writable dispatch takes a lease in the design's two transactions and moves the copy to the assignment's branch at the base; `hand_back` checks the copy, fetches the candidate into `refs/descant/` and records it with its changed paths; acceptance of a candidate writes only the store; a Claude Code writer gets the writer's launch
- acceptance: AC-004 (each refusal case, a rebased branch among them, and paths equal to Git's own comparison); AC-006; AC-008 (a second writable dispatch at `none` refused, and the team's own Git directory and working tree unchanged but for `objects/` and `refs/descant/`); `writer_busy`; a refused dispatch moves no copy; a copy left dirty by an abandoned writer is reset at the next dispatch with the discarded paths in its event; a dispatch to a writer in a turn (RISK-001); crash tests at each step of the two-transaction dispatch and of handback (AC-003); a gc with `--prune=now` of the team's repository before a handback (RISK-003); the Claude Code writer's launch arguments; a real Claude Code writer commits and hands back (behind `DESCANT_REAL_CLAUDE_TOKEN_FILE`)
- reads: design.md#writers-copies-and-leases, design.md#handback-and-candidates, design.md#acceptance, design.md#where-the-code-goes, ../../research/spike-writers-in-worktrees.md
- depends: WP-006
- risk: data, contract

### WP-008 — Verification

- outcome: `verify` queues a run that reads `.descant/verification.toml` at the base and runs it in the team's verification copy at the candidate, tagged and swept like a worker, its output in a log only; results are bound to the commit and announced; acceptance under `require_verification` needs a passed run of that commit or an override; `descant verification log` prints a run's log; this repository gets its own `.descant/verification.toml`
- acceptance: AC-005 (a result shown only with its commit; a run killed at its timeout, ended by a signal or over the log cap is untrustworthy; a candidate that changes the definition is run by the base's); AC-007; AC-017 for verification (the daemon killed during a run: the orphan killed by the next start's sweep before any queued run, the run untrustworthy, queued runs kept); `undefined` without the file or with one that does not parse; `keep_ignored` recorded; crash tests at each step of a run's record (AC-003)
- reads: design.md#verification, design.md#acceptance, design.md#security, ../../decisions.md
- depends: WP-007
- risk: data, auth

### WP-009 — Parallel writers at `worktree`

- outcome: writers at `worktree` hold leases side by side within `max_writers` and disjoint scopes; a handback reports the paths outside its scope and which are contested; acceptance of a contested candidate needs an override; every view of a worker shows its level, and setup and `start` say what `worktree` does not prevent
- acceptance: AC-009 with stand-in writers under `slp` and `lead-reviewer` (two disjoint writers, an overlapping third refused naming the path, and in a score with a limit of two a third disjoint one refused naming the limit; `none` and `worktree` mixed as the design says); AC-010; AC-011; concurrent dispatches whose scopes overlap, one of which wins
- reads: design.md#writers-copies-and-leases, design.md#handback-and-candidates, design.md#acceptance, design.md#security
- depends: WP-007
- risk: data

### WP-010 — Reclaim, closing and the waiting view for work

- outcome: a stopped writer's lease is reclaimed and its old holder's handback refused; a team with work closes by abandoning, releasing and cancelling in one transaction and then removing its copies; the waiting view and `status` show every non-final assignment and lease with its reason and party
- acceptance: AC-012 (reclaim of a running worker refused; reclaim racing a `start`; after reclaim, the old holder's handback refused as `lease_superseded`); AC-013 for faults 1 to 5; AC-017 for assignments and leases (the daemon killed and restarted: everything reported as before, preparing leases released, no mail newly acknowledged); closing with a running verification and a live lease, and a crash between the close and the copies' removal finished at the next start; a symbolic link out of a copy is not followed by the removal
- reads: design.md#reclaim-and-the-old-holder, design.md#closing-a-team-with-work, design.md#the-waiting-view, ../../product/prd.md
- depends: WP-008, WP-009
- risk: data

### WP-011 — Codex and pi writers

- outcome: a Codex writer runs in `workspace-write` with its copy's Git directory as its one writable root, and a pi writer with its usual tools; each commits and hands back
- acceptance: the launch arguments of each; a real Codex writer and a real pi writer each commit and hand back (behind `DESCANT_REAL_CODEX_HOME` and `DESCANT_REAL_PI_AGENT_DIR`); the Codex writer test also runs on macOS before the feature closes, or RISK-002's response is taken and `start` says so
- reads: design.md#where-the-code-goes, design.md#risks, ../../research/spike-writers-in-worktrees.md
- depends: WP-007
- risk: contract

### WP-012 — Work tools in attended sessions

- outcome: the Human's attended sessions of the three agents use the work tools as the Human's participant, listed as WP-001's answer and the design's decision 5 settle for each agent
- acceptance: AC-001 for attended sessions as WP-001 settled it (with the change file where an agent answered no); a session coordinates a read-only and a writable assignment through its tools; with the daemon down a work tool answers `daemon_unreachable` (INV-009)
- reads: design.md#tools-and-commands, design.md#decisions, ../../architecture/overview.md#attended-sessions
- depends: WP-001, WP-006
- risk: contract

### WP-013 — Work in `status`, `view` and `health`

- outcome: `status` and `descant view` show assignments, leases, candidates, verification results with their commits, and waiting work items; `health` names a missing or too old Git and a team whose repository is gone
- acceptance: AC-018 (the waiting view and a team's status within 500 ms with 100,000 mails and 5,000 assignments); the view's drawing tests cover each work state; a conversation-only team shows no work concept (G-008)
- reads: design.md#the-waiting-view, design.md#data-model-and-migration, ../../product/prd.md
- depends: WP-010
- risk: none

### WP-014 — The journeys with the real agents

- outcome: "Delegate, verify and accept one assignment" and "Run independent work in parallel" pass with real agents under `slp` and `lead-reviewer`, and a four-role score shipped in no release runs a conversation and an assignment; the offline scenarios gain the delegate journey with stand-ins
- acceptance: AC-009 and AC-015 with Claude Code, Codex and pi writers, each journey's record showing the same commit at handback, verification and acceptance and each candidate reachable by its ref after the copies' removal; AC-016; the offline scenario passes with no network (REQ-027)
- reads: brief.md#acceptance, design.md#verification, ../../research/exit-suite-2026-12-12.md
- depends: WP-010, WP-011, WP-012, WP-013
- risk: none

### WP-015 — The exit suite covers FEAT-004, and the feature closes

- outcome: `cargo xtask exit` maps FEAT-004's criteria to their targets; state written by the Phase 1 release migrates; the living docs say what the design's list says
- acceptance: the exit suite run and recorded under `docs/research/`; AC-019 with a database written by release v0.0.2; the design's "What changes in the living docs" done and the docs lint clean
- reads: design.md#what-changes-in-the-living-docs, ../../architecture/overview.md#how-to-verify-a-change
- depends: WP-014
- risk: none

## Risks

| ID | Risk | Response |
|---|---|---|
| RISK-101 | OpenAI's models are at capacity for hours, as on 2026-12-12, and the real Codex and pi tests fail on that. | The real tests run one at a time and are run again; a failure whose Codex log shows capacity errors is recorded as such, not as passed, and the owner decides. |
| RISK-102 | WP-001 answers no for an agent, and the change file is not approved before WP-012. | WP-012 waits on it; nothing else does. |
