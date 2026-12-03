# ADR-001 — Kernel implementation language

| Field | Value |
|---|---|
| Status | Draft |
| Owner | Repository owner |
| Created | 2026-12-03 |
| Decides | Q-001 of the [Descant PRD](../product/descant-prd.md) |
| Supersedes | none |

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
2. **Piggery already demonstrates the whole daemon shape in Go**: one binary, a SQLite file, a
   local socket, a process runner with one codec per coding agent, and embedded JavaScript
   extensions.
3. **paseo-room's reusable code is TypeScript**: scope grammar and overlap, assignment state
   projection, acceptance rules, and their tests.

## Decision drivers

| # | Driver | From |
|---|---|---|
| D1 | Supervise process trees correctly: own process group, bounded writes to a worker's input, identity-checked kill, exit reaping | REQ-002, REQ-014, REQ-024 |
| D2 | Crash-consistent transactional store | REQ-002, REQ-016 |
| D3 | State machines whose illegal transitions are hard to write | REQ-013, REQ-015, REQ-023 |
| D4 | One install step with no runtime prerequisite | PRD §8 Installability |
| D5 | An operating-system sandbox for workers | REQ-029 |
| D6 | Reuse of existing code and tests | cost |
| D7 | Shared types with the JavaScript adapters | REQ-006 |
| D8 | Speed of change, including code written by agents | cost |
| D9 | The maintainer's fluency | cost — **not yet known for Rust** |

## Options

### A. TypeScript on Node

- **For:** D6 is strongest: paseo-room's domain code and tests port almost directly. D7 is free,
  since kernel and adapters share types. D8 is fastest for the current maintainer. SQLite is
  built in: `node:sqlite` loaded without a flag on Node 24.22 in a local check (its status on
  Node 22 was not checked).
- **Against:** D4 fails as stated: the user needs a compatible Node, and Claude Code and Codex no
  longer guarantee one is present. D1 is where Node is weakest: process groups, verified kills
  and bounded pipe writes need native helpers or shelling out. D5 can only be done by launching an
  external tool. A daemon that must not lose state runs on a runtime the user may upgrade under
  it.

### B. Go

- **For:** lowest delivery risk. Piggery shows every piece working: D1, D2 and D4 on Linux, macOS
  and experimentally Windows. Concurrency for many child processes is simple. Fast builds help D8.
- **Against:** D3 relies on discipline and tests: no sum types, no exhaustive matching, so an
  unhandled state compiles. D5 needs a re-executed helper or an external tool. D6 means rewriting
  paseo-room's domain code. D7 needs generated types.

### C. Rust

- **For:** D3 is strongest: the ack and assignment state machines can be enums the compiler checks
  exhaustively, which is where this product's worst bugs would be. D5 is in reach inside the same
  binary; the `landlock` crate (0.4.8) wraps the Linux facility directly. D2 has `rusqlite`
  (0.43.0) with SQLite compiled in. D4 holds: a native binary can still be installed through npm,
  as `@openai/codex` does with per-platform packages. An official MCP SDK exists (`rmcp`).
- **Against:** D8 is slowest: longer builds and more ceremony per change. D1 is achievable but
  asynchronous process supervision is more intricate than in Go. D6 means rewriting paseo-room's
  domain code, as with Go. D7 needs generated types. D9 is unknown, and a kernel in a language the
  maintainer reads slowly is a standing risk no compiler removes.

### Summary

| Driver | TypeScript | Go | Rust |
|---|---|---|---|
| D1 process supervision | weak | proven | good |
| D2 store | good | proven | good |
| D3 state-machine safety | fair | weak | strong |
| D4 single install | fails | strong | strong |
| D5 sandbox | external only | helper needed | in-process |
| D6 reuse | strong | none | none |
| D7 shared adapter types | free | generated | generated |
| D8 speed of change | fast | fast | slow |
| D9 maintainer fluency | high | unknown | unknown |

## Proposed decision

**Rust for the kernel, TypeScript for the in-agent adapters, with the wire format defined once as
a schema from which both sides' types are generated.** This is proposed, not decided; the spike
below confirms or reverses it.

Reasoning:

- TypeScript is set aside for the kernel because it fails D4 and is weakest on D1 and D5, the
  three places where a daemon differs from a CLI. Its real advantage, D6, is smaller than it
  looks: the code worth keeping is pure domain logic, while the store and control plane it was
  written against both change. paseo-room's tests carry over as the specification in any
  language.
- Between Go and Rust the trade is delivery risk against correctness margin. Go reaches Phase 1
  sooner, with Piggery as a working reference. Rust buys compiler-checked state machines (D3) and
  an in-process sandbox (D5), which are the two things Descant claims to do better than both prior
  products.
- That trade favours Rust only if D9 does not turn against it. **If the maintainer is not
  comfortable reviewing Rust, choose Go.** The compiler helps agents write Rust that builds; it
  does not help a person judge a design they read slowly.

## Validation spike

Timebox: five working days. Throwaway code.

| # | Proves | Pass condition |
|---|---|---|
| S1 | D1 | A worker for each of two coding agents runs in its own process group; a batch is written to its input with a bounded wait; its turn end is detected; the whole tree is killed after an identity check. |
| S2 | D2, D3 | A send, a delivery and an acknowledgement are stored transactionally; a kill at each step leaves a consistent store; an illegal transition does not compile. |
| S3 | D4 | Release binaries for Linux x64, Linux arm64 and macOS arm64 install with one command on a machine with no Rust toolchain. |
| S4 | D7 | A pi extension calls the daemon over the local channel using types generated from the schema. |
| S5 | D5 | A child process started by the daemon cannot write outside one directory on Linux. macOS is recorded as supported, partial or unsupported. |

**Reversal rule:** if S1 or S2 is not passing by the end of the timebox, or the maintainer judges
the spike code harder to review than expected, the decision becomes Go and this ADR is amended
before acceptance. S5 failing on macOS does not reverse the decision; it feeds PRD Q-004.

## Consequences

If accepted as proposed:

- The repository holds two toolchains: Rust for the kernel and Node for adapters and their tests.
- The wire schema becomes a versioned artifact with its own compatibility rule (PRD REQ-032).
- paseo-room's domain rules are re-expressed in Rust, with its test cases ported as the
  specification; attribution is recorded where logic is carried over.
- Release engineering must produce per-platform binaries from the first public version.
- Contributors who know only TypeScript can work on adapters and scores, not the kernel.

## Open points for the owner

1. How fluent are you in Rust, and in Go? This is D9 and can decide the ADR on its own.
2. Is the five-day spike acceptable before any Technical Design is written, or should the design
   proceed in parallel on the language-neutral parts (data model, state machines, wire schema)?

## Revision History

| Date | Author | Change |
|---|---|---|
| 2026-12-03 | Bytes | Created Draft with Rust proposed, conditional on the spike and on D9. |
