---
type: work-items
status: active
owner: Repository owner
summary: Evidence, check and blocking blocks for the work packages in plan.md, oldest first. Appended only through `work_items.py log`.
feature: FEAT-002
---

# Log


```text
ITEM: FEAT-002/WP-020
RESULT: ready to accept
COMMIT: a835f3a (with 606a5cd, 0f2dcb2, d67deb1, b4cabc9)
TREE: 6da451f6d9f6cb51372f2dc06dd2262c16770466
VERIFIED: full — cargo xtask verify — pass — about 4 min; real agent: DESCANT_REAL_CLAUDE_TOKEN_FILE=… cargo test -p descant-daemon --test real_claude_code — pass, 4 tests, against Claude Code 2.1.337 on tree e27fc9f2 (agent code unchanged since)
ACCEPTANCE:
  turn — pass — a_real_worker_completes_a_turn_and_runs_none_of_the_humans_configuration: a worker started by `start` completes a turn on the Human's mail, which is acknowledged; health shows the version, no problem
           seen failing: n/a, observed against the real agent
  AC-025 — pass — same test: sentinel hooks and MCP servers in the user and project configuration, all six run by a plain `claude -p` first, none by the worker; settings files byte-identical; every key the Human had in .claude.json kept (owner decision 2026-12-07, in the brief)
           seen failing: before the owner's decision (.claude.json state keys), and with the user and project MCP servers sharing a name
  AC-024 — pass — a_real_worker_creates_a_file_only_when_its_role_allows_it: refuse creates no file and records the refusal, allow creates it, both turns complete
           seen failing: n/a, observed against the real agent
  AC-003 — pass — a_real_worker_asked_for_a_sub_agent_starts_none (with a control that starts one without --disallowedTools); forced: a_worker_that_lists_a_sub_agent_tool_is_stopped_and_named_by_health, CLI a_worker_that_lists_a_sub_agent_tool_fails_health_with_its_fix
           seen failing: with the check, the stop, the health problem or the clearing rule planted wrong
  AC-019 — pass — a_worker_starts_with_a_warning_at_an_untested_version_and_not_at_a_breaking_one; a_version_that_cannot_be_read_starts_no_worker_and_leaves_no_process
           seen failing: with the warning, the refusal, the exit status or the group kill planted out
  AC-004 (agent row) — pass — crates/cli/tests/health.rs, crates/daemon/tests/health.rs, the tests above
           seen failing: with health's agents left empty
OUTSIDE THE PACKAGE: the crash-points test feature renamed test-hooks; CLI stand-in answers --version; StartResult.warning in the protocol schema
DECISIONS: a worker whose session lists a sub-agent tool is stopped, not only reported (as the design does for Codex's MCP servers); claude resolved once to an absolute path; workers drop 13 Claude Code session variables, observed, keeping the Human's own; not installed is no health problem
NOT DONE: none
RISK ACCEPTED: SESSION_VARIABLES is observed, not documented (a later Claude Code may add one); the daemon's macOS build is not cross-checked (libsqlite3 C build); worker stderr still discarded

ITEM: FEAT-002/WP-020
CHECK: PASS
ROUND: 4, a confirmation round scoped to round 3's one finding and the diff since tree e27fc9f2
BY: Codex (read-only, model_reasoning_effort=high), not the implementer's session
TREE: 6da451f6d9f6cb51372f2dc06dd2262c16770466; recorded verification reused
RAN: nothing beyond the recorded verification
FINDINGS:
  none. Rounds 1-3 were SEND BACK, all answered: a later clean turn cleared another worker's finding; PATH resolved twice; exit status unchecked; session variables inherited, the messaging token among them; probe group killed after the leader could be reaped; mode bits instead of access; a test that could not fail without the answer
CAUSE: code-error (rounds 1-3)
```
