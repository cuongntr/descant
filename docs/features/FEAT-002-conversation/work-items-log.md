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

```text
ITEM: FEAT-002/WP-011
RESULT: ready to accept
COMMIT: 6530056 (change 0935d36, answers bc99a92 and 6530056)
TREE: 7f3de28e579adcc4102acc269fb4281d661eb7fc
VERIFIED: full — cargo xtask verify — pass — about 30 s; real-agent tests (DESCANT_REAL_CLAUDE_TOKEN_FILE set) — pass, 6 of 6 on Claude Code 2.1.337 — 36 s
ACCEPTANCE:
  AC-001 in full — pass — crates/daemon/tests/workers.rs a_workers_send_killed_before_its_reply_is_recorded_once (crash point "send": no reply, after restart the mail is pending for the Human, sent again with its client id it is recorded once); the other steps from WP-017 and WP-019
           seen failing: with the crash point removed
  Human's mail answered through the tools, acknowledged only by the completed turn, answer pending in the inbox — pass — real a_real_worker_answers_the_humans_mail_through_its_tools; crates/cli/tests/mcp.rs a_worker_answers_the_human_through_its_tools (descant inbox shows it, twice)
           seen failing: inbox mutations (all pending mail; Human-only mapping removed)
  AC-006 from a Claude Code worker — pass — real a_real_worker_lists_descants_tools_and_is_refused_with_the_clis_codes (route_not_allowed and start_not_allowed as Claude Code was given them, the same as the Human's); refusal in the team's record (real answers test); CLI a_workers_tools_are_refused_with_the_clis_codes on the four-role fixture
           seen failing: refusal answered as success
  AC-018 tool part — pass — CLI a_tool_call_with_the_daemon_gone_is_unreachable_and_leaves_nothing (SIGKILL and a normal stop: daemon_unreachable, no mail after restart, old credential not_registered); a_call_the_daemon_dies_in_is_unreachable (closed before hello, and after the call reached it)
           seen failing: credential read before connect; hello EOF not unreachable; broken call without the code
  AC-005 Claude Code half — pass — real test: tools/list recorded by a wrapper equals protocol's definitions; init lists exactly mcp__descant__team/send/start; the parameters Claude Code sent are within each schema; refusal codes as above
           seen failing: n/a for the real test (needs the agent); unit tests in crates/protocol/tests/tools.rs and crates/mcp/tests/serve.rs fail on extra parameters accepted
OUTSIDE THE PACKAGE: control methods team.describe and inbox and `descant inbox` (in the design, named by no package; the team tool and the acceptance need them); the CLI tests' stand-in claude ended at once (exec closed its output); client: a closed connection is a failed connection, and a daemon that does not answer hello is daemon_unreachable for every client
DECISIONS: Descant's tools allowed by server name (--allowedTools mcp__descant); --mcp-config given inline as JSON with DESCANT_STATE_DIR, paths absolute; the descant binary found once at daemon start (an upgrade leaves the path to the new binary, whose protocol the client checks); descant mcp connects before reading the credential file; a tool error is {"refusal", "message"} as JSON text; inbox lists the Human's pending mail of every team, unpaged; the real tests build descant themselves into their own target directory
NOT DONE: none
RISK ACCEPTED: the worker's MCP configuration (its argv) names its credential file and the state directory, which a same-user worker could read anyway (brief decision 3, accepted by the owner); the inbox is not paged (only the Human's mail; status and the view page later, WP-014); a mutation dropping `state = 'recorded'` from the inbox query is not caught, as the Human's mail is never offered

ITEM: FEAT-002/WP-011
CHECK: SEND BACK
ROUND: 1
BY: Codex (read-only, high effort), not the implementer's session
TREE: 479601c344fa0395893ccf22a97a768d1e22c00a, recorded verification reused
RAN: nothing beyond the recorded verification
FINDINGS:
  1. crates/mcp/src/lib.rs — a daemon dying during hello gave no daemon_unreachable code — the worker cannot classify it — map handshake I/O failures — AC-018, design § Agent tools
  2. crates/daemon/src/workers.rs — current_exe() after an upgrade names a deleted file — new workers' tools fail — find the binary usable after replacement — design § Workers
  3. crates/daemon/tests/real_claude_code.rs — the real tests checked the record, not the codes Claude Code was given; no refused start — AC-005/AC-006 unproved — inspect the agent's tool results
  4. crates/daemon/tests/real_claude_code.rs — a stale target/debug/descant could serve the real tests — wrong evidence — build or verify the binary — design § Verification
CAUSE: code-error

ITEM: FEAT-002/WP-011
CHECK: SEND BACK
ROUND: 2: the findings of round 1 and the diff since tree 479601c3
BY: Codex (read-only, high effort)
TREE: 11347f98843a3545ccc0d08d5755038af6545c01, recorded verification reused
RAN: nothing beyond the recorded verification
FINDINGS:
  1. crates/daemon/tests/real_claude_code.rs — schemas advertised to Claude Code not inspected — AC-005 unproved — record tools/list as given
  2. crates/daemon/tests/real_claude_code.rs — a modification-time check does not show the binary's build — stale evidence possible — build the binary in the test
CAUSE: code-error

ITEM: FEAT-002/WP-011
CHECK: PASS
ROUND: 3: the findings of round 2 and the diff since tree 11347f98
BY: Codex (read-only, high effort)
TREE: 7f3de28e579adcc4102acc269fb4281d661eb7fc, recorded verification reused
RAN: nothing beyond the recorded verification
FINDINGS: none
```
