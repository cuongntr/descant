---
type: brief
status: archived
owner: Repository owner
summary: Phase 2 - a score's work rules let a coordinator delegate typed assignments that are handed back as commits, verified by Descant and accepted, with writers in parallel under scoped leases.
feature: FEAT-004
review: PASS WITH FIXES by a Claude Opus 5.5 sub-agent at 26596ad (round 2), fixes applied; accepted by the owner on 2026-12-12
---

# FEAT-004 — Accountable work

## Decisions

Decided by the owner on 2026-12-12, each as recommended below.

1. **Where the repository's verification is named.** REQ-018 has Descant run "the repository's
   named verification" against a candidate. The definition can come from:
   - **a file committed in the repository, read at the assignment's base commit**
     (recommended): it belongs to the repository, not the team shape, so one shipped score
     serves every repository; reading it at the base means a candidate cannot change what
     verifies it;
   - the score: simple, but a shipped score then fits one repository only;
   - the candidate commit: the newest definition, but the writer controls what checks its work.
2. **Whether a score can require verification before acceptance.** REQ-009 lists "required
   verification" among the work rules. Recommended: a score may require it per accepting role;
   then accepting a candidate without a passed verification of that exact commit is refused
   unless an override with a reason is given, and the record shows the override. This widens
   the glossary's *Override* to "a reasoned, recorded permission to accept despite a contested
   path or a missing required verification", which the owner signs off with this decision. The
   alternative records whether verification covered the candidate and never refuses.
3. **One repository per team.** A team whose score has work rules works in exactly one Git
   repository, the one the founder's working directory is in, fixed when the team is founded
   (recommended). The alternative, a repository per assignment, adds a path to every
   assignment, every lease and every view for a case no journey has.
4. **Writers never write in the Human's checkout.** Recommended: every writer writes in a
   working copy Descant makes for its assignment, at the exact base, on a branch Descant names;
   at `none` one writer at a time in the team (REQ-020's default), at `worktree` several at once
   with disjoint scopes, up to the score's limit. The levels then name how writers share a
   repository, not what separates them from it: at `none` a writer has its own working copy but
   no other writer may run in the team, at `worktree` writers run side by side within their
   scopes; neither contains anything. In a score that mixes levels, the writer limit counts
   every writer, and a writer at `none` excludes every other. The alternative reads REQ-020 literally and
   lets a writer at `none` write in the team's own working copy, the Human's checkout: the
   writer's commits then move the Human's current branch before anyone accepts them, which
   PRD §4 rules out ("the accepting role integrates"), and any edit the Human makes during the
   lease leaves the copy dirty and gets the handback refused.
5. **Candidates stay reachable; working copies go with the team.** Recommended: a writer
   commits on the assignment's branch, which Descant names; each candidate handed back is also
   kept by its own ref under `refs/descant/`, which rework does not move, so the record can
   always show every candidate and the accepting role can always integrate it. Descant deletes
   neither the branch nor the refs, also after the team closes: the Human removes them. Descant
   removes the working copies it made when the team closes, not at acceptance, so that
   acceptance changes nothing in the repository (REQ-019).
6. **Only workers write under a lease.** The Human, and an attended session in the Human's
   seat, may create, dispatch, answer and decide assignments as the score allows, but holds no
   lease and hands back nothing (recommended). Reclaim (REQ-023) needs proof that the holder
   stopped: Descant has it for the workers it supervises, but not for the Human's CLI, nor for a
   Codex session's process; and the Human writes in their own checkout. The alternative lets the
   Human hold a lease that only the Human can release.
7. **The second score of the exit, and REQ-008.** Phase 2's exit runs both work journeys under
   `slp` and under one shipped score that is not Supervisor → Lead → Peer. Recommended: a new
   shipped score, `lead-reviewer`. The Human founds it as `lead`, usually from an attended
   session, and creates and dispatches; `peer` workers ask and hand back; a `reviewer` worker
   that may not write has Descant run verification and accepts or sends back. Acceptance is held
   by a role other than the dispatcher, the step where the journeys' "coordinator" is the
   reviewer. Under `slp` the Lead worker does every coordinating step. This adds a fifth shipped
   score to REQ-008's list, which only the owner amends. `lead-peer`, `council` and `advisor`
   stay conversation-only (G-008). The alternative adds work rules to `lead-peer`, which would
   then need a repository for every first team.

## Problem

Phase 1 delivers teams that talk: mail is durable, acknowledged only by a completed turn, and
routed by the score. The mail is opaque. A coordinator cannot say what piece of work it gave,
who may write where, what commit came back, whether it was verified, or whether anyone accepted
it; an agent's final message is the only report. G-004 (accountable work) and G-005 (safe
parallel writing) are unmet, and so is the half of G-002 that asks for an assignment, not only a
conversation, under a score no release ships. This is the PRD's test of the product's central
claim: typed work riding an acknowledged mailbox under a team shape that is data.

## Scope

**In:**

- The work rules of a score (REQ-009): which roles may create, dispatch, answer and decide
  assignments; the writer policy, which in this phase is which roles may write, at which
  isolation level, and the team's limit of concurrent writers; and required verification
  (decision 2). A stall-rule key is a finding that names Phase 3.
- The assignment lifecycle (REQ-015 to REQ-023): transitions announced by mail, handback as a
  commit Descant reads, verification, acceptance, one writer at a time at `none`, parallel
  writers at `worktree`, paths outside a scope, reclaim on proof of stop.
- The waiting view for assignments and leases (REQ-024); REQ-028 for `worktree`; REQ-008's
  work authority for `slp` and the second shipped score; `slp`'s peers and the second score's
  peers at `worktree`.
- The agent tools and CLI commands those need, the same on the three coding agents (REQ-006).
- The state's migration (REQ-042).
- From [CHG-001](changes/CHG-001-role-cards-mail-kinds-failed-turns.md): role cards for every
  participant (REQ-045), mail kinds and replies with the work notices using them (REQ-046), and a
  worker whose turns fail on its provider held and reported to whoever started it, with a retry
  (REQ-047), Phase 2's fixed defaults until Phase 3's stall rules (REQ-025) supersede them.
- The journeys "Delegate, verify and accept one assignment" and "Run independent work in
  parallel".

**Out:**

- Stall rules (REQ-025) and the Human's one list of decisions (REQ-026): Phase 3. A stalled
  assignment is shown in the waiting view with who must act; nothing re-wakes or escalates.
- Permission prompts in the waiting view (fault 6 of the matrix): Phase 3, as for attended
  sessions.
- The `sandbox` level (REQ-029) and separate role credentials (REQ-030, Q-008): Phase 4.
- Merging, rebasing, pushing, or deleting branches: the accepting role integrates.
- Exporting a team's history (REQ-034): it may slip, as a P2, to Phase 3.
- Assignments across repositories, sub-assignments, priorities, due dates, or anything an issue
  tracker would add.
- A coding agent other than pi, Claude Code and Codex (Q-006: none before Phase 4).
- Making a verification command safe: it runs as the Human, like any command the repository
  defines.

## Acceptance

Each check that involves an agent runs on the three coding agents.

| ID | Proves | Check |
|---|---|---|
| AC-001 | REQ-009, G-008 | A score with work rules is checked like any score, each problem with its line, and a stall-rule key is a finding naming Phase 3; a score without work rules exposes no assignment tool to any role, and running it creates no repository, working copy, assignment or lease state. A Codex attended session lists the work tools always and each call in a conversation-only team, or before it attends one, is refused `work_not_allowed` ([CHG-002](changes/CHG-002-codex-sessions-list-work-tools.md)). |
| AC-002 | REQ-015 | Every transition attempted by a role the score does not name for it is refused with a stable reason code and appears in the team record; an assignment's history lists every transition with its actor and time. |
| AC-003 | REQ-016 | With a crash injected at each step of dispatch, handback and decision, after a restart either the transition and its mail both exist or neither does; the coordinator's handback mail is acknowledged only by a completed turn. |
| AC-004 | REQ-017 | A handback from a dirty working copy, from a base Descant did not record, or naming a commit that does not descend from the base is refused with a code; the recorded changed paths equal Git's own comparison of base and candidate. |
| AC-005 | REQ-018 | A verification result is shown only against the commit it ran on; a run that could not be observed to finish is recorded as without a trustworthy result; a candidate that changes the verification's definition is verified by the definition at its base. |
| AC-006 | REQ-019 | After acceptance no branch, index or working tree of any participant has changed; the record names the candidate, the accepting participant, any override with its reason, and whether a passed verification covered that candidate. |
| AC-007 | REQ-009 | Under a score that requires verification for the accepting role, accepting a candidate with no passed verification of that exact commit (none run, failed, untrustworthy, or passed on an earlier candidate) is refused; with an override and a reason it is accepted and the record shows the override. |
| AC-008 | REQ-020 | At `none`, a second writable dispatch in the team is refused while the first writer's lease is live; no writer's commit changes the team's own working copy or its current branch. |
| AC-009 | REQ-021, G-005 | "Run independent work in parallel" passes with real agents under `slp` and under the second shipped score: two writers with disjoint scopes work at once in their own working copies at the exact base and both hand back; a third dispatch whose scope overlaps the first is refused before anything starts, naming the conflicting path. In a score whose writer limit is two, a third disjoint dispatch while two writers are live is refused naming the limit. |
| AC-010 | REQ-028 | Every view of a worker shows its level, setup states in plain words what `worktree` does not prevent, and no product text calls `none` or `worktree` containment. |
| AC-011 | REQ-022 | A path changed outside the writer's scope is reported at handback; uncontested, it is accepted without override; changed or held by another live writer or open candidate, acceptance is refused until an override with a reason is given. |
| AC-012 | REQ-023 | Reclaiming the lease of a running worker is refused; after the worker is stopped and the lease reclaimed, its handback is refused with a code naming the superseded lease. |
| AC-013 | REQ-024 | For each of faults 1 to 5 of the matrix happening to a worker that holds an assignment and a lease, the waiting view names within 60 seconds the assignment and the lease, why each waits, and who must act. |
| AC-014 | REQ-008 | Under `slp`, the Supervisor is refused every assignment transition, the Lead may make all of them, and a Peer only asks and hands back; under the second shipped score each role may make exactly the transitions decision 7 gives it. |
| AC-015 | REQ-015 to REQ-019, G-004 | "Delegate, verify and accept one assignment" passes with real agents under `slp` and under the second shipped score: the record shows the same commit at handback, verification and acceptance, all read by Descant, and the candidate is reachable by its ref after the writer's working copy is removed. |
| AC-016 | G-002 | A four-role score shipped in no release runs a conversation and an assignment end to end with no product code change. |
| AC-017 | REQ-002, REQ-037 | After the daemon is killed without warning and restarted, assignments, leases and verification results are reported as before the kill, a verification that was running is recorded as without a trustworthy result, and no mail is newly acknowledged. |
| AC-018 | REQ-036 | The waiting view and a team's status render within 500 ms with 100,000 recorded mails and 5,000 assignments. |
| AC-019 | REQ-042 | State written by the Phase 1 release is migrated on first start, after a backup, with the downgrade notice shown first. |
| AC-020 | REQ-045 | Launch tests: a worker of each agent gets its card from a 0600 file (Claude Code and pi) or on its input (Codex), never in its arguments. A unit test shows that the routes and rights in each shipped role's team text equal what `domain::authorize` allows that role. A real worker of each agent, whose role's prompt says to begin every mail with a given token, sends a mail that begins with it. The test passes when one of two runs does, and a run whose agent log shows the provider failing is recorded as such, not as passed. An attended session receives its card in the results of `found`, `attend` and `team`. |
| AC-021 | REQ-045 | Each shipped score checks clean. Each of its role prompts has the three headings, and *Briefs* where the role gives work, in at most 40 lines. A score with each finding of part 1 gets that finding with its line. A prompt file that is a symbolic link, a directory or outside the score's directory is refused. The daemon refuses a `team.found` whose prompts break a limit. |
| AC-022 | REQ-046 | A mail's kind and reply are shown in the recipient's batch, `inbox`, `status` and `view`. In a team with work rules, a `send` of kind `task`, `handback` or `rework` is refused `kind_reserved`, and a `send` of kind `alert` is refused everywhere. A `reply_to` naming another team's mail, a missing mail, or a mail the sender neither sent nor received is refused `unknown_mail`, the same in each case. A repeated send with another kind is refused. Whether a team has work rules is read from the score the daemon keeps for it. |
| AC-023 | REQ-047 | A stand-in worker whose provider fails twice in a row is held: there is no third offer, its mail stays unacknowledged, and its starter gets one alert. The hold is kept across a daemon restart and a `stop` and `start`. A token-limit failure holds nothing. The waiting view names the starter and the count of retries. `retry` offers the batch again marked redelivered. A retry by a participant that did not start the worker, or a fourth retry without a completed turn by one that did, is refused. With each real agent whose provider failure WP-001 recorded, a provider stand-in that cannot be reached gives the alert. |
| AC-024 | REQ-047 | For each agent where WP-001's note records an in-turn signal of waiting on the provider, a stand-in agent that emits it gives one alert per turn and no hold. For each agent where it records none, the note says so and nothing is sent. |
| AC-025 | REQ-046, D-014 | Each work notice carries its kind, and the reply that part 2 gives it. |

## What must keep working

- Every FEAT-002 and FEAT-003 acceptance check: conversation-only teams, workers of the three
  agents, attended sessions, setup and removal, the fault matrix for mail (G-003).
- A conversation-only team needs no Git repository and shows no work concept anywhere (G-008).
- The tools are the same on every coding agent, and an attended session keeps working as an
  ordinary session with the daemon down (REQ-038).

## Route

- Triggers: changes persisted data and its schema; changes contracts others consume (the agent
  tools, the CLI, the score format, the wire schema); crosses a trust boundary (Descant runs the
  repository's verification, makes working copies, writes refs, and enforces who may write
  where); adds a dependency on Git; rests on a technical unknown (Q-101).
- Documents: brief, spike, design, plan.
- Skipped: none.

## Open questions

| ID | Question | Who answers | Blocks |
|---|---|---|---|
| Q-101 | Does each coding agent, as a worker, work and commit in a `git worktree` Descant made (its Git metadata outside the working copy), with no trust or approval prompt, inside its own sandbox where it has one, and take that working copy as its project? | the spike | the design |
| Q-102 | A worker runs in the team's founding directory today. Is a writer started for its assignment in its working copy, or is a running worker moved there when dispatched, and does it keep its agent session and conversation? If a writer loses the conversation it had before its dispatch, the answer comes back to the owner. | the spike | the design |
