---
type: work-items
status: active
owner: <owner>
summary: Evidence, check and blocking blocks for the work packages in plan.md, oldest first. Appended only through `work_items.py log`.
feature: FEAT-003
---

# Log


```text
ITEM: FEAT-003/WP-001
RESULT: ready to accept
COMMIT: 39e621f (series 27fafa5, 8253629, b0bb372, 39e621f)
TREE: 2060aa18ef7764bd2d10ac899cdc25370e1ddc25
VERIFIED: full — cargo xtask verify — pass (fmt, clippy pedantic, tests, check-deps, pi bundle, offline scenarios)
ACCEPTANCE:
  lifecycle property tests cover the Human's turns — pass — crates/domain/tests/properties.rs: attend, leave, takeover, Human turns opened, bound, settled; forgeries UnattendedSession, LeaveWithTurnOpen, SessionSwapped refused; coverage test asserts Human mail acknowledged and SessionLeft ends reached
           seen failing: the coverage counts failed before raising the runs (MarkDropped 12 < 20)
  a turn whose session stopped attending — pass — lifecycle a_session_leaving_ends_its_turn_unfinished_and_cannot_leave_it_open; store sessions a_newer_session_takes_the_participant_and_the_older_ones_turn_ends_with_it
           seen failing: the checker's three findings were each reproduced by a new assertion that failed on the earlier tree
  write rule refuses a turn for a Human's participant no session attends — pass — NotAttended in lifecycle the_human_has_no_turns_without_a_session, differential test (SQLite = model, every refusal reached >= 10 times, NotAttended, OpenTurnLeft and NotLeftBehind included)
           seen failing: n/a, new refusal
  compile-fail tests unchanged and passing — pass — tests/ui/*.rs unchanged; forge_turn_change.stderr updated because TurnChange gained the private field session (the error is still private fields)
           seen failing: n/a
  a version-4 database migrates with no session — pass — upgrade a_file_at_version_4_is_brought_to_version_5_with_no_session; schema test VERSION 5 and session constraints against direct SQL
           seen failing: VERSION assertion failed at 4 before the test was updated
OUTSIDE THE PACKAGE: crates/daemon/src/delivery.rs describes the new AbandonCause::SessionLeft in the record
DECISIONS: Store::attend and Store::end_session take the ending batches so WP-002's takeover and team move are one transaction; each batch must end, as SessionLeft, an open turn of a session whose attendance actually changes (NotLeftBehind); OpenTurn::open and restore keep their signatures, open_attended and restore_for added; property-test runs 500->1000, differential 150->300 to keep every refusal reached
NOT DONE: none (records of attendance in the team's record are WP-002's)
RISK ACCEPTED: none
```

```text
ITEM: FEAT-003/WP-001
CHECK: PASS
ROUND: 4 (rounds 1-3 SEND BACK: completion batch accepted on attendance change; SessionLeft end of an unrelated turn accepted; re-attending the same participant let its own turn end)
BY: Codex (GPT-6), read-only exec, not the implementer's session
TREE: 2060aa18ef7764bd2d10ac899cdc25370e1ddc25, recorded verification reused
RAN: read the diff and tests; no reruns
FINDINGS: none
CAUSE: code-error (rounds 1-3)
```

```text
ITEM: FEAT-003/WP-002
RESULT: ready to accept, once the owner decides the open finding of check round 3
COMMIT: 4531aaa (series 82d0f66, a8b82ff, 4531aaa)
TREE: 2d68ca65d4b613012d6e59cdaa03cee861d01528
VERIFIED: full — cargo xtask verify — pass (fmt, clippy pedantic, tests, check-deps, pi bundle, offline scenarios)
ACCEPTANCE:
  no key, a wrong key or a key removed since is not_registered — pass — daemon tests/sessions.rs a_session_without_the_key_is_not_registered (also a dead process, a credential and a session together)
           seen failing: n/a, new methods
  one session cannot act as another (AC-007) — pass — a_session_acts_only_as_itself; session methods refused to the Human, daemon methods to a session: session_methods_are_the_sessions_and_daemon_methods_the_humans
           seen failing: n/a
  a session that attends nothing gets not_a_member for send and start — pass — a_session_acts_only_as_itself; a replaced one is told the team (Refusal::Replaced)
           seen failing: n/a
  a newer session takes an older one's place, its open turn ends unfinished — pass — a_newer_session_takes_the_place_and_the_older_ones_turn_ends
           seen failing: n/a
  a session started anew in the same process keeps its attendance — pass — a_session_started_anew_in_its_process_keeps_its_attendance; a_session_named_by_id_first_is_named_by_its_process_after; a_session_named_two_ways_apart_is_joined_once_named_by_both
           seen failing: the id-first and two-registrations tests failed before a8b82ff and 4531aaa
  each in the team's record — pass — Attendance records asserted in the takeover, move and /clear tests; the turn's end recorded in the same transaction (asserted after a kill)
           seen failing: the record after a kill was missing before a8b82ff
  takeover, move and new session in its process are one transaction, killed around, completion racing settles nothing — pass — a_change_of_attendance_holds_whole_or_not_at_all_across_a_kill (crash points attend/attended, succeed/succeeded); the completion batch applied after the change is refused
           seen failing: n/a
  schema at protocol 3, pi types and bundle rebuilt, pi worker tests pass — pass — schema/control.schema.json blessed; adapters/pi generated and dist rebuilt; verify's pi step and daemon workers tests pass
           seen failing: cli tests/health.rs pinned protocol 2 and failed until read from PROTOCOL_VERSION
OUTSIDE THE PACKAGE: crates/cli/tests/health.rs reads PROTOCOL_VERSION instead of a pinned 2; migration 0005 gains session.replaced_in (unreleased, a WP-001-era dev database must be recreated)
DECISIONS: a session's process dying is detected in WP-003 (plan wording; checker agreed); Store::succeed and Store::join_sessions make /clear and the joining of two registrations one transaction; a late call of a session replaced in its still-running process is not_registered
NOT DONE: none
RISK ACCEPTED: none yet
```

```text
ITEM: FEAT-003/WP-002
CHECK: SEND BACK
ROUND: 3 of 3 (round 1: /clear not atomic, id-first never got its process, record after commit, kill tests; round 2: late call of a replaced session, two registrations of one session; all fixed)
BY: Codex (GPT-6), read-only exec, not the implementer's session
TREE: 2d68ca65d4b613012d6e59cdaa03cee861d01528, recorded verification reused
RAN: read the diff; no reruns
FINDINGS: crates/daemon/src/sessions.rs:118 — a session registered by id alone whose first call with its process finds that process already running another named session only gets the process: both stay open in one process, the other keeps its attendance and turn, process-only calls resolve by order; fix: treat the other as its predecessor (take its attendance, end its turn and it in one transaction)
CAUSE: code-error
```

```text
ITEM: FEAT-003/WP-002
RESULT: accepted and closed
COMMIT: 31a1b45 (series 82d0f66, a8b82ff, 4531aaa, 31a1b45)
TREE: 29a110ab03c5ed7523b4f439027c062d9f26bd2d
VERIFIED: full — cargo xtask verify — pass on this tree
OWNER DECISION: the round-3 finding (code-error) fixed in this package, without a fourth check round; test a_session_named_by_id_alone_succeeds_the_one_its_process_ran fails on the round-3 tree (the other session kept its attendance)
ACCEPTANCE: as in the handing-back block above, all pass
RISK ACCEPTED: none
```

```text
ITEM: FEAT-003/WP-003
RESULT: ready to accept once the owner decides the open findings of check round 3
COMMIT: 30e04c1 (series 52d710e, 79ad377, 30e04c1)
TREE: 6ea7f680cbd991925d5533c97054f99477c346db
VERIFIED: full — cargo xtask verify — pass on this tree
ACCEPTANCE:
  a completed turn acknowledges its batch — pass — cli tests/hooks.rs a_completed_turn_acknowledges_the_mail_pending_before_the_session_attended (recorded Claude Code 2.1.339 inputs, daemon of the tree)
           seen failing: n/a, new
  interrupted by the next prompt, session ended, missing mark, daemon restart: mail unacknowledged and given again — pass — a_turn_the_next_prompt_interrupts_gives_its_mail_again, a_session_that_ends_leaves_its_mail_to_be_given_again, a_turn_whose_mark_is_not_in_the_transcript_gives_its_mail_again, a_daemon_restart_leaves_the_open_turns_mail_to_be_given_again; process gone: a_session_whose_process_is_gone_leaves_its_mail_pending
           seen failing: the missing-mark test fails with the mark check disabled
  mail pending before attending is taken in the session's turn (AC-009) — pass — the completed-turn test sends before attending
           seen failing: n/a
  with the daemon stopped every hook exits 0 with no output within its timeout (AC-005 in part) — pass — with_the_daemon_stopped_every_hook_prints_nothing_and_exits_0 (< 2 s each); a daemon that does not answer, or trickles: a_daemon_that_does_not_answer_is_taken_as_absent, a_daemon_that_trickles_or_never_accepts_is_taken_as_absent
           seen failing: both fail with a 30 s or 300 s wait
  cargo xtask check-deps holds the new arrows — pass — attended -> client, protocol, agents; cli -> attended in xtask/src/deps.rs
           seen failing: n/a
  busy, idle or unknown — pass — daemon unit test a_session_is_busy_from_a_turn_start_to_its_end (a late end of another turn leaves it busy)
           seen failing: n/a
OUTSIDE THE PACKAGE: Client::connect_within (client crate); domain AbandonCause::BatchNotSeen with its store code abandoned:batch_not_seen
DECISIONS: session.turn_start/turn_end in protocol 3 (unreleased); the batch mark descant-batch:<turn>:<16 hex> derived from the Human's credential hash, so no state is kept; the Stop hook sends every mark found in the transcript and the daemon compares; the next prompt ends the open turn as Reported(Interrupted); an end with no open turn and no turn bound to it does nothing (a turn with no batch); the hook answers nothing after 3 s in all
NOT DONE: none
RISK ACCEPTED: none yet
```

```text
ITEM: FEAT-003/WP-003
CHECK: SEND BACK
ROUND: 3 of 3 (round 1: a late Stop made a busy session idle, 30 s answer timeout, SessionEnd redelivery untested; round 2: unbounded connect, trickling answer; all fixed)
BY: Codex (GPT-6), read-only exec, not the implementer's session
TREE: 6ea7f680cbd991925d5533c97054f99477c346db, recorded verification reused
RAN: read the diff; no reruns
FINDINGS: crates/attended/src/lib.rs:23 — the hook's deadline is 3 s in all, the design says connect with a timeout of one second; a stuck daemon delays the session up to 3 s | crates/cli/tests/hooks.rs:356 — the backlog-filling connects are blocking before set_nonblocking, so the "never accepts" case may not reach a full backlog and may not test what it says
CAUSE: code-error
```

```text
ITEM: FEAT-003/WP-003
RESULT: accepted and closed
COMMIT: a8587c1 (series 52d710e, 79ad377, 30e04c1, a8587c1)
TREE: 7d0e66427ed5e2299c2c81bb0b61bb5602dbe6a0
VERIFIED: full — cargo xtask verify — pass on this tree
OWNER DECISION: round-3 finding 1 (3 s in all vs the design's one-second connect) is a spec-error: kept 3 s, design "When the daemon is down" amended; finding 2 (backlog test not reliable): the never-accepting case dropped, the trickling case kept, which fails with the deadline lifted
ACCEPTANCE: as in the handing-back block above, all pass
RISK ACCEPTED: none
```
