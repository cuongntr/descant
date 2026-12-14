---
type: glossary
status: active
owner: Repository owner
summary: The one word Descant uses for each concept, and the words it avoids.
---

# Glossary

One term per concept. Code, documents, work items and role text all use the term on the left.

The word *gate* means different things in different agent tools, so Descant does not use it at all:
say *verification* for a repository's own check and *enforcement* for a permission check.

`python3 tools/check_words.py .` reports every use of a word in the "Do not say" column. A
qualified entry, one with a condition in brackets, needs judgement and is not checked.

## Team

| Term | Meaning | Do not say |
|---|---|---|
| Score | The file that declares a team's shape and rules |  |
| Team | The participants running together under one score | room |
| Role | A named position in a score with its permissions |  |
| Founder | The role the participant who founds a team takes, named by the score's `founder` |  |
| Participant | One seat in a running team: the Human's, or a worker's; an attended session sits in the Human's |  |
| Human | The one person who owns the machine and acts in a team as a participant |  |
| Attended session | A coding-agent session of the Human's own, with Descant set up, that acts as the Human's participant in the one team it attends |  |
| Attend | What an attended session does to one team, by founding it or naming it: it takes the Human's seat there, its calls are the Human's, and the Human's mail there comes in its turns; a newer session attending the team takes the place of the older |  |
| Registration key | The secret in the state directory, written by setup, that Descant's hooks, MCP server and pi extension present so that the daemon accepts a session's calls; the session itself is named by its agent, never by the model |  |
| Worker | A participant whose coding-agent process Descant started and supervises |  |
| Held worker | A worker whose turns failed twice in a row on its provider or network: Descant offers it no mail until a retry |  |
| Role card | A role's description and prompt, with Descant's text about its team, given to each participant of the role and added to its coding agent's own instructions; advice, never enforcement. The *role text* of the PRD is its prompt |  |
| Coding agent | An agent product Descant supports: pi, Claude Code or Codex |  |
| Work rules | The part of a score that governs assignments; a score without them is conversation-only |  |
| Stall rule | What a score says happens, per role, when an item stops moving: whom to tell, how often to re-wake, when to escalate to the Human |  |
| Enforcement | A permission check Descant itself performs against the score | gate |
| Team record | The append-only log of a team's starts, stops, refusals and unfinished turns, kept in the store |  |

## Mail

| Term | Meaning | Do not say |
|---|---|---|
| Mail | A durable message from one participant to another |  |
| Turn | One round in which a coding agent takes its input and works until it reports it is done; pi calls this a *run* and uses *turn* for one model response inside it |  |
| Delivery | Giving mail to a recipient as input to its next turn; it does not acknowledge the mail |  |
| Wake | Starting a turn of an idle attended session because mail is pending for it; the mail comes in that turn, and a wake never interrupts a turn |  |
| Acknowledge | Record that the recipient completed a turn on a mail; nothing else acknowledges mail |  |
| Mail kind | The optional label on a mail: `task`, `handback`, `rework`, `ask`, `note`, or `alert`; in a team with work rules the first three come only from work transitions |  |
| Alert | Mail of kind `alert`, written only by Descant, such as the report that a worker is held |  |
| Batch | All the mail pending for one worker, or for the Human in a team a session attends, offered together in one turn and settled together by its end |  |
| Redelivered | The mark on a mail whose turn ended without completing, so it is offered again |  |
| Waiting view | Every mail, turn or worker not in a final state, with why it waits and who must act |  |

## Work

| Term | Meaning | Do not say |
|---|---|---|
| Assignment | A typed piece of delegated work with a recorded lifecycle |  |
| Handback | The transition in which the assignee returns an assignment: with a candidate when it is writable, with a text when it is read-only |  |
| Notice | The mail announcing a work transition, sent by the participant that acted and naming the transition's event; delivered and acknowledged as any mail |  |
| Writer | A worker whose role may write: it works in a working copy of its own and holds at most one lease at a time |  |
| Working copy | A clone of the team's repository that Descant makes, its Git directory in the state directory: one per writer, and one per team for verification; removed when the team closes |  |
| Candidate | The immutable commit a writer hands back |  |
| Verification | The repository's own named check, run by Descant against a candidate | gate, check gate |
| Acceptance | The explicit, recorded decision that a candidate is accepted; it changes nothing in the repository |  |
| Override | A reasoned, recorded permission to accept a candidate despite a contested path, one another writer holds or changed, or a missing verification the score requires |  |
| Lease | The right to write within a declared scope of one repository | lock |
| Scope | The paths a lease allows its holder to change |  |
| Isolation level | What a score declares per role about how its workers share the machine: `none`, one writer at a time in the team; `worktree`, writers side by side within disjoint scopes; `sandbox` (Phase 4), the one level that will keep a worker from writing outside its working copy and declared paths | containment (for `none` and `worktree`) |

## Product parts

| Term | Meaning | Do not say |
|---|---|---|
| Daemon | The one local Descant process that owns all team state; its code is the kernel |  |
| Adapter | The thin code inside or beside a coding agent that connects it to the daemon |  |
| Control channel | The local connection every client, adapter and surface uses to call the daemon |  |
| Health command | `descant health`: what is wrong with the daemon, each open team and each coding agent, and the fix |  |
| Surface | A program that shows Descant's state to a person; it is never an authority |  |
