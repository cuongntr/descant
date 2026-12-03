---
type: work-items
status: active
owner: <owner>
summary: Status of the work packages in plan.md, for a project without a tracker.
feature: FEAT-002
---

Changed only through `work_items.py set`. The plan holds content and order; this file holds status.

| WP | Status | Evidence |
|---|---|---|
| WP-001 | done | commit e608231, tree 118a620e; cargo xtask verify passed on that tree (format, clippy pedantic -D warnings, 6 tests, check-deps); backwards fixture workspace refused by test; probes on the real workspace: domain->store refused by check-deps, wildcard arm in domain refused by clippy; independent check: optional for risk none, not run |
| WP-002 | done | commits a59569c..271e4f3, tree 0de7a8ba54f0c8ff4bc5f37b675501a6a8903b83: cargo xtask verify passed (fmt, clippy pedantic -D warnings, tests, check-deps). Tests: 15 scenario tests; property test (2,000 sequences) over a model of the store's write rule with 7 kinds of forged restore, plus a coverage test (acked 428, redelivered 767, stray 783, each forgery refused 33-213 times); trybuild: CompletedTurn, Batch, TurnChange, MailChange cannot be built outside domain, a proof cannot be used twice (E0382), reading a Batch compiles (D-001 early check 2). Seven deliberate bugs in domain each caught. Independent check: Codex (GPT-6, read-only), SEND BACK x3 (cause: spec-error - the design's write path did not bind acknowledgement to the turn's settlement nor state the store's rule), PASS on 271e4f3. Design 'The turn proof' and WP-017 acceptance updated with the write rule. |
| WP-017 | doing |  |
| WP-003 | todo |  |
| WP-004 | todo |  |
| WP-005 | todo |  |
| WP-006 | todo |  |
| WP-007 | todo |  |
| WP-008 | todo |  |
| WP-009 | todo |  |
| WP-010 | todo |  |
| WP-011 | todo |  |
| WP-012 | todo |  |
| WP-013 | todo |  |
| WP-014 | todo |  |
| WP-018 | todo |  |
| WP-015 | todo |  |
| WP-016 | todo |  |
