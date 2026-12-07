---
type: research
status: active
owner: Repository owner
summary: How Codex 0.163.0 reports the four turn events as worker (app-server) and attended session; its completed-turn signal is reliable for REQ-013.
---

# Turn events — Codex

FEAT-001/WP-004. Observed on 2026-12-03 against Codex CLI **0.163.0** on Linux x86_64, model
`gpt-6-luna` at low reasoning effort. Throwaway driver scripts; this note is what remains.

## Answer

**Codex gives what REQ-013 needs, and more directly than Claude Code.** Both modes carry an
explicit turn identifier from start to end, and an interrupted turn has its own signal:

- started worker: the app-server notification `turn/completed`, whose `turn.status` is
  `completed`, `interrupted` or `failed`, with the `turn.id` returned by `turn/start`;
- attended session: the `Stop` hook for a completed turn and the `Interrupt` hook for an
  interrupted one, both carrying the `turn_id` that `UserPromptSubmit` announced.

The `notify` program is **not** a safe acknowledgement signal on its own; see below.

## How it was observed

A scratch Git repository as working directory, with project hooks in `ws/.codex/hooks.json` for
`SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PermissionRequest`, `PostToolUse`, `Stop`,
`Interrupt`, `SessionEnd`, `SubagentStart`, `SubagentStop`, `PreCompact` and `PostCompact`. One
script appended each hook's stdin with a timestamp to a log; the same script was the `notify`
program, given through `-c notify=[...]`.

- **Started worker:** `codex app-server` with `-c` overrides for model and `notify`, driven as
  JSON-RPC on stdio: `initialize`, `initialized`, `thread/start` (`sandbox: read-only`,
  `ephemeral: true`, `approvalPolicy: never`, or `untrusted` for the permission run), then
  `turn/start`. Runs: one turn; two turns in one thread; `turn/interrupt` one second after the
  first message delta; a `touch` command, whose `item/commandExecution/requestApproval` the
  observer answered with `decision: decline` after three seconds. Each run was made before and
  after the hooks were trusted.
- **Attended session:** the interactive `codex` (`--sandbox read-only --ask-for-approval
  on-request`) in a pseudo-terminal, typed into like a person: one short turn; a long turn
  interrupted with Escape after nine seconds; a turn asking for an escalated `touch`, with the
  approval prompt left open eight seconds and then refused with Escape; `/quit`.

## Observations

### Started worker (app-server)

| Event | Signal | Notes |
|---|---|---|
| Turn start | `turn/start` response carries `turn.id`; then `thread/status/changed` to `active` and `turn/started` with the same id; `UserPromptSubmit` hook with `turn_id` | all within 10 ms of the request |
| Turn end, completed | `item/completed` for the `agentMessage`, `thread/status/changed` to `idle`, `turn/completed` with `status: completed`, `error: null`, `durationMs`; `Stop` hook; `notify` with `type: agent-turn-complete` and the same `turn-id` | one `turn/completed` per turn in a multi-turn thread |
| Interrupted turn | the `turn/interrupt` response, `thread/status/changed` to `idle`, `turn/completed` with `status: interrupted`, `error: null` | `Interrupt` hook with the `turn_id`; no `Stop`, no `notify` |
| Pending permission | `thread/status/changed` with `activeFlags: ["waitingOnApproval"]`, `item/started` for the command (`inProgress`), then the server request `item/commandExecution/requestApproval` with `command`, `turnId`; `PreToolUse` and `PermissionRequest` hooks | the turn waits until the client answers |
| Refused permission | after `decision: decline`: `serverRequest/resolved`, `item/completed` with status `declined`, `activeFlags` cleared; the agent then replies and the turn ends `completed` | refusal does not end the turn |

### Attended session

| Event | Signal | Notes |
|---|---|---|
| Turn start | `UserPromptSubmit` hook with `turn_id` | `SessionStart` fires with the first prompt, not at launch |
| Turn end, completed | `Stop` hook with the same `turn_id`, `stop_hook_active: false`, `last_assistant_message`; then `notify` `agent-turn-complete` with the same `turn-id` | about 1 s for a one-word reply |
| Interrupted turn (Escape) | `Interrupt` hook with the `turn_id`, 30 ms after the key | no `Stop`, no `notify` |
| Pending permission | `PreToolUse`, then `PermissionRequest` 50 ms later, both with the `turn_id` | the prompt offers yes, yes-and-don't-ask-again, or an amended command |
| Refused permission (Escape) | `Interrupt` hook with the `turn_id` | Escape at the prompt ends the turn as interrupted |
| Session end | `SessionEnd` with `reason: other` after `/quit` | |

## What the design must account for

1. **Acknowledge on `turn/completed` with `status: completed` (worker) or the `Stop` hook
   (attended), matched by turn id.** Both modes also give an explicit interrupted signal, so a
   redelivery can be marked at once instead of waiting for the next prompt.
2. **Do not acknowledge on `notify` alone.** In the attended session `notify`
   `agent-turn-complete` also fired for an internal turn Codex starts by itself to generate a
   session title, on a different `thread-id`, with a generated prompt as `input-messages`. A
   consumer of `notify` must match both `thread-id` and `turn-id` to a turn Descant started.
3. **Hooks need the folder trusted and each hook reviewed.** Project hooks did not run until the
   folder was trusted in the user's `config.toml`, and then not until each hook was trusted by
   hash (`[hooks.state."<file>:<event>:0:0"] trusted_hash = ...`), which the TUI asks for at
   start. A `-c` override did not make the folder trusted. Setup (REQ-004) must either write
   these entries, listed and reversible, or Descant must rely on the app-server alone for
   workers.
4. **A refused approval means different things in the two modes.** In the worker it is an
   answer and the turn goes on to complete; in the attended session Escape ends the turn as
   interrupted.
5. **The TUI shows dialogs before the prompt** (an update offer, the hook review). Anything that
   drives or wraps an attended Codex must expect them.
6. **The read-only sandbox does not by itself produce a permission prompt.** With
   `on-request`, the model chose to report the failure instead of asking until the prompt asked
   it to request escalation.

## Changes to the Human's agent home

- `~/.codex/config.toml` gained the folder's trust entry, twelve hook trust hashes and a UI
  counter. It was backed up before the first change and restored byte for byte afterwards
  (SHA-256 `0772345e…` before and after).
- The two attended sessions were deleted with `codex delete --force <uuid>`. A first attended
  launch, whose keystrokes landed in the update dialog, may have left a session whose id was
  not recorded. Worker threads were `ephemeral` and not saved.

## Not observed

A worker process crash, an agent that hangs, and a worker that stops reading its input (the rest
of the [fault matrix](../product/prd.md#fault-matrix)); a `failed` turn; behaviour on macOS; any
version other than 0.163.0 (0.173.0 was offered as an update and not installed).

## Follow-up, 2026-12-07 (FEAT-002/WP-012)

Same version, model `gpt-6-luna` at low effort, recording the worker transcripts in
`crates/agents/tests/transcripts/codex/` with the worker's launch arguments.

- **Starting a thread with the `danger-full-access` sandbox writes to the Human's
  `config.toml`**: `[projects."<cwd>"] trust_level = "trusted"`, at `thread/start`, before any
  turn. This was so whether the sandbox was given as a `thread/start` parameter, as `-c
  sandbox_mode`, or in the thread's `config`, and also with the project trusted already through
  `-c`. A thread with the `read-only` sandbox wrote nothing. The file was restored from its copy
  each time.
- **`config/read` reports the effective configuration**, `-c` overrides included: `features`,
  `agents` and `mcp_servers` read as launched.
- **`mcpServerStatus/list` lists every configured server**, disabled ones too, with
  `runtimeStatus: disabled` and no tools.
- **Requests of the worker's carry their own ids**, from 0, apart from the client's.
- `config/read`, `mcpServerStatus/list` and `thread/start` cost no model call.

