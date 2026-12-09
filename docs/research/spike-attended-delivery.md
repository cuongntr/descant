---
type: research
status: active
owner: Repository owner
summary: Whether the hooks, transcripts and extension events FEAT-003's design relies on behave as it assumes in Claude Code 2.1.339, Codex 0.163.0 and pi 1.8.0; all five conditions were met.
---

# Spike — attended delivery and waking

## Question

FEAT-003's [design](../features/FEAT-003-attended-sessions/design.md#open-questions) delivers mail
to an attended session at the start of its turns, proves the delivery by a mark in the
session's transcript, and wakes an idle session. Do the three agents, at the versions Descant
tests, do what that needs (FEAT-003/Q-101 to FEAT-003/Q-105)?

## Timebox

One working day, the hour of idle in condition 1 included.

## Pass conditions

1. Claude Code: an asynchronous `Stop` hook with `asyncRewake` and a `timeout` of two hours,
   left waiting while the session idles for at least 60 minutes, then exiting 2, starts a new
   turn whose `UserPromptSubmit` fires (FEAT-003/Q-101).
2. Codex: in an interactive session started with `--dangerously-bypass-hook-trust`, with no hook
   trust recorded, the hooks of the user's `hooks.json` run (FEAT-003/Q-102).
3. Claude Code and Codex: a marker given as `additionalContext` by `UserPromptSubmit` is found
   in the file named by the `Stop` hook's `transcript_path` (FEAT-003/Q-103).
4. Claude Code: the hooks and an MCP server of one session have the same parent process, and
   after `/clear` `SessionStart` fires with a new session id under that same process (FEAT-003/Q-104).
5. pi: a message returned from `before_agent_start` is answered by the model in that run, and
   `sendMessage(..., { triggerTurn: true })` while idle starts a run (FEAT-003/Q-105).

## Reversal rule

- 1 not met: Claude Code is woken only within the longest wait observed; the design's waiting
  view says so, and FEAT-003/AC-001's "replies wake it" goes back to the owner.
- 2 not met: brief decision 1 goes back to the owner, with recording trust through Codex's
  app-server as the alternative.
- 3 not met for an agent: that agent's turn completes on `Stop` alone, and the design states the
  gap (FEAT-003/RISK-005).
- 4 not met: Claude Code's MCP server needs another way to name its session.
- 5 not met: pi's batch is given with `sendUserMessage`, as a follow-up.

## Result

Run on 2026-12-09 on Linux x86_64 against Claude Code **2.1.339** (`haiku`), Codex **0.163.0**
(`gpt-6-luna`, low effort) and pi **1.8.0** (`openai/gpt-6-luna`, thinking `low`), each
interactive in a pseudo-terminal typed into like a person, with spike hooks and a spike pi
extension that logged every event with its process and parent. Claude Code ran with a temporary
`CLAUDE_CONFIG_DIR` and `HOME`, pi with a temporary agent directory whose `auth.json` links to
the login, Codex with the development `CODEX_HOME`, whose two files were backed up and restored.

1. **Claude Code wake: met.** The waiting `Stop` hook (`async`, `asyncRewake`, `timeout`
   7200) was released once after 32 s and once after **3746 s** of idle; each time the session
   started a new turn at once: `UserPromptSubmit` with a new `prompt_id`, whose `prompt` was the
   hook's message wrapped as *Stop hook feedback* ("Stop hook blocking error from command ..."),
   and whose `additionalContext` reached the model. Each turn's end started a new waiter.
2. **Codex with `--dangerously-bypass-hook-trust`: met.** With no `hooks.state` entry, every
   hook of the user's `hooks.json` ran (`SessionStart`, `UserPromptSubmit`, `Stop`, `Interrupt`,
   `SessionEnd`), and nothing was written into the hook trust. The hooks' parent was the
   interactive `codex` process itself; no managed app-server ran. `codex queue --thread
   <session_id>` woke the idle session within a second, as a turn with a new `turn_id` whose
   `prompt` was the queued text; Escape during a turn gave `Interrupt` with its `turn_id`.
   Codex wrote two keys of its own into `config.toml` (`[tui] screen_reader_detection_done`
   and `[tui.model_availability_nux]`).
3. **The mark in the transcript: met for both.** Claude Code writes `additionalContext` as an
   `attachment` of type `hook_additional_context` in the file named by `transcript_path`; Codex
   writes it as a `developer` message (`response_item`) carrying the turn's `turn_id` in the
   rollout file named by `transcript_path`.
4. **Claude Code's process: met.** Every hook and the MCP server given with `--mcp-config` had
   the same parent, the `claude` process. `/clear` gave `SessionEnd` with `reason: clear`, then
   `SessionStart` with `source: clear` and a new `session_id`, under the same process and with
   the same MCP server process; the waiter started by the cleared session's last turn kept
   running. `/exit` ended the process and every hook with it.
5. **pi: met.** A message returned from `before_agent_start` was stored in the session as a
   `custom_message` before the run and the model answered from it. `sendMessage` with
   `triggerTurn: true` while idle started a run (`before_agent_start` with `messageType:
   custom`), which took the returned message too, then `agent_settled` with `aborted: false`.
   Ctrl-D ended the session with `session_shutdown`.

**Answer:** yes. Every behaviour the design relies on was observed at the tested versions: Claude
Code wakes after an idle of an hour, Codex runs untrusted hooks with the flag, both transcripts
hold the batch's mark, Claude Code's hooks and server share its process, and pi takes a message
from `before_agent_start` and starts a run by itself.

## What follows

- FEAT-003's design: FEAT-003/Q-101 to FEAT-003/Q-105 answered; the reversal rules do not apply. Two details are
  added: the daemon releases the waiter of a session that ended, so a cleared Claude Code
  session's waiter cannot wake its successor a second time; and the wake's text is written to be
  read as a hook's feedback, the form Claude Code gives it.
- The earlier [spike](spike-attended-sessions.md) saw Codex run hooks under a shared managed
  app-server; this run saw them under the interactive `codex` process, with no app-server. The
  design keeps a Codex session's end to its `SessionEnd` hook and to another session taking its
  place, which hold either way.
