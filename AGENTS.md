# AGENTS.md

## What this repository is

Descant: a standalone local product that coordinates coding agents (pi, Claude Code, Codex) as
teams whose shape is a *score* file, with an acknowledged mailbox and a typed work ledger.
`bytes-flow` is only the directory name. No code exists yet; the project is in documentation.

Read [docs/product/descant-prd.md](docs/product/descant-prd.md) first. It owns the Routing
Decision, the vocabulary, the requirements and the phase roadmap.

## Documentation

- Written in English.
- Layout: `docs/product/` (PRDs), `docs/adr/` (`ADR-NNN-<topic>.md`), `docs/design/` (technical
  designs), `docs/plans/` (implementation plans and `<feature>-change-NNN-<short>.md` deltas).
- Status lifecycle: Draft → Review → Accepted → Active → Superseded → Archived. Only the
  repository owner moves a PRD or ADR to Accepted.
- An approved plan is never edited in place; record a delta-change beside it.
- A PRD says what, why and for whom. Schemas, signatures and technology choices belong in a
  design or an ADR.

## Current state

- PRD: Review, awaiting the owner's acceptance.
- [ADR-001](docs/adr/ADR-001-kernel-implementation-language.md) (kernel language): Draft. No
  stack, build or test commands exist until it is Accepted; do not assume one.
- Technical Design and Implementation Plan: not started; blocked on the two items above.

## Vocabulary rule

Do not use the word *gate*. Piggery and paseo-room use it for different things. Say
*verification* for a repository's check and *enforcement* for a permission check.
