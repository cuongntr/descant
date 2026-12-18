# Changelog

## Unreleased

Attended sessions of all three agents (the rest of FEAT-003) and accountable work (FEAT-004).

- `descant setup` also sets up Codex and pi; their sessions found and attend teams, take mail in
  their turns and are woken while idle, as Claude Code's do.
- A score may give a team work rules: assignments are created, dispatched, asked about, handed
  back as a commit, verified by the repository's own `.descant/verification.toml` and accepted
  or sent back, by the roles the score names. Writers work in copies of their own under leases,
  several side by side at the `worktree` level. New shipped score: `lead-reviewer`.
- Each role may have a card (a description and a prompt) added to its agent's instructions.
- Mail may carry a kind and the mail it replies to.
- A worker whose provider fails two turns in a row is held and its starter alerted;
  `descant retry` offers its mail again.
- New commands: `descant assignment …`, `descant verification log`, `descant retry`.

## 0.0.2 - 2026-12-10

Attended Claude Code sessions (FEAT-003, first slice).

- `descant setup` lists what it would change in Claude Code's user configuration, with what that
  means, and changes nothing; `descant setup --yes` adds Descant's hooks and its MCP server, and
  `descant setup --remove` takes them out again.
- From an ordinary Claude Code session you can found a team (`found`), start workers, send mail,
  and attend an open team (`attend`); mail to you reaches the session at its next turn, and a
  worker's reply wakes the session while it is idle.
- Codex and pi sessions are not attended yet: they work as workers, as in 0.0.1, but setup does
  not change their configuration.

## 0.0.1 - 2026-12-09

The first release: teams of pi, Claude Code and Codex workers from a score file.
