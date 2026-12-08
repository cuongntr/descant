---
type: research
status: active
owner: Repository owner
summary: How pi 1.7.0 reports the four turn events as worker (RPC) and attended session; its settled-run signal is reliable for REQ-013; permission prompts exist only through an extension.
---

# Turn events — pi

FEAT-001/WP-002. Observed on 2026-12-03 against pi **1.7.0** on Linux x86_64, model
`openai/gpt-6-luna` at thinking level `low`. Throwaway driver scripts and a throwaway extension;
this note is what remains.

## Answer

**pi gives what REQ-013 needs.** In both modes the extension event `agent_settled` closes the
work a prompt started and carries `aborted: true` when it was interrupted. The same event
reaches an RPC client on stdout.

Two things differ from the other agents and shape the adapter:

- **pi's *turn* is smaller than Descant's.** `turn_start`/`turn_end` bracket one model response
  and its tool calls; one prompt can run several. The unit REQ-013 needs is pi's *run*:
  `agent_start` … `agent_settled`. `agent_end` is not enough, because retries, compaction
  recovery and queued messages can follow it.
- **pi has no permission prompt of its own.** It runs every tool without asking, as
  `docs/security.md` in the installed package states. A pending permission
  exists only if an extension creates one, which is what Descant's pi adapter would do.

## How it was observed

A scratch Git repository as working directory. One extension, loaded with `-e observer.ts`,
appended every lifecycle event with a timestamp to a log (`session_start`, `input`,
`before_agent_start`, `agent_start`, `turn_start`, `turn_end`, `agent_end`,
`agent_before_settle`, `agent_settled`, `tool_execution_start`, `tool_execution_end`,
`tool_call`, `ui_prompt_start`, `ui_prompt_end`, `session_shutdown`). Its `tool_call` handler
asked `ctx.ui.confirm` before any `bash` call and blocked the call when refused. Every run used
`--no-extensions --no-skills --no-mcp --no-context-files --no-prompt-templates --no-approve
--offline`, so nothing of the Human's own pi configuration took part.

- **Started worker:** `pi --mode rpc --no-session`, driven with JSONL on stdin and stdout: one
  prompt; two prompts in one process; `{"type":"abort"}` about a second into the reply; a
  `touch` prompt, whose `extension_ui_request` (`method: confirm`) the observer answered with
  `confirmed: false` after three seconds.
- **Attended session:** the interactive `pi` with `--session-dir` in the scratch folder, in a
  pseudo-terminal, typed into like a person: one short turn; a long story interrupted with
  Escape three seconds in; a `touch` prompt with the confirmation left open five seconds and
  then refused with Escape; `/quit`.

## Observations

The extension events were the same in both modes; the mode changes only who answers a
confirmation and how an interruption is sent.

| Event | Signal | Notes |
|---|---|---|
| Run start | `input` (`source: rpc` or `interactive`, with the text), `before_agent_start`, `agent_start`, `turn_start` | the RPC `prompt` response has `data.disposition: started`; it does not mean the work is done |
| Run end, completed | `turn_end` (`stopReason: stop`), `agent_end`, `agent_before_settle`, `agent_settled` with `aborted: false` | in a two-prompt process, one `agent_settled` per prompt |
| Interrupted run | worker: `abort` command, its response 20 ms later; attended: Escape, "Operation aborted" on screen. Both: `turn_end` with `stopReason: aborted`, `agent_end`, `agent_settled` with `aborted: true` within 30 ms | `agent_before_settle` does not fire |
| Pending permission (extension) | `tool_execution_start`, `tool_call`, `ui_prompt_start` (`kind: confirm`); worker: stdout `extension_ui_request` with `method: confirm`, title and message; attended: a dialog | pi waits until it is answered |
| Refused permission | `ui_prompt_end`, the call blocked, `tool_execution_end` with `isError: true`, `turn_end` (`stopReason: toolUse`), then a new model turn and `agent_settled` with `aborted: false` | in both modes refusal is an answer, not an interruption; Escape on the attended dialog counts as "no" |

## What the design must account for

1. **Acknowledge on `agent_settled` with `aborted: false`, and on nothing earlier.** Neither
   `turn_end` nor `agent_end` means the run is over. Added 2026-12-08 (WP-013, recorded with
   pi 1.8.0): a run the provider failed also settles with `aborted: false`; its last assistant
   `message_end` has `stopReason: error`, so that stop must be `stop` as well.
2. **`agent_settled` carries no prompt identifier.** The RPC `prompt` response has the command
   `id`, but the events that follow do not. Descant has to keep at most one run in flight per
   session and pair each settled run with the delivery that started it, or attach its own
   identifier through the extension. A prompt sent while a run is active may be queued into
   the same run (`disposition: queued`); one `agent_settled` then covers several deliveries.
3. **Event order inside the settle is not guaranteed.** In the attended session
   `agent_before_settle` was once logged before `agent_end`: extension handlers are not awaited
   in order. Descant should key on `agent_settled` alone.
4. **The pending-permission signal in REQ-024 is Descant's own.** Since pi never prompts, the
   adapter extension decides what needs permission, and `ui_prompt_start`/`ui_prompt_end` make
   the wait visible.
5. **The adapter is the extension.** Everything above was observable from inside pi through the
   extension API alone, in both modes, without a separate hook mechanism.

## Changes to the Human's agent home

None. Nothing under `~/.pi` changed during the runs: worker runs used `--no-session`, the
attended sessions were stored under the scratch folder through `--session-dir`, and
`--offline` turned off startup network work.

## Not observed

A worker process crash, an agent that hangs, and a worker that stops reading its input (the rest
of the [fault matrix](../product/prd.md#fault-matrix)); a provider failure with retries;
compaction; behaviour on macOS; any version other than 1.7.0.
