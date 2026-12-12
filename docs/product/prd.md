---
type: product
status: active
owner: Repository owner
summary: Descant is a standalone local product that coordinates coding agents as teams whose shape is a score file, with an acknowledged mailbox and a typed work ledger.
---

# Descant — Product PRD

> **Name.** *Descant* is a free melody sung above a fixed line. The fixed line is the contract the
> product enforces in code; the descant is what each agent is free to do inside it.

## Decisions needed from the owner

1. **The name (Q-002).** It blocks no phase.

## 1. Context

Running several coding agents on one repository raises two separate problems, and the tools that
exist today each solve one of them.

**Coordination.** A mailbox keeps mail while an agent is away, acknowledges it only when the
agent's turn completes, and enforces from a file who may talk to whom and who may start whom. Any
team shape is then a file. But the mail is opaque: there is no notion of a piece of work, of who
holds the right to write, of what commit was handed back, or of whether anyone accepted it. When a
worker dies, its mail is kept but may wait indefinitely with no named owner for the wait.

**Accountable work.** A runtime records typed assignments, binds a handback to an immutable
commit, reruns the repository's verification independently, records acceptance, and lets several
writers work in parallel under scoped leases. But the tools that do this have two limits:

- **They depend on a host orchestrator.** Agent lifecycle, worktrees, the panel and the plugin
  host all belong to another product. Without it running, there is no team.
- **They are fixed to one team shape**, such as Supervisor → Lead → Peer. A council, an advisor,
  a pipeline or a plain lead-and-peers team cannot be expressed. The work ledger, which is the
  valuable part, is welded to one team shape.

A third weakness sits between the two: when a notice of work is recorded as sent once the send
call returns, rather than when the recipient finished a turn on it, the ledger and the
conversation can disagree about what was actually processed.

Neither kind of tool isolates a worker from the machine, and neither offers a level that does.

The opportunity is the combination neither has: **typed work that travels on an acknowledged
mailbox, under a team shape that is data, in a product that stands on its own.** The design risk
is equally plain: this is larger than either kind of tool, so the scope must be layered so that a
team pays only for what it uses.

## 2. Product Principles

1. **Stands alone.** Descant needs only itself and at least one supported coding agent. Any other
   orchestrator is an optional surface that reads Descant's state, never a prerequisite.
2. **Shape is data.** A team's roles, routes, spawn rights and work rules live in a *score* file.
   Supervisor → Lead → Peer is one shipped score, not the product's structure.
3. **Enforcement is code; prompts are advice.** What a role may do is checked by Descant. What a
   role should say or how it should work is role text. Neither is moved into the other.
4. **Mail carries work.** There is one delivery path. An assignment transition and the mail that
   announces it are one recorded fact, so the conversation and the ledger cannot diverge.
5. **Processed is not the same as sent.** Mail is acknowledged only when the recipient completed a
   turn on it. Time, idleness or a retry never acknowledges mail or accepts work.
6. **Nothing waits without an owner.** Every unfinished item states why it is waiting and who must
   act.
7. **Isolation is named for what it is.** A lease, a scope or a separate working copy prevents
   collisions; it is never described as containment. Containment is a separate, declared level.
8. **Pay only for what the score uses.** A conversation-only team touches no work ledger, lease
   or working-copy machinery.
9. **Evidence over assertion.** Descant reads commits, changed paths and verification results
   itself. It never treats an agent's final message as a report.
10. **Local and private.** Everything runs as one user on one machine. Nothing leaves it, and no
    model ranks or routes anything.

### Vocabulary

The terms this product uses, and the words it avoids, are in the
[glossary](glossary.md).

## 3. Goals and Success Evidence

### G-001 — Independence

A team runs with no host orchestrator.

**Evidence:** on a machine with no Paseo installed, every journey in §6 except "Observe from
another surface" completes.

### G-002 — Free team shape

A new team shape needs a file, not a release.

**Evidence:** a score with four roles that ships in no release runs a conversation and an
assignment end to end with no product code change; the shipped `slp` score gives its three
roles exactly the authority REQ-008 states.

### G-003 — Mail that is never silently lost

**Evidence:** across the [fault matrix](#fault-matrix), zero mails are acknowledged without a completed turn, and zero
unacknowledged mails disappear.

### G-004 — Accountable work

**Evidence:** for any accepted assignment, Descant shows the base commit, the candidate commit,
the changed paths, the verification result bound to that candidate, who accepted it and any
override — all read by Descant, none taken from an agent's prose.

### G-005 — Safe parallel writing

**Evidence:** two writers with disjoint scopes run at once in separate working copies and both
hand back; a third whose scope overlaps is refused before anything is started.

### G-006 — No ownerless waiting

**Evidence:** for each fault in the [fault matrix](#fault-matrix), within 60 seconds one view names the stuck item, the
reason, and the party who must act.

### G-007 — Honest isolation, with a real option

**Evidence:** at `sandbox` level a worker's write outside its working copy and declared paths
fails at the operating-system level; at every lower level the product's own text states that the
worker can write wherever its user can.

### G-008 — Proportionate complexity

**Evidence:** a conversation-only score runs with no repository, no working copy and no
assignment state created; its setup and views show no work concepts.

## 4. Out of Scope

- Multi-user, multi-machine, hosted or multi-tenant operation.
- Merging, rebasing or pushing. Descant records acceptance; the accepting role integrates.
- Being an issue tracker, backlog or project planner. An assignment is a delegation record, not a
  ticket.
- Replacing or wrapping a coding agent's own loop, model choice, login or permission system.
- Installing or upgrading coding agents, Paseo, or any agent extension.
- Any model that ranks, routes or summarises mail or attention.
- Importing state from other agent-coordination tools.
- A graphical interface of its own beyond the terminal. Graphical surfaces are third-party
  consumers of the read API.
- Security guarantees against a hostile worker at the `none` and `worktree` levels.
- Windows in Phase 1 through Phase 3 (see Q-003).

## 5. Affected Actors

- **Human owner.** One developer running several agents on their own machine and repositories.
  Wants to give direction once, see what is stuck and why, and decide only what needs a person.
  Today must either accept one fixed hierarchy inside Paseo or run a flexible mailbox that cannot
  say what was delivered as work.
- **Coordinating agent.** Holds a role with authority to create, dispatch, answer and decide
  assignments (a Lead in `slp`, a chair in a council). Needs to know which handbacks are real,
  which were verified, and which writers hold which paths.
- **Working agent.** Holds a role that does one piece of work. Should see only its own work and
  the one who gave it, and needs an unambiguous way to ask and to hand back.
- **Observing agent.** Holds a role that watches and advises without authority over work (a
  Supervisor, an advisor). Needs facts the product detected, not a transcript to interpret.
- **Score author.** Often the Human. Wants to describe a team shape and its work rules and be told
  about mistakes before anything starts.
- **Surface integrator.** Builds a panel or monitor for another host, such as a Paseo plugin.
  Needs a stable, read-only description of Descant's teams and their state.
- **Adapter maintainer.** Adds or updates support for a coding agent. Needs one bounded place to
  work and recorded evidence of how that agent actually behaves.

## 6. Operational Journeys

### Start a first team

The Human installs Descant and runs setup, which lists exactly what it would change in each
detected coding agent's configuration and changes nothing until confirmed. From an ordinary
session in their usual agent, the Human founds a team from a shipped score. Descant starts the
workers the score allows, each on the agent and model the Human's configuration names for its
role. The session can now message its team, and replies wake it: a pi or Codex session whenever
it is idle; a Claude Code session within the hours after its last turn that the tested version
allows, after which mail waits for the person's next prompt.

### Run a conversation-only team

The Human picks the `council` score to settle one hard decision. A chair asks three members on
different agents for independent views, then has them answer each other's conflicts. No
repository is required, no assignment exists, and nothing about leases or working copies appears
anywhere.

### Delegate, verify and accept one assignment

A coordinating agent creates an assignment at an exact base commit with an outcome and a write
scope, and dispatches it. The working agent asks one question; the answer arrives as mail in its
next turn. It hands back; Descant reads the candidate commit and changed paths, and the
coordinator is told in the turn where that mail is delivered. The coordinator asks Descant to run
the repository's verification against that candidate, reads the result, and accepts. The record
shows the same commit at handback, verification and acceptance.

### Run independent work in parallel

The coordinator dispatches two assignments with disjoint scopes under the `worktree` level. Each
writer gets its own working copy at the exact base. A third dispatch whose scope overlaps the
first is refused with the conflicting path named. One writer changes a file outside its scope;
at handback the coordinator is told which paths, and accepting needs an explicit override only if
another writer holds or changed them.

### Recover after an interruption

A worker's process dies mid-turn and the daemon is restarted. On return, one view lists what is
unfinished: the mail that was not acknowledged, the assignment that worker held, its lease, and
for each the reason and who must act. The score's stall rule for that role re-wakes the worker
once; when it dies again the item escalates to the Human, who reclaims the lease to a fresh
worker. The old worker's late report is refused.

### Write a custom score

The Human copies a shipped score, adds a `reviewer` role that may receive candidates but not
write, and gives acceptance to the Human. A check command points at a route that names an
undefined role, with the line. After the fix the team runs with no change to Descant.

### Decide what needs a person

Over an afternoon, three items need the Human: a permission prompt an agent is waiting on, a
contested out-of-scope change, and an acceptance the score assigns to the Human. All three are in
one list in the terminal, each with the evidence and the available actions, and each action goes
through the same checks an agent's would.

### Observe from another surface

A Paseo user installs a plugin that shows teams, workers, mail and assignments. The plugin reads
Descant's state; it starts nothing and decides nothing. Stopping Paseo changes nothing about the
running team.

## 7. Functional Requirements

Priority: **P1** is required for the phase that owns the requirement; **P2** may slip one phase.

### Foundation

| ID | Requirement | Priority | Acceptance Criteria |
|---|---|---|---|
| REQ-001 | Descant operates with no other orchestrator installed. | P1 | On a machine with only Descant and one supported coding agent, "Start a first team" completes; no command reports a missing host product. |
| REQ-002 | One local authority owns all team state and keeps it across restarts. | P1 | After the daemon is killed without warning and restarted, teams, participants, mail, assignments and leases are reported as before the kill, with no mail newly acknowledged. |
| REQ-003 | pi, Claude Code and Codex are supported, each both as a session a person attends and as a worker Descant starts, and may be mixed in one team. | P1 | One team with a member on each of the three exchanges mail in both directions; each is exercised as an attended session and as a started worker. |
| REQ-004 | Setup and removal are dry runs by default, list every change to a coding agent's own files, back those files up once, and remove exactly what setup added. | P1 | Setup without confirmation changes nothing; after setup then removal, each touched file equals its backup apart from keys the agent itself rewrote, which are listed. |
| REQ-005 | A coding agent's own multi-agent facilities are closed for a participant, or their presence is reported. | P1 | For each supported agent, a worker cannot start a sub-agent by the agent's native means, and the health command (REQ-043) fails naming any closure that is missing. |
| REQ-006 | The tools an agent sees are the same small set with the same meaning on every supported coding agent. | P1 | The tool names, parameters and refusal codes observed from pi, Claude Code and Codex are identical for the same score and role. |

### Scores

| ID | Requirement | Priority | Acceptance Criteria |
|---|---|---|---|
| REQ-007 | A score declares roles, who may message whom, who may start whom, and limits. A new shape needs no product change. | P1 | A four-role score absent from every release founds a team and its routes and spawn rights are enforced. |
| REQ-008 | Scores ship for `slp`, `lead-peer`, `council`, `advisor` and, from Phase 2, `lead-reviewer`. | P1 | Each founds a team from one command and its routes and spawn rights are enforced. From Phase 2, when work rules exist, `slp` gives the Supervisor no authority over assignments, the Lead all of it, and the Peer only asking and handing back. |
| REQ-009 | A score may declare work rules per role: who may create, dispatch, answer and decide assignments, the writer policy, required verification, the stall rule and the isolation level. Omitting them makes the team conversation-only. | P1 | A score with no work rules runs "Run a conversation-only team" and exposes no assignment tool to any role. |
| REQ-010 | A score is checked before use, and every problem names its place in the file. | P1 | A score with an undefined role in a route, an unknown key and an unreachable role yields three findings, each with a line and the valid alternatives. |
| REQ-011 | Every permission is enforced by Descant whatever the role text says, and a refusal carries a stable reason code and is recorded. | P1 | An agent whose role may not message the Supervisor is refused with the same code on all three coding agents, and the refusal appears in the team's record. |

### Mail

| ID | Requirement | Priority | Acceptance Criteria |
|---|---|---|---|
| REQ-012 | Mail between participants is durable, crosses coding agents, and is delivered when the recipient can take it. A repeated send with the same client identifier is not duplicated. | P1 | Mail sent to an absent participant is delivered when it returns; the same send repeated five times yields one mail. |
| REQ-013 | Mail is acknowledged only when the recipient's turn on it completes. A failed, interrupted or cancelled turn acknowledges nothing, and that mail is given again and marked as given again. | P1 | Interrupting a turn at each observable point leaves its mail unacknowledged; the next delivery marks it redelivered. |
| REQ-014 | Sending returns once the mail is recorded, whatever the recipient's condition. | P1 | With a recipient whose process has stopped reading input, a send to it returns within the latency target in §8. |

### Work

| ID | Requirement | Priority | Acceptance Criteria |
|---|---|---|---|
| REQ-015 | An assignment has a recorded lifecycle: created, dispatched, questions and answers, handed back, optionally verified, then accepted, sent back for rework, or abandoned. Each transition is allowed only to the roles the score names. | P1 | Each transition attempted by a role the score does not name is refused with a reason code; the recorded history lists every transition with its actor and time. |
| REQ-016 | An assignment transition and the mail announcing it are recorded together and delivered under REQ-013. | P1 | With a crash injected at every step of a handback, after restart either both the transition and its mail exist or neither does; the coordinator's record of a handback is acknowledged only by a completed turn. |
| REQ-017 | Writable work starts from a clean working copy at an exact base commit and is handed back as an immutable commit. Descant reads the commit and changed paths itself. | P1 | A handback from a dirty tree, from an unknown base, or naming a commit that does not descend from the base is refused; the recorded changed paths match the repository's own comparison. |
| REQ-018 | Descant can run the repository's named verification against a candidate in the background and records the result bound to that commit as passed, failed, or without a trustworthy result. | P1 | A verification result for one commit is never shown against another; a run that could not be observed to finish is recorded as untrustworthy, not as passed. |
| REQ-019 | Acceptance is explicit, names the candidate, the accepting participant and any override, and changes nothing in the repository. | P1 | After acceptance no branch, index or working tree of the accepting participant has changed; the record shows whether verification covered the accepted commit. |
| REQ-020 | By default one writer at a time may write in a working copy. | P1 | A second writable dispatch into the same working copy is refused while the first writer's lease is live. |
| REQ-021 | Under the `worktree` level several writers run in separate working copies with declared scopes. An overlapping scope is refused before anything starts; the number of concurrent writers is a score limit (default three). | P1 | The "Run independent work in parallel" journey passes, including the refused third dispatch naming the conflicting path. |
| REQ-022 | Paths changed outside a writer's scope are detected at handback. Acceptance needs an explicit override only for a path another live writer holds or another open candidate changed. | P1 | An uncontested outside path is reported and accepted without override; a contested one blocks acceptance until an override with a reason is given. |
| REQ-023 | A lease is reclaimed only on proof that its holder has stopped, never by elapsed time. Reports from the previous holder are refused afterwards. | P1 | Reclaim of a live worker is refused; after a proven stop and reclaim, the old worker's handback is refused with a code naming the superseded lease. |

### Attention

| ID | Requirement | Priority | Acceptance Criteria |
|---|---|---|---|
| REQ-024 | Every unfinished mail, assignment, lease and worker has a state, a reason, and a named party who must act, visible in one view. | P1 | For each fault in the [fault matrix](#fault-matrix), the view names the item, reason and acting party within 60 seconds. |
| REQ-025 | A score declares per role what happens when an item stalls: whom to tell, how many times to re-wake, whether to offer reclaim, and when to escalate to the Human. A stall rule may notify, wake and escalate; it never acknowledges mail or decides an assignment. | P1 | A role with "re-wake once, then escalate" produces exactly one wake and one Human item for a worker that dies twice on the same mail. |
| REQ-026 | Everything that needs the Human is in one terminal list with its evidence and available actions, and each action is checked like an agent's. | P1 | The "Decide what needs a person" journey passes; an action the score does not give the Human is refused. |
| REQ-027 | Attention is chosen by code. No model ranks or routes it, and nothing about a team leaves the machine. | P1 | With network access denied to the daemon, every journey that does not itself need a model provider still completes. |

### Isolation

| ID | Requirement | Priority | Acceptance Criteria |
|---|---|---|---|
| REQ-028 | A score declares an isolation level per role, shown wherever a worker is shown. Product text never describes `none` or `worktree` as containment. | P1 | Every view of a worker shows its level; setup states in plain words what each level does not prevent. |
| REQ-029 | At the `sandbox` level a worker cannot write outside its working copy and the paths its role declares. | P1 | A write to the Human's home directory and to another worker's working copy both fail at the operating-system level. |
| REQ-030 | Each role's mutable credentials are separate from every other role's, and a coding agent's own home is never written by a worker. | P2 | Logging one role out leaves the others logged in; after a team runs, no file in the Human's own agent homes has changed except those setup listed. |

### Surfaces

| ID | Requirement | Priority | Acceptance Criteria |
|---|---|---|---|
| REQ-031 | A terminal surface shows teams, workers, mail, assignments and waiting items live. | P1 | Each journey can be followed from the terminal alone. |
| REQ-032 | A stable, versioned, read-only description of Descant's teams and their state is available to other programs. A surface is never an authority. | P1 | A consumer written against one minor version keeps working on the next; no consumer call can change state without the same check as the equivalent command. |
| REQ-033 | A Paseo surface shows the teams and offers the Human's actions. Paseo is not required for anything else. | P2 | "Observe from another surface" passes; stopping Paseo leaves the team running and its state unchanged. |
| REQ-034 | A team's assignment history can be exported for review, with verification output excluded unless asked for and known secret forms masked. | P2 | The export of a finished team contains every transition and decision and no credential in a recognised form. |

### Proposed

Draft, from [FEAT-004/CHG-001](../features/FEAT-004-accountable-work/changes/CHG-001-role-cards-mail-kinds-failed-turns.md):
not in force and not a basis for work until the owner moves each row into its table above.

| ID | Requirement | Priority | Acceptance Criteria |
|---|---|---|---|
| REQ-045 | A score may give each role a one-line description and a prompt, and every role a common prompt. Each participant receives its role's card, with Descant's text about its team, added to its coding agent's own instructions and never replacing them. A card is advice: it grants nothing and Descant enforces the score whatever it says. | P1 | A worker of each coding agent follows a distinctive instruction of its role's prompt; an attended session receives its card; a card telling a role to message a role its routes forbid changes no refusal. |
| REQ-046 | A mail may carry a kind (`task`, `handback`, `rework`, `ask`, `note`) and the mail it replies to; both are recorded and shown wherever the mail is shown. In a team with work rules, the kinds that hand over work or its result (`task`, `handback`, `rework`) come only from work transitions. | P1 | A mail's kind and reply are shown in the recipient's batch and every view of it; a plain send of kind `handback` in a team with work rules is refused with a reason code; a reply naming a mail its sender neither sent nor received is refused, with the same code as for a mail that does not exist. |
| REQ-047 | When a worker's turns fail twice in a row because of its provider or the network, as its coding agent reports them, Descant stops offering it mail and sends the participant that started it an alert that only Descant can write: which worker, which work and what error. Mail is offered again only when someone with the right asks for a retry, and nothing is acknowledged meanwhile. These are Phase 2's fixed defaults, which a score's stall rules (REQ-025) supersede. | P1 | A worker whose provider cannot be reached is held after its second failed turn, its starter gets one alert, the hold survives a restart, and its mail stays unacknowledged until a retry offers it again. |

### Fault matrix

The faults that G-003, G-006, REQ-024 and REQ-037 are proved against. This list is the one
home of the matrix; everything else links here.

1. A worker's process crashes mid-turn.
2. A coding agent never reports the end of a turn.
3. A turn is interrupted or cancelled.
4. A worker stops reading its input.
5. The daemon is killed without warning and restarted.
6. A coding agent waits on a permission prompt.

## 8. Quality Requirements

Targets below are for the operating envelope: one user, one machine, up to 10 open teams and 30
live workers. They are to be confirmed or revised with reasons in the first design. Each quality
requirement applies from the first phase that delivers the behaviour it constrains, and is part
of that phase's exit.

- **REQ-036 — Performance.** A send returns within 100 ms at the 95th percentile, independent of the
  recipient (REQ-014). The waiting-items view and a team's status render within 500 ms with
  100,000 recorded mails and 5,000 assignments; cost must not grow with total history on each
  call.
- **REQ-037 — Reliability.** No acknowledged-but-unprocessed mail and no lost unacknowledged mail across the
  [fault matrix](#fault-matrix). State is consistent after a kill at any instant. After a restart the daemon
  serves requests within 10 seconds in the envelope.
- **REQ-038 — Availability.** A single local process with no redundancy. When it is down, the Human's own
  agent sessions keep working as ordinary sessions and report plainly that the team is
  unreachable; mail sent meanwhile is refused, not dropped. *Check:* with the daemon stopped, a
  send from an attended session reports the team unreachable, and after restart no such mail
  exists.
- **REQ-039 — Security.** Local only. State, the control channel and credentials are readable by the owning
  user alone. A worker holds a credential for its own participant and never the Human's. Mail
  bodies and credentials never appear in logs. Descant states at setup that it is trusted code
  running as the user and that workers below `sandbox` have that user's full rights.
- **REQ-040 — Privacy.** No telemetry. Nothing is sent off the machine by Descant.
- **REQ-041 — Compatibility.** Linux and macOS. Each coding agent has recorded tested versions; an untested
  newer version warns and proceeds, and a version known to break is refused with the reason.
  *Check:* each supported agent at a version listed as breaking is refused with that reason; at
  an unlisted newer version the team starts and the warning is shown.
- **REQ-042 — Upgrade.** State migrates forward automatically after a backup. Downgrade is not supported
  and says so before migrating. *Check:* state written by the previous release is migrated on
  first start, a backup of it exists before the first write, and the notice about downgrade is
  shown before migration begins.
- **REQ-043 — Diagnosability.** One command reports the health of the daemon, each integration and each
  team, and exits non-zero when it finds a problem, each with its fix.
- **REQ-044 — Installability.** One install step with no prerequisite beyond the coding agents themselves.

## 9. Boundaries and Dependencies

- **Depends on:** at least one of pi, Claude Code or Codex, installed and logged in by the Human;
  Git for any score with work rules; an operating-system facility for the `sandbox` level, to be
  named in the design.
- **Optional:** Paseo, only for REQ-033.
- **Does NOT own:** a coding agent's loop, models, login, permission prompts or session files;
  merging and repository history; the content of a repository's own workflow rules; the quality
  of what an agent produces; the lifecycle of any agent Descant did not start or join.
- **Code from other projects:** whether any is reused is a design decision; code that is reused
  keeps its project's license notice.

## 10. Roadmap

| Phase | Scope | Exit criteria |
|---|---|---|
| Phase 0 Qualification | Decide D-001. Record from the real pi, Claude Code and Codex how each reports turn start, turn end, interruption and a pending permission. | D-001 is in force. For each agent a recorded turn-end signal exists that REQ-013 can rely on, or that agent is moved out of Phase 1 by a change to this PRD. |
| Phase 1 MVP — Conversation | REQ-001 to REQ-008, REQ-010 to REQ-014, REQ-024 for mail and workers, REQ-027, REQ-028 for `none`, REQ-031. | "Start a first team", "Run a conversation-only team" and "Write a custom score" pass on a machine without Paseo with all three agents; the [fault matrix](#fault-matrix) shows G-003. |
| Phase 2 MVP — Accountable work | REQ-009, REQ-015 to REQ-023, REQ-024 for assignments and leases, REQ-028 for `worktree`. | "Delegate, verify and accept" and "Run independent work in parallel" pass under `slp` **and** under one shipped score that is not Supervisor → Lead → Peer. If the second cannot pass without special-casing a team shape, stop and revise the design before Phase 3. |
| Phase 3 MVP — Attention | REQ-025, REQ-026, REQ-034. | "Recover after an interruption" and "Decide what needs a person" pass; G-006 holds for every fault in the matrix. |
| Phase 4 MVP — Isolation and surfaces | REQ-029, REQ-030, REQ-032 frozen at a first stable version, REQ-033. | G-007 holds; "Observe from another surface" passes. |

The Phase 2 exit is the test of the product's central claim, that typed work can ride an
acknowledged mailbox under an arbitrary team shape. It is placed before the attention and
isolation work on purpose.

## 11. Open Questions

| ID | Question | Owner | Status |
|---|---|---|---|
| Q-002 | Is the name *Descant* free as a domain and clear of trademarks in this field? Only npm and GitHub were checked. | Repository owner | open |
| Q-003 | Is Windows required before a 1.0 release? | Repository owner | deferred to Phase 4 planning |
| Q-004 | Does the `sandbox` level confine only file writes, or also network access and reads of the Human's credentials? | Repository owner, with the Technical Design | open — must close before Phase 4 planning |
| Q-006 | Which coding agents follow the first three, and in what order (opencode, omp, dsh)? | Repository owner | deferred to Phase 4 planning: no agent is added before it (owner, 2026-12-12) |
| Q-008 | Does REQ-030 (separate role credentials) need to move from Phase 4 to Phase 2, because `slp` teams rely on roles not sharing credentials? | Repository owner | closed: REQ-030 stays in Phase 4; until then the workers of one agent share its login (owner, 2026-12-12) |
