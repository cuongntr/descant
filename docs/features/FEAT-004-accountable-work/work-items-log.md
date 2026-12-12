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
