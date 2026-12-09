# Changelog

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
