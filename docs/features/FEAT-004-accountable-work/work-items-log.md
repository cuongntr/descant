---
type: work-items
status: active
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
