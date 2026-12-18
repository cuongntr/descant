---
type: research
status: archived
owner: Repository owner
summary: FEAT-002's exit suite on 2026-12-10: every criterion a script drives, with the real agents, all passed.
---

# Exit suite — FEAT-002

Written by `cargo xtask exit` (FEAT-002/WP-016). Run on 2026-12-10 at commit `2f0a132`, tree `2190bc770d1143076f87234f72813b50c341f779`.

Agents: Claude Code `2.1.339 (Claude Code)`, Codex `codex-cli 0.163.0`, pi `1.8.0`.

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

## Criteria

| Criterion | Proved by | Result |
|---|---|---|
| AC-001 | daemon/workers, daemon/restart, store/crash | passed |
| AC-002 | daemon/real_journeys | passed |
| AC-003 | daemon/workers, cli/health, daemon/real_claude_code, daemon/real_codex, daemon/real_pi | passed |
| AC-004 | cli/health, daemon/health, daemon/workers | passed |
| AC-005 | protocol/tools, mcp/serve, daemon/real_claude_code, daemon/real_codex, daemon/real_pi | passed |
| AC-006 | cli/mcp, cli/teams, daemon/real_claude_code, daemon/real_codex, daemon/real_pi | passed |
| AC-007 | daemon/enforcement, cli/teams | passed |
| AC-008 | score/findings, cli/score | passed |
| AC-009 | store/send, daemon/workers | passed |
| AC-010 | daemon/workers | passed |
| AC-011 | daemon/workers | passed |
| AC-012 | daemon/status | passed |
| AC-013 | xtask offline (in verify) | passed |
| AC-014 | cli/teams, daemon/status, tui/draw | passed |
| AC-015 | daemon/status, store/teams, tui/draw | passed |
| AC-016 | cli/teams, cli/daemon, daemon/restart | passed |
| AC-017 | store/upgrade, daemon/upgrade, cli/upgrade | passed |
| AC-018 | cli/daemon, cli/mcp | passed |
| AC-019 | daemon/workers, daemon/real_codex, daemon/real_pi | passed |
| AC-021 | daemon/status | passed |
| AC-022 | daemon/real_journeys | passed |
| AC-023 | daemon/real_journeys, cli/score | passed |
| AC-024 | daemon/real_claude_code, daemon/real_codex, daemon/real_pi | passed |
| AC-025 | daemon/real_claude_code, daemon/real_codex, daemon/real_pi | passed |
| AC-020 | the release workflow's install check, on a tag | recorded below, when run |

## Test targets

With the real agents' settings, all at once.

| Target | Passed | Failed | Ignored |
|---|---|---|---|
| agents/claude_code | 20 | 0 | 0 |
| agents/codex | 32 | 0 | 0 |
| agents/doc-tests | 0 | 0 | 0 |
| agents/hooks | 2 | 0 | 0 |
| agents/pi | 15 | 0 | 0 |
| agents/unit | 8 | 0 | 0 |
| attended/doc-tests | 0 | 0 | 0 |
| attended/unit | 2 | 0 | 0 |
| cli/attended_mcp | 8 | 0 | 0 |
| cli/daemon | 18 | 0 | 0 |
| cli/health | 5 | 0 | 0 |
| cli/hooks | 9 | 0 | 0 |
| cli/mcp | 7 | 0 | 0 |
| cli/real_attended_claude_code | 2 | 0 | 0 |
| cli/score | 2 | 0 | 0 |
| cli/setup | 17 | 0 | 0 |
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
| daemon/real_codex | 6 | 0 | 0 |
| daemon/real_journeys | 4 | 0 | 0 |
| daemon/real_pi | 6 | 0 | 0 |
| daemon/restart | 2 | 0 | 0 |
| daemon/sessions | 13 | 0 | 0 |
| daemon/status | 13 | 0 | 0 |
| daemon/unit | 13 | 0 | 0 |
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

## Tests against the real agents

```
test real_a_person_starts_a_first_team_from_an_attended_claude_code_session has been running for over 60 seconds
test real_a_person_starts_a_first_team_from_an_attended_claude_code_session ... ok
test a_real_worker_answers_the_humans_mail_through_its_tools ... ok
test a_real_worker_lists_descants_tools_and_is_refused_with_the_clis_codes ... ok
test a_real_worker_creates_a_file_only_when_its_role_allows_it ... ok
test a_real_worker_completes_a_turn_and_runs_none_of_the_humans_configuration ... ok
test a_real_worker_asked_for_a_sub_agent_starts_none ... ok
test a_real_codex_worker_asked_for_a_sub_agent_starts_none ... ok
test a_real_codex_and_claude_code_worker_exchange_mail ... ok
test a_real_codex_worker_completes_a_turn_and_runs_none_of_the_humans_configuration ... ok
test a_real_codex_worker_creates_a_file_only_when_its_role_allows_it ... ok
test a_real_codex_worker_is_given_descants_tools_and_refused_with_the_clis_codes has been running for over 60 seconds
test a_real_codex_worker_is_given_descants_tools_and_refused_with_the_clis_codes ... ok
test real_a_copied_score_with_a_reviewer_is_checked_fixed_and_run ... ok
test real_a_council_of_three_agents_deliberates_without_any_work_rule has been running for over 60 seconds
test real_three_agents_exchange_mail_between_every_pair_and_with_the_human has been running for over 60 seconds
test real_a_council_of_three_agents_deliberates_without_any_work_rule ... ok
test real_three_agents_exchange_mail_between_every_pair_and_with_the_human ... ok
test a_real_pi_and_claude_code_worker_exchange_mail ... ok
test a_real_pi_worker_completes_a_turn_and_runs_none_of_the_humans_configuration ... ok
test a_real_pi_worker_creates_a_file_only_when_its_role_allows_it ... ok
test a_real_pi_worker_is_refused_with_the_clis_codes ... ok
test a_real_pi_worker_is_given_descants_tools_and_starts_no_sub_agent ... ok
```

## FEAT-003/WP-015: the release with Claude Code attended sessions

This run is the one FEAT-003/WP-015 asks for on the tree to be released as `v0.0.2`. Its target
`cli/real_attended_claude_code` is FEAT-003/WP-007's journey with a real, interactive Claude
Code session: AC-001, and AC-004 and AC-005 for Claude Code, passed. The Human's own
`~/.claude/settings.json`, `~/.codex/config.toml` and `~/.pi/agent/settings.json` were the same
before and after.

An earlier run that day, at commit `c96a6d2`, failed one test only:
`real_pi/a_real_pi_worker_creates_a_file_only_when_its_role_allows_it`. The pi worker (`openai/gpt-6-luna`,
thinking `low`) often replied without calling its bash tool, for the allowed role as for the
refused one; the same test failed three times in three at `v0.0.1`, so the model's behaviour had
changed, not Descant. The test now asks each worker again, up to five times, until it calls the
tool (commit `2f0a132`), and passed four times in four before this run.

Tag `v0.0.2` at commit `99519ae`, which adds only this record to the tree run above; the release
workflow's run `48360497748` built the three archives, and its install check passed on
`ubuntu-24.04`, `ubuntu-24.04-arm` and `macos-15`. Each read setup's text for Claude Code from
the installed binary, every statement AC-008 requires, with nothing changed, and found none of
the test hooks in it. The release is a draft for the owner to publish; its notes say Codex and pi
sessions are not attended yet.
