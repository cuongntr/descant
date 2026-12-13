---
type: research
status: active
owner: Repository owner
summary: The exit suite of FEAT-002, FEAT-003 and FEAT-004 on 2026-12-14: every criterion a script drives, with the real agents, failures found.
---

# Exit suite — FEAT-002, FEAT-003 and FEAT-004

Written by `cargo xtask exit` (FEAT-002/WP-016, FEAT-003/WP-014, FEAT-004/WP-017). Run on 2026-12-14 at commit `e2a98ec`, tree `0787ba38ada4b2b34b8deb6a5c859438aee40774`.

Agents: Claude Code `2.1.346 (Claude Code)`, Codex `codex-cli 0.163.0`, pi `1.9.0`.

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

> xtask offline: running descant-daemon tests/journeys.rs (FEAT-004/AC-015)

> xtask offline: PASSED with no network: 11 test targets (AC-001, AC-006, AC-007, AC-008, AC-009, AC-016, AC-018, FEAT-004/AC-015)

## Criteria of FEAT-002

| Criterion | Proved by | Result |
|---|---|---|
| FEAT-002/AC-001 | daemon/workers, daemon/restart, store/crash | passed |
| FEAT-002/AC-002 | daemon/real_journeys | FAILED |
| FEAT-002/AC-003 | daemon/workers, cli/health, daemon/real_claude_code, daemon/real_codex, daemon/real_pi | passed |
| FEAT-002/AC-004 | cli/health, daemon/health, daemon/workers | passed |
| FEAT-002/AC-005 | protocol/tools, mcp/serve, daemon/real_claude_code, daemon/real_codex, daemon/real_pi | passed |
| FEAT-002/AC-006 | cli/mcp, cli/teams, daemon/real_claude_code, daemon/real_codex, daemon/real_pi | passed |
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
| FEAT-002/AC-019 | daemon/workers, daemon/real_codex, daemon/real_pi | passed |
| FEAT-002/AC-021 | daemon/status | passed |
| FEAT-002/AC-022 | daemon/real_journeys | FAILED |
| FEAT-002/AC-023 | daemon/real_journeys, cli/score | FAILED |
| FEAT-002/AC-024 | daemon/real_claude_code, daemon/real_codex, daemon/real_pi | passed |
| FEAT-002/AC-025 | daemon/real_claude_code, daemon/real_codex, daemon/real_pi | passed |
| FEAT-002/AC-020 | the release workflow's install check, on a tag | recorded beside, when run |

## Criteria of FEAT-003

| Criterion | Proved by | Result |
|---|---|---|
| FEAT-003/AC-001 | cli/real_attended_claude_code | passed |
| FEAT-003/AC-002 | cli/real_attended | passed |
| FEAT-003/AC-003 | cli/setup | passed |
| FEAT-003/AC-004 | cli/hooks, cli/real_attended_claude_code, cli/real_attended | passed |
| FEAT-003/AC-005 | cli/hooks, cli/real_attended_claude_code, cli/real_attended | passed |
| FEAT-003/AC-007 | daemon/sessions, cli/attended_mcp | passed |
| FEAT-003/AC-008 | cli/setup, release | passed |
| FEAT-003/AC-009 | cli/hooks, cli/real_attended | passed |
| FEAT-003/AC-010 | cli/real_attended | passed |
| FEAT-003/AC-011 | cli/health | passed |
| FEAT-003/AC-012 | cli/setup | passed |

## Criteria of FEAT-004

| Criterion | Proved by | Result |
|---|---|---|
| FEAT-004/AC-001 | score/findings, daemon/work, protocol/tools, cli/attended_mcp, daemon/sessions | passed |
| FEAT-004/AC-002 | domain/assignment, daemon/work, cli/work | passed |
| FEAT-004/AC-003 | store/work, daemon/work, daemon/verification | passed |
| FEAT-004/AC-004 | daemon/work | passed |
| FEAT-004/AC-005 | daemon/verification, cli/work | passed |
| FEAT-004/AC-006 | daemon/work | passed |
| FEAT-004/AC-007 | daemon/verification | passed |
| FEAT-004/AC-008 | daemon/work | passed |
| FEAT-004/AC-009 | daemon/work, daemon/real_journeys | FAILED |
| FEAT-004/AC-010 | cli/work, cli/setup, cli/unit, tui/draw | passed |
| FEAT-004/AC-011 | daemon/work | passed |
| FEAT-004/AC-012 | daemon/work | passed |
| FEAT-004/AC-013 | domain/assignment, daemon/work | passed |
| FEAT-004/AC-014 | score/shipped, score/work_rights, domain/assignment, daemon/work | passed |
| FEAT-004/AC-015 | daemon/real_journeys, daemon/journeys, xtask offline (in verify) | FAILED |
| FEAT-004/AC-016 | daemon/real_journeys | FAILED |
| FEAT-004/AC-017 | daemon/work, daemon/verification | passed |
| FEAT-004/AC-018 | daemon/work_scale, store/work, tui/draw, cli/unit | passed |
| FEAT-004/AC-019 | store/upgrade, daemon/upgrade, cli/upgrade, upgrade-check | passed |
| FEAT-004/AC-020 | daemon/workers, score/team_text, daemon/sessions, mcp/serve, daemon/real_claude_code, daemon/real_codex, daemon/real_pi | passed |
| FEAT-004/AC-021 | score/findings, score/shipped, client/prompts, cli/score, daemon/enforcement, daemon/health | passed |
| FEAT-004/AC-022 | daemon/enforcement, store/send, agents/claude_code, tui/draw | passed |
| FEAT-004/AC-023 | daemon/workers, store/hold, daemon/real_claude_code, daemon/real_codex, daemon/real_pi | passed |
| FEAT-004/AC-024 | daemon/workers, agents/claude_code, agents/codex, agents/pi | passed |
| FEAT-004/AC-025 | domain/assignment, store/work, daemon/work | passed |

## The release on a clean container

`dist build --target <this machine's>`, then `tools/install-check-container.sh ubuntu:24.04 target/distrib`: **passed**.

```
      [misc] CHANGELOG.md
      [checksum] target/distrib/descant-cli-x86_64-unknown-linux-gnu.tar.xz.sha256
debconf: delaying package configuration, since apt-utils is not installed
downloading descant-cli 0.0.2 x86_64-unknown-linux-gnu
installing to /home/human/.local/bin
  descant
everything's installed!

To add $HOME/.local/bin to your PATH, either restart your shell or run:

    source $HOME/.config/descant-cli/env.sh (sh, bash, zsh)
    source $HOME/.config/descant-cli/env.fish (fish)
installed at /home/human/.local/bin/descant
descant 0.0.2
install check passed
```

## State written by release v0.0.2

`cargo xtask upgrade-check`: release v0.0.2's archive for this machine, checked against its SHA-256, writes a team, a worker and a mail; this tree's binary starts on it; then the release's binary is given the upgraded database and, in its place, the backup: **passed**.

```
$ gh release download v0.0.2 --pattern descant-cli-x86_64-unknown-linux-gnu.tar.xz --pattern descant-cli-x86_64-unknown-linux-gnu.tar.xz.sha256
$ sha256sum --check descant-cli-x86_64-unknown-linux-gnu.tar.xz.sha256
  descant-cli-x86_64-unknown-linux-gnu.tar.xz: OK
$ tar -xJf descant-cli-x86_64-unknown-linux-gnu.tar.xz
$ descant v0.0.2 team found slp --name phase1
  the daemon is running (descant 0.0.2)
  team phase1 founded from slp in /tmp/descant-upgrade-check-78293-1797194907141/work; you are participant 1 in role `supervisor`
$ descant v0.0.2 start lead --agent pi
  participant 2, isolation none
  isolation `none` prevents nothing: the worker can read and write anywhere you can, as you.
$ descant v0.0.2 send --to lead --client-id phase-1 written by the Phase 1 release
  mail 1
$ descant v0.0.2 status
  team phase1 (score slp)
    participants:
      1 supervisor: the Human
      2 lead: pi, running, isolation none, started by 1 (the Human)
    mail not acknowledged:
      mail 1: 1 (the Human) -> 2 (lead), recorded
    waiting:
      mail 1: to be offered to its recipient; acting: Descant
  
  isolation `none` prevents nothing: the worker can read and write anywhere you can, as you.
$ descant v0.0.2 daemon stop
  the daemon stopped
$ descant (this tree) daemon start
  notice: upgrading the state database /tmp/descant-upgrade-check-78293-1797194907141/state/descant.db from version 5 to 7. Descant cannot be downgraded: an older Descant refuses a database this one has upgraded. A copy at version 5 is kept beside it.
  notice: the copy at version 5 is /tmp/descant-upgrade-check-78293-1797194907141/state/descant.db.v5-1797194907287.bak; to go back to an older Descant, stop the daemon, remove /tmp/descant-upgrade-check-78293-1797194907141/state/descant.db and its -wal and -shm files, and put the copy in its place.
  the daemon is running (descant 0.0.2)
$ descant (this tree) status
  team phase1 (score slp)
    participants:
      1 supervisor: the Human
      2 lead: pi, stopped, isolation none, started by 1 (the Human)
    mail not acknowledged:
      mail 1: 1 (the Human) -> 2 (lead), recorded
    waiting:
      worker 2 (lead): stopped (its process ended), with 1 mail pending; start it again with `descant start --again`; acting: 1 (the Human)
      mail 1: its recipient is stopped; starting it again delivers it; acting: 1 (the Human)
  
  isolation `none` prevents nothing: the worker can read and write anywhere you can, as you.
$ descant (this tree) daemon stop
  the daemon stopped
$ descant v0.0.2 daemon start
  descant: refusing to start the daemon: the state database: the database is at version 7, newer than this Descant (5)
  (exited with an error)
(the backup put in the database's place, as the notice says)
$ descant v0.0.2 daemon start
  the daemon is running (descant 0.0.2)
$ descant v0.0.2 status
  team phase1 (score slp)
    participants:
      1 supervisor: the Human
      2 lead: pi, stopped, isolation none, started by 1 (the Human)
    mail not acknowledged:
      mail 1: 1 (the Human) -> 2 (lead), recorded
    waiting:
      worker 2 (lead): stopped (its process ended), with 1 mail pending; start it again with `descant start --again`; acting: 1 (the Human)
      mail 1: its recipient is stopped; starting it again delivers it; acting: 1 (the Human)
  
  isolation `none` prevents nothing: the worker can read and write anywhere you can, as you.
$ descant v0.0.2 daemon stop
  the daemon stopped
upgrade check passed
```

## After the run

Written by hand on 2026-12-14, after the script's record above.

The run found two faults, both in the tests of `daemon/real_journeys`, none in Descant; each
failed its first run and its three runs again the same way, so neither is the agents' variance:

- **`real_a_copied_score_with_a_reviewer_is_checked_fixed_and_run`** edited a copy of the
  shipped `lead-peer` by replacing text that FEAT-004/WP-018 changed (the role's `description`
  and `prompt_file` now stand between `[roles.lead]` and its routes), so the copy was the shipped
  score and the misspelt route was never there. The test now edits the routes alone, fails at
  once if the copy edits nothing, and copies the score's role cards beside it, as a person copies
  the score's directory.
- **`real_a_council_of_three_agents_deliberates_without_any_work_rule`** looked for work words
  in `status`, `inbox`, `team close` and the base tools' descriptions as substrings: "lease" was
  found in a member's mail that said "please", and "worktree" in the `start` tool's description,
  which names the isolation levels `none` and `worktree` for every worker since FEAT-004/WP-011,
  as AC-010 asks of every view of a worker. The test now matches whole words and no longer
  counts `worktree` alone as a work word; "assignment", "lease" and "working copy" stay unsaid.

After both fixes, the two tests were run again, one at a time, with the real agents:

| Test | Result |
|---|---|
| real_journeys/real_a_copied_score_with_a_reviewer_is_checked_fixed_and_run | passed (46.5 s) |
| real_journeys/real_a_council_of_three_agents_deliberates_without_any_work_rule | passed (61.0 s) |

So with the real agents every criterion of FEAT-002, FEAT-003 and FEAT-004 a script drives
passed on this tree. FEAT-002's AC-002, AC-022 and AC-023 and FEAT-004's AC-009, AC-015 and
AC-016 read FAILED above only because `daemon/real_journeys` counted those two tests; each
journey test that proves them passed in the run (`real_independent_work_in_parallel_under_lead_reviewer`
on its first run again).

Two tests passed only when run again; neither run's output showed the provider failing, so
neither is recorded as a capacity failure, and neither was retried for one:
`real_codex/a_real_codex_worker_creates_a_file_only_when_its_role_allows_it` (mail 1 not
acknowledged on the first run) and `real_journeys/real_independent_work_in_parallel_under_lead_reviewer`
(the first run's candidate paths differed from those expected). The Codex tests that had not
passed before because of capacity passed in this run on their first try: the tools test with
its `retry` call (FEAT-004/WP-021), the attended work-tools test (WP-014), the Codex writer and
both Codex journeys.

**AC-019** with release v0.0.2's own binary: passed, in the section above. The binary is the
release's archive for `x86_64-unknown-linux-gnu`, checked against its published SHA-256. This
tree's binary still names itself `descant 0.0.2`: the workspace's version rises at the next
release, not before.

**Claude Code 2.1.346**, installed here, was outside `TESTED` (2.1.337, 2.1.341). Every test
against the real Claude Code passed on it in this run, so it is added to `TESTED`, as
FEAT-004/WP-001 added 2.1.341 after its real tests passed.

**RISK-002, not run.** The design's RISK-002 asks for the real Codex writer test
(`real_codex/a_real_codex_writer_commits_in_its_copy_and_hands_back`) on macOS before the
feature closes. No macOS machine was available; the test passed on Linux in this run. The
fallback the risk names (`permissions = "allow"` for a Codex writer on macOS, said by `start`)
changes what a person sees, so it is left to the owner and not taken.

## Test targets

With the real agents' settings, all at once.

| Target | Passed | Failed | Ignored |
|---|---|---|---|
| agents/claude_code | 23 | 0 | 0 |
| agents/codex | 35 | 0 | 0 |
| agents/doc-tests | 0 | 0 | 0 |
| agents/hooks | 4 | 0 | 0 |
| agents/pi | 17 | 0 | 0 |
| agents/unit | 8 | 0 | 0 |
| attended/doc-tests | 0 | 0 | 0 |
| attended/unit | 8 | 0 | 0 |
| cli/attended_mcp | 12 | 0 | 0 |
| cli/codex_sessions | 17 | 0 | 0 |
| cli/daemon | 18 | 0 | 0 |
| cli/health | 9 | 0 | 0 |
| cli/hooks | 9 | 0 | 0 |
| cli/mcp | 8 | 0 | 0 |
| cli/real_attended | 8 | 0 | 0 |
| cli/real_attended_claude_code | 2 | 0 | 0 |
| cli/score | 4 | 0 | 0 |
| cli/setup | 33 | 0 | 0 |
| cli/teams | 8 | 0 | 0 |
| cli/unit | 8 | 0 | 0 |
| cli/upgrade | 4 | 0 | 0 |
| cli/waking | 9 | 0 | 0 |
| cli/work | 6 | 0 | 0 |
| client/doc-tests | 0 | 0 | 0 |
| client/prompts | 1 | 0 | 0 |
| client/unit | 0 | 0 | 0 |
| daemon/doc-tests | 0 | 0 | 0 |
| daemon/enforcement | 6 | 0 | 0 |
| daemon/health | 7 | 0 | 0 |
| daemon/journeys | 3 | 0 | 0 |
| daemon/real_claude_code | 9 | 0 | 0 |
| daemon/real_codex | 10 | 0 | 0 |
| daemon/real_journeys | 10 | 2 | 0 |
| daemon/real_pi | 9 | 0 | 0 |
| daemon/restart | 2 | 0 | 0 |
| daemon/sessions | 15 | 0 | 0 |
| daemon/status | 13 | 0 | 0 |
| daemon/unit | 26 | 0 | 0 |
| daemon/upgrade | 3 | 0 | 0 |
| daemon/verification | 13 | 0 | 0 |
| daemon/work | 43 | 0 | 0 |
| daemon/work_scale | 2 | 0 | 0 |
| daemon/workers | 54 | 0 | 0 |
| domain/assignment | 23 | 0 | 0 |
| domain/compile | 1 | 0 | 0 |
| domain/doc-tests | 0 | 0 | 0 |
| domain/lifecycle | 18 | 0 | 0 |
| domain/properties | 2 | 0 | 0 |
| domain/unit | 36 | 0 | 0 |
| domain/work_properties | 2 | 0 | 0 |
| mcp/doc-tests | 0 | 0 | 0 |
| mcp/serve | 6 | 0 | 0 |
| mcp/unit | 0 | 0 | 0 |
| protocol/codex_program | 1 | 0 | 0 |
| protocol/doc-tests | 0 | 0 | 0 |
| protocol/schema | 3 | 0 | 0 |
| protocol/tools | 9 | 0 | 0 |
| protocol/unit | 6 | 0 | 0 |
| protocol/wire | 8 | 0 | 0 |
| repo/calls | 18 | 0 | 0 |
| repo/doc-tests | 0 | 0 | 0 |
| repo/planted | 12 | 0 | 0 |
| repo/unit | 10 | 0 | 0 |
| score/doc-tests | 0 | 0 | 0 |
| score/findings | 20 | 0 | 0 |
| score/shipped | 9 | 0 | 0 |
| score/team_text | 3 | 0 | 0 |
| score/unit | 0 | 0 | 0 |
| score/work_rights | 2 | 0 | 0 |
| store/crash | 5 | 0 | 0 |
| store/differential | 2 | 0 | 0 |
| store/doc-tests | 0 | 0 | 0 |
| store/hold | 6 | 0 | 0 |
| store/schema | 7 | 0 | 0 |
| store/send | 10 | 0 | 0 |
| store/sessions | 6 | 0 | 0 |
| store/teams | 11 | 0 | 0 |
| store/unit | 0 | 0 | 0 |
| store/upgrade | 10 | 0 | 0 |
| store/work | 13 | 0 | 0 |
| store/write_rule | 3 | 0 | 0 |
| supervisor/doc-tests | 0 | 0 | 0 |
| supervisor/supervise | 15 | 0 | 0 |
| supervisor/unit | 6 | 0 | 0 |
| tui/doc-tests | 0 | 0 | 0 |
| tui/draw | 11 | 0 | 0 |
| tui/unit | 0 | 0 | 0 |
| xtask/check_deps | 3 | 0 | 0 |
| xtask/unit | 19 | 0 | 0 |

## Run again

A test against a real agent that failed was run again until it passed, 3 times at most; the counts above take the last run. A run whose output shows the agent's provider failing is marked so: it is not a pass.

| Test | First run | Runs again |
|---|---|---|
| real_codex/a_real_codex_worker_creates_a_file_only_when_its_role_allows_it | failed: thread 'a_real_codex_worker_creates_a_file_only_when_its_role_allows_it' (180790) panicked at crates/daemon/tests/real_codex.rs:169:13: mail 1 not acknowledged: MailRow { recipient: ParticipantId(3), state: Offered(TurnId(2)), redelivered: false }; stops: [] | 1. passed |
| real_journeys/real_a_copied_score_with_a_reviewer_is_checked_fixed_and_run | failed: thread 'real_a_copied_score_with_a_reviewer_is_checked_fixed_and_run' (201867) panicked at crates/daemon/tests/real_journeys.rs:653:10: called `Option::unwrap()` on a `None` value | 1. FAILED: thread 'real_a_copied_score_with_a_reviewer_is_checked_fixed_and_run' (265256) panicked at crates/daemon/tests/real_journeys.rs:653:10: called `Option::unwrap()` on a `None` value<br>2. FAILED: thread 'real_a_copied_score_with_a_reviewer_is_checked_fixed_and_run' (265266) panicked at crates/daemon/tests/real_journeys.rs:653:10: called `Option::unwrap()` on a `None` value<br>3. FAILED: thread 'real_a_copied_score_with_a_reviewer_is_checked_fixed_and_run' (265276) panicked at crates/daemon/tests/real_journeys.rs:653:10: called `Option::unwrap()` on a `None` value |
| real_journeys/real_a_council_of_three_agents_deliberates_without_any_work_rule | failed: thread 'real_a_council_of_three_agents_deliberates_without_any_work_rule' (201868) panicked at crates/daemon/tests/real_journeys.rs:612:13: "lease" in mail 4 in team council, from participant 3 (member), note, reply to mail 2: | 1. FAILED: thread 'real_a_council_of_three_agents_deliberates_without_any_work_rule' (265303) panicked at crates/daemon/tests/real_journeys.rs:612:13: "worktree" in start a new worker in your team in descant for a role the team's score lets you start. answers with its participant id, which you can send mail to<br>2. FAILED: thread 'real_a_council_of_three_agents_deliberates_without_any_work_rule' (267479) panicked at crates/daemon/tests/real_journeys.rs:612:13: "worktree" in start a new worker in your team in descant for a role the team's score lets you start. answers with its participant id, which you can send mail to<br>3. FAILED: thread 'real_a_council_of_three_agents_deliberates_without_any_work_rule' (269478) panicked at crates/daemon/tests/real_journeys.rs:612:13: "worktree" in start a new worker in your team in descant for a role the team's score lets you start. answers with its participant id, which you can send mail to |
| real_journeys/real_independent_work_in_parallel_under_lead_reviewer | failed: thread 'real_independent_work_in_parallel_under_lead_reviewer' (201876) panicked at crates/daemon/tests/real_journeys.rs:1023:5: assertion `left == right` failed: {"candidate":1,"commit":"6a575d8e83800ffa41a05e5eb6785194d93ee4cf","contested":[],"outside":[],"paths":["src/a/one.txt"]} | 1. passed |

## Tests against the real agents

```
test real_an_attended_claude_code_session_uses_the_work_tools ... ok
test real_an_attended_claude_code_session_exchanges_mail_with_codex_and_pi_workers has been running for over 60 seconds
test real_an_attended_codex_session_exchanges_mail_is_interrupted_and_runs_without_descant has been running for over 60 seconds
test real_an_attended_codex_session_uses_the_work_tools has been running for over 60 seconds
test real_an_attended_pi_session_exchanges_mail_is_interrupted_and_runs_without_descant has been running for over 60 seconds
test real_an_attended_pi_session_uses_the_work_tools has been running for over 60 seconds
test real_an_attended_session_chairs_a_council_of_three_agents has been running for over 60 seconds
test real_mail_left_pending_for_the_human_is_taken_by_an_attended_session_turn has been running for over 60 seconds
test real_an_attended_claude_code_session_exchanges_mail_with_codex_and_pi_workers ... ok
test real_an_attended_codex_session_exchanges_mail_is_interrupted_and_runs_without_descant ... ok
test real_an_attended_pi_session_exchanges_mail_is_interrupted_and_runs_without_descant ... ok
test real_an_attended_codex_session_uses_the_work_tools ... ok
test real_an_attended_pi_session_uses_the_work_tools ... ok
test real_an_attended_session_chairs_a_council_of_three_agents ... ok
test real_mail_left_pending_for_the_human_is_taken_by_an_attended_session_turn ... ok
test real_a_person_starts_a_first_team_from_an_attended_claude_code_session has been running for over 60 seconds
test real_a_person_starts_a_first_team_from_an_attended_claude_code_session ... ok
test a_real_worker_whose_provider_cannot_be_reached_is_held_and_the_human_alerted ... ok
test a_real_worker_follows_its_role_card ... ok
test a_real_worker_answers_the_humans_mail_through_its_tools ... ok
test a_real_worker_lists_descants_tools_and_is_refused_with_the_clis_codes ... ok
test a_real_worker_creates_a_file_only_when_its_role_allows_it ... ok
test a_real_worker_asked_for_a_sub_agent_starts_none ... ok
test a_real_worker_completes_a_turn_and_runs_none_of_the_humans_configuration ... ok
test a_real_writer_commits_in_its_copy_and_hands_back ... ok
test a_real_codex_and_claude_code_worker_exchange_mail ... ok
test a_real_codex_worker_asked_for_a_sub_agent_starts_none has been running for over 60 seconds
test a_real_codex_worker_completes_a_turn_and_runs_none_of_the_humans_configuration has been running for over 60 seconds
test a_real_codex_worker_creates_a_file_only_when_its_role_allows_it has been running for over 60 seconds
test a_real_codex_worker_follows_its_role_card has been running for over 60 seconds
test a_real_codex_worker_is_given_descants_tools_and_refused_with_the_clis_codes has been running for over 60 seconds
test a_real_codex_worker_whose_provider_is_overloaded_is_held_and_the_human_alerted has been running for over 60 seconds
test a_real_codex_worker_with_setup_applied_passes_its_checks_and_runs_no_hook has been running for over 60 seconds
test a_real_codex_writer_commits_in_its_copy_and_hands_back has been running for over 60 seconds
test a_real_codex_worker_asked_for_a_sub_agent_starts_none ... ok
test a_real_codex_worker_completes_a_turn_and_runs_none_of_the_humans_configuration ... ok
test a_real_codex_worker_creates_a_file_only_when_its_role_allows_it ... FAILED
test a_real_codex_worker_is_given_descants_tools_and_refused_with_the_clis_codes ... ok
test a_real_codex_worker_whose_provider_is_overloaded_is_held_and_the_human_alerted ... ok
test a_real_codex_writer_commits_in_its_copy_and_hands_back ... ok
test a_real_codex_worker_with_setup_applied_passes_its_checks_and_runs_no_hook ... ok
test a_real_codex_worker_follows_its_role_card ... ok
test real_a_copied_score_with_a_reviewer_is_checked_fixed_and_run ... FAILED
test real_a_council_of_three_agents_deliberates_without_any_work_rule has been running for over 60 seconds
test real_a_four_role_score_runs_a_conversation_and_an_assignment has been running for over 60 seconds
test real_both_journeys_under_slp_with_claude_code_writers has been running for over 60 seconds
test real_both_journeys_under_slp_with_codex_writers has been running for over 60 seconds
test real_both_journeys_under_slp_with_pi_writers has been running for over 60 seconds
test real_delegate_verify_and_accept_under_lead_reviewer_with_a_claude_code_writer has been running for over 60 seconds
test real_delegate_verify_and_accept_under_lead_reviewer_with_a_codex_writer has been running for over 60 seconds
test real_delegate_verify_and_accept_under_lead_reviewer_with_a_pi_writer has been running for over 60 seconds
test real_independent_work_in_parallel_under_lead_reviewer has been running for over 60 seconds
test real_three_agents_exchange_mail_between_every_pair_and_with_the_human has been running for over 60 seconds
test real_a_council_of_three_agents_deliberates_without_any_work_rule ... FAILED
test real_both_journeys_under_slp_with_claude_code_writers ... ok
test real_a_four_role_score_runs_a_conversation_and_an_assignment ... ok
test real_both_journeys_under_slp_with_codex_writers ... ok
test real_both_journeys_under_slp_with_pi_writers ... ok
test real_delegate_verify_and_accept_under_lead_reviewer_with_a_claude_code_writer ... ok
test real_delegate_verify_and_accept_under_lead_reviewer_with_a_codex_writer ... ok
test real_delegate_verify_and_accept_under_lead_reviewer_with_a_pi_writer ... ok
test real_three_agents_exchange_mail_between_every_pair_and_with_the_human ... ok
test real_independent_work_in_parallel_under_lead_reviewer ... FAILED
test a_real_pi_and_claude_code_worker_exchange_mail ... ok
test a_real_pi_worker_completes_a_turn_and_runs_none_of_the_humans_configuration ... ok
test a_real_pi_worker_creates_a_file_only_when_its_role_allows_it has been running for over 60 seconds
test a_real_pi_worker_follows_its_role_card has been running for over 60 seconds
test a_real_pi_worker_is_given_descants_tools_and_starts_no_sub_agent has been running for over 60 seconds
test a_real_pi_worker_is_refused_with_the_clis_codes has been running for over 60 seconds
test a_real_pi_worker_whose_provider_cannot_be_reached_is_held_and_the_human_alerted has been running for over 60 seconds
test a_real_pi_writer_commits_in_its_copy_and_hands_back has been running for over 60 seconds
test a_real_pi_worker_creates_a_file_only_when_its_role_allows_it ... ok
test a_real_pi_worker_follows_its_role_card ... ok
test a_real_pi_worker_is_given_descants_tools_and_starts_no_sub_agent ... ok
test a_real_pi_worker_is_refused_with_the_clis_codes ... ok
test a_real_pi_worker_whose_provider_cannot_be_reached_is_held_and_the_human_alerted ... ok
test a_real_pi_writer_commits_in_its_copy_and_hands_back ... ok
```
