---
type: change
status: archived
owner: Repository owner
summary: After an architect's review of the accepted brief and design - a limit on wakes without the person, mail's reach stated in setup, a simpler setup, permission prompts moved to Phase 3, and a release after the Claude Code slice.
feature: FEAT-003
---

# CHG-001 — Wake limit, simpler setup, permission prompts later, an early release

## What changes

1. **Wakes without the person are limited (design, Waking).** An attended session acts as the
   Human in its team and runs with the Human's own configuration, and a wake starts its turn with
   no person present. Two workers' replies can wake it, and its replies wake them, without end.
   The daemon now wakes a session at most ten times in a row without a turn the person started;
   past that, mail waits for the person's next prompt and the waiting view says so.
2. **Mail's reach is stated (brief AC-008, design Security).** AC-008 gains: *mail to the Human's
   session is read by it as input, and can lead it to act with the Human's rights and the
   Human's agent configuration, also in turns a wake starts with no person present; Descant does
   not filter mail.*
3. **Setup is simpler (design, Setup and removal).** An entry is Descant's when it has Descant's
   form and names this state directory; removal takes out every such entry. Dropped: the
   per-entry records and `setup.json` itself (the backups, synced before each file's first
   change, are the record), the lock on each agent's home, and the case of an entry of Descant's
   form the Human wrote. Accepted: a write in the moment between setup's final read and its
   rename is lost, and two Descants setting up one agent's home at the same moment are not
   serialised. Kept: one `setup.lock`, the backups, the refusal of an agent
   whose home holds another Descant's entries, and the refusal of a file changed since setup read
   it.
4. **Setup warns, not refuses, while an agent runs (design, Setup and removal).** It lists the
   agent's running processes and says that sessions started before setup have none of its
   entries; the re-read before each rename stays. Replaces the refusal the owner accepted with
   the design.
5. **AC-006 moves to Phase 3, Attention.** Permission prompts of attended sessions in the
   waiting view are not mail or workers, which is all REQ-024 asks of Phase 1. The brief drops
   AC-006; the design drops its Attention section, the hooks that served it and
   `session.attention`; the plan drops WP-011. The roadmap's Phase 3 gains it.
6. **A release after WP-007 (plan).** A new package, WP-015, releases Descant with Claude Code
   attended sessions once WP-007 passes, so the owner uses it before Codex and pi follow. Protocol
   3 is released with it; a later package that adds a method or field raises it to 4, once.

AC-011 stays: it proves REQ-005 for attended sessions, and REQ-005 is in Phase 1.

## Why

An independent architect's review of the brief, the design and the plan (2026-12-09) found the
authority that mail gains through the Human's session unaddressed by any earlier review, the
setup's safeguards heavier than one user needs, the running-agent refusal in the way of the
first journey (setup is run from inside the agent), and Phase 1 carrying a Phase 3 item.

## Effect on work

Nothing is built yet. Plan: WP-005, WP-006, WP-008, WP-009, WP-010, WP-012, WP-013 and WP-014
change; WP-011 is dropped; WP-015 is added.

## Approval

- Approved by: the repository owner, on 2026-12-09
- Decision: approved
