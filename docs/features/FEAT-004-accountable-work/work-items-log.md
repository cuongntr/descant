---
type: work-items
status: archived
owner: <owner>
summary: Evidence, check and blocking blocks for the work packages in plan.md, oldest first. Appended only through `work_items.py log`.
feature: FEAT-004
---

# Log


```text
ITEM: FEAT-004/WP-002
RESULT: ready for check
COMMIT: afd1a25
TREE: d371cf60f6091f4d725e70e5e54f3ba6e91e3ceb
VERIFIED: full — cargo xtask verify — pass (offline scenarios PASSED) — about 6 min
ACCEPTANCE:
  AC-001 (checker) — pass — crates/score/tests/findings.rs ac_001_each_work_rule_problem_is_a_finding_at_its_line and work_rules_outside_their_place_are_findings: a finding with line and column for an unknown right, a duplicate right, require_verification without decide, isolation without write, max_writers without work rules, max_writers 0, each missing right, write on the founder's role, a stall key naming Phase 3, a top-level work, sandbox naming Phase 4; domain unit tests in crates/domain/src/score.rs
           seen failing: before the change (the old test expected the Phase 2 `work` finding)
  AC-014 (rights) — pass — crates/score/tests/shipped.rs ac_014_each_shipped_role_has_the_rights_of_the_brief: every role of every shipped score with its rights, isolation and require_verification; each_shipped_score_is_the_designs_table covers lead-reviewer's routes
           seen failing: before the change (lead-reviewer did not exist)
  shipped scores clean — pass — crates/cli/tests/score.rs the_shipped_scores_check_clean (five scores, no note)
  Phase 1 score unchanged — pass — shipped.rs a_phase_1_score_reads_as_before
  routing note — pass — shipped.rs a_score_whose_writers_may_not_message_the_lead_has_a_note; cli score.rs a_clean_score_whose_notices_travel_beyond_its_mail_routes_is_noted
OUTSIDE THE PACKAGE: crates/domain/src/authorize.rs test helper (Score::new now takes Limits); cli help text lists lead-reviewer
DECISIONS: Score::new takes a Limits struct; max_writers = 0 is a finding (no writer place); a missing right is one finding per right, at the roles key; notes are a separate function descant_score::notes, printed by score check as `path: note: ...`; lead-reviewer has max_writers 3, the reviewer one instance
NOT DONE: none
RISK ACCEPTED: none
```

```text
ITEM: FEAT-004/WP-002
CHECK: PASS
ROUND: 1
BY: Claude Sonnet 5.5, independent subagent without the implementer's context
TREE: d371cf60f6091f4d725e70e5e54f3ba6e91e3ceb (recorded verification reused)
RAN: cargo test -p descant-score -p descant-domain; cargo test -p descant-cli --test score; cargo test -p descant-daemon --test enforcement; descant score check on the shipped scores and on throwaway files for every checker case and malformed values; tools/check_words.py
FINDINGS:
  1. scores/lead-reviewer.toml — max_writers = 3 beside four peer instances may surprise a reader — nit, left as is (the design caps live leases, default 3)
  2. crates/tui/src/draw.rs:61 — the footer's "prevents nothing" warning shows only for `none`, not `worktree` — beyond the package: AC-010, WP-015 (status, view)
  3. docs/architecture/overview.md:62 — lists four shipped scores — beyond the package: the feature-close fold
```

```text
ITEM: FEAT-004/WP-003
RESULT: ready for check
COMMIT: f351a0f
TREE: d77484da0db01cdf2f88da5abed3c6c0a35af162
VERIFIED: full — cargo xtask verify — pass (offline scenarios PASSED) — about 6 min
ACCEPTANCE:
  AC-002 (domain level) — pass — crates/domain/tests/assignment.rs ac_002_every_act_without_its_right_is_refused_with_work_not_allowed, g_008_a_conversation_only_team_refuses_every_act, each_act_outside_its_states_is_wrong_state, each_allowed_act_yields_its_event_its_next_state_and_its_notices
           seen failing: n/a, new module (the wrong-state test failed on a fixture error before it was fixed)
  properties — pass — crates/domain/tests/work_properties.rs the_work_lifecycle_invariants_hold (512 generated sequences): no accepted writable assignment without a candidate, no overlapping holding leases, one per holder, within max_writers, a superseded holder's handback refused, a holding lease only on a dispatched or handed-back assignment
  AC-014 (rights) — pass — crates/score/tests/work_rights.rs on the shipped slp and lead-reviewer
  waiting rows — pass — assignment.rs ac_013_each_open_assignment_and_holding_lease_waits_with_its_reason_and_party (the design's eight rows); wildcard_enum_match_arm still denied in domain
  refusal codes — pass — the_refusal_codes_are_the_designs_closed_list_each_with_words, plus a test per code the domain decides (writer_busy, scope_conflict, writer_limit, no_change, not_latest, override_needed, holder_running, lease_superseded, work_not_allowed, wrong_state)
OUTSIDE THE PACKAGE: crates/daemon/src/status.rs maps the new Subject (assignment, lease) and Party (roles) variants to no field: the daemon gives no such item before WP-012, and WP-015 adds the fields
DECISIONS: one function per act taking a Team (score and live members) and the facts it needs; Work enum (read-only or writable with a Scope) instead of a flag; CommitId accepts 40 or 64 hex digits; a writable dispatch to the Human or to a role without write is work_not_allowed; a candidate named for a read-only acceptance is not_latest; JSON built by a small writer inside domain, which has no external dependency; ids AssignmentId, LeaseId, EventId, RunId
NOT DONE: none
RISK ACCEPTED: none
```

```text
ITEM: FEAT-004/WP-003
CHECK: PASS
ROUND: 1
BY: Claude Sonnet 5.5, independent subagent without the implementer's context
TREE: d77484da0db01cdf2f88da5abed3c6c0a35af162 (recorded verification reused)
RAN: cargo test -p descant-domain; cargo test -p descant-score --test work_rights; a throwaway test parsing every event's details and notice with serde_json over control characters, quotes, backslashes, U+2028, non-ASCII and emoji (all parsed, text round-tripped, Debug hid it); scope path normalisation and overlap traps
FINDINGS:
  1. assignment.rs decide — an override reason where nothing needs one was recorded as an override of nothing — fixed in 5c4a3d6 (tree be2185e5f5c146ee36e021ae4e43f7bb48c8b544; domain tests and clippy rerun)
  2. waiting.rs work — a stopped assignee with an open question shows holder_stopped, not asked — nit, kept: the stop is what must be acted on first
  3. assignment.rs abandon/reclaim — after a reclaim the assignee stays named, and abandon returns Release for a superseded lease — handed to WP-005: the store clears the assignee on reclaim and releases only a holding lease
  4. assignment.rs Event::notice — the sentence embeds the branch, safe while team names are checked — nit, kept
```

```text
ITEM: FEAT-004/WP-005
RESULT: ready for check
COMMIT: c732e83
TREE: aa8d748fa54514c8f218eebe164c95e26d6c34e8
VERIFIED: full — cargo xtask verify — pass (offline scenarios PASSED) — about 6 min
ACCEPTANCE:
  AC-019 (store) — pass — crates/store/tests/upgrade.rs ac_019_a_file_at_version_5_is_backed_up_then_brought_to_version_6_with_every_row_kept (mail, turns, deliveries, a session; backup equal to version 5; every version-5 row kept; work tables empty)
           seen failing: before the change (no version 6)
  AC-003 (store) — pass — crates/store/tests/work.rs ac_003_a_crash_at_each_write_of_a_handback_leaves_all_of_it_or_none (candidate, state, event, notice) and ..._of_an_abandonment_... (state, lease, event, notice): a process aborted inside the transaction leaves none of it; uncrashed, all of it
  unique indexes — pass — work.rs the_unique_indexes_refuse_a_second_holding_lease_and_a_second_notice (assignment, holder, event+recipient; events append-only)
  write rule — pass — work.rs a_transition_decided_on_a_stale_state_writes_nothing, a_handback_whose_lease_was_superseded_meanwhile_writes_nothing, the_store_refuses_a_lease_domain_refuses_and_writes_nothing
  reads and AC-018 (store) — pass — work.rs ac_018_the_work_reads_stay_within_100_ms_over_a_long_history (100,000 mails, 5,000 assignments, one in 25 open; open list, waiting facts, holding leases and pending runs, page of 200)
  lifecycle — pass — work.rs a_whole_writable_lifecycle_is_written_with_its_events_leases_candidates_runs_and_notices (create, dispatch with lease, ask, answer, handback with candidate, verify queued/running/passed, accept; notices with senders, recipients and client ids)
OUTSIDE THE PACKAGE: domain gains Event::LeaseReleased and assignment::lease_released, the event of a preparing lease Descant releases (design "Writers' copies and leases", which the domain lacked); store's dev-dependency on itself with test-hooks, as the daemon has
DECISIONS: verification has a requester column (the result's notice goes to it) and a detail column; lease has a team column for per-team reads; a reclaim clears the assignee; run ids are read before the event that names them (one writer); crash points exist only with the test-hooks feature; StoreError gains Work, UnknownAssignment and Stale
NOT DONE: none
RISK ACCEPTED: none
```

```text
ITEM: FEAT-004/WP-004
CHECK: SEND BACK
ROUND: 1
BY: Claude Sonnet 5.5, independent subagent without the implementer's context
TREE: 0175b0bec22cf604e5bc5d824ea7aa1d0936ff16 (recorded verification reused)
RAN: the diff read whole; the attack reproduced with plain git 2.56.1 on a throwaway shared clone in repo's environment
DEPARTURES: 1 accept (--no-ext-diff); 2 accept, RISK-007 to be reworded; 3 accept, SHA-256 to be recorded as unsupported; 4 accept; 5 accept as a known gap (reftable not in the comparison test)
FINDINGS:
  1. crates/repo/src/allowlist.rs — every remote.origin.* key allowed: promisor + uploadpack planted with the alternates removed made a lazy fetch run the program — fixed in f3f3396 (allowlist url and fetch only; GIT_NO_LAZY_FETCH=1 and -c remote.origin.promisor=false; planted tests for uploadpack, promisor and vcs; the unit test with the check skipped hangs on the planted program without the fix) — breaks: design § Security, RISK-007
  2. crates/repo/tests/planted.rs — no remote.* key planted — fixed with 1
CAUSE: code-error
```

```text
ITEM: FEAT-004/WP-005
CHECK: SEND BACK
ROUND: 1
BY: Claude Sonnet 5.5, independent subagent without the implementer's context
TREE: aa8d748fa54514c8f218eebe164c95e26d6c34e8 (recorded verification reused)
RAN: cargo test -p descant-store; build without features; cargo tree of descant-cli for test-hooks; raw SQL on a migrated version-5 file (foreign_key_check, integrity_check); throwaway sequences (reclaim then abandon, send back and a second candidate, verified twice, no sender, wrong lease, lease_released, read-only); EXPLAIN QUERY PLAN
FINDINGS:
  1. work.rs open reads — the partial index assignment_open was never chosen; the reads walked closed history — fixed in c4abc8a (INDEXED BY assignment_open on the three open reads, a plan test) — breaks: WP-005 acceptance, AC-018
  2. work.rs Verified — a run's end not tied to its assignment — fixed in c4abc8a (team and candidate's assignment in the update; a test)
  3. work.rs question_open — sent_back did not close a question — fixed in c4abc8a
  4. preparing_leases and running_runs scan, pending_runs and holding_leases unlimited — nit, kept: daemon start and small queues, not views
  5. RunEnd.detail, LeaseReleased.cause, RunEnd.log plain strings — nit, kept: Descant's own words; callers must keep participant text out
CAUSE: code-error
```

```text
ITEM: FEAT-004/WP-004
RESULT: ready to accept
COMMIT: 40eb949, f3f3396, f29b3f9 (branch worktree-agent-a20d1f33a3d075d5a), merged into main as 3cc0333
TREE: 8a5709311e1043c417aaeb5893b26e916df7ca31 (f3f3396; f29b3f9 changes one comment)
VERIFIED: full — cargo xtask verify — pass at 0175b0be (40eb949), at 8a570931 (f3f3396) and at 7e6f7a12 (merged main 3cc0333); crate tests against the real Git 2.56.1
ACCEPTANCE:
  repo calls — pass — crates/repo/tests/calls.rs (version, toplevel, clone, checkouts, status, rev-parse, merge-base, fetch under refs/descant/, diff, show, clean; the team repository's Git directory and working tree compared before and after)
  planted configuration — pass — crates/repo/tests/planted.rs: a hook, fsmonitor, pager, external diff, alias, clean and smudge filters, alternateRefsCommand, core.worktree, info/attributes, an include, a rewritten .git file, and a promisor origin with uploadpack or vcs and the alternates removed: each refused as copy_tampered naming its key, no program run
           seen failing: the lazy-fetch unit test (check skipped) hangs on the planted program without GIT_NO_LAZY_FETCH
  hardened settings alone — pass — crates/repo/src/tests.rs, every call with the check skipped (RISK-007)
  dependency rules — pass — xtask/src/deps.rs: repo depends on nothing; daemon may depend on repo
OUTSIDE THE PACKAGE: none
DECISIONS: make_copy clones from the common Git directory; show_file uses ls-tree and cat-file blob; current_branch added for wrong_branch; fetch adds --no-prune --no-auto-maintenance; every call drops inherited GIT_* variables; refs checked under refs/descant/ with check-ref-format; the allowlist's core keys a closed list; remote.origin.url and .fetch only
NOT DONE: the before-and-after comparison does not cover a reftable repository
RISK ACCEPTED: SHA-256 repositories unsupported in this phase (design § Security, team found refuses them, WP-006); reftable not covered by the comparison test; on Git before 2.44 the allowlist alone stops a lazy fetch — recorded for the owner
```

```text
ITEM: FEAT-004/WP-004
CHECK: PASS
ROUND: 2
BY: Claude Sonnet 5.5, independent subagent without the implementer's context
TREE: 8a5709311e1043c417aaeb5893b26e916df7ca31 (recorded verification reused)
RAN: cargo test -p descant-repo; the round-1 attack with plain git 2.56.1 in repo's environment: no protection (ran), GIT_NO_LAZY_FETCH alone (no), promisor=false alone (ran), both (no), an ext:: url (no), the team repository's fetch from a poisoned copy (no)
FINDINGS:
  1. finding 1 of round 1 closed
  2. lib.rs comment overstated remote.origin.promisor=false — nit, reworded in f29b3f9
  3. no minimum Git for GIT_NO_LAZY_FETCH — nit, accepted: the allowlist holds on older Git
```

```text
ITEM: FEAT-004/WP-005
CHECK: PASS
ROUND: 2
BY: Claude Sonnet 5.5, independent subagent without the implementer's context
TREE: f37bfd4 (recorded verification reused); store code unchanged in merged main 3cc0333, verified at 7e6f7a12
FINDINGS:
  1-3. findings of round 1 closed in c4abc8a (open reads INDEXED BY assignment_open; a run's end tied to its team and assignment; sent_back closes a question)
  4. no test for the sent_back fix — nit, accepted
  5. no cost test with many closed and few open assignments — nit, accepted
```

```text
ITEM: FEAT-004/WP-020
RESULT: ready for check
COMMIT: f6030b4
TREE: ec76bc2f52750f429c0ea9f50e0c989544547aac
VERIFIED: full — cargo xtask verify — pass (offline scenarios PASSED) — about 6 min
ACCEPTANCE:
  AC-022 (daemon) — pass — crates/daemon/tests/enforcement.rs ac_022_kinds_and_replies_are_enforced_from_the_teams_score_and_shown (six kinds in a conversation-only team and in a team with work rules; reply_to to a received mail, mail between others, another team's, a missing id; a repeat with another kind; inbox and status show and omit the label; four kind_reserved in the team's record)
  AC-022 (domain) — pass — authorize.rs ac_022_reserved_kinds_are_refused_by_whether_the_score_has_work_rules
  AC-022 (store) — pass — crates/store/tests/send.rs ac_022_a_mails_kind_and_reply_are_kept_and_read_back, ac_022_a_repeated_send_with_another_kind_or_reply_is_refused, ac_022_a_reply_to_a_mail_the_sender_cannot_see_is_refused_alike (u64::MAX included)
  batch, status, view — pass — agents/tests/claude_code.rs a_batch_is_one_user_message_on_one_line (kind and reply_to present, absent when unset); cli status.rs render test; tui/tests/draw.rs
  notice kinds and replies (AC-025 for domain and store) — pass — domain/tests/assignment.rs ac_025_each_events_notice_has_its_kind_and_its_reply; store/tests/work.rs lifecycle labels
  migration 7 — pass — store/tests/upgrade.rs a_file_at_version_6_is_backed_up_then_brought_to_version_7_with_every_row_kept (mail, a notice, assignment, event; backup equal to version 6; new columns unset, retries 0)
  protocol 5 — pass — schema/control.schema.json blessed; adapters/pi generated types and bundle rebuilt (verify checks they are current); protocol/tests/tools.rs send's params
  seen failing: before the change (no kind or reply_to fields, version 6)
OUTSIDE THE PACKAGE: CLI send gains --kind (alert not offered) and --reply-to; design.md typo (a stray backslash)
DECISIONS: protocol has its own MailKind wire enum with conversions; the kind_reserved message names the work tool (dispatch, hand_back, decide); a reply_to beyond i64 is unknown_mail; the reply check runs after the repeat check, so a changed reply under the same client id is client_id_reused
NOT DONE: none
RISK ACCEPTED: none
```

```text
ITEM: FEAT-004/WP-020
CHECK: PASS
ROUND: 1
BY: Claude Sonnet 5.5, independent subagent without the implementer's context (a different model from the implementer's, for auth)
TREE: the working tree before f6030b4's two last fixes; verification of f6030b4 recorded above
RAN: cargo test for store, domain, protocol, agents, tui, cli; daemon enforcement and sessions; npm run generate and build in adapters/pi (no change)
FINDINGS:
  1. write.rs send — a reply_to beyond i64 gave an internal error, not unknown_mail — fixed in f6030b4 (a test with u64::MAX)
  2. the send tool's schema offers alert — nit, its description now says alert is always refused
  3. no database check that reply_to is in the same team — nit, accepted: the design places it in send and the notice writer
  4. cli attended_mcp found_does_not_wait_on_a_daemon_that_does_not_answer failed once in parallel, passed on rerun, untouched — environment
```

```text
ITEM: FEAT-004/WP-018
RESULT: ready for check
COMMIT: d467caa
TREE: 94485120a994f709d3e9d87375771047bbea1dba
VERIFIED: full — cargo xtask verify — pass (offline scenarios PASSED) — about 6 min
ACCEPTANCE:
  AC-021 (score) — pass — crates/score/tests/findings.rs ac_021_each_card_finding_is_at_its_line (both keys, multi-line and 121-character descriptions, a path outside, an unreadable file, one not given), ac_021_a_card_over_16_kib_is_a_finding_at_its_role (at the limit it checks; common alone over it at its key)
  AC-021 (client) — pass — crates/client/tests/prompts.rs ac_021_only_a_regular_file_inside_the_scores_directory_is_read (link at the last and at a middle component, .., absolute, ./, //, a file as a directory, missing, a directory, a FIFO, over the limit, not UTF-8)
  AC-021 (cli) — pass — crates/cli/tests/score.rs ac_021_prompt_files_are_read_beside_the_score_and_never_through_a_link
  AC-021 (daemon) — pass — crates/daemon/tests/enforcement.rs ac_021_the_daemon_checks_the_cards_again_and_keeps_those_the_score_names (over the limit and missing refused, an unnamed file not kept, kept prompts used after a restart); health.rs a_team_whose_kept_prompts_are_unreadable_is_named_with_why
  shipped cards — pass — crates/score/tests/shipped.rs ac_021_every_shipped_role_has_a_card_within_every_limit (description, headings, Briefs exactly for roles that give work, 40 lines, 16 KiB, embedded files are those named), the_shipped_files_are_the_files_under_scores
  a Phase 1 score parses to the same model — pass — shipped.rs ac_021_a_shipped_score_without_its_cards_is_the_same_score; every Phase 1 test unchanged
  seen failing: before the change (unknown keys description, prompt and prompt_file in a role)
OUTSIDE THE PACKAGE: daemon test helpers found_shipped and shipped_prompts, since shipped scores now need their prompts; store gains found_team_with_prompts and team_prompts
DECISIONS: shipped card files under scores/cards/<score>/<role>.md; a common prompt is allowed but no shipped score has one; check(text) is check_with with no files, so a score naming prompt files fails it; the daemon keeps only the files the score names; a path with ., .. or an empty component is a finding in score and refused by the reader; a hard link inside the directory is read (the design rules out followed links only); prompts kept as JSON, an unreadable one makes the team's score fail with that reason
NOT DONE: delivering the cards to participants (WP-019)
RISK ACCEPTED: none
```

```text
ITEM: FEAT-004/WP-018
CHECK: PASS
ROUND: 1
BY: Claude Sonnet 5.5, independent subagent without the implementer's context (a different model from the implementer's, for auth)
TREE: the working tree before d467caa's last fixes; verification of d467caa recorded above
RAN: cargo test for score, client, protocol, cli score; daemon enforcement, health, upgrade; cargo xtask check-deps; each card compared with its score's routes, starts and rights
FINDINGS:
  1. corrupt kept prompts JSON reported as a missing file — nit, fixed in d467caa (its own reason; a health test)
  2. no test of a hard link — nit, the test says the design reads it
  3. rustix twice in client's Cargo.toml — nit, fixed in d467caa
  4. the slp supervisor card claimed a power Descant does not define — nit, reworded in d467caa
```

```text
ITEM: FEAT-004/WP-001
RESULT: ready for check
COMMIT: c881151 (TESTED lists in e9f8dc9)
TREE: 169f0b287cd6dde0b41db9694a5d5478f4bd45f6
VERIFIED: the TESTED change within WP-020's full verify (f6030b4 pass); real worker tests: Claude Code 6/6 on 2.1.341, pi 6/6 on 1.9.0 (refusal test on a second run, the first lost to the provider's overload)
ACCEPTANCE:
  research note — pass — docs/research/spike-role-cards-and-provider-failures.md answers, per agent and version: added instructions, repository instructions, MCP instructions, Q-104, pi's per-turn system prompt, provider failures (stand-in 529/503 and unreachable, and real capacity), in-turn retry signals, Codex's failed end
  Q-104 no for Codex — change file written: changes/CHG-002-codex-sessions-list-work-tools.md, a draft awaiting the owner before WP-014
  TESTED lists — pass — crates/agents/src/claude_code.rs, pi.rs; Codex stays 0.163.0
OUTSIDE THE PACKAGE: none
DECISIONS: Codex's attended answer taken from its workers (three attended runs ended at capacity on two models); WP-014 repeats the attended check
NOT DONE: Codex attended observation of Q-104 and of MCP instructions (capacity)
RISK ACCEPTED: Codex's answer from its workers only, until WP-014 repeats it
```

```text
ITEM: FEAT-004/WP-019
COMMIT: e55ed5b (WP-019 is b94a820 and fca32d1; dae7d03 and e55ed5b fix two flaky tests met while verifying)
TREE: 683402738530
RAN: cargo xtask verify on the tree above, in a clean worktree: all steps passed (fmt, clippy pedantic, every test, pi build and its tests, dependency direction, offline scenarios). Real agents, once each, all passed on the first of their two runs: a_real_worker_follows_its_role_card (Claude Code, haiku), a_real_pi_worker_follows_its_role_card (pi, openai-codex/gpt-5.6-luna), a_real_codex_worker_follows_its_role_card (Codex, gpt-5.6-luna, dev CODEX_HOME, its config restored after).
AC-020:
- launch: workers.rs ac_020_each_worker_is_given_its_role_card_without_it_in_its_arguments — Claude Code `--append-system-prompt-file` and pi `--append-system-prompt` name workers/<id>.card, mode 0600, holding the card, gone with the worker; Codex's thread/start carries developerInstructions equal to the card file; no card text in any arguments.
- team text equals authorize: score team_text.rs ac_020_each_shipped_roles_team_text_states_what_authorize_allows; card order and a score name kept on its line tested beside it.
- real: one test per agent whose role prompt asks for a token at the start of every mail; the worker's mail began with it. common::one_of_two runs at most twice and reports a run whose agent output shows the provider failing as such, never as passed.
- attended: sessions.rs ac_020_an_attended_session_is_given_the_humans_role_card (found, attend, team.describe, turn_start; none before attending); pi attended.test.ts (found, attend, team, and the system prompt before_agent_start returns); MCP initialize carries Descant's instructions (mcp serve.rs).
CHECK: independent check (Sonnet, no implementer context): PASS with three nits; the score name in the card and a partial private file left on a failed write were fixed in fca32d1; the third (a team lookup by scan) left as is.
```

```text
ITEM: FEAT-004/WP-021
RESULT: ready to accept
COMMIT: 7746349 (implementation a53554b, the check's nits 7746349)
TREE: b0674309e0696e6dabfdf7dcefba2c0cf5aeb2fd
VERIFIED: full — cargo xtask verify in a clean worktree — pass on a53554b and again on 7746349 (fmt, clippy pedantic, every test, pi build and tests, dependency direction, offline scenarios) — about 10 min each
ACCEPTANCE:
  AC-023 — pass — workers.rs ac_023_a_worker_its_provider_fails_twice_is_held_until_it_is_retried (no third offer, mail pending and marked, one held alert to the Human, Held record, waiting view held/recipient_held with the Human and "retried 0 times", kept across a daemon kill and restart and a stop and start, retry offers the batch marked, one more failure holds nothing, the next holds, a completed turn resets the retries); ac_023_only_the_starter_retries_and_a_worker_three_times_at_most (alert to a running starter, start_not_allowed for another worker, not_held, retries_exhausted at the fourth by a worker, the Human's fourth allowed, party moves to the Human when the starter stops); ac_023_a_failure_at_the_usage_limit_holds_nothing (Codex usageLimitExceeded); ac_023_each_agents_failure_of_its_provider_holds_its_worker (Claude Code unreachable, Codex overloaded, pi overloaded and unreachable); domain authorize table test; store/tests/hold.rs (count, hold with alert, retry, forged client id)
           real agents, no quota: a_real_worker_whose_provider_cannot_be_reached… (Claude Code, closed ANTHROPIC_BASE_URL), a_real_pi_worker_whose_provider_cannot_be_reached… (models.json at a closed port), a_real_codex_worker_whose_provider_is_overloaded… (a 503 stand-in; WP-001: Codex never ends an unreachable turn) — each pass, Codex twice
           seen failing: n/a, new behaviour; the store crash tests fail without the transaction (checked by the crash helper's exit status)
  AC-024 — pass — ac_024_an_agent_waiting_on_its_provider_gives_one_alert_a_turn_and_no_hold (Claude api_retry twice in a turn: one alert; pi auto_retry_start three times: one; Codex error willRetry over two turns: two); parser tests on WP-001's fixtures for each agent
  crash tests — pass — store/tests/hold.rs ac_023_a_crash_at_each_write_of_a_hold_leaves_all_of_it_or_none (points hold, alert), ac_023_a_crash_in_a_retry_leaves_the_worker_held_and_uncounted (point retry)
  parser tests — pass — agents tests on provider-overloaded/unreachable/waiting fixtures of each agent; usage and token limits are other
OUTSIDE THE PACKAGE: the real tool tests of the three agents now also call retry; pi::TOOLS gains retry
DECISIONS: the failure count is derived from turn reasons since the last completed turn (no column; design corrected in place); an alert whose client id a worker used first takes a random suffix (design says so); a held or exhausted starter defers to the Human; Codex's refused turn/start records fixed words
NOT DONE: the real Codex tools test with its new retry call did not complete: gpt-5.6-luna was at capacity in five runs over forty minutes (Codex waits 310 to 372 s silently before its second attempt; added to the WP-001 note); Claude Code and pi passed it; the exit suite repeats it
RISK ACCEPTED: none beyond the Codex run above

ITEM: FEAT-004/WP-021
CHECK: PASS
ROUND: 1
BY: Claude Sonnet, independent subagent without the implementer's context
TREE: a53554b's tree; its full verification reused
RAN: nothing (a verification ran meanwhile); read the diff against the design
FINDINGS:
  1. turn-end record written before the hold transaction — nit, fixed in 7746349 (in the hold's record)
  2. Codex refused start never provider — nit, design now says so
  3. held starter named to act — nit, fixed (the Human)
  4. no domain test of retry — nit, added
  5. dead match arm — nit, removed
  6. Codex error text in the team record — nit, fixed words
  7. alert wording after retries — nit, fixed
```

```text
ITEM: FEAT-004/WP-006
RESULT: ready to accept
COMMIT: c902a3c (a5cb5f5, 2d5ebdb, 2a30686, c902a3c)
TREE: eea947919e2082d15ddf205e1391eb94668d39a6
VERIFIED: full — cargo xtask verify on the branch — pass on 2a30686 and on c902a3c (fmt, clippy pedantic, every test, pi build and tests, dependency direction, offline scenarios); merged to main by fast-forward, same tree
ACCEPTANCE:
  founding — pass — daemon work.rs a_team_with_work_rules_is_founded_only_inside_a_repository_and_records_it (outside: not_a_repository, nothing kept; inside: top and Git directory recorded; a conversation-only score founds anywhere with no repository), a_team_with_work_rules_is_not_founded_in_a_sha256_repository (design § Security, risk accepted at WP-004)
  AC-002 for create and dispatch — pass — work.rs ac_002_an_assignment_created_by_the_lead_of_slp_is_dispatched_to_a_peer_and_listed (lead creates and dispatches to a peer; the peer's next turn gets the notice, kind task; acknowledged by its completed turn; assignments lists it with its history, actor and time; supervisor and peer refused work_not_allowed, refusals in the team record without the outcome text); a_conversation_only_team_refuses_every_work_method; CLI tests/work.rs for descant assignment create|dispatch|list|show
  AC-003 for create and dispatch — pass — crash tests at the store's assignment, create, state, event, notice points and the daemon's create and dispatch points: after restart both or neither, and a later dispatch succeeds
  AC-025 for create and dispatch — pass — the notice's kind task, no reply_to, asserted in the AC-002 test
  alert to the dispatcher — pass — work.rs tests of a held assignee: one alert each to its starter and the assignment's dispatcher naming the assignment; one when they are the same participant
  schema and pi — pass — schema regenerated; pi types and bundle rebuilt, its tests and the verify's stale-bundle check pass
  base — pass — options, paths, trees, blobs, NUL, newline and empty bases refused as invalid params
OUTSIDE THE PACKAGE: repo gains keep_ref and object_format; every worker and attended session lists the work tools until WP-007 narrows a worker's set by role (calls in a conversation-only team are work_not_allowed)
DECISIONS: a writable dispatch is refused work_not_allowed ("not available yet") in the daemon until WP-008; a base ref that cannot be kept refuses the dispatch (fault) and only reports at create
NOT DONE: none of the package
RISK ACCEPTED: check nits left: no test forces the dispatch keep_base fault; found's Git faults are invalid params while dispatch's is internal. Open for the owner: self-dispatch gives no notice (design silent)

ITEM: FEAT-004/WP-006
CHECK: PASS
ROUND: 2
BY: Claude Sonnet, independent subagents without the implementer's context
TREE: round 1 on 2a30686 (SEND BACK), round 2 on c902a3c; verification reused
RAN: nothing (verifications ran meanwhile); read the diff against the design
FINDINGS:
  1. team found accepted a SHA-256 repository (design § Security) — blocking, fixed in c902a3c with a test
  2. base resolution untested for the singled-out cases, NUL answered as internal — nit, fixed
  3. keep_base failure silent at dispatch — nit, now refuses the dispatch
  4. keep_ref runs with the repository's own configuration — nit, consistent with the fetch rule; left
  5. writable-dispatch refusal in the shell — nit, until WP-008
  6. work tools on every worker — nit, WP-007
  round 2: two nits left (see RISK ACCEPTED)
CAUSE: code-error (round 1)
```

```text
ITEM: FEAT-004/WP-007
RESULT: ready to accept
COMMIT: ec8a057 (2e227ba, ec8a057; design text in 83b7097)
TREE: 6f5ffb2460ddf7cdf8b3520ebb9548eac0a8c918 (code tree d51330f9 verified; the last commit changes design.md only)
VERIFIED: full — cargo xtask verify on ec8a057 — pass (fmt, clippy pedantic, every test, pi build and its 18 tests, dependency direction, offline scenarios); merged to main by fast-forward
ACCEPTANCE:
  AC-001 — pass — daemon work.rs ac_001_a_workers_tools_are_chosen_from_its_role_and_a_conversation_only_team_has_no_work (launch arguments per role under slp and lead-peer; a conversation-only team makes no repository record, ref, copy, assignment or lease; its work calls work_not_allowed); protocol tools.rs a_workers_tools_are_chosen_from_its_role; cli mcp.rs a_server_serves_the_tools_its_arguments_name; pi "a worker registers only the tools the daemon chose for its role"
  AC-002 — pass — ac_002_ac_014_the_read_only_lifecycle_under_slp (every read-only transition, history with actor and time, refusals in the record without participant text); cli work.rs the_human_answers_decides_and_abandons_and_a_worker_asks_and_hands_back
  AC-003 — pass — ac_003_a_daemon_killed_at_each_step_of_the_read_only_transitions_leaves_both_or_neither (ask, answer, hand back, the three decisions, abandon; killed at state, event, notice, lease and after commit)
  AC-014 — pass — slp: supervisor refused every transition, peer only asks and hands back; lead-reviewer: ac_014_each_role_of_lead_reviewer_makes_exactly_its_transitions
  notices — pass — folded (a question reaches the lead once), none to the actor, one per event and recipient (a repeat refused wrong_state; store unique index test)
  AC-025 — pass — kinds ask, note, handback, rework and reply_to asserted for workers' batches and the Human's inbox
OUTSIDE THE PACKAGE: descant mcp takes --tools; pi gets DESCANT_TOOLS; the Codex stand-in reports its server's arguments as launched
DECISIONS: owner (2026-12-13): only a role with at least one work right is a possible assignee, a dispatch to another refused work_not_allowed, design updated, AC-014 kept; a self-dispatch is allowed with no notice (design gap, written into the design); writable hand_back and decide refused "not available yet" until WP-009/010/011; decide has no candidate or override yet; an accept's reason is not recorded
NOT DONE: none of the package (reclaim and verify are later packages)
RISK ACCEPTED: check nits left: the writable "not available yet" branch decided in the daemon until WP-009; a role without rights has no assignments tool but may list through the control channel; --tools accepts empty entries (it only narrows)

ITEM: FEAT-004/WP-007
CHECK: PASS
ROUND: 1
BY: Claude Sonnet, independent subagent without the implementer's context
TREE: d51330f9 (ec8a057); its verification reused
RAN: nothing; read the diff against the design
FINDINGS:
  1. writable refusals shaped in the daemon (INV-003) — nit, goes with WP-009
  2. assignments listable without the tool — nit, design wording; left
  3. --tools accepts empty entries — nit, safe; left
```

```text
ITEM: FEAT-004/WP-008
RESULT: ready to accept
COMMIT: 5b3426d (5043fbf, 23ef991, 5b3426d)
TREE: f158a4988f21ee6f0900c22ad262a6a136bc4304
VERIFIED: full — cargo xtask verify on the branch — pass on 23ef991 (second run; the first failed two supervisor tests in supervise.rs, untouched, which passed three times alone: environment) and pass on 5b3426d at its first run; merged to main by fast-forward, same tree
ACCEPTANCE:
  writer's copy — pass — daemon work.rs ac_001_… and ac_008_… (a writing role's worker starts in its own copy under the state dir); a_copy_whose_making_was_interrupted_is_made_again_at_the_next_start
  AC-008 — pass — ac_008_a_second_writable_dispatch_at_none_is_refused_and_the_teams_repository_is_unchanged (writer_busy; the team's Git directory, config, hooks, packed-refs, index, HEAD and working tree unchanged but for objects/, refs/descant/, logs/refs/descant/, also after the writer commits)
  a refused dispatch moves no copy — pass — same test
  dirty copy reset with discarded paths in its event — pass — a_copy_left_dirty_by_an_abandoned_writer_is_reset_at_the_next_dispatch; a_dispatch_removes_ignored_files_from_the_copy
  copy_unusable releases the lease — pass — a_copy_that_cannot_be_prepared_releases_the_lease (and copy_tampered); a_dispatch_whose_assignment_is_abandoned_during_its_preparation_is_refused (wrong_state, lease released, no notice)
  RISK-001 — pass — risk_001_a_dispatch_to_a_writer_in_a_turn_moves_its_copy_and_the_next_turn_gets_the_notice
  AC-003 — pass — ac_003_a_daemon_killed_at_each_step_of_a_writable_dispatch_leaves_both_or_neither (store points take_lease, state, event, notice; kills after the lease, the copy, the dispatch; preparing leases released at the next start, stale Git index files removed); ac_003_a_daemon_killed_as_a_refused_preparation_releases_the_lease (points lease and released)
  Claude Code writer's launch — pass — agents claude_code.rs a_writer_accepts_edits_and_its_git_commands_and_refuses_every_other_prompt
OUTSIDE THE PACKAGE: none beyond the daemon's new copies module and test hooks (DESCANT_TEST_HOLD_PREPARE, crash points clone and released)
DECISIONS: design gaps decided and written into design.md: branch descant/<team id>/<a>; a copy failing the security check at dispatch is refused copy_tampered; a change during step 2 releases the lease and refuses wrong_state; a worker whose copy cannot be made does not start, a copy counts as made only whole (marker after clone and checkout); paths discarded by a crashed step 2 are named in no event; cleanup of stale Git index files only for holders of released preparing leases
NOT DONE: Codex and pi writer launches (WP-013 by the plan): until then a Codex worker of a writing role runs in its copy but cannot commit there; concurrent overlapping dispatches (WP-011)
RISK ACCEPTED: none

ITEM: FEAT-004/WP-008
CHECK: PASS
ROUND: 2
BY: Claude Sonnet, independent subagents without the implementer's context
TREE: round 1 on 23ef991 (SEND BACK), round 2 on 5b3426d; verification reused; round 2 ran the four new work tests
FINDINGS:
  1. a half-made copy used at the next start — blocking, fixed (marker; remade)
  2. ignored files survived the reset — blocking, fixed (always reset and clean)
  3. step-2 stale path, released crash point untested — fixed with tests
  4. take_lease concurrency — nit, WP-011
  round 2 nits: copies without a marker are remade (none exist before WP-008); a line wrap in design.md
CAUSE: code-error (round 1)
```

```text
ITEM: FEAT-004/WP-009
RESULT: ready to accept
COMMIT: 7b688d6 (ee900c7, 9246def, 7b688d6)
TREE: 238c0c30fffc43b1c181bad8ec9a8474a0673c0f
VERIFIED: full — cargo xtask verify on the branch — pass on 9246def's first version (tree 3f733fe0) and pass on 7b688d6 after the rebase onto 45f32f0; merged to main by fast-forward, same tree
ACCEPTANCE:
  AC-004 refusals — pass — daemon work.rs ac_004_each_refusal_of_a_writable_handback_names_its_cause (copy_dirty naming ten of thirteen paths, wrong_branch detached and on another branch, not_head, not_descendant after a real rebase --onto, no_change for the base and the previous candidate, wrong_state after a handback)
  AC-004 paths — pass — ac_004_ac_006_paths_are_gits_own_and_acceptance_changes_no_branch_index_or_tree (equal to git diff --name-only -z --no-renames; rename as both paths; deletion, space, non-ASCII); paths_that_are_not_utf8_and_read_alike_are_recorded_once
  AC-006 — pass — same test (team repository and both writers' copies unchanged after accept; not_latest; record candidate, actor, verified false; lease released)
  contested paths, override — pass — contested_paths_are_reported_and_acceptance_needs_an_override_with_a_reason
  retried handback writes the same ref and one candidate; AC-003 for handback — pass — ac_003_a_daemon_killed_at_each_step_of_a_writable_handback_leaves_both_or_neither; ac_003_a_daemon_killed_at_each_step_of_an_acceptance_leaves_both_or_neither
  RISK-003 — pass — risk_003_a_pruned_repository_keeps_what_a_handback_needs (branch deleted, reflogs expired, gc --prune=now)
  real Claude Code writer commits and hands back — pass — real_claude_code.rs a_real_writer_commits_in_its_copy_and_hands_back, 3 of 3 with the neutral prompt after the dispatch notice's Git sentence (before it: 3 of 4, the failure a git -C refused by the writer's narrow permission)
  CLI — pass — cli work.rs the_human_accepts_a_writers_candidate_by_its_number
OUTSIDE THE PACKAGE: none
DECISIONS: design gaps decided and written into design.md: a writable handback takes commit and no text, a read-only one text and no commit; an abbreviated commit is resolved in the copy, one naming nothing is not_head; copy_dirty names the first ten paths in Git's status order; other Git failures answer an internal fault and record nothing; non-UTF-8 paths recorded lossily, read-alike ones once; the handback answer carries the candidate number; decide takes candidate, override and reason, override without reason is invalid params; require_verification is enforced from WP-009, so until WP-010 such a role's acceptance needs an override; candidate on a read-only accept is not_latest; a writable dispatch's notice tells the writer to run plain git add and git commit from its directory (the permission boundary unchanged, no git -C)
NOT DONE: lease_superseded on handback end to end (reclaim is WP-012)
RISK ACCEPTED: none

ITEM: FEAT-004/WP-009
CHECK: PASS
ROUND: 1
BY: Claude Sonnet, independent subagent without the implementer's context
TREE: 3f733fe0 (before the fixes); the two findings fixed in 7b688d6 with a test, verification rerun
FINDINGS:
  1. two non-UTF-8 paths collapse into one and fail the primary key — non-blocking, fixed (deduplicated, test)
  2. candidate on a read-only accept refused not_latest unstated in design — nit, fixed
CAUSE: none
```

```text
ITEM: FEAT-004/WP-010
RESULT: ready to accept
COMMIT: 324ea46 (2c34b5d, b1a887a, fba1711, 324ea46)
TREE: 2fe440bc4816e8015bc9a0ea535fd8fc38e1fd79
VERIFIED: full — cargo xtask verify on the branch — on fba1711 all steps passed but the offline scenarios, where one existing worker test failed on a foreign systemd coredump helper read in the sweep (passed rerun alone and cargo xtask offline then passed: environment, follow-up below); on 324ea46 every step passed at the first run; merged to main by fast-forward, same tree
ACCEPTANCE:
  AC-005 result with its commit — pass — daemon verification.rs ac_005_a_run_passes_or_fails_by_its_exit_and_its_result_is_shown_with_its_commit; cli work.rs the_human_verifies_a_candidate_and_reads_its_log
  AC-005 untrustworthy — pass — ac_005_a_run_killed_at_its_timeout_or_over_the_log_cap_is_untrustworthy; signal in the AC-007 test
  AC-005 definition at the base; undefined without or with a broken file — pass — ac_005_the_definition_is_read_at_the_base_and_a_missing_or_broken_one_is_undefined
  AC-007 — pass — ac_007_acceptance_needs_a_passed_run_of_that_exact_commit_or_an_override
  AC-017 for verification — pass — ac_017_a_run_cut_by_a_killed_daemon_is_untrustworthy_and_its_orphan_dies_first; a_daemon_that_stops_kills_its_run_and_keeps_the_queued_ones
  AC-003 — pass — ac_003_a_daemon_killed_at_each_step_of_a_runs_record_leaves_both_or_neither
  keep_ignored recorded — pass — keep_ignored_keeps_ignored_files_between_runs_and_is_recorded
  one run per team in order — pass — a_teams_runs_go_one_at_a_time_in_order
  tagged and swept like a worker — pass — supervisor supervise.rs a_verification_is_stopped_whole_and_its_orphans_are_found_by_their_tag
  this repository's .descant/verification.toml — pass — cargo xtask verify, 45 minutes, keep_ignored true, parsed by a unit test
OUTSIDE THE PACKAGE: descant team found prints the trust sentence of design Security for a team with work rules; a store fix keeps an assignment's closed_at when a later run's result arrives
DECISIONS: design gaps decided and written into design.md: a definition's exact keys and types, anything else undefined with the reason; a run Descant could not carry out is untrustworthy with the reason; when the command's first process ends the rest of its group or tag is killed, output held open by an escaped process makes it untrustworthy; a daemon stopping normally kills its run (untrustworthy) and keeps the queued ones; the verification copy has its own queue; the sweep finds runs by tag alone; verify answers run id and commit, assignments lists runs with commits; verification.log is Human-only and the log never crosses the channel; a run that cannot be prepared is untrustworthy and the queue goes on, a store failure retries the team's queue after 30 seconds
NOT DONE: the trust sentence in setup's text (with WP-011's setup wording, AC-010); runs at a team's close (WP-012); living docs at the feature's close
RISK ACCEPTED: none

ITEM: FEAT-004/WP-010
CHECK: PASS
ROUND: 2
BY: Claude Sonnet, independent subagents without the implementer's context (a different model from the implementer's)
TREE: round 1 on dab2d618 (SEND BACK), round 2 on 324ea46; verification reused; round 2 ran the supervisor tests 3 times and the verification tests twice
FINDINGS:
  1. a new supervisor test read its pid file before it was written (1 failure in 4) — blocking, fixed (written whole by mv), also in two daemon tests
  2. take() marked a run running before reads that could fail — fixed
  3. a store error stopped a team's queue — fixed (retry after 30 seconds)
  round 2: no test of the retry path (reasoned); the same pid-file pattern in common/mod.rs version-hang fixture — follow-up
CAUSE: code-error (round 1)
```

```text
ITEM: FEAT-004/WP-011
RESULT: ready to accept
COMMIT: b8c7562 (bb901e2, b8c7562)
TREE: 230e9e1ea9c96493d6371bb5b71484269f205fce
VERIFIED: full — cargo xtask verify on the branch — pass at the first run; merged to main by fast-forward, same tree
ACCEPTANCE:
  AC-009 under slp — pass — daemon work.rs ac_009_ac_011_parallel_writers_under_slp (two disjoint writers live at once at the exact base, both hand back; an overlapping third refused scope_conflict naming the path, nothing moved)
  AC-009 under lead-reviewer — pass — ac_009_parallel_writers_under_lead_reviewer
  AC-009 limit of two — pass — ac_009_a_third_disjoint_writer_is_refused_naming_the_limit_of_two
  AC-009 none and worktree mixed — pass — ac_009_a_writer_at_none_excludes_writers_at_worktree_and_they_it
  concurrent overlapping dispatches, one wins — pass — of_concurrent_dispatches_whose_scopes_overlap_exactly_one_wins (4 connections behind a barrier, 6 rounds)
  AC-011 — pass — in the slp test (an uncontested outside path accepted without override; a contested one needs an override with a reason)
  AC-010 control channel, setup, start — pass — start answers and status show the level; cli work.rs start_shows_a_writers_level_and_what_worktree_does_not_prevent; cli setup.rs setup_lists_then_sets_up_once_and_removal_puts_everything_back; schema descriptions of isolation fields and the start tool; no product text says containment of a level
OUTSIDE THE PACKAGE: none (most behaviour was built in WP-006 to WP-010; this package adds its tests and the AC-010 wording)
DECISIONS: design gaps decided and written into design.md (Security): setup, which knows no team, gives the trust sentence for every team with work rules; on the control channel, whose answers carry the level's name alone, the schema's descriptions of each isolation field and of the start tool say what worktree does not prevent
NOT DONE: the sentence in status and view (WP-015 by the plan)
RISK ACCEPTED: none

ITEM: FEAT-004/WP-011
CHECK: PASS
ROUND: 1
BY: Claude Sonnet, independent subagent without the implementer's context
TREE: 230e9e1ea9c96493d6371bb5b71484269f205fce; verification reused; reran the new daemon tests and the start test
FINDINGS:
  nits: scope comparison is case-sensitive (a case-insensitive file system would not see Src and src overlap); contested paths read outside the handback's write transaction (advisory, conservative); the worktree sentence adapts the design's words to one level; design clarifications only
CAUSE: none
```

```text
ITEM: FEAT-004/WP-012
RESULT: ready to accept
COMMIT: 17d04fe (7b47928, fadf5b4, f231555, e120bc3, 17d04fe)
TREE: 8944991b8dae0eef413d6eb5be33c600cf1cc492
VERIFIED: full — cargo xtask verify on the branch — pass at fadf5b4, f231555, e120bc3 and 17d04fe, each at its first run; merged to main by fast-forward, same tree
ACCEPTANCE:
  AC-012 running worker refused, lease_superseded after stop and reclaim — pass — daemon work.rs ac_012_a_running_writer_keeps_its_lease_and_a_stopped_ones_handback_is_refused_once_reclaimed
  AC-012 reclaim racing start — pass — ac_012_a_reclaim_racing_a_start_has_one_consistent_outcome (both outcomes seen over 6 rounds)
  AC-013 faults 1 to 5 through the control channel within 60 s — pass — ac_013_fault_1_… to ac_013_fault_4_…, and ac_013_ac_017_a_killed_daemon_restarts_with_its_work_as_it_was for fault 5
  AC-017 for assignments and leases — pass — ac_013_ac_017_a_killed_daemon_restarts_with_its_work_as_it_was (assignments answer as before, preparing lease released, no mail newly acknowledged)
  closing with a running verification and live leases; a symbolic link out of a copy not followed — pass — verification.rs closing_a_team_with_work_ends_its_work_in_one_transaction_then_removes_its_copies; copies.rs unit tests (links at each level, copies/ a link, team directory a link, a tree 5000 levels deep under a low file limit in a child process, directories 0555 and 0000)
  crash between close and removal finished at the next start; AC-003 — pass — ac_003_a_daemon_killed_at_each_step_of_closing_a_team_with_work_leaves_all_or_nothing; ac_003_a_daemon_killed_at_each_step_of_a_reclaim_leaves_both_or_neither
  a dispatch preparing when its team closes — pass — a_dispatch_preparing_when_its_team_closes_is_refused_and_removes_its_copy
  every non-final assignment in the waiting view — pass — store work test with 250 open assignments
OUTSIDE THE PACKAGE: descant status and the TUI print the waiting view's work lines in a basic form (full views WP-015); a run's log path recorded at its start
DECISIONS: design gaps decided and written into design.md: a worker still recorded after a failed stop, and the Human, count as running for reclaim (holder_running); the running run is recorded untrustworthy inside the closing transaction and killed after it, a cancelled run recorded cancelled; removal opens every directory without following a link, removes relative to handles, gives the owner rwx where missing, holds at most 64 directories open moving deeper ones up; a running worker's copy is left for a later start's sweep; a dispatch whose team closed while preparing is refused as a call naming a closed team (not_a_member) and removes the team's copies; waiting items carry a subject, an assignment's item names its lease and a lease's its assignment, and roles with a right are given as right and roles
NOT DONE: team.close's answer shape unchanged (the close's effects are in the team's record line)
RISK ACCEPTED: none

ITEM: FEAT-004/WP-012
CHECK: PASS
ROUND: 3
BY: Claude Sonnet, independent subagents without the implementer's context
TREE: round 1 on 4f2238d7 (PASS with nits, fixed), round 2 on f231555 (SEND BACK), round 3 on e120bc3 (PASS, two low findings fixed in 17d04fe); verification reused
FINDINGS:
  round 1: a copy could outlive a close; removal could follow a swapped team directory; removal while a failed-stop worker holds its copy; waiting view cut at 200 — fixed
  round 2: recursion per level (fd exhaustion, stack overflow at start); directories without the owner's rights — blocking, fixed
  round 3: the deep-tree test lowered the file limit for the whole test process (moved to a child); EPERM on chmod of an open directory — fixed
CAUSE: code-error (round 2)
```

```text
ITEM: FEAT-004/WP-014
RESULT: ready to accept
COMMIT: 587e14f (64b5f70, 333bdad, 587e14f)
TREE: 600a30e3ac199bcb15768ff3a7ed6aa27db652df
VERIFIED: full — cargo xtask verify on the branch — pass at its first run; merged to main by fast-forward, same tree
ACCEPTANCE:
  Codex's attended check repeated (CHG-002) — done — three runs on Codex 0.163.0: after list_changed Codex never asked tools/list again over 25 minutes (run 3); runs 1 and 2 at capacity; CHG-002 stands; spike note "Later observation (2026-12-13, FEAT-004/WP-014)"
  AC-001 as written, Claude Code — pass — cli attended_mcp.rs a_claude_code_session_lists_the_work_tools_only_while_it_attends_a_team_with_work_rules
  AC-001 as written, pi — pass — adapters/pi attended.test.ts "the work tools are active only while the session attends a team with work rules"
  AC-001 as amended, Codex — pass — a_codex_session_lists_the_work_tools_always_and_is_refused_them_outside_a_team_with_work; daemon sessions.rs ac_001_a_session_outside_a_team_with_work_rules_is_refused_every_work_call (ten work calls; no repository record, assignment, lease, copy or ref)
  a session coordinates a read-only and a writable assignment — pass — a_claude_code_session_coordinates_a_read_only_and_a_writable_assignment; a_codex_session_coordinates_…
  INV-009 — pass — the listing tests stop the daemon and a work tool answers daemon_unreachable
  real attended sessions — Claude Code pass (57 s); pi pass on the third run (two provider overloads, RISK-101); Codex not passed in three runs, at capacity each time (run 3 showed work_not_allowed live, then capacity at create): repeated in the exit suite (WP-017)
OUTSIDE THE PACKAGE: docs/invariants.md lists the INV-009 tests
DECISIONS: design gaps decided and written into design.md (Tools and commands): Claude Code told apart by clientInfo.name claude-code, any other client served as Codex; nothing polls, a session keeps its list until its next Descant call; work_not_allowed for a conversation-only team and for a session attending no team (unless replaced); pi switches the tools with setActiveTools
NOT DONE: Codex's real attended test (capacity); overview.md#attended-sessions at the feature's close
RISK ACCEPTED: none

ITEM: FEAT-004/WP-014
CHECK: PASS
ROUND: 1
BY: Claude Sonnet, independent subagent without the implementer's context
TREE: 600a30e3ac199bcb15768ff3a7ed6aa27db652df; verification reused; reran attended_mcp and sessions tests
FINDINGS:
  nits: pi's listed flag can drift after a manual tool change (corrected at the next run); attends_work reads through session.register (idempotent, worth a comment); a stale list until the next Descant call (documented, the daemon refuses)
CAUSE: none
```

```text
ITEM: FEAT-004/WP-013
RESULT: ready to accept
COMMIT: d8bb51a (2b32d21, d8bb51a)
TREE: 7bc122446f6888fe5e048993579a919fb889eb83
VERIFIED: full — cargo xtask verify on the branch after the rebase onto 7e6599e — pass at its first run; merged to main by fast-forward, same tree
ACCEPTANCE:
  Codex launch arguments — pass — agents codex.rs a_codex_writer_runs_in_workspace_write_with_its_copys_git_directory_as_its_one_root; a_codex_writer_starts_only_in_the_sandbox_it_asked_for; daemon workers.rs a_codex_writer_is_given_its_copys_git_directory
  pi launch arguments — pass — workers.rs launch_tests (a pi writer as any pi worker plus DESCANT_WRITER=1, a reader without it); pi extension tests of the writer's confirmations (16 allowed commands, 59 refused lookalikes)
  real Codex writer commits and hands back — pass — real_codex.rs a_real_codex_writer_commits_in_its_copy_and_hands_back: on 2b32d21 the third run (two at capacity), on the merged tree the second run in 52.8 s (the first at capacity); the sandbox answered exactly as asked
  real pi writer commits and hands back — pass — real_pi.rs a_real_pi_writer_commits_in_its_copy_and_hands_back at permissions refuse, first run, 91.7 s
  macOS — open — no macOS machine; RISK-002's response is not taken without its evidence; for WP-017
  Codex dev home config.toml 031e6e40d7d2 and ~/.codex/config.toml 0772345e3306 after every restore
OUTSIDE THE PACKAGE: the lookup of the Human's MCP servers moved from speak into the launch (for a test without the Human's home)
DECISIONS: owner, 2026-12-13: a pi writer at refuse is like Claude Code's: the extension confirms edit and write, and bash only for one plain git add, commit, status, diff or log; every other call asked and refused (resolves the contradiction with FEAT-002's design; recorded in design.md). Decided and written into design.md: a Codex writer's thread names every setting of its sandbox in thread/start's config (Git directory the one writable root, no network, /tmp and TMPDIR not writable) and starts only when the answer reports it exactly; the Git directory is canonicalized; the writer signal is DESCANT_WRITER=1 from the daemon; the bash check's rules, a quoted ; allowed, --output refused
NOT DONE: macOS run of the Codex writer (WP-017)
RISK ACCEPTED: none

ITEM: FEAT-004/WP-013
CHECK: PASS
ROUND: 2
BY: Claude Sonnet, independent subagents without the implementer's context (a different model from the implementer's)
TREE: round 1 on 5535bbb (Codex sandbox; PASS, two nits fixed), round 2 on d8bb51a (pi writer; PASS); round 2 fuzzed the bash check with 40000 strings run through bash -c, 0 mismatches
FINDINGS:
  round 1: canonical Git directory; no test of the Codex wiring — fixed
  round 2 nits: config-driven execution through a written .git/config (a writer's edit and write reach anywhere, as the design states); -c and -C refused as prefixes also refuse git diff -C and git log -c; reads outside the copy (read already allows them)
CAUSE: spec-error (the pi writer's row contradicted FEAT-002's design; owner decided)
```

```text
ITEM: FEAT-004/WP-015
RESULT: ready to accept
COMMIT: c8e9a06
TREE: b6200e5a081f57cd8bf86342d43b55139546a382
VERIFIED: full — cargo xtask verify on the branch — the first run failed one store test that counts the uses of the open-assignments index in the source (the new read adds one; expected 5 changed to 6), the second passed every step; merged to main by fast-forward, same tree
ACCEPTANCE:
  AC-018 — pass — daemon work_scale.rs (own binary; 100,000 mails and 5,000 assignments; status 28–58 ms, view 25–36 ms, limit 400 ms); tui draw.rs ac_018_a_view_of_a_long_history_draws_quickly (3–17 ms) and cli status.rs ac_018_a_status_of_a_long_history_renders_quickly (0.5–1.9 ms), limit 100 ms; store ac_018 test extended
  AC-010 for status and view — pass — no_level_is_called_containment; a_team_with_work_shows_its_assignments_and_its_writers_level
  drawing tests for each work state — pass — the_view_draws_each_work_state; many_assignments_point_to_the_list
  end to end — pass — verification.rs status_and_view_give_each_open_assignment_with_its_lease_candidate_and_run
  G-008 — pass — view, status, daemon, store and health tests of a conversation-only team
  health — pass — a_missing_or_too_old_git_is_named_with_its_fix; a_team_whose_repository_is_gone_is_named_with_its_fix
OUTSIDE THE PACKAGE: the levels' sentences in one place in domain, used by start, status and view
DECISIONS: written into design.md (The waiting view, As built): the work list has every open assignment oldest first with its latest candidate and run; the view draws at most 12 work lines and points to descant assignment list; a conversation-only team has no work field and health names Git only when an open team has work rules; a repository is gone when its top or Git directory is no longer a directory; AC-018 measured as calls (400 ms) and rendering (100 ms), since the store stays out of the CLI and view crates
NOT DONE: none in scope
RISK ACCEPTED: none

ITEM: FEAT-004/WP-015
CHECK: not run (risk none; optional by the rule)
```

```text
ITEM: FEAT-004/WP-016
RESULT: ready to accept
COMMIT: deda764 (b27bdf3, b348ddc, fc28901, d0e1f8a, 759ebcf, faff2bf, deda764)
TREE: c1362042abdd9766e4066cb0811a8244ee29a401
VERIFIED: full — cargo xtask verify on the branch — pass on deda764; merged to main by fast-forward, same tree
ACCEPTANCE:
  AC-015 with Claude Code, Codex and pi writers under slp and lead-reviewer — pass — daemon real_journeys.rs (same commit at handback, verification and acceptance from Descant's record; each candidate's ref in the team repository after the close removed the copies): delegate under lead-reviewer Claude Code 2 of 3 (one a test fault, fixed), pi 2 of 3 (fix 1), Codex 1 of 2 (capacity); both journeys under slp Claude Code 2 of 3 (fix 2), pi 2 of 2, Codex 1 of 2 (capacity)
  AC-009 with real agents — pass — the slp runs above; parallel under lead-reviewer with pi, Claude Code and Codex writers at once 1 of 3 (fix 3; capacity)
  AC-016 — pass — four-role fixture score (tests/fixtures/four-roles.toml) with a pi scribe, a Codex coder and a Claude Code checker, a conversation and an assignment, no product code change for the score
  offline delegate journey with stand-ins, no network — pass — daemon journeys.rs under slp and lead-reviewer, run by cargo xtask offline (FEAT-004/AC-015)
  Codex dev home config.toml 031e6e40d7d2 and ~/.codex/config.toml 0772345e3306 after every restore
OUTSIDE THE PACKAGE: three product fixes found by the real journeys: the dispatch notice and pi's refusal tell a writer to run each Git command alone; a writing role's card carries that rule; the dispatch event records the scope and the notice names it and where to read the outcome (code brought to the design)
DECISIONS: written into design.md (Verification): under slp a Claude Code lead coordinates and its peers' agent comes from the Human's configuration; the real parallel journey checks the writer limit at lead-reviewer's three, the limit of two stays with the stand-in test
NOT DONE: the record of these runs under docs/research (WP-017's exit record); Claude Code 2.1.346 here is outside the tested versions list (for WP-017)
RISK ACCEPTED: none

ITEM: FEAT-004/WP-016
CHECK: not run (risk integration; the real journeys are the check)
```

```text
ITEM: FEAT-004/WP-017
RESULT: ready to accept
COMMIT: c443578 (e2a98ec, dae6264, 7d2c18d, c443578)
TREE: 0d13a93235f68a7f3a3a49a33c03de2dfae6a2cb
VERIFIED: full — cargo xtask verify on c443578 — pass; the exit suite ran at e2a98ec with verify inside it passing; merged to main by fast-forward, same tree
ACCEPTANCE:
  exit suite run and recorded — pass — docs/research/exit-suite-feat-004-2026-12-14.md: FEAT-003 all pass; FEAT-002 and FEAT-004 all pass but the criteria read through daemon/real_journeys (FEAT-002 AC-002, AC-022, AC-023; FEAT-004 AC-009, AC-015, AC-016), failed by two journey tests' own faults (a copied score edited text WP-018 moved; work words matched as substrings), fixed in dae6264 and passed on their first real run after (46.5 s, 61.0 s), recorded under "After the run"; the release's install on a clean ubuntu:24.04 container passed
  AC-020 to AC-025 mapped — pass — xtask exit mapping
  AC-019 with release v0.0.2's binary — pass — cargo xtask upgrade-check (also in exit): the v0.0.2 archive checked against its SHA-256 founded a team and sent a mail; this tree's binary showed the downgrade notice first, wrote the backup, migrated 5 to 7, and status showed the team and the pending mail; v0.0.2 refused the upgraded database and started from the backup
  RISK-002 — not run — no macOS machine; the fallback is not taken without the owner
OUTSIDE THE PACKAGE: Claude Code 2.1.346 added to TESTED (precedent e9f8dc9, every real Claude Code test passed on it); AGENTS.md and overview.md name cargo xtask upgrade-check; records show repository paths without the home path
DECISIONS: a failed real-agent test runs again up to 3 times in the exit suite, every attempt recorded, a capacity or overload attempt never counted a pass; the release binary is the GitHub release download checked by its SHA-256; the record is named exit-suite-feat-004-<date>
NOT DONE: RISK-002's macOS run (owner)
RISK ACCEPTED: none

ITEM: FEAT-004/WP-017
CHECK: not run (risk integration; the exit suite is the check)
```
