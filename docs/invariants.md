---
type: invariants
status: draft
owner: Repository owner
summary: The rules about mail, authorization, structure, network, secrets and workers that must always hold, each with the check that enforces it.
---

# Invariants

## Decisions needed from the owner

1. **Make this file `active`:** each rule below was a proposal of FEAT-002's design and is now
   enforced by the checks named, with the gaps marked.

A rule belongs here when breaking it corrupts data, loses work, opens a security hole or breaks
a promise to a user. `not enforced yet` is an open risk, to be closed with a test or a check.

| ID | Rule | Enforced by |
|---|---|---|
| INV-001 | Mail is acknowledged only by a completed turn of the turn it was offered in. | Compile-fail tests that the proof and batches cannot be built or reused outside `domain` (`crates/domain/tests/compile.rs`); lifecycle property tests (`crates/domain/tests/properties.rs`) and `crates/domain/tests/lifecycle.rs`; the store's write rule (`crates/store/src/write.rs`) and its tests (`crates/store/tests/write_rule.rs`, `differential.rs`); each agent's transcript tests (`crates/agents/tests/{claude_code,codex,pi}.rs`) |
| INV-002 | Every mail is committed before any delivery, and a crash at any step loses none. | Crash tests at each step of send, offer, write, bind and settle (`crates/store/tests/crash.rs`; `crates/daemon/tests/workers.rs`, `a_daemon_killed_at_each_step_of_*delivery_*`; `crates/daemon/tests/restart.rs`) |
| INV-003 | Every control-channel method has an authorization decision. | The exhaustive `Call::action` match with catch-all arms denied (`crates/protocol/src/lib.rs`); `domain::authorize` tests and `crates/daemon/tests/enforcement.rs` |
| INV-004 | Crate dependencies point one way; `domain` uses no external crate at run time; only `store` reaches the database. | `cargo xtask check-deps`, in `verify` (`xtask/src/deps.rs`, `xtask/tests/check_deps.rs`). `std` I/O inside `domain` is not checked: not enforced yet |
| INV-005 | The daemon opens no network connection. | `cargo xtask offline`, in `verify`: the scenario tests in a namespace with no network (`xtask/src/offline.rs`); skipped, never passed, where the system forbids the namespace |
| INV-006 | No mail body or credential is written to a log. | Body, credential and mail-text types whose `Debug` hides the content and that have no `Display` (`crates/store/tests/send.rs`, `crates/protocol/tests/wire.rs`); the Human's credential is checked absent from the daemon's log, arguments and environment (`crates/cli/tests/daemon.rs`). A scan of the log for mail bodies and worker credentials: not enforced yet |
| INV-007 | Every non-final state of a mail, turn or worker has a reason and an acting party. | `domain::waiting`'s exhaustive matches with `clippy::wildcard_enum_match_arm` denied in `domain`; its tests and `crates/daemon/tests/status.rs` |
| INV-008 | A worker runs none of the Human's hooks, MCP servers, extensions or settings, and the Human's agent configuration is left unchanged. | Launch-argument tests (`crates/agents/tests/{claude_code,codex,pi}.rs`); `a_worker_inherits_nothing_of_a_claude_code_session` (`crates/daemon/tests/workers.rs`); with the real agents, `*_runs_none_of_the_humans_configuration` in `crates/daemon/tests/real_*.rs` |
