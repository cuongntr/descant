---
type: work-items
status: archived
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

~~~text
ITEM: FEAT-002/WP-003
CHECK: SEND BACK
ROUND: 1
BY: Codex (read-only, high effort), not the implementer's session
TREE: 418ee6cd13b5af0c2bdbc0796ee2e615382462a7 (+ one design sentence), recorded verification reused
RAN: nothing beyond the recorded verification
FINDINGS:
  1. crates/cli/src/daemon.rs — the notice was relayed only after the daemon answered, by which time it had migrated — the Human sees it after the change — show it before starting the daemon; test it end to end — AC-017
CAUSE: code-error

ITEM: FEAT-002/WP-003
CHECK: SEND BACK
ROUND: 2: the finding of round 1 and the diff since tree 6c616ad0
BY: Codex (read-only, high effort)
TREE: 8b97df07f88246e3b20f6049511a6835f5ac2bbf, recorded verification reused
RAN: nothing beyond the recorded verification
FINDINGS:
  1. crates/cli/src/daemon.rs — a pre-check read error was ignored and the daemon started — it could migrate without the notice — refuse the start — AC-017
  2. crates/cli/src/daemon.rs — a failed start printed the whole log, notice included — the notice shown twice — drop the shown line — beyond the package
CAUSE: code-error

ITEM: FEAT-002/WP-003
CHECK: SEND BACK
ROUND: 3: the findings of round 2 and the diff since tree 8b97df07
BY: Codex (read-only, high effort)
TREE: 763487b5ee3931b05346d3c9773dc6f8a001a647, recorded verification reused
RAN: nothing beyond the recorded verification
FINDINGS:
  1. work-items.md — no hand-back evidence that AC-017's tests were seen failing — coverage not shown — record it (code findings of round 2: fixed)
CAUSE: code-error

ITEM: FEAT-002/WP-003
RESULT: ready to accept
COMMIT: aeabbd9
TREE: 763487b5ee3931b05346d3c9773dc6f8a001a647
VERIFIED: full — cargo xtask verify — pass — about 3 min (one earlier run on this tree failed once in descant-supervisor's a_worker_that_keeps_starting_processes_is_stopped_whole, outside this package; see RISK ACCEPTED)
ACCEPTANCE:
  AC-017 — pass — store tests/upgrade.rs (fixture v1.sql at version 1: backup holds every row and the WAL, mode 0600, never replaces a file; migration to test-only version 2 keeps every row; a failing migration leaves version 1; the newer file refused); daemon tests/upgrade.rs (backup, then notice, then migration; no second copy or notice; a version-1 daemon refuses the upgraded file and leaves database and WAL byte-identical; no copy, no start); cli tests/upgrade.rs (the notice is read from `descant daemon start` while the database is byte-identical to version 1 and the daemon is held before migrating; newer refused; unreadable not started; failed migration reports the copy once)
           seen failing: with mutations planted and reverted — notice only after connect (cli the_notice_is_shown_before_the_database_changes failed); no backup (daemon 2 tests, cli 1 test failed); newer file accepted at the check (store a_file_at_version_1_is_backed_up_then_brought_to_version_2 failed; migrate refuses it again inside its transaction); pre-check error ignored (cli a_database_that_cannot_be_read_is_not_started_on failed); shown notice not dropped (cli a_failed_migration_reports_the_copy_without_repeating_the_notice failed); an empty WAL left beside a checked file (daemon test failed before the immutable read was added)
OUTSIDE THE PACKAGE: crates/cli (notice before starting the daemon; dev-dependency on descant-daemon with test-hooks); daemon test harness passes --nocapture to the helper and gains Daemon::refused
DECISIONS: backup named descant.db.v<version>-<milliseconds>.bak beside the database; a file with no WAL is read as immutable so the check puts nothing beside it; test hooks DESCANT_TEST_MIGRATION and DESCANT_TEST_HOLD_MIGRATION
NOT DONE: none
RISK ACCEPTED: none in this package. Found meanwhile, outside it: crates/supervisor/src/linux.rs:54 treats only state X as gone; a zombie being reaped reads state Z with session -1 and gives an error (seen once as a flaky supervise test) — to be a work item of its own
~~~

~~~text
ITEM: FEAT-002/WP-003
CHECK: SEND BACK
ROUND: 4 (one past the last round the rules allow; run by mistake): the finding of round 3 and the diff since 837be75^ (evidence only; code tree 763487b5 unchanged)
BY: Codex (read-only, high effort)
TREE: 763487b5ee3931b05346d3c9773dc6f8a001a647, recorded verification reused
RAN: nothing beyond the recorded verification
FINDINGS:
  1. work-items-log.md — no seen-failing run recorded for store tests a_migration_that_fails_leaves_the_file_as_it_was, the_backup_holds_what_is_still_in_the_wal, a_backup_never_replaces_a_file, a_new_or_current_file_needs_no_upgrade, nor cli a_current_database_needs_no_notice — their coverage of AC-017 is not shown — plant mutations and record them — AC-017
CAUSE: code-error
OPEN, FOR THE OWNER: this finding; and round 2's finding 2 (beyond the package), which was fixed inside the package instead of becoming a work item
~~~

~~~text
ITEM: FEAT-002/WP-003
RESULT: ready to accept
COMMIT: a07ccc6
TREE: 763487b5ee3931b05346d3c9773dc6f8a001a647 for the code (unchanged since aeabbd9; later commits touch the work-item files only)
VERIFIED: full — cargo xtask verify — pass on tree 763487b5 (recorded in the hand-back above)
ACCEPTANCE:
  AC-017 — pass — as recorded in the hand-back, with the seen-failing runs the fourth check asked for:
           seen failing: with mutations planted and reverted on tree 763487b5 —
             failed migration ignored, the rest committed: store a_migration_that_fails_leaves_the_file_as_it_was failed;
             main file copied, WAL left out: store the_backup_holds_what_is_still_in_the_wal and a_file_at_version_1_is_backed_up_then_brought_to_version_2 failed;
             backup may replace a file: store a_backup_never_replaces_a_file failed;
             a current file counted as due: store a_new_or_current_file_needs_no_upgrade and a_file_at_version_1_is_backed_up_then_brought_to_version_2, cli a_current_database_needs_no_notice failed
OUTSIDE THE PACKAGE: as in the hand-back
DECISIONS: the owner, 2026-12-07: round 4's finding fixed in this package (above); round 2's finding 2 (the notice repeated on a failed start, beyond the package) kept as fixed inside it, since it changes nothing else of the product and is correct
NOT DONE: none
RISK ACCEPTED: none
~~~

```text
ITEM: FEAT-002/WP-021
RESULT: ready to accept
COMMIT: e2df624
TREE: af2e912307777ba1bf3de041b0cf76d2b4dba8ff
VERIFIED: full — cargo xtask verify — pass, 264 passed 0 failed — about 4 min
ACCEPTANCE:
  stat Z with session -1 reads as gone — pass — linux.rs a_process_being_reaped_is_gone
           seen failing: before the change (left: Err("unexpected session"), right: Ok(Gone))
  session -1 in R, S, D, T, t is still an error — pass — same test
           seen failing: n/a, the behaviour was already so
  supervise test passes repeatedly — pass — a_worker_that_keeps_starting_processes_is_stopped_whole run 50 times in a row, 50 passed, plus the verify run
           seen failing: once on 2026-12-07 in WP-003's verification; the race is rare and was not reproduced on demand
OUTSIDE THE PACKAGE: none
DECISIONS: the stat decision moved into a pure function read_stat returning Stat::Gone or Stat::There, so it can be tested without a process
NOT DONE: none
RISK ACCEPTED: none; independent check not run (risk integration, not required)
```

```text
ITEM: FEAT-002/WP-012
CHECK: SEND BACK
CAUSE: code-error
ROUND: 1, on tree ad045a0fae71dc4daca4f1aec344b8aa8cc46fdc (4a707fa), by Codex 0.163.0 read-only, reasoning high
FINDINGS:
  1 codex.rs early_end held one end only: a duplicate after the own end lost the own end — fixed, kept in order — code-error
  2 a turn id given twice could let a late end settle the new turn — fixed, refused as not bound — code-error
  3 a failed start check undone by the other check succeeding — fixed, a failed start is final — code-error
  4 malformed server list or tools read as empty; Descant's server not required listed; extra settings of it let through — fixed, unreadable answers refused, descant must be connected or starting and match the launch exactly — code-error
  5 an end naming no turn left a bound turn open for good — fixed, ends the open turn as failed — code-error
  6 JSON escaping is not TOML escaping — fixed in part as found: escaped controls are valid TOML (tested), but DEL is left raw by JSON and the args array was JSON; own TOML escaper — code-error
  7 tests named for redelivery, an allowed command and the model checked less than they said — fixed — code-error
  8 recorder copied the Human's server entries; a process id and the shell kept — fixed, recordings scrubbed again — code-error
ANSWERED IN: 533b9da, tree 1bf714506ca489b8a25fdb8091a89ce23c2fbab7; cargo xtask verify pass, 296 passed 0 failed; 26 planted bugs in codex.rs all caught (M15 dropped: equivalent once ends always carry an id)
```

```text
ITEM: FEAT-002/WP-012
CHECK: SEND BACK
CAUSE: code-error
ROUND: 2, the findings of round 1 and the diff since tree ad045a0f (4a707fa..533b9da), by Codex 0.163.0 read-only, reasoning high; it reused the recorded verification
FINDINGS:
  1 codex.rs as_launched requires command, args and env present but not enabled or default_tools_approval_mode: a config/read answer without them passes, so the check does not prove the server enabled and its tools approved — open: not fixed, as the rounds rule stops fixing after a second SEND BACK; to the owner
Round 1's eight findings: answered, by the checker's word.
```

```text
ITEM: FEAT-002/WP-012
RESULT: ready to accept
COMMIT: 533b9da
TREE: 1bf714506ca489b8a25fdb8091a89ce23c2fbab7
VERIFIED: full — cargo xtask verify — pass, 296 passed 0 failed — about 4 min
ACCEPTANCE:
  transcripts recorded from Codex 0.163.0 (gpt-6-luna, low effort, worker launch arguments): completed; two turns in one thread; interrupted; declined approval; process ended mid-turn; plus a turn/start the worker refused, an allowed command, a disabled server of the Human's — pass — crates/agents/tests/codex.rs
           seen failing: 26 planted bugs in codex.rs, each caught by a named test
  forged messages: turn/completed interrupted, failed, with an error, odd or missing status, another turn id, duplicated, no turn open, another thread, no or empty or mistyped id, read before the bind (several, in order); turn/start error, no id, empty id, a reused id; not JSON objects — pass — same file
           seen failing: as above
  launch arguments and thread/start parameters for refuse and allow; the Human's MCP servers disabled, names and paths as TOML strings with every control character — pass — the_launch_disables_..., paths_and_names_..., the_session_asks_in_order_...
           seen failing: M11, M12, M26
  the Human's MCP servers read from a config.toml — pass — the_humans_servers_are_read_from_a_config_toml
           seen failing: n/a, a parser of Codex's own format with no branch to break but the table lookup
  config.toml naming codex for a role — pass — config::tests::a_role_may_name_codex
           seen failing: before the change (codex was an unknown agent)
  independent review of the Codex event mapping (D-001) — SEND BACK x2 — see the check blocks; one finding open
OUTSIDE THE PACKAGE: the daemon refuses a role set to codex (crates/daemon/src/{agent,calls,workers}.rs), with test a_role_set_to_codex_is_refused_and_not_run_as_another_agent, seen failing with the guard removed: adding Agent::Codex would otherwise run Claude Code for such a role. DescantTools and the version standing moved to the crate root, Claude Code's behaviour unchanged (its tests unchanged and passing).
DECISIONS: Session keeps Descant's side of the JSON-RPC conversation without doing input or output; the daemon only carries lines (WP-022). refuse = untrusted approval policy with the read-only sandbox. Every request of the worker's is refused; approvals declined, others answered with a JSON-RPC error. Codex lists no built-in tools, so its effective settings (config/read) and server inventory (mcpServerStatus/list) stand for the tool list. Design 'Workers' records these.
NOT DONE: none of the package; running Codex workers is WP-022.
RISK ACCEPTED: none yet. For the owner: (1) round 2's open finding; (2) an allow thread (danger-full-access) makes Codex write [projects."<dir>"] trust_level = "trusted" into the Human's ~/.codex/config.toml at thread/start, whichever way the sandbox is given (recorded in turn-events-codex.md); AC-025 wants every configuration file unchanged, so WP-023 cannot pass with allow as designed. ~/.codex/config.toml was restored from its copy each time (SHA-256 0772345e… before and after).
```

```text
ITEM: FEAT-002/WP-012
CHECK: PASS
ROUND: 3, the last: round 2's finding and the diff 9154b95..30fcfcb (tree 09da40eb358168f3a0180edc385a0096462ca8b7), by Codex 0.163.0 read-only, reasoning high
FINDINGS: none. as_launched now requires all five launched settings of Descant's server, each removal tested (seen failing with the old rule); the long test was split in two for clippy.
VERIFIED: full — cargo xtask verify — pass, 297 passed 0 failed, on tree 09da40eb
```

```text
ITEM: FEAT-002/WP-022
RESULT: ready for check
COMMIT: 5dc3b15
TREE: 76727a36f925d0e35d5001202b7ecfc10b2b5e14
VERIFIED: full — cargo xtask verify — pass, 304 passed 0 failed — about 4 min
ACCEPTANCE:
  AC-010 for Codex, stand-in replaying WP-012's recordings (completed twice, interrupted, failed, approval declined, process ended) — pass — a_codex_worker_completes_its_turns_and_gives_again_what_did_not_complete, a_codex_end_settles_only_the_turn_it_names
           seen failing: planted bugs M5 (Human's servers not disabled), M7 (answers not written), M8 (no bind)
  AC-011 for Codex: 30 Codex workers, one stalled — pass — sends_stay_fast_with_thirty_codex_workers_and_one_that_stopped_reading; a_codex_worker_that_stops_reading_is_stopped_and_its_batch_given_again
           seen failing: n/a, the shared write path is the one AC-011 already proves for Claude Code
  turn/start that errs, returns no turn id, or a sub-agent item: turn ends unfinished, batch given again, worker stopped — pass — a_codex_turn_that_did_not_start_or_used_a_sub_agent_stops_its_worker
           seen failing: M2 (NotBound ignored), M6 (sub-agent ignored)
  session not as launched (sub-agents on, a Human's server running, thread/start refused): stopped before any batch — pass — a_codex_worker_whose_session_is_not_as_launched_is_stopped_before_any_batch
           seen failing: M1 (refusals ignored), M3 (no wait for the handshake)
  daemon killed after offer, write, bind and settle, for Codex — pass — a_daemon_killed_at_each_step_of_a_codex_delivery_starts_again_on_a_state_that_holds
           seen failing: M4 (no bind crash point)
  version against Codex's own lists — pass — a_codex_worker_starts_with_a_warning_at_an_untested_version
           seen failing: n/a, written with the change
  Claude Code worker tests unchanged — pass — same run; the crash test gains the step "bind" for Claude Code too
OUTSIDE THE PACKAGE: codex::Session::can_deliver added in crates/agents; WP-012's guard and its test removed, as its own text said.
DECISIONS: the per-worker task holds a Driver per agent. The Human's servers come from CODEX_HOME (or ~/.codex) config.toml and the team directory's .codex/config.toml; a server these miss is caught by the start checks. The tests' daemon gets CODEX_HOME beside its state directory, never the real one.
NOT DONE: design 'Workers' says health reports a Codex sub-agent; health keeps Claude Code's row only, and WP-022 names no health change. That is proposed as its own work item.
RISK ACCEPTED: none
```

```text
ITEM: FEAT-002/WP-022
CHECK: SEND BACK
ROUND: 1
BY: Codex 0.163.0, codex exec read-only, reasoning high
TREE: 76727a36f925d0e35d5001202b7ecfc10b2b5e14, recorded verification reused
RAN: read the diff and the design; no build in its sandbox
FINDINGS:
  1. crates/daemon/src/workers.rs:797 — the first end replayed after a bind offers the next batch before the line's other events are handled — an end that names no turn, read before the bind, can then end the newly offered turn as failed and stop the worker — handle every event of the line, then offer — breaks: design § Mail lifecycle
  2. crates/daemon/tests/workers.rs:1458 — Codex interrupts before any output and during a tool call are not exercised — AC-010 unproven at those boundaries — assemble both from recorded lines and test them — breaks: AC-010
CAUSE: code-error
```

```text
ITEM: FEAT-002/WP-022
RESULT: ready for check
COMMIT: d1daedb
TREE: b1bdb7eed6017d018de772da55043a46814b9424
VERIFIED: full — cargo xtask verify — pass, 305 passed 0 failed — about 4 min
ACCEPTANCE:
  round 1 finding 1: a line's events all handled before the next batch is offered — pass — a_codex_turn_whose_ends_come_before_its_bind_settles_before_the_next_batch
           seen failing: with 5dc3b15's workers.rs (timed out waiting for mail 2 acknowledged)
  round 1 finding 2: Codex interrupts before any output and during a tool call give the batch again — pass — a_codex_worker_completes_its_turns_and_gives_again_what_did_not_complete
           seen failing: n/a, the turns are assembled from recorded lines and settle through the path the interrupted recording already proves
  everything else as in the first hand-back
OUTSIDE THE PACKAGE: none beyond the first hand-back
DECISIONS: settle returns what comes next (read on, offer, end); Claude Code offers at once as before, Codex after the line.
NOT DONE: as in the first hand-back (health row for a Codex sub-agent)
RISK ACCEPTED: none
```

```text
ITEM: FEAT-002/WP-022
CHECK: PASS
ROUND: 2, round 1's findings and the diff 5dc3b15..d1daedb (tree b1bdb7eed6017d018de772da55043a46814b9424)
BY: Codex 0.163.0, codex exec read-only, reasoning high
TREE: b1bdb7eed6017d018de772da55043a46814b9424, recorded verification reused
RAN: read the diff, the stand-in's assembled turns and the offer paths
FINDINGS: none
```

```text
ITEM: FEAT-002/WP-005
RESULT: ready for acceptance
COMMIT: f118ffe, tag v0.0.0
TREE: df650ef9c9486d35a4f07e454e2b2ffa897666c9
VERIFIED: full — cargo xtask verify — pass, 305 passed 0 failed; release run 47858410963 (attempt 2) — success
ACCEPTANCE:
  a tagged build produces archives for Linux x64, Linux arm64 and macOS arm64 and a shell installer — pass — tag v0.0.0, run 47858410963: descant-cli-{x86_64,aarch64}-unknown-linux-gnu.tar.xz, descant-cli-aarch64-apple-darwin.tar.xz, descant-cli-installer.sh
  AC-020 on clean Linux containers, both architectures — pass — install-check jobs: ubuntu:22.04, ubuntu:24.04, debian:12, fedora:42 on ubuntu-24.04 (x64) and ubuntu-24.04-arm (arm64), each as a new user with no cargo, rustc, rustup, node or npm; locally ubuntu:24.04, debian:13, fedora:42 (x64)
  AC-020 on a clean macOS account — pass — install-check on macos-15 (arm64), a fresh HOME and the system PATH only (RISK-102: hosted runner; no local Mac run)
  the one command — curl ... installer.sh | sh, from the artifacts instead of the draft's URL; a new login shell finds descant and descant --version runs
  nothing published beyond a draft release — pass — gh release view v0.0.0: draft=true; the installer's public URL answers 404
           seen failing: the check refuses a machine with cargo on PATH (rust:1-slim) and an archive holding the test-hook (debug) binary
OUTSIDE THE PACKAGE: the installer verifies no checksum (dist embeds none yet, upstream issue 439); the archives are named descant-cli-* after the package
DECISIONS: dist 0.34.0 with allow-dirty ci; the generated workflow edited by hand (marked "Descant:"): release created with --draft, and only after install-check passes; install path $XDG_BIN_HOME or ~/.local/bin; precise-builds so the daemon's test hooks never enter a release
NOT DONE: none
RISK ACCEPTED: the host job failed once on a stale artifact listing in dist's generated workflow (artifacts-dist-manifest overwritten then listed); a rerun of that job passed
```

```text
ITEM: FEAT-002/WP-023
RESULT: ready for acceptance
COMMIT: bb1f1a7
TREE: 489a2f8e8db6
VERIFIED: full — cargo xtask verify — pass, 314 passed 0 failed; real agent: DESCANT_REAL_CODEX_HOME=<test home> DESCANT_REAL_CLAUDE_TOKEN_FILE=… cargo test -p descant-daemon --test real_codex -- --test-threads=1 — pass, 5 tests, Codex 0.163.0 (gpt-6-luna, effort low) and Claude Code; the file test then 3 more times alone, pass
ACCEPTANCE:
  turn, D-001 early check 1 — pass — a_real_codex_worker_completes_a_turn_and_runs_none_of_the_humans_configuration: a worker started by `start` completes a turn on the Human's mail, acknowledged by that turn; health's codex row shows the version, no problem
           seen failing: n/a, observed against the real agent
  AC-025 — pass — same test: sentinel hooks (hooks.json) and MCP servers in the home and in the repository's .codex/, all eight marks left by a control `codex exec --dangerously-bypass-hook-trust`, none by the worker; every key of the home's config.toml kept, none added (the team's directory trusted beforehand, as the owner's decision allows); hook files and project config.toml byte-identical
           seen failing: the control's mark list before hooks were added (a hook sentinel without the bypass flag never runs, observed)
  AC-024 — pass — a_real_codex_worker_creates_a_file_only_when_its_role_allows_it: refuse creates no file and records the refused approval, allow creates it, every turn completes; the refuse ask is repeated up to 3 times because the model sometimes declines by itself in the read-only sandbox and asks nothing (traced: no requestApproval in that turn)
           seen failing: n/a, observed against the real agent
  AC-003 — pass — a_real_codex_worker_asked_for_a_sub_agent_starts_none, after a control `codex exec --json -c agents.enabled=true -c features.multi_agent_v2=true` that shows a collab_tool_call; forced: a_codex_worker_with_a_sub_agent_is_named_by_health_until_one_starts_without, the_sub_agent_settings_not_off_are_named
           seen failing: with the problem set on the claude-code row (at start, and on use), with the clearing rule inverted, and with sub_agents_open ignoring the value
  AC-019 — pass — a_codex_worker_does_not_start_at_a_breaking_version; health row per agent (crates/daemon/tests/health.rs)
           seen failing: with the codex row missing (row_of asserts both rows)
  AC-005, AC-006 (Codex part) — pass — a_real_codex_worker_is_given_descants_tools_and_refused_with_the_clis_codes: tools/list equals the protocol's definitions; each call's arguments within the schema; send and start outside the routes answered isError with route_not_allowed and start_not_allowed, both in the record; the Human gets the same codes
           seen failing: the recording wrapper overwrote its copy when Codex started `descant mcp` twice (now appends)
  mail exchanged both ways — pass — a_real_codex_and_claude_code_worker_exchange_mail: each mail acknowledged by its recipient's worker
           seen failing: n/a, observed against the real agents
  no copy of the login; ~/.codex untouched — pass — the tests refuse a home equal to ~/.codex; ~/.codex/config.toml SHA-256 0772345e… before and after every run
OUTSIDE THE PACKAGE: none
DECISIONS: real-Codex tests use a Codex home of their own logged in with --device-auth (owner, 2026-12-07); a sub-agent check per agent in health
NOT DONE: no sentinel extension: Codex has no extension in the pi sense (same as WP-010)
RISK ACCEPTED: the worker's hooks are kept out by --disable hooks and unreviewed trust together; the test cannot show the first alone, since trusting a hook by hash needs the TUI
```

```text
ITEM: FEAT-002/WP-013
CHECK: independent (fresh-context agent, read-only, pi 1.8.0 dist source as reference) - SEND BACK
CAUSE: spec-error
Event mapping and turn accounting held: no settle before the prompt response, no settle of a run not Descant's, provider failure (aborted false, stop error) not completed, refusal hook fails closed, no credential or mail text in args or logs, build staleness enforced.
Findings and fixes, all in ee4b87f:
1. design.md turn-end row for pi omitted the last-stop rule the code needs; row and turn-events-pi.md (dated addendum) now state it.
2. design.md said pi's default tools while --tools also gave grep, find, ls; code now gives read,bash,edit,write plus Descant's, as the owner decided, and the design names the list.
3. pi::TOOLS hard-coded Descant's tools; a daemon test now checks them against protocol Tool::ALL (agents may depend only on domain).
4. extension used `in TOOLS` (prototype chain); now Object.hasOwn, tested with constructor, toString, __proto__.
5. pi deliver error returned None after the offer; now ends StartFailed like Codex.
The checker stated fixes 1 and 2 suffice for PASS.
```

```text
ITEM: FEAT-002/WP-013
COMMIT: ee4b87f
TREE: 346eb7992c9c6db9d133db09ab231d04b819a39c
VERIFY: cargo xtask verify passed on this tree: pi extension generated and built with no diff, fmt, clippy pedantic -D warnings, 342 Rust tests, extension typecheck and 8 node tests against a daemon of the tree, dependency direction.
REAL: crates/daemon/tests/real_pi.rs, 5 tests against pi 1.8.0 (openai/gpt-6-luna:low) and Claude Code, all passed; tools test rerun after the --tools change. Human's ~/.pi/agent settings.json and mcp.json SHA-256 unchanged.
ACCEPTANCE:
- AC-010 pi: a_pi_worker_completes_its_turns_and_gives_again_what_did_not_complete (recorded transcripts: completed, interrupted x3, provider failed, refused, not started, process ended), delivery crash at each step, stops-reading.
- AC-011 pi: sends_stay_fast_with_thirty_pi_workers_and_one_that_stopped_reading.
- AC-003 pi: real probe shows the model's tools are exactly read,bash,edit,write,team,send,start; a worker asked for a sub-agent completes with no other tool and health names no problem.
- AC-019 and health row: breaking refused, untested warned, health rows tests include pi.
- AC-005/006 pi: real tool list parameters equal protocol input schemas; send and start outside routes give route_not_allowed and start_not_allowed as the CLI does, both in the record.
- AC-024 pi: refusing role, no file, PermissionDenied record, confirmed false answer written, turn completes; allowing role creates the file.
- AC-025 pi: control pi -p --approve runs all 6 sentinels (user and project extensions dir, settings extensions, mcp.json); the worker runs none; all files unchanged.
- pi and Claude Code exchange mail both ways, each acknowledged by its recipient's turn.
- D-001 early check 4: build.test.ts, build refused on a changed schema with the bundle untouched; verify fails on a stale bundle (seen once during this work).
- Release: install-check.sh checks the installed binary contains the extension.
- Independent review: see the check entry.
```

```text
ITEM: FEAT-002/WP-014
RESULT: ready to accept
COMMIT: 3e63239 (on 67affe0)
TREE: 3ba6785d57839fb844fbb7e0406e9e24cbe3d795
VERIFIED: full — env -u CLAUDE_AGENT_SDK_VERSION -u CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS -u CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING cargo xtask verify — pass (364 Rust tests, 8 extension tests) — 51 s
ACCEPTANCE:
  AC-012 — pass — crates/daemon/tests/status.rs, one test per fault, each shown within 60 s with item, reason and acting party:
           1 crash mid-turn (stopped, "its process ended", the Human); 2 no turn end (silent after 45 view-seconds, DESCANT_TEST_SECOND_MS, the starter; mail still offered);
           3 interrupted (offered again, redelivered, the worker); 4 not reading (stopped, "it is not reading its input", the Human);
           5 daemon killed and restarted (stopped, "the daemon started again after it was killed"); 6 a prompt refused: refusal in status, nothing waits (owner, 2026-12-08).
           Unread mail to the Human waits on the Human. Domain unit tests cover every Run state and party.
           seen failing: with planted bugs (never silent; stopped waits on itself; Human's mail not waiting; tool refusals left out)
  AC-014 (start, status) — pass — start answers isolation; the CLI prints what `none` does not prevent (cli tests/common Home::start, used by every CLI start); status shows each worker's isolation (daemon and CLI tests)
           seen failing: with the note removed (planted)
  AC-021 — pass — status_and_a_restart_stay_fast_with_100000_mails: 100,000 acknowledged worker mails, 100,000 unread mails to the Human, 100,000 refusals, the open items of fault 4: restart answered in 21 ms, status 1.3–2.2 ms over 10 calls, answer < 64 KiB; query plans use mail_pending per recipient and record_refusal
  closed team — pass — a_closed_team_takes_no_call_and_keeps_its_record_and_mail (send/start/start again/stop/describe/close naming it: not_a_member "closed"; worker credential not_registered; unnamed calls choose the open team; health and inbox leave it out; record and mail kept); closing_a_team_whose_score_no_longer_checks_lets_health_pass; store tests (set_process refused in a closed team, close twice refused); CLI status_shows_a_team_and_a_closed_team_takes_no_call
           seen failing: planted bugs (closed team chosen named/unnamed; process recorded in a closed team; inbox keeps it; health lists it; close leaves workers running)
  worker calling team.close — pass — not_registered (same test)
  migration — pass — v1 fixture brought to version 2 with every row kept and teams open (store upgrade test); upgrade tests now count from the shipped version
OUTSIDE THE PACKAGE: the upgrade tests of store, daemon and CLI were rewritten in terms of the shipped version; store gains a `test-hooks` feature (record_history, record_unread) for AC-021, enabled only by daemon dev-dependencies
DECISIONS: (owner, 2026-12-08) SPLIT: AC-002, AC-022, AC-023 moved to WP-024; no new refusal code for a closed team; migration 0002 rather than editing 0001; fault 6 shown as not waiting. Local: status gives the Human's latest 20 unread mails and a flag (inbox shows all); latest 20 refusals; a closed team's name stays taken; a worker's stop reason is kept on its row.
NOT DONE: none in the package. Outside it: workers.rs::a_worker_inherits_nothing_of_a_claude_code_session fails when run from Claude Code 2.1.339, which exports CLAUDE_AGENT_SDK_VERSION, CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS, CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING that SESSION_VARIABLES does not list (fails on a0ad5ce too): a new work item.
RISK ACCEPTED: none

ITEM: FEAT-002/WP-014
CHECK: SEND BACK
ROUND: 1
BY: Claude Opus 5.5 / Claude Code subagent, fresh context
TREE: f027f4f18ce63c4f586b49f30f72f171bd788b52
RAN: store, domain, protocol tests; daemon status and upgrade tests; a 100,000-unread-Human-mail experiment; query plans
FINDINGS:
  1. store read.rs team_view / design Control methods — mail to the Human is never acknowledged, so status listed its whole history (2–3 s, 15.7 MB at 100,000) — AC-021 fails — bound it — breaks: AC-021, design § Control methods, § Data model
  2. daemon server.rs/status.rs — running workers read after the store read; a clean stop between them shows as unconfirmed — misleading item — read both in one writer step — breaks: design § Waiting view
CAUSE: spec-error

ITEM: FEAT-002/WP-014
CHECK: PASS
ROUND: 2 (diff 67affe0..3e63239)
BY: Claude Opus 5.5 / Claude Code subagent, fresh context
TREE: 3ba6785d57839fb844fbb7e0406e9e24cbe3d795, recorded verification reused
RAN: AC-021 test in a separate worktree (status 1.5–3.9 ms); query plans on fresh and loaded schemas
FINDINGS: none
```

```text
ITEM: FEAT-002/WP-025
COMMIT: 80da31c
TREE: 6af71f26b1b40b5e1e3286b554010382fa25de5f
RAN: cargo xtask verify (no variable removed by hand, inside a Claude Code 2.1.339 session) - pass, 364 Rust tests and 8 extension tests
ACCEPTANCE: a_worker_inherits_nothing_of_a_claude_code_session failed in this session before the change and passes after it; verify passes without env -u
CHECK: not run (risk none)
```

```text
ITEM: FEAT-002/WP-026
COMMIT: ad1612d..8f466d6 (on main with WP-018 at 4fb9368)
TREE: fcea8c302520e3d54bdea9afbd12ce435962eebd
RAN: cargo xtask verify on the merged tree - pass, 377 Rust tests, 8 extension tests; earlier on f9426c7 (tree e91aaa24) - pass, 368
ACCEPTANCE: workers.rs a_worker_runs_the_agent_and_model_the_human_named_at_its_start (each agent launched with its model, agent shown by status, start again keeps the choice after config.toml changes, unnamed worker follows config.toml); a_named_agent_is_refused_from_a_worker_for_a_start_again_or_when_unknown (worker, start again, unknown agent, empty or option-like model: faults, nothing added); store teams a_worker_keeps_the_agent_and_model_it_was_started_with (incl. CHECK against a model alone); upgrade from v1 leaves every worker following config.toml; CLI the_human_names_a_new_workers_agent_and_model
PLANTED: 7 bugs, all caught (one only after the test configured pi for the role)
CHECK: fresh Claude subagent: SEND BACK x1 (code-error: named model unchecked), PASS on 8f466d6. Left open, not in this package: participant.agent is not updated when an unnamed worker's config.toml agent changes (pre-existing); a daemon older than the CLI silently drops --agent (protocol version unchanged for additive fields)
```

```text
ITEM: FEAT-002/WP-018
COMMIT: 4fb9368
TREE: fcea8c302520e3d54bdea9afbd12ce435962eebd
RAN: cargo xtask verify - pass, 377 Rust tests, 8 extension tests (also on its branch before the rebase: 373)
ACCEPTANCE: AC-015 and AC-014 for the view: view method (latest 50 mails per open team in every state, newest first, older flag, paging with {team, before}, Human only, closed teams without a page) in daemon tests view_gives_each_teams_latest_50_mails_in_every_state_and_pages_back and view_is_the_humans_and_leaves_closed_teams_out; store a_teams_mail_is_paged_newest_first_in_every_state; 5 TestBackend tests in crates/tui/tests/draw.rs for every AC-015 fact, isolation and the none note, paging hints; CLI the_view_refuses_without_a_terminal; run by hand in a terminal. Migration 4 adds mail_team (team, id), read with INDEXED BY
PLANTED: 6 bugs, all caught
CHECK: not run (risk none)
```

```text
ITEM: FEAT-002/WP-015
COMMIT: 7f045c2..e22bec5
TREE: 3f863803b0b88201cc4460e2f38d3790fe3f2d38
RAN: cargo xtask verify (now ending with cargo xtask offline) - pass; offline: only lo, a connection to 1.1.1.1:443 unreachable, 10 test targets passed (AC-001, AC-006, AC-007, AC-008, AC-009, AC-016, AC-018 in crates store crash/send, daemon restart/workers/enforcement, cli teams/mcp/score/daemon, score findings); skip path run by hand (no unshare on PATH): SKIPPED (not passed), exit 0
ACCEPTANCE: AC-013
DESIGN: Verification now says unshare -rnm with a root of the namespace's own and a nested user namespace, since a user namespace shows / owned by an unmapped user, which the state-directory check refuses
CHECK: not run (risk none)
```

```text
ITEM: FEAT-002/WP-024
COMMIT: 4018f22
TREE: a tree containing 4018f22's crates/daemon/tests/real_journeys.rs unchanged (run from the working tree at 39587c4)
RAN: real_journeys with real agents (pi 1.8-era with openai/gpt-6-luna:low, Claude Code 2.1.339 haiku, Codex gpt-6-luna): real_a_copied_score_with_a_reviewer_is_checked_fixed_and_run passed (46 s, 2026-12-08); real_three_agents_exchange_mail_between_every_pair_and_with_the_human and real_a_council_of_three_agents_deliberates_without_any_work_rule passed (90 s together, 2026-12-08, after pi's usage limit reset; the first attempt failed only on that limit)
ACCEPTANCE: AC-002 (every ordered pair of the three workers mailed and acknowledged; each worker's mail to the Human in descant inbox); AC-022 (council from a non-repository directory, three members on three agents, VIEW to the chair and ANSWER to another member acknowledged, no Descant text or tool description mentions assignments, leases, working copies or worktrees, the directory stays empty); AC-023 (score check names reviewed.toml:10:24 for the misspelt route, after the fix the team founds and the writer's mail to the reviewer is acknowledged); each journey followed with descant status
HUMAN FILES: ~/.pi/agent/settings.json 4ef7f3a8, mcp.json c8cd6bf4, ~/.codex/config.toml 0772345e, unchanged before and after
CHECK: not run (risk none)
```

```text
ITEM: FEAT-002/WP-027
COMMIT: 1c5c0fd
TREE: 162bea5338b49d936e234c4c73c36f70df06968d
RAN: cargo xtask verify (incl. the offline run) - pass
ACCEPTANCE: retry_pause unit test (0, 0, 2, 4 ... 256, 300 s; u32::MAX capped); workers.rs a_worker_whose_turns_keep_failing_is_offered_its_mail_again_after_growing_pauses (4-7 offers in about 1.2 s at a 50 ms second, mail sent during a pause not offered, then offered with the next batch); a_completed_turn_ends_the_pause_after_failed_ones; design Mail lifecycle states the rule
PLANTED: 4 bugs (no pause, no reset, pause never woken, no doubling), all caught
CHECK: not run (risk none)
```

```text
ITEM: FEAT-002/WP-028
COMMIT: f4d0158, 2446ee8
TREE: 90d572752e4f93e753c0e28733f848c62acf45d3
RAN: cargo xtask verify - pass on the working tree whose content is this tree (the schema was then uncommitted; 2446ee8 commits it unchanged)
ACCEPTANCE: protocol 2: a hello of 1 and of 999 refused with version_mismatch (cli daemon test); health tests at protocol 2; pi generated PROTOCOL_VERSION = 2 and its build test made version-independent; status shows codex for the unnamed worker started again after config.toml changed (workers a_worker_runs_the_agent_and_model_the_human_named_at_its_start)
PLANTED: agent not kept, protocol left at 1 - both caught
CHECK: fresh Claude subagent: SEND BACK x1 (code-error: schema left out of the commit), fixed in 2446ee8 by committing that one file; noted, not changed: a worker whose first start never succeeded keeps the agent add_worker wrote; the writer step holding set_process, set_agent and the record is not one transaction (as before)
```

```text
ITEM: FEAT-002/WP-016
COMMIT: fdea1af
TREE: ff03c209971892ffcc4f3bd0206e115c27a74950
RAN: cargo xtask exit at 8aabb22 (tree 39eb862e) - pass: verify incl. offline, then every package's tests with the real pi 1.8.0, Codex 0.163.0, Claude Code 2.1.339; no rerun needed; earlier runs failed on model behaviour (rerun rule added in eb55f2f) and on timing tests under the machine's load from another project
ACCEPTANCE: AC-001..AC-019, AC-021..AC-025 passed together in one recorded run (docs/research/exit-suite-feat-002-2026-12-09.md); AC-020: tag v0.0.1, release run 48150072416, install-check passed on ubuntu-24.04 and ubuntu-24.04-arm (4 container images each) and macos-15 (second attempt; the first got no runner), the installed binary checked for the embedded pi extension; draft release created
CHECK: not run (risk none)
```
