---
type: research
status: active
owner: Repository owner
summary: How Claude Code 2.1.335 reports the four turn events as worker and attended session; its completed-turn signal is reliable for REQ-013.
---

# Turn events — Claude Code

FEAT-001/WP-003. Observed on 2026-12-03 against Claude Code **2.1.335** on Linux x86_64, model
`haiku`. Throwaway driver scripts; this note is what remains.

## Answer

**Claude Code gives what REQ-013 needs.** Both modes give a positive signal for a *completed* turn
that is distinct from an interrupted one, and the signal names the prompt it completes:

- started worker: the stream's `result` message, `subtype: success`, `terminal_reason: completed`;
- attended session: the `Stop` hook, whose `prompt_id` equals the `prompt_id` of the
  `UserPromptSubmit` that started the turn.

An interrupted turn, and a turn whose permission prompt is refused, never produce `Stop`. The
caveats that shape the adapter design are under "What the design must account for".

## How it was observed

A scratch Git repository as working directory; hooks added only through `--settings <file>` with
`--setting-sources project`, so nothing of the Human's own settings, hooks or MCP servers took
part. Every hook event (`SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`,
`PermissionRequest`, `Notification`, `Stop`, `StopFailure`, `SubagentStop`, `PreCompact`,
`SessionEnd`) ran one script that appended its stdin JSON with a timestamp to a log. `CLAUDE*`
variables of the observing session were removed from the child's environment.

- **Started worker:** `claude -p --input-format stream-json --output-format stream-json
  --verbose --model haiku --no-session-persistence --strict-mcp-config`, driven over stdin and
  stdout. Four runs: one turn; two turns in one process; an interruption by the control message
  `{"type":"control_request","request":{"subtype":"interrupt"}}` one second after the first
  assistant output; a prompt that runs `touch`, with `--permission-mode default`, first without
  and then with `--permission-prompt-tool stdio` (the observer answered `deny`).
- **Attended session:** the interactive `claude` (same model and settings, `--permission-mode
  default`) in a pseudo-terminal, typed into like a person: one short turn; a long turn
  interrupted with Escape after six seconds; a `touch` prompt left open five seconds, then
  refused with Escape; `/exit`.

## Observations

### Started worker

| Event | Signal | Notes |
|---|---|---|
| Turn start | `UserPromptSubmit` hook, with a new `prompt_id`; the stream also emits `system`/`init` for each user message | |
| Turn end, completed | stream `result`: `subtype: success`, `is_error: false`, `stop_reason: end_turn`, `terminal_reason: completed`, `result_index` counting turns from 0; then `Stop` hook with the same `prompt_id` | one `result` per turn in a multi-turn process |
| Interrupted turn | after the interrupt control message: `control_response`, the partial assistant text, a user message `[Request interrupted by user]`, then `result`: `subtype: error_during_execution`, `is_error: true`, `stop_reason: null`, `terminal_reason: aborted_streaming` | no `Stop` hook; the process later exited with code 1 |
| Permission, no prompt tool | the call is denied at once: stream `system`/`permission_denied` with the reason, an error `tool_result`, `PermissionRequest` hook; the turn continues and ends `success` | nobody is asked; the agent is simply refused |
| Permission, `--permission-prompt-tool stdio` | stream `control_request` `subtype: can_use_tool` with tool name, input and suggestions; the turn waits for the host's `control_response` (`behavior: allow` or `deny`) | with this flag **no settings hook fired at all** in the run, not even `SessionStart` or `Stop`; observed twice, with and without an `initialize` control message; cause not established |

### Attended session

| Event | Signal | Notes |
|---|---|---|
| Turn start | `UserPromptSubmit` hook with a new `prompt_id` | |
| Turn end, completed | `Stop` hook, `stop_hook_active: false`, same `prompt_id`, `last_assistant_message` | 1.4 s after `UserPromptSubmit` for a one-word reply |
| Interrupted turn (Escape) | nothing: no `Stop`, no `StopFailure`, no `Notification` within 6 s | the screen shows "Interrupted · What should Claude do instead?"; the next sign is the next `UserPromptSubmit` |
| Pending permission | `PreToolUse`, then `PermissionRequest` at once (0.1 s), then `Notification` with `notification_type: permission_prompt` and "Claude needs your permission" **6 s later** | |
| Refused permission (Escape) | nothing: no `Stop` within 60 s | the screen shows "Did not run" and the session returns to its prompt |
| Session end | `SessionEnd` with `reason: prompt_input_exit` after `/exit` | |

## What the design must account for

1. **Acknowledge on `Stop` (attended) or `result` with `subtype: success` (worker), matched by
   `prompt_id` or `result_index`, and on nothing else.** That alone satisfies REQ-013's
   "a failed, interrupted or cancelled turn acknowledges nothing".
2. **An attended session gives no signal that a turn ended without completing.** Descant learns
   it only from the next `UserPromptSubmit` or from silence. For REQ-024 this means an
   interrupted attended turn and an agent that never reports turn end look the same until the
   Human types again; the stall rule has to cover both.
3. **The permission prompt has two signals with different latency.** `PermissionRequest` is
   immediate; `Notification`/`permission_prompt` arrives about six seconds later. REQ-024's
   "pending permission prompt" should be detected from the former.
4. **A worker's permission prompts go nowhere unless the host takes them.** Without a prompt
   tool, anything that would prompt is denied silently. With `--permission-prompt-tool stdio`
   the host must answer each `can_use_tool`, and in that configuration settings hooks did not
   run, so a worker adapter cannot rely on both the stream and the hooks at once.
5. **The Human's own permission mode leaks in.** On this machine an interactive session starts
   in auto mode, which ran `touch` without a prompt. A started worker must set its permission
   mode explicitly.

## Changes to the Human's agent home

- Accepting the folder-trust dialog added the scratch path to `~/.claude.json` (several dated
  copies of that file appeared in `~/.claude/backups/`), and the typed prompts were appended to
  `~/.claude/history.jsonl`. Left in place: both files are shared with live sessions.
- Three attended transcripts under `~/.claude/projects/` for the scratch path were removed after
  the run. `--no-session-persistence` kept the worker runs from writing transcripts.

## Not observed

A worker process crash, an agent that hangs, and a worker that stops reading its input (the rest
of the [fault matrix](../product/prd.md#fault-matrix)); behaviour on macOS; any version other
than 2.1.335.
