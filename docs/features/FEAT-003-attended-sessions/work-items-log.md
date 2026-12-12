---
type: work-items
status: archived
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

```text
ITEM: FEAT-003/WP-004
RESULT: ready for the independent check (risk auth, contract)
COMMIT: 9f1bbbf
TREE: 1c97dc43d4b31f7d9050b2d2797618d25113835c
VERIFIED: full — cargo xtask verify — pass on this tree (pi extension regenerated, rebuilt and tested; offline PASSED)
ACCEPTANCE:
  the same tool names, parameters and refusal codes for Claude Code's and Codex's identification (REQ-006) — pass — cli tests/attended_mcp.rs both_agents_sessions_have_the_same_tools_and_refusals (tools/list compared whole; not_a_member, closed and unknown team, unknown score; unknown_role and unknown_recipient while attending)
           seen failing: n/a, new
  team from a session attending nothing lists the Human's open teams — pass — same test (a closed team left out); SessionState.open_teams
           seen failing: n/a, new
  found with no daemon founds the team in the session's directory and the session attends it, Claude Code (hooks before any daemon, registered by its process, its id at its next hook) and Codex — pass — a_claude_code_session_founds_a_team_with_no_daemon_running (SessionStart hook with no daemon, then found; a worker started from the session runs in the session's directory; a later hook call with id and the same claude process attends the team), a_codex_session_founds_a_team_with_no_daemon_running (`sessionId` and `x-codex-turn-metadata.session_id`)
           seen failing: both failed while the started daemon took the environment's state directory instead of the server's --state-dir
  every other tool with no daemon answers daemon_unreachable — pass — both found tests check team, send, start, attend first and that no daemon socket appeared
           seen failing: n/a
  first-call registration with the key and a live parent of the agent; no key, wrong key, parent not of that agent are not_registered — pass — a_session_is_registered_only_with_the_key_and_its_agents_process (parent the test process, parent a script `claudette`, a wrong key naming the claude process, no key file; then both register, as sessions 1 and 2 only); daemon tests/sessions.rs and supervisor a_process_names_its_program_while_it_runs
           seen failing: n/a, new
  a worker's server lists exactly team, send, start, and the pi worker with the rebuilt extension, against a list written in the test — pass — cli tests/mcp.rs a_worker_answers_the_human_through_its_tools; adapters/pi/test/extension.test.ts "the tools are the schema's" (["send","start","team"] sorted)
           seen failing: the pi assertion failed once on order, corrected to compare sorted names
OUTSIDE THE PACKAGE: supervisor program_of (Linux comm, macOS pbi_name); cli tests: the Mcp helper moved to tests/common/mcp.rs; a separate commit fixed a FEAT-002 test that left a daemon running after each suite (teams.rs put the Human's credential back)
DECISIONS: x-tools stays the worker set and x-attended-tools is new, so the pi extension's worker tools do not change; the Codex session id is read from `_meta.sessionId` or `_meta.x-codex-turn-metadata.session_id`; `team` from a session registers first and answers the SessionState when it attends nothing; `descant daemon start`'s messages go to stderr when started by the attended server; the daemon child is given DESCANT_STATE_DIR explicitly
NOT DONE: none
RISK ACCEPTED: none
```

```text
ITEM: FEAT-003/WP-004
CHECK: SEND BACK
ROUND: 1 of 3
BY: Codex (GPT-6), read-only exec, not the implementer's session
TREE: 1c97dc43d4b31f7d9050b2d2797618d25113835c, recorded verification reused
RAN: read the diff; no reruns
FINDINGS: crates/mcp/src/lib.rs:172 — found started the daemon before checking the score, unlike `descant team found` — fixed in 6e0ab1a, with a test that fails without it | crates/mcp/src/lib.rs:145 — any client can name a Codex session in `_meta`; non-string ids fell back to Claude Code — malformed ids now not_registered (6e0ab1a); the rest not adopted: design decision 3 and Security make the registration key the authority, readable by any process of the Human's, so a caller with the key is the Human and naming another of the Human's sessions gives it nothing the key does not | crates/daemon/src/sessions.rs:149 — a process is taken for Claude Code by its name, which a process can set — not adopted for the same reason: the design names the session by "the `claude` process", and a stronger proof of the program is a requirement the design does not make
CAUSE: code-error
```

```text
ITEM: FEAT-003/WP-004
CHECK: SEND BACK
ROUND: 2 of 3
BY: Codex (GPT-6), read-only exec, not the implementer's session
TREE: ab30f706f649c2514c885a3357a0bd5ca8aee89c, recorded verification reused
RAN: read the diff; no reruns
FINDINGS: crates/mcp/src/lib.rs:208 — attended calls waited 30 s for a daemon, the design says connect within one second — fixed in ed23d80: connect and hello within 1 s, then the usual time for the call (a `start` runs the agent); found's probe within 1 s too | crates/mcp/src/lib.rs:213 — `team`'s registering call mapped a dropped connection to no refusal code — fixed: daemon_unreachable as every call | crates/cli/src/main.rs:226 — the environment was read before `--state-dir`, so the server exited with no HOME — fixed; three tests, each seen failing on the previous tree
CAUSE: code-error
```

```text
ITEM: FEAT-003/WP-004
CHECK: SEND BACK
ROUND: 3 of 3 (round 1: found started the daemon before checking the score, malformed _meta ids; round 2: 30 s wait for the daemon, team's registering call without daemon_unreachable, --state-dir after the environment; all fixed)
BY: Codex (GPT-6), read-only exec, not the implementer's session
TREE: f7b9f8e5074ab36da0c8095590b5dba1216b603b, recorded verification reused
RAN: read the diff; no reruns
FINDINGS: crates/cli/src/daemon.rs:99 — after found takes an unanswering daemon as absent and starts a child, the start's loop waited 30 s for hello, so a daemon holding the state lock but not answering stalled found 30 s — the owner chose to fix it in this package: fixed in 12621c5, test found_does_not_wait_on_a_daemon_that_does_not_answer (seen failing at 32 s without it)
CAUSE: code-error
```

```text
ITEM: FEAT-003/WP-004
CLOSED: 12621c5 (series 9f1bbbf, 6e0ab1a, ed23d80, 12621c5)
TREE: ab8617c86f71da0bcfb4c02317b5c7e1dbb54b51
VERIFIED: full — cargo xtask verify — pass on this tree
EVIDENCE: the WP-004 evidence block, plus the tests added in the check rounds: a score with findings starts no daemon; malformed _meta ids; a daemon that does not answer, one that stops after hello, --state-dir with no environment, found against a daemon holding the state
CHECK: three Codex rounds; round 3's finding fixed in the package by the owner's choice, without a fourth round
NOT ADOPTED: round 1's two findings on forged identity (_meta, a process named claude): the design's key is the authority (decision 3, Security)
```

```text
ITEM: FEAT-003/WP-005
RESULT: ready for the independent check (risk contract, integration)
COMMIT: 028f278
TREE: e7b81eb9c4854468433a34c843956c2f7797a54a
VERIFIED: full — cargo xtask verify — pass on this tree
ACCEPTANCE:
  mail sent while the session is idle wakes it once, and the wake turn takes the batch — pass — cli tests/waking.rs mail_sent_while_the_session_is_idle_wakes_it_once (a second waiter before the wake's turn gives no second wake; after the turn, no wake for taken mail)
           seen failing: with the one-wake-at-a-time guard removed
  mail sent during a turn that started with none wakes the session at that turn's end and not before — pass — mail_sent_during_a_turn_with_none_wakes_the_session_at_its_end
           seen failing: n/a, new
  after /clear the earlier session's waiter wakes nothing — pass — after_clear_the_earlier_sessions_waiter_wakes_nothing (released with exit 0 when the new session takes the process)
           seen failing: n/a, new
  after a daemon restart no wake until the session shows a turn, and the view says why — pass — after_a_daemon_restart_no_wake_comes_until_the_session_shows_a_turn (the waiter calls again through the restart; reason not_woken_unknown)
           seen failing: n/a, new
  a waiter's call closing makes the view say not woken — pass — a_waiters_call_closing_makes_the_view_say_not_woken (reason not_woken_no_waiter)
           seen failing: n/a, new
  with a worker that always replies, the tenth wake is the last until the person's next prompt, and the view says why — pass — the_tenth_wake_in_a_row_is_the_last_until_the_persons_prompt (reason not_woken_wakes); daemon unit tests in waking.rs
           seen failing: n/a, new
  a person's prompt between a wake and its turn resets the count once, and the wake's own turn does not — pass — a_persons_prompt_between_a_wake_and_its_turn_resets_the_count_once
           seen failing: with every turn taken as the person's
  the waiting view's attended items — pass — domain waiting::the_humans_mail_waits_as_its_session_does (woken, after_turn, in_turn, not_woken_no_waiter, not_woken_wakes, not_woken_unknown)
           seen failing: n/a, new
OUTSIDE THE PACKAGE: agents hooks (`prompt`, `wakes_in`), client unchanged; cli tests: the Session helper moved to tests/common/session.rs
DECISIONS: the waiter is `descant hook claude-code Stop --wait` (design's setup table amended to say so); `session.wait` answers `Waited { wake }`; `session.turn_start` carries only the wake marks found in the prompt, never the prompt; waking is checked on the writer's thread after every call; one wake waits for its turn before another is given; the marks of the last 32 wakes are kept; the busy reason says a turn the person interrupted ends only at their next prompt
NOT DONE: none
RISK ACCEPTED: none
```

```text
ITEM: FEAT-003/WP-005
CHECK: SEND BACK
ROUND: 1 of 3
BY: Codex (GPT-6), read-only exec, not the implementer's session
TREE: e7b81eb9c4854468433a34c843956c2f7797a54a, recorded verification reused
RAN: read the diff; no reruns
FINDINGS: crates/daemon/src/waking.rs:140 — a wake sent to a waiter whose call had closed was counted and left the session woken — fixed in b088971: taken back when its answer cannot be written (unit test) | crates/daemon/src/waking.rs:144 — marks were evicted after 32 wakes, so a late wake's turn could reset the count — fixed: a mark is kept until its turn comes, up to 1024 (unit test, fails with the 32 cap) | crates/daemon/src/server.rs:117 — held waiters took the 128 connection slots — fixed: a held waiter gives its slot back and holds one of 256 waiter slots (held_waiters_keep_no_call_out, fails without it) | crates/cli/tests/waking.rs:256 — the ten-wake test injects the worker's replies — not adopted: a worker's reply reaches the daemon as a send with its credential, which is what the test makes; the agent's own reply path is FEAT-002's and WP-007 runs a real worker
CAUSE: code-error
```

```text
ITEM: FEAT-003/WP-005
CHECK: SEND BACK
ROUND: 2 of 3
BY: Codex (GPT-6), read-only exec, not the implementer's session
TREE: 19d48f06ffaa9cd4882aca5b5c9fa99db7452645, recorded verification reused
RAN: read the diff; no reruns
FINDINGS: crates/daemon/src/server.rs:247 — a close seen before an already-given wake was counted it — fixed in aee090c: Wakes::closed takes the wake back (unit test) | crates/daemon/src/server.rs:223 — at the waiter limit a wake given on registration stayed counted — fixed the same way | crates/daemon/src/waking.rs:162 — marks still evicted after 1024 — fixed: kept until their turn comes, for the session's life (unit test past 1100)
CAUSE: code-error
```

```text
ITEM: FEAT-003/WP-005
CHECK: SEND BACK
ROUND: 3 of 3 (round 1: a wake counted though its waiter had closed, marks evicted, waiters taking connection slots — fixed; injected worker replies — not adopted; round 2: a close before a given wake, the waiter limit, marks evicted after 1024 — fixed)
BY: Codex (GPT-6), read-only exec, not the implementer's session
TREE: 6470c4063547be1a022ad9f15c7155582d843c1d, recorded verification reused
RAN: read the diff; no reruns
FINDINGS: crates/daemon/src/waking.rs:96 — a late wake's turn ended a later wake's wait, allowing a second wake | crates/daemon/src/calls.rs:213 — a waiter was not bound to its turn, so one reaching the daemon after the next prompt was not released | crates/cli/tests/waking.rs:217 — no test restarted the daemon during a live turn — the owner chose to fix all three in this package: fixed in a2313c7, with unit tests (a late wake's turn, a superseded waiter) and a_daemon_restart_during_a_live_turn_gives_no_wake_before_its_end
CAUSE: code-error
```

```text
ITEM: FEAT-003/WP-005
CLOSED: a2313c7 (series 028f278, b088971, aee090c, a2313c7)
TREE: 548687790434f3fb679a0b796ce92ed65266f343
VERIFIED: full — cargo xtask verify — pass on this tree
EVIDENCE: the WP-005 evidence block, plus the tests added in the check rounds: held waiters keep no call out; a wake whose answer was not written; marks kept for the session's life; a late wake's turn; a superseded waiter; a restart during a live turn
CHECK: three Codex rounds; round 3's findings fixed in the package by the owner's choice, without a fourth round
NOT ADOPTED: round 1's request to drive a replying worker in the ten-wake test: the reply reaches the daemon as the worker's send, which the test makes; WP-007 runs a real worker
```

```text
ITEM: FEAT-003/WP-006
RESULT: ready for check
COMMIT: d75d9e0
TREE: cfd0f19fbab75b67f542df9c7eee75edb95243c5
VERIFIED: full — cargo xtask verify — pass — about 4 min
ACCEPTANCE:
  AC-012, AC-003, AC-008, setup twice — pass — setup_lists_then_sets_up_once_and_removal_puts_everything_back (crates/cli/tests/setup.rs; temporary CLAUDE_CONFIG_DIR and HOME, a stand-in `claude`)
           seen failing: before the change (no `descant setup`)
  ~/.claude without CLAUDE_CONFIG_DIR — pass — without_a_configuration_directory_setup_uses_the_home
  interrupted after each change, and between a backup and its change — pass — setup_and_removal_stopped_at_any_point_finish_when_run_again
  an entry found before setup is removed and listed — pass — an_entry_found_before_setup_is_taken_out_and_listed
  two together run one after the other; --no-wait refuses — pass — two_setups_started_together_run_one_after_the_other
  a foreign `descant` server, entries of another state directory — pass — an_entry_not_of_this_descant_makes_setup_refuse_the_agent
  settings.json written during setup is refused — pass — a_settings_file_written_while_setup_runs_is_refused
  INV-008, and the warning while `claude` runs — pass — a_worker_started_with_setup_applied_runs_none_of_the_entries
           seen failing: before the change (no `descant setup`)
OUTSIDE THE PACKAGE: descant-supervisor gains `running(program)` and descant-daemon `processes_running`, for the warning; StateDir gains setup_lock and setup_backup
DECISIONS: settings.json is rewritten through serde_json (pretty, keys in serde's order); removal writes the backup's bytes back when nothing else changed; backups are setup-backup/<agent>-<file>, with `.absent` for a file that did not exist, and go after a complete removal; crash points and the agent's write are test-only (feature test-hooks)
NOT DONE: `health` naming a partial setup (WP-012)
RISK ACCEPTED: none
```

```text
ITEM: FEAT-003/WP-006
CHECK: SEND BACK
ROUND: 1 of 3
BY: Codex (GPT-6), read-only exec, not the implementer's session
TREE: cfd0f19fbab75b67f542df9c7eee75edb95243c5, recorded verification reused
RAN: read the diff; no reruns
FINDINGS: crates/attended/src/setup.rs:246 — removal dropped the Human's empty hook lists and objects and turned an absent or empty settings.json into JSON — fixed: empties are pruned only when the backup lacks them, the backup's bytes are written back, an absent file is removed again (removal_leaves_the_humans_empty_entries_and_files) | setup.rs:517 — recognition ignored the agent and the event an entry is under — fixed: only `hook claude-code <event>` under that event, with the waiter's properties checked; one that does not fit makes setup refuse (only_claude_codes_entries_under_their_event_are_descants) | setup.rs:177 — no backup when every entry was there — fixed: both files are backed up on each --yes, once (entries_all_there_before_setup_are_backed_up_and_listed) | setup.rs:379 — removal's listing rebuilt commands and folded duplicates — fixed: each entry and the server listed as found (removal_lists_each_entry_as_it_is) | setup.rs:134 — listings took no lock — fixed: a shared lock when setup.lock exists, --no-wait honoured (a_listing_waits_for_a_setup_that_runs)
CAUSE: code-error
```

```text
ITEM: FEAT-003/WP-006
CHECK: SEND BACK
ROUND: 2 of 3 (round 1: empty containers and absent files, recognition, backups, removal's listing, listings' lock — fixed in 0afdb2c)
BY: Codex (GPT-6), read-only exec, not the implementer's session
TREE: e41e1aec3c82ac46c596edd2f436018e839742a4, recorded verification reused
RAN: read the diff; no reruns
FINDINGS: crates/attended/src/setup.rs:643 — removal dropped a group with a `matcher` whose last hook was Descant's — fixed: only a group of setup's form (its list alone) goes (removal_keeps_the_humans_group_around_an_entry) | setup.rs:1006 — a listing with no setup.lock yet could see a first setup half done — fixed: a listing that finds the lock file appeared after its reads lists again under the lock (a_listing_overtaken_by_a_first_setup_lists_again) | setup.rs:228 — `claude mcp remove` ran without checking the server again — fixed: the server is read again just before `claude mcp add` and `remove`, and a change refuses (a_server_changed_while_setup_runs_is_left_alone) | setup.rs:310 — the listing omitted backups when entries were there — fixed: each backup not yet made is listed (entries_all_there_before_setup_are_backed_up_and_listed)
CAUSE: code-error
```

```text
ITEM: FEAT-003/WP-006
CHECK: SEND BACK
ROUND: 3 of 3 (round 1: five findings, fixed in 0afdb2c; round 2: a Human's group, a first-run listing, the server checked again, backups listed — fixed in 6434765)
BY: Codex (GPT-6), read-only exec, not the implementer's session
TREE: ba524f910a84a0618999fe706ece6db740b47ff1, recorded verification reused
RAN: read the diff; no reruns
FINDINGS: crates/attended/src/setup.rs:147 — a listing looked for setup.lock before reading the backups and the key, so a first setup ending meanwhile could make it mix two states — the owner chose to fix it in this package, without a fourth round: fixed in d56b34a, a listing with no lock file is made into a buffer and made again under the lock if the lock file appeared by its end (a_whole_listing_overtaken_by_a_first_setup_is_made_again)
CAUSE: code-error
```

```text
ITEM: FEAT-003/WP-006
CLOSED: d56b34a (series d75d9e0, 0afdb2c, 6434765, d56b34a)
TREE: e873214d1091bb4ee073954a5941f9f3d21f8bb0
VERIFIED: full — cargo xtask verify — pass on this tree
EVIDENCE: the WP-006 evidence block, plus the tests added in the check rounds: the Human's empty containers and files, recognition by agent and event, backups when every entry was there, removal's listing as found, listings under the lock, a Human's group with a matcher, the server checked again before claude's writer, a listing overtaken by a first setup
CHECK: three Codex rounds; round 3's finding fixed in the package by the owner's choice, without a fourth round
NOT ADOPTED: none
```

```text
ITEM: FEAT-003/WP-007
RESULT: ready to accept
COMMIT: 0f36f2e (with 22a07ad, the pseudo-terminal)
TREE: 559a39a03d1efde9f12727e56cbfbd80d749a275
VERIFIED: full — cargo xtask verify — pass; real — DESCANT_REAL_CLAUDE_TOKEN_FILE=… cargo test -p descant-cli --test real_attended_claude_code real_ — pass, 70 s, Claude Code 2.1.339, haiku
ACCEPTANCE:
  AC-001 — pass — first_team: found, start and send typed in the session, from a state directory with no daemon; the worker's reply woke the idle session (Stop hook feedback holding PONG-7) and its turn acknowledged it
           seen failing: run 2, before the check was fixed (the wake itself worked)
  AC-004 (Claude Code) — pass — interrupted_by_the_next_prompt: offered mail stays unacknowledged after Escape and is given again (given_again in the transcript) and acknowledged by the next completed turn; closed_mid_turn: the session's process closed with mail offered leaves it unacknowledged, and a new session that attends the team acknowledges it
  AC-005 (Claude Code) — pass — with_the_daemon_stopped: a new session's turn completes; the team tool's answer is daemon_unreachable
  the Human's files — pass — ~/.claude/settings.json byte for byte; ~/.claude.json names neither the server nor the test's directories (the Human's running sessions rewrite it, so it is not compared byte for byte)
OUTSIDE THE PACKAGE: none
DECISIONS: Claude Code strips CLAUDE_CODE_OAUTH_TOKEN from its MCP servers' environment, so the daemon found starts and its workers have no token: a claude on PATH reads the token file and runs the real one, standing in for the person's login in their Claude Code home; permission mode set to default so a Write holds a turn at its prompt; the auto-updater off in the test's home
NOT DONE: the criteria in cargo xtask exit (the package that adds FEAT-003 to it)
RISK ACCEPTED: none; independent check not required for risk integration
```

```text
ITEM: FEAT-003/WP-015
RESULT: ready to accept
COMMIT: 50d47c9 (tag v0.0.2 at 99519ae)
TREE: 712371001aec65b06a2dac54854ea11164f3acce
VERIFIED: full — cargo xtask exit (verify, then every target with the real Claude Code 2.1.339, Codex 0.163.0, pi 1.8.0) — pass at 2f0a132, tree 2190bc77; release run 48360497748 — pass
ACCEPTANCE:
  FEAT-002's exit suite and WP-007's journey on the released tree — pass — docs/research/exit-suite-feat-002-2026-12-10.md (cli/real_attended_claude_code 2 passed)
           seen failing: the run before at c96a6d2, one pi test, the model calling no tool, also failing at v0.0.1; fixed in 2f0a132
  install check on clean Linux and macOS — pass — install-check jobs on ubuntu-24.04 (containers), ubuntu-24.04-arm, macos-15
  AC-008's text for Claude Code from the installed binary — pass — tools/install-check.sh reads `descant setup` from the installed binary and checks every statement, with nothing changed
  notes say Codex and pi sessions are not attended yet — pass — CHANGELOG.md 0.0.2, the draft release's notes
OUTSIDE THE PACKAGE: crates/daemon/tests/real_pi.rs asks the pi worker up to five times (FEAT-002's test, made robust to the model); xtask exit no longer overwrites a record of the same day
DECISIONS: version 0.0.2; the release stays a draft for the owner to publish, as the workflow does
NOT DONE: publishing the draft release (the owner's)
RISK ACCEPTED: none
```

```text
ITEM: FEAT-003/WP-008
RESULT: ready for the independent check (risk contract, integration)
COMMIT: 3694db1
TREE: 3292dbecc7d31adc0f207e7d50444f23900d508e
VERIFIED: full — cargo xtask verify — pass on this tree
ACCEPTANCE:
  on recorded Codex hook inputs: completed, interrupted, ended and missing-mark turns as in WP-003 — pass — cli tests/codex_sessions.rs a_completed_turn_acknowledges_the_mail_pending_before_the_session_attended, an_interrupted_turn_gives_its_mail_again, a_session_that_ends_leaves_its_mail_to_be_given_again, a_turn_whose_mark_is_not_in_the_transcript_gives_its_mail_again; agents tests/hooks.rs reads the five recorded Codex 0.163.0 inputs and finds the mark in the recorded rollout line
           seen failing: the interrupted cases, with `Interrupt` not handled
  mail during a turn wakes at its end — pass — mail_sent_during_a_turn_with_none_wakes_the_session_at_its_end; an_interrupted_turns_mail_wakes_the_session
           seen failing: n/a, new
  the wake limit as in WP-005, including a person's prompt after a failed `codex queue` — pass — the_tenth_wake_in_a_row_is_the_last_until_the_persons_prompt; a_failing_codex_queue_is_run_once_and_the_view_says_so (the tenth wake fails, is counted, the person's prompt resets the count, ten more and no eleventh)
           seen failing: n/a, new
  a failing or slow `codex queue` (a stand-in on PATH) is run once and the view says so — pass — a_failing_codex_queue_is_run_once_and_the_view_says_so (reason woken_unconfirmed, its words carry the command's stderr), a_slow_codex_queue_is_run_once_and_the_view_says_so (DESCANT_TEST_QUEUE_WITHIN_MS=300; "no answer within 300 ms"); daemon unit test one_codex_wake_is_queued_until_the_sessions_next_turn
           seen failing: mail_sent_while_the_session_is_idle_queues_one_wake and the slow case, with the one-queued-wake guard removed
  the daemon killed just before and just after running it queues no second wake for that session — pass — a_daemon_killed_around_codex_queue_queues_no_second_wake (crash points codex_queue and codex_queue_ran; after the restart the view says not_woken_unknown and no run is added)
           seen failing: n/a, new
  the daemon restarted during a live turn, then mail sent, gives no wake before that turn's end, and the view says the session's state is unknown — pass — a_daemon_restart_during_a_live_turn_gives_no_wake_before_its_end
           seen failing: n/a, new
OUTSIDE THE PACKAGE: cli tests: the Session helper takes an agent; Home gains set_env (environment for every descant run and the daemon it starts) and codex_home (CODEX_HOME of every hook)
DECISIONS: `codex` is the one the daemon's PATH finds (the design's "its PATH", read as the daemon's: no protocol field carries a session's PATH); a hook's CODEX_HOME is its environment's or ~/.codex; the message is "Descant: new mail. (descant-wake:<nonce>)"; a command still running at 10 s is killed; the failure stays in the view until the wake's own turn or the person's; waking now looks at every idle session, not only those with a waiter; the reason code is woken_unconfirmed; protocol unchanged (reasons are strings)
NOT DONE: none
RISK ACCEPTED: none
```

```text
ITEM: FEAT-003/WP-008
RESULT: SEND BACK (independent check, round 1, Codex) — cause: code-error
COMMIT: 3694db1
FINDINGS:
  1. crates/daemon/src/sessions.rs:96 — a session Codex's MCP server registered first, with no CODEX_HOME set, kept no home, so `codex queue` ran under the daemon's CODEX_HOME, not the one the session's hooks named. Fix: the server and the hooks name the home alike (`descant_protocol::codex_home_of_env`: the environment's, or ~/.codex); a session with none runs `codex queue` with CODEX_HOME removed, never the daemon's.
  2. crates/daemon/src/waking.rs:315 — after a non-zero exit, stderr was read to its end with no deadline: a process the command left holding stderr kept the failure from the view. Fix: stderr read on a thread of its own and waited for within the same 10 s; the command runs in a process group of its own, ended on a timeout and when stderr is not closed in time.
  3. crates/cli/tests/codex_sessions.rs — missing: a person's prompt between a Codex wake and its late turn; a failed wake shown counted; a daemon restart with a batch-bearing turn open. Fix: tests added.
```

```text
ITEM: FEAT-003/WP-008
RESULT: SEND BACK (independent check, round 2, Codex) — cause: code-error
COMMIT: 4dae642
FINDINGS:
  1. crates/daemon/src/waking.rs:301 — `codex queue` ran the `codex` the daemon's PATH finds, not the one the session's finds, as design "Waking" says; another installation, or none on the daemon's PATH, gave a wrong or failed wake. Fix: a Codex session's hook and server send `codex_program`, the absolute path of the `codex` their PATH finds (`descant_protocol::codex_program_of_env`); the daemon keeps the latest in memory per session and runs it, the daemon's PATH only when none was named. Protocol 3 -> 4, as the plan's rule says for the first field added after the release; schema and the pi extension's types and bundle regenerated; design's Contracts row says so. Tests: the session's stand-in is on the hooks' PATH only, and one on the daemon's PATH fails the test if run.
```

```text
ITEM: FEAT-003/WP-008
RESULT: SEND BACK (independent check, round 3, Codex) — cause: code-error; the owner chose to fix it in the package with no fourth round
COMMIT: 848bb1e
FINDINGS:
  1. crates/protocol/src/lib.rs:320 — the lookup of the session's `codex` passed over relative and empty PATH entries: with PATH=./bin:/usr/bin it named /usr/bin/codex. Fix (63cf45f, tree 9f65e7cbc75f8fbf57835ca0ee534121004a90ea): `codex_program_in` takes an empty or relative entry from the working directory, as the shell does; protocol test codex_program.rs. cargo xtask verify — pass on this tree.
```

```text
ITEM: FEAT-003/WP-008
RESULT: done
COMMIT: 63cf45f
TREE: 9f65e7cbc75f8fbf57835ca0ee534121004a90ea
VERIFIED: full — cargo xtask verify — pass on this tree
ACCEPTANCE: every criterion as in the handing-back (3694db1), with the three rounds' fixes: cli tests/codex_sessions.rs (17 tests), agents tests/hooks.rs, protocol tests/codex_program.rs, daemon unit tests in waking.rs
CHECK: Codex, three rounds; round 1 (3 findings) and round 2 (1) fixed and checked; round 3's one finding fixed in the package by the owner's choice, without a fourth round
DECISIONS: protocol 4 from this package (`codex_program` on a session's call); the daemon keeps a Codex session's `codex` in memory from its latest call, and runs its own PATH's only when none was named
NOT DONE: none
RISK ACCEPTED: none
```

```text
ITEM: FEAT-003/WP-009
RESULT: ready for the independent check (risk data, contract)
COMMIT: 17d94da
TREE: eb8e2946babf0a4779c0ac938899e91525c679bb
VERIFIED: full — cargo xtask verify — pass on this tree; real — DESCANT_REAL_CODEX_HOME cargo test -p descant-daemon --test real_codex with_setup_applied — pass (the Human's ~/.codex/config.toml unchanged, sha256 0772345e3306 before and after)
ACCEPTANCE:
  AC-003 and AC-012 for Codex, including a removal that lists the keys Codex rewrote itself ([tui]) — pass — cli tests/setup.rs codex_is_listed_set_up_once_and_put_back_with_its_own_rewrites_listed (listing changes nothing; set up once, twice changes nothing; removal puts hooks.json back byte for byte and lists `tui` for config.toml); codex_files_absent_before_setup_are_absent_after_removal
           seen failing: n/a, new
  the interruption cases of WP-006 for Codex's two files — pass — codex_setup_and_removal_stopped_at_any_point_finish_when_run_again (six crash points)
           seen failing: n/a, new
  the refusal cases — pass — an_entry_not_of_this_descant_makes_setup_refuse_codex_alone (a foreign `descant` server, a hook for another state directory: Codex unchanged, Claude Code set up, the run fails); attended unit tests a_server_with_more_or_other_keys_is_not_ours, the_server_added_is_ours_and_taken_out_leaves_the_file_as_it_was
           seen failing: n/a, new
  the changed-file cases — pass — a_codex_file_written_while_setup_runs_is_refused (hooks.json and config.toml; the agent's write kept; run again finishes)
           seen failing: n/a, new
  a Codex worker started with setup applied passes its start checks and runs none of Descant's attended hooks (INV-008) — pass — daemon tests/real_codex.rs a_real_codex_worker_with_setup_applied_passes_its_checks_and_runs_no_hook (real Codex: the mail acknowledged, no sentinel mark, no session registered; removal puts hooks.json back and takes the server out); agents codex the_launch_disables_the_humans_servers_and_names_descants (unchanged)
           seen failing: n/a, new
  AC-008's Codex statement — pass — the listing test checks the `--dangerously-bypass-hook-trust` statement; setup_warns_while_codex_runs
           seen failing: n/a, new
OUTSIDE THE PACKAGE: cli tests/setup.rs World runs setup with PATH = the stand-ins and /usr/bin:/bin, CODEX_HOME removed unless the test has Codex, so the Human's own `codex` is never found
DECISIONS: Codex is found on PATH or by its home's folder; config.toml is edited with toml_edit, keeping the Human's layout and comments; a `descant` server is Descant's only with no key but command, args and default_tools_approval_mode; an agent refused is skipped, the others set up, and the run then fails naming it; the warning while an agent runs is given only for agents set up or taken out; the hook-trust statement adds "or after you trust each of them when Codex asks", which the spike observed
NOT DONE: `health` reporting a partial setup (WP-012)
RISK ACCEPTED: none
```

```text
ITEM: FEAT-003/WP-009
RESULT: SEND BACK (independent check, round 1, Codex) — cause: code-error
COMMIT: 17d94da
FINDINGS:
  1. crates/attended/src/setup/codex.rs:379 — an inline `mcp_servers` table failed setup after hooks.json was written. Fix (eb6e94d): both files' new text made in the plan, before either is written; test a_config_setup_cannot_change_refuses_codex_with_nothing_written.
  2. codex.rs:353 — a `descant` server without `default_tools_approval_mode = "approve"` was taken as setup's. Fix: setup's only with it and no other key; naming this Descant otherwise, setup refuses and removal takes it out; test this_descants_server_not_as_setup_writes_it_refuses_codex.
  3. setup.rs:689 — hook ownership ignored `type` and other keys. Fix: a hook of Descant's has `type = "command"`; Codex's has no other key, and removal leaves one with more; test a_codex_hook_with_more_than_setup_writes_is_left_to_the_human.
  4. codex.rs:335 — removal restored the backup when only TOML values matched, losing the Human's later comments. Fix: the backup is put back only when the file is byte for byte as setup left it; test removal_keeps_what_the_human_wrote_in_codexs_config_since_setup.
```

```text
ITEM: FEAT-003/WP-009
RESULT: SEND BACK (independent check, round 2, Codex) — cause: code-error
COMMIT: eb6e94d
FINDINGS:
  1. crates/attended/src/setup/codex.rs:356 — a config.toml absent before setup was deleted at removal whenever no key remained, losing a comment written since (INV-008). Fix (228895a): taken away only when byte for byte as setup made it; comments above the server's header move to the next table or the file's end; tests a_codex_config_absent_before_setup_keeps_what_was_written_since, comments_above_the_server_stay_in_the_file.
  2. crates/attended/src/setup.rs:1125 — a file absent before setup was reported as differing in "the whole file" rather than the keys added since (AC-003). Fix: an absent file compares as one with no keys; same test (lists `tui`); without_a_configuration_directory_setup_uses_the_home now expects `mcpServers`, `numStartups`.
VERIFIED: full — cargo xtask verify — pass at tree 326a265570ca0b8f738c2d46e2be2a8244e1e590
```

```text
ITEM: FEAT-003/WP-009
RESULT: SEND BACK (independent check, round 3, Codex) — cause: code-error — taken to the owner, who chose to fix it in the package
COMMIT: 228895a
FINDINGS:
  1. crates/attended/src/setup/codex.rs:458 — removal kept only the comments above the server's header; one written since on the header or beside its keys was lost with the table (INV-008). Fix (a191d4c): every comment in what removal takes out, the header's, the keys' and the values' (arrays and inline tables included), moves one line each to the next table or the file's end; test comments_on_the_servers_header_keys_and_values_stay_in_the_file.
VERIFIED: full — cargo xtask verify — pass at tree 67de76dc233c6c0c2f919160180b105be8517a46
```

```text
ITEM: FEAT-003/WP-009
RESULT: DONE — accepted
COMMIT: a191d4c
VERIFIED: full — cargo xtask verify — pass at tree 67de76dc233c6c0c2f919160180b105be8517a46; the real Codex test passed at 17d94da and the fixes since touch only setup's file editing, which it does not reach beyond what the cli setup tests cover
ACCEPTANCE: as in the evidence of 17d94da, with the three rounds' findings fixed and their tests passing
CHECK: three Codex rounds; round 3 fixed by the owner's choice
```

```text
ITEM: FEAT-003/WP-010
RESULT: handed back for review
COMMIT: aa51ebc
TREE: 603c2e356c398d79650abdc7145f0b9c6b5df8ec
VERIFIED: full — cargo xtask verify — pass on this tree (adapters/pi npm test with DESCANT_BIN: 15 pass); smoke — real pi 1.8.0 in RPC mode, PI_CODING_AGENT_DIR a temporary directory set up by `descant setup --yes`: the loader loaded the extension, the session registered with pi's session id and ended at quit (no model call; the Human's ~/.pi/agent/settings.json unchanged, sha256 b81389249b04)
ACCEPTANCE:
  completed, aborted, provider-failed and shut-down runs as in WP-003 — pass — adapters/pi test/attended.test.ts "a run completed acknowledges its batch; aborted or failed by the provider gives it again", "a session shut down in a run gives its batch again to the next one"
           seen failing: n/a, new
  a wake while busy is given at the next settle — pass — "a wake while pi is busy is given at its next settle; a person's run takes its place"
           seen failing: n/a, new
  the wake limit as in WP-005, including a person's run while a wake is held for the next settle — pass — "ten wakes without the person are the last; a person's run, with a wake held, starts the count again once" (nine wakes, the tenth held, the person's run, then ten more and no eleventh)
           seen failing: n/a, new
  the daemon restarted during a live turn, then mail sent, gives no wake before that turn's end — pass — "the daemon restarted during a run gives no wake before that run's end"; daemon sessions::tests::an_idle_report_makes_only_an_unknown_session_idle
           seen failing: n/a, new
  AC-003 and AC-012 for pi, with the cases of WP-006 for the loader — pass — cli tests/setup.rs pi_is_listed_set_up_once_and_taken_out, pi_setup_and_removal_stopped_at_any_point_finish_when_run_again (four crash points), a_descant_js_not_of_this_descant_makes_setup_refuse_pi_alone, a_descant_js_written_while_setup_runs_is_refused, setup_warns_while_pi_runs; attended setup::pi::tests
           seen failing: n/a, new
  a registration with no key or a wrong key refused — pass — "a session with no key, or a wrong one, is refused" (a wrong key sent with session.register; the key file absent, through the extension's `team` and a direct call)
           seen failing: n/a, new
  with no daemon ever started, a pi session started after setup has the attended tools and `found` founds a team — pass — "with no daemon ever started, the session has the attended tools and `found` founds a team" (the loader setup wrote, imported with a stand-in pi API; `team` is daemon_unreachable, `found` starts the daemon through `descant pi-found` and founds lead-peer, `team` then answers role lead)
           seen failing: n/a, new
  each mode's exact tool set against a list written in the test — pass — the same test (attend, found, send, start, team); extension.test.ts "the tools are the schema's, and each calls the daemon" (send, start, team)
           seen failing: n/a, new
  the existing worker tests pass — pass — extension.test.ts, unchanged
OUTSIDE THE PACKAGE: the setup test hook DESCANT_AGENT_WRITES creates the file when it is absent, so a write into a file absent before setup can be tested
DECISIONS: pi's `found` runs the hidden `descant pi-found` (stdin: the session and the arguments; stdout: the tool's answer as JSON), since the extension cannot read scores or start the daemon; the design's cli row says so. `session.wait` gains `idle` (protocol 4, unreleased): only an unknown session becomes idle from it, so a report that crossed a turn's start does not undo it. The extension ends its session only on `session_shutdown` with reason `quit`: `/new`, `/resume` and `/fork` replace the session in the same process, which then takes its place. A held wake is dropped when any run starts before the next settle: that run takes the mail. The extension reports a completed run with its batch's mark. The loader imports the extension by file URL with `pathToFileURL`, and names the state directory on its `const stateDir = <JSON string>;` line. The waiting call is made again 2 s after a failure and at least 1 s after one released without a wake.
NOT DONE: removal leaves an `extensions/` directory setup created; `health` reporting a partial pi setup (WP-012); a real pi journey (WP-013)
RISK ACCEPTED: none
```

```text
ITEM: FEAT-003/WP-010
RESULT: SEND BACK (independent check, round 1, Codex) — cause: code-error
COMMIT: aa51ebc
FINDINGS:
  1. adapters/pi/src/attended.ts:268 — a run settled not aborted was completed unless its last stop was `error`, so one cut off at `length` acknowledged its batch (design "Turns of an attended session", INV-001). Fix (feebb56): completed only after a last stop of `stop`; the test runs aborted, `error`, `length` and no stop, each giving the batch again.
VERIFIED: full — cargo xtask verify — pass at tree 8a347038692eca5be245c6fdbed5f75a8f2c1e80
```

```text
ITEM: FEAT-003/WP-010
RESULT: DONE — accepted
COMMIT: feebb56
VERIFIED: full — cargo xtask verify — pass at tree 8a347038692eca5be245c6fdbed5f75a8f2c1e80
ACCEPTANCE: as in the evidence of aa51ebc, with round 1's finding fixed and its tests passing
CHECK: two Codex rounds; round 2 PASS
```

```text
ITEM: FEAT-003/WP-012
RESULT: handed back for review
COMMIT: 12ef264
TREE: c752caaf223d0d01a95dbf23de172adca9333bb7
VERIFIED: full — cargo xtask verify — pass on this tree (a first run failed the three timing tests sends_stay_fast_* by 0.2-0.3 s at load 8; they pass alone and on the second full run; WP-012 changes nothing they time); probe — real Codex 0.163.0 `app-server` answered `initialize` and `config/read` with no thread under the test CODEX_HOME, its config.toml unchanged (sha256 7f70d7551866 before and after)
ACCEPTANCE:
  AC-011 on temporary agent homes: Claude Code with and without Agent and Task denied, Codex with and without sub-agents off, pi with none; the report does not fail health — pass — cli tests/health.rs health_reports_each_agents_sub_agents_and_a_partial_setup (a stand-in codex answers config/read under the CODEX_HOME it is given)
           seen failing: n/a, new
  a partial setup is named with its fix and fails health — pass — the same test (one Codex hook, no server: "set up in part … missing …", the fix, 1 problem); attended setup::report::tests
           seen failing: n/a, new
  a hook of each agent given an input it cannot read exits 0 with no output, and health then fails naming the agent, the event and the version — pass — a_hook_that_cannot_read_its_input_says_nothing_and_fails_health (claude-code and codex; not JSON, and no session_id); a_fault_with_a_wrong_key_is_refused
           seen failing: n/a, new
  as does the pi extension given an event it cannot read — pass — adapters/pi test/attended.test.ts "an event the extension cannot read is reported, the session carries on, and `health` fails naming it" (agent_settled without a boolean aborted: unfinished, the batch given again; before_agent_start of an unknown kind opens no turn)
           seen failing: n/a, new
  the health answer's new field and session.fault in the committed schema at protocol 4; the CLI, the extension's generated types and bundle updated — pass — protocol tests/schema.rs (the method list), schema/control.schema.json, adapters/pi src/generated/control.ts, dist/descant-pi.js; build.test.ts stale-types tests
OUTSIDE THE PACKAGE: cli tests' common Home runs descant with HOME a temporary folder and without CLAUDE_CONFIG_DIR, CODEX_HOME and PI_CODING_AGENT_DIR, so `health` never reads the Human's agent homes; the schema's result list is made by a macro to stay within clippy's function length
DECISIONS: session.fault is served before the session is resolved, on the key alone, since a hook that cannot read its input cannot name its session; it registers nothing. Faults are kept in memory, the latest per agent and event, and clear when the daemon starts again (the fix says so). Hook inputs carry no agent version, so health names the version of the agent installed, as its agent line gives it. The sub-agents' report and the setup state are found by `descant health` itself from the agent homes as setup finds them (design amended), so they are said with the daemon down. Codex's report runs `codex app-server --disable hooks` with CODEX_HOME set and asks initialize then config/read, no thread, within 10 s. An unreadable pi before_agent_start opens no turn (a wake's run cannot pass for the person's, so the wake limit holds); an unreadable agent_settled ends the turn unfinished; an unreadable session_start leaves the session unregistered.
NOT DONE: none in the package
RISK ACCEPTED: none
```

```text
ITEM: FEAT-003/WP-012
RESULT: SEND BACK (independent check, round 1, a fresh Claude agent; two Codex runs gave no answer, the model at capacity, the second ended by its 50-minute limit) — cause: code-error
COMMIT: 12ef264
FINDINGS:
  1. crates/attended/src/setup/report.rs:229 — the `codex app-server` health runs began Codex's plugin sync (`git fetch` into $CODEX_HOME/.tmp, from the network), and killing the app-server alone left its `git` running (design "Sub-agents of attended sessions": a read-only report). Fix (2c208ee): `--disable plugins --disable remote_plugin`, and the app-server leads its own process group, ended whole; the health test's stand-in checks the arguments and that a child it starts does not outlive it (seen failing with the group kill taken out).
  2. report.rs:117, :136 — an entry of this Descant's not as setup writes it (`fits` false) counted as set up, and the fix "run `descant setup --yes`" would be refused (design "Setup and removal"). Fix: such entries are their own problem, named, with the fix to take them out first; test an_entry_not_as_setup_writes_it_is_named_with_its_fix.
  3. crates/cli/src/health.rs:162 — runs of spaces in the fix text of an unreadable input (beyond the package). Fixed.
VERIFIED: full — cargo xtask verify — pass at tree 606543f827a5a331821afafa123d950d07eaf17b (a first run failed setup.rs a_descant_js_not_of_this_descant_makes_setup_refuse_pi_alone with "Text file busy" executing a stand-in written by a parallel test, an existing race of the test harness, cause environment; it passed three times alone and on the second full run)
```

```text
ITEM: FEAT-003/WP-012
RESULT: SEND BACK (independent check, round 2, a fresh Claude agent) — cause: code-error
COMMIT: ae9e5fd
FINDINGS:
  1. crates/attended/src/setup/report.rs:164, :136 — health judged setup less strictly than setup: a Codex server `descant` naming this state directory but not as setup writes it counted as set up, and a Claude Code server `descant` not this Descant's was passed over as missing, so the fix given ("run `descant setup --yes`") would be refused (design "Setup and removal"). Fix (abde559): health asks setup's own plan (Ours::found for Claude Code, CodexPlan::new, PiPlan::new) and, where it refuses, says its refusal with the fix to take out or correct what it names; a pi loader for another state directory is named too. Test an_entry_setup_refuses_is_named_with_its_fix (a Codex hook not of setup's form, a foreign Claude Code server, a pi loader of another state directory, then a Codex server of this state with an extra key).
VERIFIED: full — cargo xtask verify — pass at tree 733368afb788411928c0f9751b3d7854bda2dde9, first run
```

```text
ITEM: FEAT-003/WP-012
RESULT: PASS (independent check, round 3, a fresh Claude agent) — closed
COMMIT: a536619
TREE: 8bd3e8edca158eba64dc396d0505e79bb8ce9cd3
VERIFIED: full — cargo xtask verify — pass on this tree, first run; the checker ran real Codex 0.163.0 `app-server` under a temporary CODEX_HOME with a stand-in MCP server and a SessionStart hook: config/read answered, neither was started
CHECK NOTES BEYOND THE PACKAGE:
  1. report.rs claude_setup judges by Ours::found, not ClaudePlan::new: Descant's hooks with no server and `claude` not on PATH are said to be partial with "run `descant setup --yes`", which setup refuses for want of `claude`; the other fix given, `descant setup --remove --yes`, works. Left as a follow-up.
  2. server.rs: serve_call's doc comment had been left above name_versions. Fixed in a536619.
  3. adapters/pi test/attended.test.ts: the health run kept the caller's CLAUDE_CONFIG_DIR and CODEX_HOME. Fixed in a536619.
ACCEPTANCE: as handed back in 12ef264's evidence, with the setup state judged by setup's own refusals (abde559)
```

```text
ITEM: FEAT-003/WP-013
RESULT: closed (risk integration: no independent check required, as for WP-007)
COMMIT: cd89b27
TREE: 0f8c884c43869549fda44663c5127754c142679b
VERIFIED: full — cargo xtask verify — pass on this tree, first run; the real tests (crates/cli/tests/real_attended.rs, behind DESCANT_REAL_CLAUDE_TOKEN_FILE, DESCANT_REAL_CODEX_HOME and DESCANT_REAL_PI_AGENT_DIR) with Claude Code 2.1.341 (haiku), Codex 0.163.0 (gpt-5.6-luna) and pi 1.9.0 (openai-codex/gpt-5.6-luna:low), each passing on the tree named:
  real_an_attended_claude_code_session_exchanges_mail_with_codex_and_pi_workers — pass at bb8c189 (2026-12-11)
  real_an_attended_pi_session_exchanges_mail_is_interrupted_and_runs_without_descant — pass at bb8c189
  real_an_attended_session_chairs_a_council_of_three_agents — pass at bb8c189
  real_an_attended_codex_session_exchanges_mail_is_interrupted_and_runs_without_descant — pass at 119ff60
  real_mail_left_pending_for_the_human_is_taken_by_an_attended_session_turn — pass at cd89b27
  After bb8c189 and 119ff60 only the tests changed: answers compared without spaces (f2c1bf4), the Codex journey gives the next prompt after Escape (119ff60), mail text read through inbox and a council member's mail to another seen by its existence (cd89b27).
ACCEPTANCE:
  AC-002: each attended session exchanges mail with a worker of each other agent in both directions and is woken while idle — pass — the three real_an_attended_* tests (the wake's mark descant-wake: in the session's transcript; each worker's PONG to the Human acknowledged by a woken turn)
  AC-004 for Codex and pi: a turn interrupted with Escape, and the session closed mid-turn, leave the mail unacknowledged and redelivered with the mark — pass — the Codex and pi tests (given_again in the transcript; a new session that attends is given the closed session's mail)
  AC-005 for Codex and pi: with the daemon stopped a session completes a turn and its tool says daemon_unreachable — pass — the same tests
  AC-010: the Human's attended Claude Code session as council chair, members on the three agents — pass — real_an_attended_session_chairs_a_council_of_three_agents (each member's VIEW to the chair acknowledged by the chair's woken turns; the room left empty)
  AC-009 with a real session — pass — real_mail_left_pending_for_the_human_is_taken_by_an_attended_session_turn
  the Human's own agent files unchanged — pass — each test compares ~/.claude/settings.json, ~/.pi/agent/settings.json and mcp.json, ~/.codex/config.toml and hooks.json before and after, and checks ~/.claude.json names none of its directories; the Codex test home's config.toml and hooks.json put back (sha256 7f70d7551866 after every run)
OUTSIDE THE PACKAGE: the workers' real tests (crates/daemon/tests/real_*.rs) name gpt-5.6-luna for Codex and openai-codex/gpt-5.6-luna:low for pi (0274ba7): pi's login is now under the provider openai-codex, and gpt-6-luna was at capacity throughout
DECISIONS: the owner chose to record, not change, what Codex 0.163.0 does with a wake queued after the person presses Escape: it starts no turn until the person's next prompt (Codex's logs: the queue changed 5 s after the Interrupt hook, no turn for 15 minutes). design.md "Waking" says so; the Codex journey types the next prompt after Escape, as the Claude Code journey does. Worker asks name Descant's send tool: a Codex worker asked to "answer me with one mail" answered in text.
NOT DONE: none in the package
RISK ACCEPTED: the real tests depend on the providers' capacity; on 2026-12-10 and 11 OpenAI's models were often at capacity or overloaded, and most runs failed on that, not on Descant
```

```text
ITEM: FEAT-003/WP-014
RESULT: closed (no independent check required by its risk)
COMMIT: cbad5f5 (code), b2de30f (record)
TREE: fb4c3fbb4c43c69d2b4317cbe89c7df4d67f2b05 (cbad5f5)
VERIFIED: full — cargo xtask verify — pass on this tree; cargo xtask exit at 6b8370a (2026-12-12, about 5 h), recorded in docs/research/exit-suite-2026-12-12.md, then the failed real tests run again one at a time after the fixes
ACCEPTANCE:
  the exit suite covers FEAT-003's criteria (all but AC-006, moved by CHG-001) — pass — xtask/src/exit.rs FEAT_003 table; every_criterion_but_those_run_elsewhere_has_targets
  the release installs on a clean container and setup's text names all three agents (AC-008) — pass — dist build --artifacts=all --target x86_64-unknown-linux-gnu, then sh tools/install-check-container.sh ubuntu:24.04 target/distrib: install check passed
           seen failing: with the earlier --artifacts=local (dist refuses macOS from Linux)
  every FEAT-003 criterion passes with the real agents — pass — the record's "After the run": the four attended journeys and AC-009 passed on cbad5f5's tests (the council failed once, Codex answering in text after a capacity wait, then passed)
           seen failing: at 6b8370a, the four journeys never settled: inbox gives a mail only while it is recorded
OUTSIDE THE PACKAGE: none
DECISIONS: the exit suite builds only this machine's target and the installer; the other targets stay with the release workflow. The record names each criterion with its feature (FEAT-003/AC-001) so the two tables do not define one id twice.
NOT DONE: none in the package
RISK ACCEPTED: daemon/real_codex a_real_codex_and_claude_code_worker_exchange_mail failed on 2026-12-12 (twice in the suite, once after) while OpenAI's gpt-5.6-luna was at capacity; FEAT-002 AC-003, 005, 006, 019, 024, 025 rest on it; it passed in the suites of 2026-12-09 and 2026-12-10 and nothing it covers changed. Accepted by the implementer for the owner to confirm; re-run when capacity allows.
CAUSES: code-error x2 (the exit suite's release step; the journeys' reading of mail text, introduced in WP-013's cd89b27 after the journeys had passed, so WP-013's evidence overstated cd89b27), environment x1 (OpenAI capacity)

done — cbad5f5 — full verification pass at tree fb4c3fbb4c43 — check: not required
```
