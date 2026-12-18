---
type: research
status: archived
owner: Repository owner
summary: The exit suite of FEAT-002 and FEAT-003 on 2026-12-12, the two faults it found, their fixes, and the failed tests run again after them.
---

# Exit suite — FEAT-002 and FEAT-003

Written by `cargo xtask exit` (FEAT-002/WP-016, FEAT-003/WP-014). Run on 2026-12-12 at commit `6b8370a`, tree `7bc267bac34bf47054e8d42834e2826a4816837e`.

Agents: Claude Code `2.1.341 (Claude Code)`, Codex `codex-cli 0.163.0`, pi `1.9.0`.

`cargo xtask verify`, without the real agents: **passed**.

> xtask offline: building the tests

> xtask offline: no network: interfaces ["lo"]; a connection to 1.1.1.1:443 failed: Network is unreachable (os error 101)

> xtask offline: running descant-store tests/crash.rs (AC-001)

> xtask offline: running descant-daemon tests/restart.rs (AC-001, AC-016)

> xtask offline: running descant-daemon tests/workers.rs (AC-001)

> xtask offline: running descant-cli tests/teams.rs (AC-006, AC-007, AC-016)

> xtask offline: running descant-cli tests/mcp.rs (AC-006, AC-018)

> xtask offline: running descant-daemon tests/enforcement.rs (AC-007)

> xtask offline: running descant-cli tests/score.rs (AC-008)

> xtask offline: running descant-score tests/findings.rs (AC-008)

> xtask offline: running descant-store tests/send.rs (AC-009)

> xtask offline: running descant-cli tests/daemon.rs (AC-016, AC-018)

> xtask offline: PASSED with no network: 10 test targets (AC-001, AC-006, AC-007, AC-008, AC-009, AC-016, AC-018)

## Criteria of FEAT-002

| Criterion | Proved by | Result |
|---|---|---|
| FEAT-002/AC-001 | daemon/workers, daemon/restart, store/crash | passed |
| FEAT-002/AC-002 | daemon/real_journeys | passed |
| FEAT-002/AC-003 | daemon/workers, cli/health, daemon/real_claude_code, daemon/real_codex, daemon/real_pi | FAILED |
| FEAT-002/AC-004 | cli/health, daemon/health, daemon/workers | passed |
| FEAT-002/AC-005 | protocol/tools, mcp/serve, daemon/real_claude_code, daemon/real_codex, daemon/real_pi | FAILED |
| FEAT-002/AC-006 | cli/mcp, cli/teams, daemon/real_claude_code, daemon/real_codex, daemon/real_pi | FAILED |
| FEAT-002/AC-007 | daemon/enforcement, cli/teams | passed |
| FEAT-002/AC-008 | score/findings, cli/score | passed |
| FEAT-002/AC-009 | store/send, daemon/workers | passed |
| FEAT-002/AC-010 | daemon/workers | passed |
| FEAT-002/AC-011 | daemon/workers | passed |
| FEAT-002/AC-012 | daemon/status | passed |
| FEAT-002/AC-013 | xtask offline (in verify) | passed |
| FEAT-002/AC-014 | cli/teams, daemon/status, tui/draw | passed |
| FEAT-002/AC-015 | daemon/status, store/teams, tui/draw | passed |
| FEAT-002/AC-016 | cli/teams, cli/daemon, daemon/restart | passed |
| FEAT-002/AC-017 | store/upgrade, daemon/upgrade, cli/upgrade | passed |
| FEAT-002/AC-018 | cli/daemon, cli/mcp | passed |
| FEAT-002/AC-019 | daemon/workers, daemon/real_codex, daemon/real_pi | FAILED |
| FEAT-002/AC-021 | daemon/status | passed |
| FEAT-002/AC-022 | daemon/real_journeys | passed |
| FEAT-002/AC-023 | daemon/real_journeys, cli/score | passed |
| FEAT-002/AC-024 | daemon/real_claude_code, daemon/real_codex, daemon/real_pi | FAILED |
| FEAT-002/AC-025 | daemon/real_claude_code, daemon/real_codex, daemon/real_pi | FAILED |
| FEAT-002/AC-020 | the release workflow's install check, on a tag | recorded beside, when run |

## Criteria of FEAT-003

| Criterion | Proved by | Result |
|---|---|---|
| FEAT-003/AC-001 | cli/real_attended_claude_code | passed |
| FEAT-003/AC-002 | cli/real_attended | FAILED |
| FEAT-003/AC-003 | cli/setup | passed |
| FEAT-003/AC-004 | cli/hooks, cli/real_attended_claude_code, cli/real_attended | FAILED |
| FEAT-003/AC-005 | cli/hooks, cli/real_attended_claude_code, cli/real_attended | FAILED |
| FEAT-003/AC-007 | daemon/sessions, cli/attended_mcp | passed |
| FEAT-003/AC-008 | cli/setup, release | FAILED |
| FEAT-003/AC-009 | cli/hooks, cli/real_attended | FAILED |
| FEAT-003/AC-010 | cli/real_attended | FAILED |
| FEAT-003/AC-011 | cli/health | passed |
| FEAT-003/AC-012 | cli/setup | passed |

## The release on a clean container

`dist build`, then `tools/install-check-container.sh ubuntu:24.04 target/distrib`: **failed**.

```
  × Cross-compilation from x86_64-unknown-linux-gnu to aarch64-apple-darwin is not supported
  help: cross-compiling to macOS is a road paved with sadness — we cowardly refuse to walk it.

```

## After the run

Written by hand on 2026-12-12, after the script's record above.

The run found two faults of its own code, not of Descant's:

- **The release step** ran `dist build --artifacts=local`, which builds every target of
  `dist-workspace.toml`, and `dist` refuses to build macOS from Linux. The step now builds this
  machine's target and the installer (`dist build --artifacts=all --target <host>`). Run by hand
  so, then `sh tools/install-check-container.sh ubuntu:24.04 target/distrib`: **passed**
  (`installed at /home/human/.local/bin/descant`, `descant 0.0.2`, `install check passed`).
  FEAT-003 AC-008 is proved by that and by `cli/setup`.
- **The real attended tests** read the text of mail to the Human through `inbox`, which gives a
  mail only while it is `recorded`. An attended session takes its mail within moments, so the
  texts were empty and four tests never settled (`not settled: 0 open`, every mail
  acknowledged). The tests now read each text from the batch that gave it to the session, in
  the session's transcript, and from `inbox` while it waits.

After both fixes, the tests that had failed were run again, one at a time, with the real
agents:

| Test | Result |
|---|---|
| real_attended/real_an_attended_claude_code_session_exchanges_mail_with_codex_and_pi_workers | passed |
| real_attended/real_an_attended_codex_session_exchanges_mail_is_interrupted_and_runs_without_descant | passed |
| real_attended/real_an_attended_pi_session_exchanges_mail_is_interrupted_and_runs_without_descant | passed |
| real_attended/real_an_attended_session_chairs_a_council_of_three_agents | failed once (the Codex member answered in text and sent nothing, after a five-minute wait on `Selected model is at capacity`), then passed |
| real_attended/real_mail_left_pending_for_the_human_is_taken_by_an_attended_session_turn | passed (run again because the tests' reading of mail changed) |
| real_codex/a_real_codex_worker_completes_a_turn_and_runs_none_of_the_humans_configuration | passed |
| real_codex/a_real_codex_and_claude_code_worker_exchange_mail | FAILED: `mail 1 not acknowledged`; Codex's log shows `Selected model is at capacity` at 16:43 and 16:52, and the worker's turn waits about five minutes on each before it tries again |

So every criterion of FEAT-003 passed with the real agents. Of FEAT-002, AC-003, AC-005, AC-006,
AC-019, AC-024 and AC-025 rest on `daemon/real_codex`, whose
`a_real_codex_and_claude_code_worker_exchange_mail` failed on the day while OpenAI's
`gpt-5.6-luna` was at capacity; it passed in the exit suites of 2026-12-09 and 2026-12-10 and
nothing it covers changed since. Codex's log showed `Selected model is at capacity` at intervals
of a few minutes from 07:00 to 17:00 that day.

## Test targets

With the real agents' settings, all at once.

| Target | Passed | Failed | Ignored |
|---|---|---|---|
| agents/claude_code | 20 | 0 | 0 |
| agents/codex | 32 | 0 | 0 |
| agents/doc-tests | 0 | 0 | 0 |
| agents/hooks | 4 | 0 | 0 |
| agents/pi | 15 | 0 | 0 |
| agents/unit | 8 | 0 | 0 |
| attended/doc-tests | 0 | 0 | 0 |
| attended/unit | 8 | 0 | 0 |
| cli/attended_mcp | 8 | 0 | 0 |
| cli/codex_sessions | 17 | 0 | 0 |
| cli/daemon | 18 | 0 | 0 |
| cli/health | 9 | 0 | 0 |
| cli/hooks | 9 | 0 | 0 |
| cli/mcp | 7 | 0 | 0 |
| cli/real_attended | 1 | 4 | 0 |
| cli/real_attended_claude_code | 2 | 0 | 0 |
| cli/score | 2 | 0 | 0 |
| cli/setup | 33 | 0 | 0 |
| cli/teams | 8 | 0 | 0 |
| cli/unit | 4 | 0 | 0 |
| cli/upgrade | 4 | 0 | 0 |
| cli/waking | 9 | 0 | 0 |
| client/doc-tests | 0 | 0 | 0 |
| client/unit | 0 | 0 | 0 |
| daemon/doc-tests | 0 | 0 | 0 |
| daemon/enforcement | 4 | 0 | 0 |
| daemon/health | 3 | 0 | 0 |
| daemon/real_claude_code | 6 | 0 | 0 |
| daemon/real_codex | 5 | 2 | 0 |
| daemon/real_journeys | 4 | 0 | 0 |
| daemon/real_pi | 6 | 0 | 0 |
| daemon/restart | 2 | 0 | 0 |
| daemon/sessions | 13 | 0 | 0 |
| daemon/status | 13 | 0 | 0 |
| daemon/unit | 15 | 0 | 0 |
| daemon/upgrade | 3 | 0 | 0 |
| daemon/workers | 48 | 0 | 0 |
| domain/compile | 1 | 0 | 0 |
| domain/doc-tests | 0 | 0 | 0 |
| domain/lifecycle | 18 | 0 | 0 |
| domain/properties | 2 | 0 | 0 |
| domain/unit | 27 | 0 | 0 |
| mcp/doc-tests | 0 | 0 | 0 |
| mcp/serve | 6 | 0 | 0 |
| mcp/unit | 0 | 0 | 0 |
| protocol/codex_program | 1 | 0 | 0 |
| protocol/doc-tests | 0 | 0 | 0 |
| protocol/schema | 3 | 0 | 0 |
| protocol/tools | 7 | 0 | 0 |
| protocol/unit | 6 | 0 | 0 |
| protocol/wire | 8 | 0 | 0 |
| score/doc-tests | 0 | 0 | 0 |
| score/findings | 17 | 0 | 0 |
| score/shipped | 2 | 0 | 0 |
| score/unit | 0 | 0 | 0 |
| store/crash | 5 | 0 | 0 |
| store/differential | 2 | 0 | 0 |
| store/doc-tests | 0 | 0 | 0 |
| store/schema | 7 | 0 | 0 |
| store/send | 7 | 0 | 0 |
| store/sessions | 6 | 0 | 0 |
| store/teams | 11 | 0 | 0 |
| store/unit | 0 | 0 | 0 |
| store/upgrade | 8 | 0 | 0 |
| store/write_rule | 3 | 0 | 0 |
| supervisor/doc-tests | 0 | 0 | 0 |
| supervisor/supervise | 14 | 0 | 0 |
| supervisor/unit | 6 | 0 | 0 |
| tui/doc-tests | 0 | 0 | 0 |
| tui/draw | 5 | 0 | 0 |
| tui/unit | 0 | 0 | 0 |
| xtask/check_deps | 3 | 0 | 0 |
| xtask/unit | 18 | 0 | 0 |

## Run once more

A test against a real agent that failed was run once more; the counts above take the second run.

| Test | First run | Second run |
|---|---|---|
| real_attended/real_an_attended_claude_code_session_exchanges_mail_with_codex_and_pi_workers | failed: thread 'real_an_attended_claude_code_session_exchanges_mail_with_codex_and_pi_workers' (2473258) panicked at crates/cli/tests/real_attended.rs:441:17: not settled: 0 open; [ | FAILED |
| real_attended/real_an_attended_codex_session_exchanges_mail_is_interrupted_and_runs_without_descant | failed: thread 'real_an_attended_codex_session_exchanges_mail_is_interrupted_and_runs_without_descant' (2473259) panicked at crates/cli/tests/real_attended.rs:441:17: not settled: 0 open; [ | FAILED |
| real_attended/real_an_attended_session_chairs_a_council_of_three_agents | failed: thread 'real_an_attended_session_chairs_a_council_of_three_agents' (2473261) panicked at crates/cli/tests/real_attended.rs:441:17: not settled: 1 open; [ | FAILED |
| real_attended/real_an_attended_pi_session_exchanges_mail_is_interrupted_and_runs_without_descant | failed: thread 'real_an_attended_pi_session_exchanges_mail_is_interrupted_and_runs_without_descant' (2473260) panicked at crates/cli/tests/real_attended.rs:441:17: not settled: 0 open; [ | FAILED |
| real_codex/a_real_codex_worker_asked_for_a_sub_agent_starts_none | failed: thread 'a_real_codex_worker_asked_for_a_sub_agent_starts_none' (2845800) panicked at crates/daemon/tests/real_codex.rs:169:13: mail 1 not acknowledged: MailRow { recipient: ParticipantId(2), state: Offered(TurnId(1)), redelivered: false }; stops: [] | passed |
| real_codex/a_real_codex_worker_completes_a_turn_and_runs_none_of_the_humans_configuration | failed: thread 'a_real_codex_worker_completes_a_turn_and_runs_none_of_the_humans_configuration' (2845801) panicked at crates/daemon/tests/real_codex.rs:169:13: mail 1 not acknowledged: MailRow { recipient: ParticipantId(2), state: Offered(TurnId(1)), redelivered: false }; stops: [] | FAILED |
| real_codex/a_real_codex_and_claude_code_worker_exchange_mail | failed: thread 'a_real_codex_and_claude_code_worker_exchange_mail' (2845799) panicked at crates/daemon/tests/real_codex.rs:169:13: mail 1 not acknowledged: MailRow { recipient: ParticipantId(2), state: Offered(TurnId(1)), redelivered: false }; stops: [] | FAILED |
| real_codex/a_real_codex_worker_creates_a_file_only_when_its_role_allows_it | failed: thread 'a_real_codex_worker_creates_a_file_only_when_its_role_allows_it' (2845802) panicked at crates/daemon/tests/real_codex.rs:169:13: mail 2 not acknowledged: MailRow { recipient: ParticipantId(2), state: Offered(TurnId(1)), redelivered: false }; stops: [] | passed |
| real_journeys/real_a_council_of_three_agents_deliberates_without_any_work_rule | failed: thread 'real_a_council_of_three_agents_deliberates_without_any_work_rule' (2872813) panicked at crates/daemon/tests/real_journeys.rs:254:17: not settled: 3 open; [ | passed |
| real_journeys/real_three_agents_exchange_mail_between_every_pair_and_with_the_human | failed: thread 'real_three_agents_exchange_mail_between_every_pair_and_with_the_human' (2872814) panicked at crates/daemon/tests/real_journeys.rs:254:17: not settled: 3 open; [ | passed |

## Tests against the real agents

```
test real_an_attended_claude_code_session_exchanges_mail_with_codex_and_pi_workers has been running for over 60 seconds
test real_an_attended_codex_session_exchanges_mail_is_interrupted_and_runs_without_descant has been running for over 60 seconds
test real_an_attended_pi_session_exchanges_mail_is_interrupted_and_runs_without_descant has been running for over 60 seconds
test real_an_attended_session_chairs_a_council_of_three_agents has been running for over 60 seconds
test real_mail_left_pending_for_the_human_is_taken_by_an_attended_session_turn has been running for over 60 seconds
test real_an_attended_claude_code_session_exchanges_mail_with_codex_and_pi_workers ... FAILED
test real_an_attended_codex_session_exchanges_mail_is_interrupted_and_runs_without_descant ... FAILED
test real_an_attended_session_chairs_a_council_of_three_agents ... FAILED
test real_an_attended_pi_session_exchanges_mail_is_interrupted_and_runs_without_descant ... FAILED
test real_mail_left_pending_for_the_human_is_taken_by_an_attended_session_turn ... ok
test real_a_person_starts_a_first_team_from_an_attended_claude_code_session has been running for over 60 seconds
test real_a_person_starts_a_first_team_from_an_attended_claude_code_session ... ok
test a_real_worker_creates_a_file_only_when_its_role_allows_it ... ok
test a_real_worker_completes_a_turn_and_runs_none_of_the_humans_configuration ... ok
test a_real_worker_answers_the_humans_mail_through_its_tools ... ok
test a_real_worker_lists_descants_tools_and_is_refused_with_the_clis_codes ... ok
test a_real_worker_asked_for_a_sub_agent_starts_none ... ok
test a_real_codex_and_claude_code_worker_exchange_mail has been running for over 60 seconds
test a_real_codex_worker_asked_for_a_sub_agent_starts_none has been running for over 60 seconds
test a_real_codex_worker_completes_a_turn_and_runs_none_of_the_humans_configuration has been running for over 60 seconds
test a_real_codex_worker_creates_a_file_only_when_its_role_allows_it has been running for over 60 seconds
test a_real_codex_worker_is_given_descants_tools_and_refused_with_the_clis_codes has been running for over 60 seconds
test a_real_codex_worker_with_setup_applied_passes_its_checks_and_runs_no_hook has been running for over 60 seconds
test a_real_codex_worker_asked_for_a_sub_agent_starts_none ... FAILED
test a_real_codex_worker_completes_a_turn_and_runs_none_of_the_humans_configuration ... FAILED
test a_real_codex_and_claude_code_worker_exchange_mail ... FAILED
test a_real_codex_worker_creates_a_file_only_when_its_role_allows_it ... FAILED
test a_real_codex_worker_with_setup_applied_passes_its_checks_and_runs_no_hook ... ok
test a_real_codex_worker_is_given_descants_tools_and_refused_with_the_clis_codes ... ok
test real_a_copied_score_with_a_reviewer_is_checked_fixed_and_run has been running for over 60 seconds
test real_a_council_of_three_agents_deliberates_without_any_work_rule has been running for over 60 seconds
test real_three_agents_exchange_mail_between_every_pair_and_with_the_human has been running for over 60 seconds
test real_a_council_of_three_agents_deliberates_without_any_work_rule ... FAILED
test real_a_copied_score_with_a_reviewer_is_checked_fixed_and_run ... ok
test real_three_agents_exchange_mail_between_every_pair_and_with_the_human ... FAILED
test a_real_pi_worker_completes_a_turn_and_runs_none_of_the_humans_configuration ... ok
test a_real_pi_and_claude_code_worker_exchange_mail has been running for over 60 seconds
test a_real_pi_worker_creates_a_file_only_when_its_role_allows_it has been running for over 60 seconds
test a_real_pi_worker_is_given_descants_tools_and_starts_no_sub_agent has been running for over 60 seconds
test a_real_pi_worker_is_refused_with_the_clis_codes has been running for over 60 seconds
test a_real_pi_and_claude_code_worker_exchange_mail ... ok
test a_real_pi_worker_is_given_descants_tools_and_starts_no_sub_agent ... ok
test a_real_pi_worker_creates_a_file_only_when_its_role_allows_it ... ok
test a_real_pi_worker_is_refused_with_the_clis_codes ... ok
```
