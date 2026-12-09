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
