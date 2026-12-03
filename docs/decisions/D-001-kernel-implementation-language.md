---
type: decision
status: draft
owner: Repository owner
summary: Which language Descant's kernel is written in; Rust is proposed, with TypeScript adapters, to be confirmed or reversed by a five-day spike.
---

# D-001 — Kernel implementation language

Decides the kernel language that the [product PRD](../product/prd.md) leaves open (Phase 0,
REQ-044). Supersedes nothing.

The owner has settled how it is confirmed: the spike runs before any Technical Design is
written (FEAT-001), within five working days.

## Context

Descant's kernel is a long-lived local daemon. It owns one transactional store, starts and stops
coding-agent processes, delivers mail into them, enforces a score, and runs state machines where
a wrong transition loses work silently (PRD REQ-013, REQ-016, REQ-023). The language is chosen
once and is expensive to change.

Three facts bound the choice whatever is picked:

1. **Part of the product is JavaScript in any case.** pi and opencode load extensions in their
   own process, written in TypeScript or JavaScript. Claude Code and Codex are reached through
   hooks and an MCP server, which may be any language. So the kernel talks to thin in-agent
   adapters over a local channel, and the wire format between them is a contract of its own.
2. **This daemon shape is well trodden in Go**: one binary, a SQLite file, a local socket, a
   process runner with one codec per coding agent, and embedded JavaScript extensions have all
   been built that way in existing open-source tools.
3. **The owner's earlier domain code is TypeScript**: scope grammar and overlap, assignment
   state projection, acceptance rules, and their tests.

## Decision drivers

| # | Driver | From |
|---|---|---|
| 1 | Supervise process trees correctly: own process group, bounded writes to a worker's input, identity-checked kill, exit reaping | REQ-002, REQ-014, REQ-024 |
| 2 | Crash-consistent transactional store | REQ-002, REQ-016 |
| 3 | State machines whose illegal transitions are hard to write | REQ-013, REQ-015, REQ-023 |
| 4 | One install step with no runtime prerequisite | REQ-044 |
| 5 | An operating-system sandbox for workers | REQ-029 |
| 6 | Reuse of existing code and tests | cost |
| 7 | Shared types with the JavaScript adapters | REQ-006 |
| 8 | Speed of change, including code written by agents | cost |
| 9 | The maintainer's fluency | cost — fluent in Go, new to Rust |

## Options

### A. TypeScript on Node

- **For:** driver 6 is strongest: the earlier domain code and tests port almost directly. driver 7 is free,
  since kernel and adapters share types. driver 8 is fastest for the current maintainer. SQLite is
  built in: `node:sqlite` loaded without a flag on Node 24.22 in a local check (its status on
  Node 22 was not checked).
- **Against:** driver 4 fails as stated: the user needs a compatible Node, and Claude Code and Codex no
  longer guarantee one is present. driver 1 is where Node is weakest: process groups, verified kills
  and bounded pipe writes need native helpers or shelling out. driver 5 can only be done by launching an
  external tool. A daemon that must not lose state runs on a runtime the user may upgrade under
  it.

### B. Go

- **For:** lowest delivery risk. Existing Go daemons of the same shape show driver 1, driver 2 and driver 4
  working on Linux, macOS and experimentally Windows. Concurrency for many child processes is simple. Fast builds help driver 8.
- **Against:** driver 3 relies on discipline and tests: no sum types, no exhaustive matching, so an
  unhandled state compiles. driver 5 needs a re-executed helper or an external tool. driver 6 means rewriting
  the earlier domain code. driver 7 needs generated types.

### C. Rust

- **For:** driver 3 is strongest: the ack and assignment state machines can be enums the compiler checks
  exhaustively, which is where this product's worst bugs would be. driver 5 is in reach inside the same
  binary; the `landlock` crate (0.4.8) wraps the Linux facility directly. driver 2 has `rusqlite`
  (0.43.0) with SQLite compiled in. driver 4 holds: a native binary can still be installed through npm,
  as `@openai/codex` does with per-platform packages. An official MCP SDK exists (`rmcp`).
- **Against:** driver 8 is slowest: longer builds and more ceremony per change. driver 1 is achievable but
  asynchronous process supervision is more intricate than in Go. driver 6 means rewriting the earlier
  domain code, as with Go. driver 7 needs generated types. driver 9 is against it: this is the
  maintainer's first Rust project, and a kernel in a language the maintainer reads slowly is a
  standing risk no compiler removes.

### Summary

| Driver | TypeScript | Go | Rust |
|---|---|---|---|
| 1 process supervision | weak | proven | good |
| 2 store | good | proven | good |
| 3 state-machine safety | fair | weak | strong |
| 4 single install | fails | strong | strong |
| 5 sandbox | external only | helper needed | in-process |
| 6 reuse | strong | none | none |
| 7 shared adapter types | free | generated | generated |
| 8 speed of change | fast | fast | slow |
| 9 maintainer fluency | high | high | new |

## Proposed decision

**Rust for the kernel, TypeScript for the in-agent adapters, with the wire format defined once as
a schema from which both sides' types are generated.** This is proposed, not decided; the spike
below confirms or reverses it.

Reasoning:

- TypeScript is set aside for the kernel because it fails driver 4 and is weakest on driver 1 and driver 5, the
  three places where a daemon differs from a CLI. Its real advantage, driver 6, is smaller than it
  looks: the code worth keeping is pure domain logic, while the store and control plane it was
  written against both change. The earlier tests carry over as the specification in any
  language.
- Between Go and Rust the trade is delivery risk against correctness margin. Go reaches Phase 1
  sooner, with existing Go daemons of the same shape as working references. Rust buys compiler-checked state machines (driver 3) and
  an in-process sandbox (driver 5), which are the two things Descant claims to do better than the tools
  that exist today.
- Driver 9 favours Go: the maintainer is fluent in Go and new to Rust. **The owner chooses
  Rust anyway, as a deliberate investment in the language**, and accepts that the kernel will be
  slower to review at first. The compiler helps agents write Rust that builds; it does not help a
  person judge a design they read slowly. That cost is limited by keeping the riskiest logic
  (the acknowledgement and assignment state machines) in the form where Rust's checks do the
  most work, by existing Go daemons of the same shape remaining readable references, and by the
  reversal rule below.

## Validation spike

Timebox: five working days. Throwaway code.

| # | Proves | Pass condition |
|---|---|---|
| 1 | driver 1 | A worker for each of two coding agents runs in its own process group; a batch is written to its input with a bounded wait; its turn end is detected; the whole tree is killed after an identity check. |
| 2 | driver 2, driver 3 | A send, a delivery and an acknowledgement are stored transactionally; a kill at each step leaves a consistent store; an illegal transition does not compile. |
| 3 | driver 4 | Release binaries for Linux x64, Linux arm64 and macOS arm64 install with one command on a machine with no Rust toolchain. |
| 4 | driver 7 | A pi extension calls the daemon over the local channel using types generated from the schema. |
| 5 | driver 5 | A child process started by the daemon cannot write outside one directory on Linux. macOS is recorded as supported, partial or unsupported. |

**Reversal rule:** if check 1 or check 2 is not passing by the end of the timebox, the owner
either extends the timebox once or the decision becomes Go and this file is amended before
acceptance; the spike note records which. At the end of the spike
the owner also records whether the spike code could be reviewed with confidence; if not, the
owner decides between Go and continuing in Rust with an independent reviewer for kernel code.
Check 5 failing on macOS does not reverse the decision; it feeds PRD Q-004.

## Consequences

If accepted as proposed:

- The repository holds two toolchains: Rust for the kernel and Node for adapters and their tests.
- The wire schema between kernel and adapters becomes a versioned artifact with its own
  compatibility rule; PRD REQ-006 depends on it. No PRD requirement names it; the design does.
- The earlier domain rules are re-expressed in Rust, with their test cases ported as the
  specification. Code taken from another project keeps that project's license notice.
- Release engineering must produce per-platform binaries from the first public version.
- Contributors who know only TypeScript can work on adapters and scores, not the kernel.
- While the maintainer learns Rust, kernel changes take longer to review; work packages that
  touch the kernel's state machines get an independent review in addition to the owner's.
