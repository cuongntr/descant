---
type: research
status: active
owner: Repository owner
summary: FEAT-004/WP-001 - added instructions, MCP instructions, changed tool lists (Q-104) and provider failures of Claude Code, Codex and pi.
---

# Spike — role cards, tool lists and provider failures

The spike of [FEAT-004/WP-001](../features/FEAT-004-accountable-work/plan.md), run on 2026-12-12
and 13 on Linux x86_64. It answers FEAT-004/Q-104 of the [design](../features/FEAT-004-accountable-work/design.md#open-questions)
and the questions [FEAT-004/CHG-001](../features/FEAT-004-accountable-work/changes/CHG-001-role-cards-mail-kinds-failed-turns.md)
added.

## Setup

- **Agents and models.**
  - Claude Code 2.1.341, with `haiku`.
  - Codex 0.163.0, with `gpt-5.6-terra` and `gpt-5.6-luna` at low effort.
  - pi 1.9.0, with `openai-codex/gpt-5.6-terra:low`.
- **Homes.**
  - Claude Code ran in a temporary `CLAUDE_CONFIG_DIR`.
  - Codex ran in the development home, `~/.config/descant-dev/codex-home`.
  - pi ran in a temporary agent directory whose `auth.json` links to the development one.
- **Throwaway pieces.** These are kept only in the evidence directory, not in the repository:
  - an MCP server whose `initialize` answer carries instructions holding a word, with a tool
    `alpha`; once `alpha` is called it adds `beta` and sends `notifications/tools/list_changed`;
  - a pi extension that does the same with `pi.registerTool`, and adds a file's text to the
    system prompt in `before_agent_start`;
  - a repository whose `AGENTS.md` and `CLAUDE.md` each hold a different word;
  - a card file asking that every reply begin with a token;
  - a local stand-in provider that answers every request with an overload error (HTTP 529 in
    Anthropic's form, HTTP 503 in OpenAI's), and a closed port for an unreachable provider.
- **How each agent was run.**
  - Workers were launched with Descant's own worker arguments (`crates/agents/src/*.rs`), plus the
    flag under test.
  - Attended sessions ran interactively in a pseudo-terminal, typed into like a person.
- **Cost.** The stand-in runs spent no quota. Every other run spent a few turns.

## Answer

| Question | Claude Code | Codex | pi |
|---|---|---|---|
| Added instructions take effect in a worker | **yes**: `--append-system-prompt-file <file>`; every reply began with the card's token | **yes**: `developerInstructions` in `thread/start`; the replies began with the token | **yes**: `--append-system-prompt <file>`, which pi reads as a file |
| The worker loads the repository's instructions | `CLAUDE.md` yes, `AGENTS.md` no (with `--setting-sources project`) | `AGENTS.md` yes, `CLAUDE.md` no | `AGENTS.md` yes; `CLAUDE.md` was not reported beside it |
| MCP server `instructions` reach the model | **yes**, in a worker and in an attended session | **no** in a worker, with two models; not seen in an attended session, whose model was at capacity in each run | — (pi gets Descant's tools from its extension, not MCP) |
| A tool added after the session started is callable (FEAT-004/Q-104) | **yes**, from the next turn, in a worker and in an attended session: `tools/list` is asked again after `list_changed`, and the new tool is offered as a deferred tool | **no** in a worker: `tools/list` was not asked again, within the turn or once the next started, and the new tool was absent. Not seen in an attended session: three runs, two with `gpt-5.6-terra` and one with `gpt-5.6-luna`, ended without a model answer, at capacity; the server got `initialize` and one `tools/list` | **yes**, from the next turn, in a worker and in an attended session; not within the turn that registered it |
| An extension adds to the system prompt each turn | — | — | **yes**, through `before_agent_start` returning `systemPrompt`, in RPC mode and in an attended session |
| A signal during a turn that the agent retries its provider | **yes**: a `system` message `api_retry` with `attempt`, `max_retries`, `retry_delay_ms`, `error_status` (529, or null when unreachable) and `error` (`overloaded`, `unknown`) | **yes**: an `error` notification with `willRetry: true`, `error.message` such as `Reconnecting... 2/5` or `Reconnecting... waiting for network`, and `additionalDetails` such as `Selected model is at capacity. Please try a different model.` | **yes**: an `auto_retry_start` event with `attempt`, `maxAttempts` (3), `delayMs` and `errorMessage` |
| How a turn ends when the provider fails | `result` with `subtype: success`, `is_error: true`, `terminal_reason: api_error`, `api_error_status` (529, or null), and `result` holding the message (`API Error: 529 Overloaded …`, `API Error: Connection refused …`). Before it, an assistant message from model `<synthetic>` with `error: server_error`, `is_api_error_message: true`, `api_error_type: overloaded_error`. The process lives on and takes the next turn | overloaded: an `error` notification with `willRetry: false` and `codexErrorInfo: serverOverloaded`, then `turn/completed` with `status: failed` and the same `error`. **Unreachable: the turn did not end** within five minutes; Codex kept sending `Reconnecting... waiting for network` (eight times), whatever `stream_max_retries` said | after its three retries, `auto_retry_end` with `success: false` and `finalError`; each attempt's assistant `message_end` has `stopReason: error` and `errorMessage`; then `agent_settled` with `aborted: false` |
| A refused turn start | not seen | not seen: `turn/start` was accepted while the model was at capacity | not seen |

## Observations

### The real capacity failures of the day

Codex's `gpt-5.6-luna` was at capacity again during the spike.
- **What Codex's log showed.** For a one-word prompt, the log had `stream disconnected -
  retrying sampling request (1/5 in 327s)` with `sampling_error=Selected model is at capacity`.
- **What the client saw.** The app server sent its client nothing for the first retry. It sent
  one `error` notification at the second (`Reconnecting... 2/5`).
- **How it ended.** The turn completed normally after 11 minutes, once the model answered.

pi's provider, `openai-codex`, answered `Codex error: Our servers are currently overloaded.
Please try again later.` many times over the two days.
- pi retried three times inside the run.
- Some runs recovered: `auto_retry_end` with `success: true`.
- Others ended failed, as in the table.

### The development Codex home

The development Codex home has an MCP server `user-sentinel`, which the real tests plant.
- A first Codex run did not turn it off, so its startup timed out after 30 seconds and held the
  turn.
- Descant's worker launch turns off every server of the Human's by name, which avoids this.
- The spike then did the same.

### Codex's trust prompt

Codex's interactive session asked whether to trust the folder, although a `-c
projects."<dir>".trust_level` setting named it.
- The spike answered it.
- That saved the trust into the development home's `config.toml`, which was then restored from
  its backup.

## What follows

1. **Decision 7 of FEAT-004/CHG-001 does not apply.** All three agents signal during a turn that they
   retry their provider, so the in-turn alert of the design's [Failed turns reported
   upward](../features/FEAT-004-accountable-work/design.md#failed-turns-reported-upward) is built
   for each:

   | Agent | Signal |
   |---|---|
   | Claude Code | `api_retry` |
   | Codex | `error` with `willRetry: true` |
   | pi | `auto_retry_start` |

   For Codex it is the only report of an unreachable network, because that turn does not end.
2. **The `provider` class of a failed end**, as the parsers will classify it:

   | Agent | Failed end |
   |---|---|
   | Claude Code | a `result` with `terminal_reason: api_error` |
   | Codex | a `turn/completed` with `status: failed` and an `error` carrying `codexErrorInfo` |
   | pi | a settled run whose last assistant message has `stopReason: error`, after `auto_retry_end` with `success: false` |

   Any other failed end stays `other`.
3. **The error text** comes from:

   | Agent | Field |
   |---|---|
   | Claude Code | `result` |
   | Codex | `error.message`, with `additionalDetails` when set |
   | pi | `finalError` or `errorMessage` |

4. **FEAT-004/AC-023's real-agent check for Codex** uses an overloaded provider, not an unreachable one:
   only the first ends the turn.
5. **Codex's MCP server instructions do not reach its model.** For an attended Codex session, a
   card must come in the results of `found`, `attend` and `team`. The design already provides
   this.
6. **Repository instructions.** Each agent loads its own file: Claude Code `CLAUDE.md`, Codex and
   pi `AGENTS.md`. Where an agent places that file relative to added instructions cannot be seen
   from its output. The agents give both to the model, and the card is added to the system
   prompt.
7. **`TESTED`** gains Claude Code 2.1.341 and pi 1.9.0. The real worker tests passed on both:
   Claude Code's six, and pi's six, its refusal test on a second run after the provider's
   overload failed the first one's turn. Codex stays 0.163.0.
8. **FEAT-004/Q-104 is no for Codex.** Its workers do not take a changed tool list, and its attended
   sessions use the same MCP client. As the design's decision 5 requires,
   [FEAT-004/CHG-002](../features/FEAT-004-accountable-work/changes/CHG-002-codex-sessions-list-work-tools.md)
   records FEAT-004/AC-001's amendment for Codex sessions, option (a), for the owner's approval before
   FEAT-004/WP-014, which repeats the attended check first.

## Later observation (2026-12-13)

While FEAT-004/WP-021 was checked, `gpt-5.6-luna` was at capacity for Codex 0.163.0 in four
runs over twenty minutes. Each time Codex's own log said `stream disconnected - retrying
sampling request (1/5 in 330 to 372 s)`, and its app-server sent no `error` notification, nor
any other, in the 90 to 240 seconds watched. The `Reconnecting... 2/5` recorded above comes from
the second attempt. So for Codex the in-turn signal starts only after the first wait, about six
minutes on a model at capacity, and no alert can come before it. `codex exec` with the same home
and model answered at once in the same minutes. No quota was spent beyond that one answer.

## Later observation (2026-12-13, FEAT-004/WP-014)

FEAT-004/WP-014 repeated Codex's attended check of FEAT-004/Q-104 before it built, as
[FEAT-004/CHG-002](../features/FEAT-004-accountable-work/changes/CHG-002-codex-sessions-list-work-tools.md)
asks. Codex 0.163.0 ran interactively in a pseudo-terminal, in the development home, with the
spike's MCP server: tool `alpha`, which adds `beta` and sends `notifications/tools/list_changed`
once called. Three runs:

| Run | Model | What the server got | Model's answers |
|---|---|---|---|
| 1 | `gpt-5.6-luna` | `initialize` and one `tools/list` | after about 11 minutes at capacity, a reply that did not call `alpha`; the second prompt stayed unanswered for 12 minutes |
| 2 | `gpt-5.6-terra` | `initialize` and one `tools/list` | none: at capacity for the whole 24 minutes (`Reconnecting... 2/5`) |
| 3 | `gpt-5.6-luna` | `initialize`, one `tools/list`, and after 7 minutes `tools/call` of `alpha`, answered with `list_changed` | none after the call: the turn retried the model at capacity up to `Reconnecting... 5/5` |

- **No re-listing.** In run 3, Codex did not ask `tools/list` again in the 25 minutes after the
  notification. That is what its workers did.
- **Not seen.** A new turn's start after the notification was not seen: the turn holding the
  call had not ended when the run stopped.
- **Outcome.** The attended answer does not differ from the workers'. CHG-002 stands:
  Codex's attended sessions list the work tools always, and FEAT-004/WP-014 builds them so.
- **Quota.** Runs 1 and 3 each spent one model turn; run 2 spent none.
- **Codex home.** The development home's `config.toml` and `hooks.json` were put back after each
  run, with their hashes checked.
