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
| WP-017 | done | commits c73d088..3b1f6bb, tree 6b0171e9368af62fa61cdd396ca88448c8733c6b: cargo xtask verify passed (fmt, clippy pedantic -D warnings, tests, check-deps). Acceptance: check-deps reserves rusqlite and libsqlite3-sys to store (unit test + fixture workspace xtask/tests/fixtures/database); write rule in one transaction, checked by a differential property test (300 sequences, SQLite vs the model of crates/domain/tests/common: same verdict, same refusal reason, same mail/turn/delivery rows, also after reopening; every refusal reached >= 18 times) with forged restores (recipient, mark, state, binding, ended turn, other worker, omitted pending, Human turn), plus scenario tests (refusal after an earlier change leaves no trace, mail named twice, record only through send); AC-009's repeated send (5x -> one mail) and reused identifier (other body/recipient refused); SIGKILL after the offer commit, after a failed write and after the bind, each recovered by abandon_open_turns to unfinished + redelivered and then delivered. Nine deliberate bugs in write.rs/codec.rs/schema.rs each caught. Independent check: Codex (GPT-6, read-only) SEND BACK x3 (newer-file probe opened read-write; deliveries unchecked; deliveries ordered by turn id; -shm written by the probe, answered by stating the limit in the design), PASS on 3b1f6bb. Causes: code-error (first three), spec-error (the -shm limit). |
| WP-003 | todo |  |
| WP-004 | done | commits 3834595..0928192, tree ffd1db1eb8ccfd515ade2eba1ff0d81b0af944bb: cargo xtask verify passed (fmt, clippy pedantic -D warnings, tests, check-deps). Acceptance: AC-018's CLI part (send and status with the daemon stopped refused as daemon_unreachable, nothing created; send is served from WP-007, so no mail can exist yet); generated-schema check (committed schema equals the types; every $ref resolves; ajv 2020-12 accepted sample lines and rejected an unknown method and refusal; json-schema-to-typescript generated types, both run once by hand); a hello with another protocol version refused with version_mismatch and closed, and the client refuses a daemon answering another version before sending a credential; a second daemon refuses to start; wider directory, database, credential, lock or stale socket make it refuse; a SIGKILLed daemon restarts on what the store holds (team written while down, same Human credential). Security: state path resolved component by component (every directory this user's or root's and writable by no one else unless sticky, every link followed this user's or root's), missing directories created 0700 inside checked ones, the client connects only to a socket found in the same checked lookup; credential in no argument, environment or log; 128-connection bound, one hello deadline, 10 s write bound; stop waits until the store is closed. Owner decisions 2026-12-04: one daemon per state directory (DESCANT_STATE_DIR selects another instance); the -shm guarantee. Deliberate removals of the stale-socket, client privacy, version, ancestry, link-following, creation and hello-deadline checks each made a test fail. A link owned by another user cannot be made without root, so that branch is checked by reading. Independent check: Codex (read-only) SEND BACK x9, PASS on 8916e05 with two notes, both fixed in 0928192. Causes: code-error (client trust, stale socket, lock order, connection bounds, schema refs, ancestry, links, missing parts, creation), spec-error (one daemon per user vs a lock in the state directory). |
| WP-005 | todo |  |
| WP-006 | doing |  |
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
