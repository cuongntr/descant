---
type: research
status: active
owner: Repository owner
summary: How pi 1.7.0, Claude Code 2.1.335 and Codex 0.163.0 can be woken, given mail, identified and closed as workers, with Codex source findings; all six conditions can be met.
---

# Spike — attended sessions and agent wiring

The spike defined in the FEAT-002 design, run on 2026-12-03 on Linux x86_64 against pi **1.7.0**
(`openai/gpt-6-luna`, thinking `low`), Claude Code **2.1.335** (`haiku`) and Codex **0.163.0**
(`gpt-6-luna`, low effort). Throwaway hook scripts, a throwaway MCP server with one tool, a
throwaway pi extension and a pseudo-terminal driver typing like a person; this note is what
remains. The earlier notes ([pi](turn-events-pi.md), [Claude Code](turn-events-claude-code.md),
[Codex](turn-events-codex.md)) give the turn signals this builds on.

## Answer

| Condition | Claude Code | Codex | pi |
|---|---|---|---|
| 1. Wake an idle attended session | **met**: an async `Stop` hook with `asyncRewake` that exits 2 | **met**: `codex queue --thread <session> --message <text>` | **met**: the extension calls `pi.sendUserMessage` |
| 2. Deliver at a turn boundary | **met**: `UserPromptSubmit` `additionalContext`; `Stop` returning `block` | **met**: the same two hooks | **met**: `sendUserMessage` with `deliverAs: "followUp"` while a run is active |
| 3. Identify the session from a hook and from the MCP server | **met**: both are children of the agent process | **met, not by ancestry**: hooks carry `session_id`, and each MCP `tools/call` carries the thread, session and turn ids in `_meta` | **met**: the extension runs inside pi; the MCP server is pi's child |
| 4. pi loads an MCP server | — | — | **met, with a condition**: not with `--no-extensions`, and a project's file only in a trusted project |
| 5. Close a worker's sub-agents and outside configuration | **met** | **met**: hooks, the Human's MCP servers, sub-agents and app tools each have a setting | not tested: pi has no sub-agent facility of its own |
| 6. Setup can compute Codex's hook trust | — | **met through Codex's own interface**, from the source; not yet run | — |

## Observations

### Claude Code

- **Wake.** A `Stop` hook entry with `"async": true, "asyncRewake": true` keeps running after
  the turn ends. When it exits with code 2, its standard error becomes a new prompt: 8 s after
  the session went idle the hook exited, `UserPromptSubmit` fired with a **new** `prompt_id`, the
  model answered the text, and `Stop` followed with `stop_hook_active: true`. A new waiter starts
  with every `Stop`.
- **Boundary.** `additionalContext` from `UserPromptSubmit` reached the model (it answered a
  secret word it was only given there). A `Stop` hook answering
  `{"decision": "block", "reason": <text>}` made the model answer the text in the **same**
  `prompt_id`; `Stop` then fired a second time with `stop_hook_active: true`.
- **Identity.** Every hook process's parent and the MCP server's parent were the same `claude`
  process. The MCP server received the `env` given in `--mcp-config`.
- **Worker.** `claude -p --input-format stream-json --output-format stream-json --setting-sources
  project --strict-mcp-config --mcp-config <file> --permission-prompts none --disallowedTools
  "Agent Task"`: the `init` message listed no sub-agent tool and only the given MCP server; a
  `Bash` call was denied at once and listed in the result's `permission_denials`; the given MCP
  tool, allowed with `--allowedTools`, ran.
- **Project hooks.** `--setting-sources project` still runs hooks in the working directory's
  `.claude/settings.json`; adding `--settings '{"disableAllHooks": true}'` stopped a sentinel
  project hook (a follow-up run the same day).
- **Session end.** `/exit` gave `SessionEnd` with `reason: prompt_input_exit`.

### Codex

- **Wake.** With the interactive session idle, `codex queue --thread <session_id> --message
  <text>` returned at once; within 1 s the session started a turn with a **new** `turn_id`
  (`UserPromptSubmit`, then `Stop`) and answered the text.
- **Boundary.** The same hook answers as Claude Code worked: `additionalContext` reached the
  model; `block` continued the **same** `turn_id` and `Stop` fired again with
  `stop_hook_active: true`.
- **Identity.** The interactive `codex` runs its sessions on a **shared, managed app-server
  daemon** (`codex app-server --listen unix:// --managed-daemon`), one per `CODEX_HOME`, which
  outlives the terminal. Hooks and MCP servers are children of that daemon, not of the session.
  Hooks carry `session_id`; the MCP server receives nothing that names its session.
- **The managed daemon updated itself** to 0.173.0 during the spike, with
  `check_for_update_on_startup = false`, while `codex --version` still said 0.163.0.
- **MCP approval.** In the interactive session the first call to the MCP tool asked the person
  to allow the server. In a worker (`codex app-server` on stdio, `approvalPolicy: never`) the
  call failed ("requires approval, but approval policy is never") until the server entry had
  `default_tools_approval_mode = "approve"`; then it ran.
- **Worker.** `codex app-server --disable hooks`: no hook ran. `-c
  mcp_servers.<name>.env.<KEY>=…` reached the MCP server, whose parent was the worker process.
  No sub-agent tool was listed with or without `--disable multi_agent`, so the flag's effect was
  not shown. The worker was offered the account's ChatGPT app tools (`mcp__codex_apps__*`).
- **The Human's own MCP servers.** With a second server added to `config.toml`, a worker started
  it; with `-c mcp_servers.<name>.enabled=false` for that name, it did not start (a follow-up run
  the same day).
- **Hook trust.** Hooks in `$CODEX_HOME/hooks.json` (the user level, not a project) also need
  review: the interactive session showed "6 hooks are new or changed" and ran none until they
  were trusted. Trusting wrote one `[hooks.state."<file>:<event>:0:0"] trusted_hash =
  "sha256:…"` per hook; the hash differs per event for the same command and was not reproduced
  from the hook's JSON. The CLI has `--dangerously-bypass-hook-trust`.

### pi

- **Wake.** An extension that watched a file called `pi.sendUserMessage(text)` while idle: an
  `input` event with `source: extension`, a run, `agent_settled`.
- **Boundary.** The same call with `deliverAs: "followUp"` during a run queued the message
  ("Follow-up: …" on screen); **one** `agent_settled` closed the typed prompt and the follow-up
  together.
- **Identity.** The extension runs in pi's process and has its session id
  (`ctx.sessionManager.getSessionId()`); the MCP server's parent was pi.
- **MCP.** pi read `mcp.json` from its agent directory and gave the tool to the model as
  `mcp__spike__spike_ping` (with `exposure: direct`). With `--no-extensions` the server was not
  started and the model had no such tool. A project's `.pi/mcp.json` was ignored in an untrusted
  project, also with `--approve`.

### Codex, from its source

Read from tag `rust-v0.163.0` (commit `83086188`), paths under `codex-rs/`; the first two points
were then confirmed on the running agent.

- **MCP calls carry their session.** `tools/call` has `_meta` with `threadId`, `sessionId`,
  `callId` and `x-codex-turn-metadata` (`turn_id`, `session_id`, `thread_id`, `codex_version`, …)
  (`core/src/mcp_tool_call.rs`). Observed: a worker's call carried all of them. Each thread has
  its own MCP server processes (`codex-mcp/src/runtime.rs`, "thread-owned MCP runtime").
- **Closing sub-agents and app tools.** `multi_agent` is on by default and the model catalogue
  can turn sub-agents on regardless, so the reliable setting is `agents.enabled = false` with
  `features.multi_agent_v2 = false` (`core/src/config/mod.rs`); app tools go with
  `features.apps = false`. Observed: with those three `-c` settings a worker listed no
  `mcp__codex_apps__*` tool and no agent tool, and Descant's tool still ran.
- **Hook trust can be written through Codex.** The hash is SHA-256 of sorted, compact JSON of
  the hook after Codex fills in defaults, with the event name and without the file path
  (`hooks/src/engine/discovery.rs`, `config/src/fingerprint.rs`). The supported route is what
  Codex's own interface does: app-server `hooks/list` returns each hook's key and current hash,
  and `config/batchWrite` records `hooks.state` (`tui/src/hooks_rpc.rs`).
- **The managed daemon's updates** are set in `$CODEX_HOME/app-server-daemon/settings.json`
  (`{"updater": {"autoUpdateEnabled": false}}`), not in `config.toml`; the default checks every
  60 minutes. `codex app-server daemon update --from-cli` pins the daemon to the CLI's package.
- **`Stop` has no loop guard.** Every `block` re-enters the turn with `stop_hook_active: true`;
  the hook must stop blocking by itself (`core/src/session/turn.rs`).
- **`codex queue`** stores the message durably in the daemon and starts it as a new turn when
  the thread is next idle, never inside a running turn; after an interrupted turn it waits for
  the next idle. If the terminal closed, the message waits until the thread is resumed.

## What the designs must account for

1. **Waking is possible for all three agents**, each by its own path; the product's "replies
   wake it" promise stands.
2. **A `block` continuation is part of the same turn** for Claude Code and Codex. A batch given
   by `block` binds to the open turn, and the turn ends at the first `Stop` of that id that
   Descant does not answer with `block`. A wake starts a new turn: Claude Code reports it with
   `stop_hook_active: true` although no `block` preceded it, so that flag cannot tell the two
   apart.
3. **Attended Codex is identified by ids, not by process ancestry**: `session_id` in hooks and
   the same id in each MCP call's `_meta`.
4. **pi workers cannot use `--no-extensions` and MCP together.** Either Descant's own pi
   extension provides the tools, or pi workers load the Human's extensions.
5. **Codex hook trust can be recorded by setup through Codex's own app-server interface**, as
   Codex's dialog does, once the Human confirms; the format must not be hand-written.
6. **The Codex version that runs an attended session is the managed daemon's**, which updates
   itself unless its settings say otherwise. Version checks must ask the daemon, not the CLI.
7. **A `Stop` hook that delivers by `block` must bound its own repeats.**

## Changes to the Human's agent home

- `~/.claude.json` gained a project entry for the scratch folder (trust); left in place. The
  scratch session transcripts under `~/.claude/projects/` were deleted.
- Codex ran with `CODEX_HOME` in the scratch folder, with a copy of the credentials, deleted
  afterwards, and its daemon processes stopped. `~/.codex/models_cache.json` was refreshed by
  read-only `codex` commands run without that variable.
- pi's attended run used the Human's agent directory with sessions stored in the scratch
  folder; pi refreshed `~/.pi/agent/auth.json` itself. The MCP runs used a scratch agent
  directory with a copy of the credentials, deleted afterwards.

## Not observed

macOS; any other version; a hook or extension failing or timing out; several attended sessions
at once; whether `asyncRewake` survives `/clear` or compaction; `codex queue` to a session whose
terminal has closed.
