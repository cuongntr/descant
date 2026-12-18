---
type: research
status: archived
owner: Repository owner
summary: First direction and context-health review of Descant's documentation, before any code; what to correct in the living set so it stays true over a long build.
---

# Direction review 001

Scope: everything at commit `c9b7f38`: `AGENTS.md`, the product PRD, the glossary, the
decision register with the long form of D-001, and `tools/docs_lint.py`. No code exists, so question 1 (are we building what the PRD says)
and the architecture part of question 2 have nothing to examine yet. `docs_lint` reports
0 errors, 0 warnings; every finding below is one the lint cannot see.

## Verdict: CORRECT COURSE

The direction is coherent and the layout already follows the conventions. The defects are
small, but four of them are facts with two homes that already disagree, and that is how a
living set stops being trusted. Fix them before Phase 0 work starts writing against them.

## Decisions the owner must make

1. **Where Phase 0 lives.** Phase 0 has two pieces of work (the D-001 spike and the turn-end
   qualification of pi, Claude Code and Codex), and no document says where either is planned or
   tracked. `AGENTS.md` says status lives in `work-items.md` beside each plan, but there is no
   plan. Options: (a) one feature `FEAT-001-qualification` with a plan and two work packages,
   results recorded under `docs/research/`; (b) two research notes with no feature folder.
   **Recommendation: (a)**, because the turn-end result can move an agent out of Phase 1 by a
   PRD change, which is an owner decision that needs a traceable source.
2. **The answers D-001 is waiting on** (Rust/Go fluency, spike before or in parallel with the
   design). Unchanged by this review; listed because everything in Phase 1 waits on them.

## Corrections to the living set

Ranked by how likely each is to mislead a fresh agent.

| # | Where | Defect | Correction |
|---|---|---|---|
| 1 | PRD G-003, REQ-024, REQ-037, Phase 1 exit | "The fault matrix" is cited four times and defined twice, differently. G-003 lists *worker crash, agent hang, interrupted turn, daemon kill and restart*; REQ-024 lists *worker crash, never reports turn end, stops reading input, daemon kill, pending permission prompt*. | Define the matrix once, as a short named list in the PRD (§8 or its own subsection), the union of both; every other place links to it. When code exists it becomes a test suite and the PRD links to that. |
| 2 | PRD "Decisions needed" item 2, the open question on the kernel language, REQ-044; D-001 line 10 | Item 2 says the language is "Decided on D-001", but D-001 is only proposed. The language question is still listed as open and restates the options D-001 already holds. Conventions: once a question has a `D` number, the question is removed. | Remove the question. Item 2 becomes "Accept or reverse the D-001 proposal". REQ-044 and D-001 cite D-001 only. |
| 3 | `AGENTS.md` line 7, PRD line 11 | "`bytes-flow` is only the directory name": the directory is now `descant`. | Delete the sentence in both places. |
| 4 | PRD REQ-005 acceptance; glossary | "A verification command" names a Descant self-diagnostic, but the glossary reserves *verification* for the repository's own check run against a candidate. It is the same diagnostic as REQ-043. | Say "the health command (REQ-043)". |
| 5 | PRD REQ-032, REQ-033, Actors | "The room" is a word borrowed from an earlier tool and is not in the glossary; elsewhere the PRD says *team*. | Say *team* (or define a term for "all of Descant's state" if that is what is meant) and add *room* to a "Do not say" column. |
| 6 | Glossary | Core terms the PRD relies on are undefined: *team, worker, the Human, turn, acknowledge, handback, scope, override, work rules, stall rule, adapter, daemon/kernel*. Seven of ten rows have an empty "Do not say" column. | Add the missing rows; fill "Do not say" where earlier tools used another word (e.g. *room* for team, *lock* for lease). This is the cheapest drift prevention available before code. |
| 7 | PRD §8 | REQ-036 to REQ-044 are assigned to no phase, and several have no pass/fail acceptance (REQ-038, REQ-041, REQ-042). | Add one line: quality requirements apply from the phase that first delivers the behaviour they constrain; give each a checkable acceptance, as the functional table does. |
| 8 | D-001 Consequences | Cites REQ-032 for the adapter wire schema. REQ-032 is the read API for other programs; the adapter channel has no requirement. | Cite REQ-006, or note that the wire contract is a design matter with no PRD requirement. |
| 9 | PRD "Route" section | A shaping-work artefact; it describes how documents will be produced, which belongs in the roadmap or a feature, and it will be stale after Phase 0. | Remove it when the PRD is accepted; the phase table already carries the order. |

## Rules that should move from prose into a check

- **"Do not use the word *gate*"** (`AGENTS.md`, glossary) and every future "Do not say" entry:
  a short script in `tools/` that greps `docs/` (and later the code) for the glossary's
  forbidden words. Then the `AGENTS.md` rule can be deleted, since the check carries it.
- **Principles 4, 5, 6 and 9** (one delivery path; ack only on completed turn; nothing waits
  without an owner; evidence over assertion) are the product's invariants. Do not write
  `docs/invariants.md` yet; create it with the first design, each row naming the test that
  enforces it or `not enforced yet`.

## What not to add yet

`docs/architecture/overview.md`, `docs/invariants.md` and `docs/roadmap.md` should not be
created before there is structure to describe or more ordering than the PRD's phase table
carries. Written now they would be read as fact.

## Fresh-agent check

From `AGENTS.md` and the living set alone: what the product is, for whom and what it will not
do is answered well (PRD §1–4). Which rules must never break is answered only as principles,
with no way to detect a breach, which is expected before code. **What comes next is not
answerable**: nothing names the Phase 0 work or where it is tracked (decision 1 above).

## Not examined

Any code (none exists); whether the PRD's claims about existing tools are
accurate; the crate and Node version facts in D-001; trademark status of the name (Q-002).
