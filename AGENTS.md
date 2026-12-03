# AGENTS.md

## What this repository is

Descant: a standalone local product that coordinates coding agents (pi, Claude Code, Codex) as
teams whose shape is a *score* file, with an acknowledged mailbox and a typed work ledger.
No code exists yet; the project is in documentation.

## Commands

The stack is set by D-001: Rust for the kernel, TypeScript for the in-agent adapters. No build or
test commands exist until the first code lands; do not assume one.

| To | Run |
|---|---|
| check the docs | `python3 tools/docs_lint.py .` (copied from the `shaping-work` skill; copy again when the skill changes) |
| check for words the glossary rules out | `python3 tools/check_words.py .` |
| see or change work-item status | `python3 tools/work_items.py ready\|set <plan.md> …` (copied from the `delivering-work` skill) |

## Work items

No tracker yet: status is in `work-items.md` beside each plan and changes only through
`tools/work_items.py`. Change this section when a tracker is chosen.

## What to read

| When you are about to | Open |
|---|---|
| do anything for the first time here | [docs/product/prd.md](docs/product/prd.md) §1–4 and [docs/product/glossary.md](docs/product/glossary.md) |
| propose or rely on a structural choice | [docs/decisions.md](docs/decisions.md) |
| find out what is settled | each document's `status`; `draft` is not a basis for work, and each draft opens with the decisions it needs from the owner |
| work on a feature | that feature's folder under `docs/features/`; `archived` ones are history |
| work on adapters, turns or acknowledgement | `docs/research/turn-events-*.md` and `spike-attended-sessions.md`: what each coding agent actually signals and accepts |
| rely on any other research result | `docs/research/`: dated evidence, not rules |

## Rules

- Documents are written in English and follow the conventions of the `product-stewardship`,
  `shaping-work` and `delivering-work` skills (`references/conventions.md` in each): frontmatter
  on every file under `docs/`, the three statuses, the registered identifiers, one home per fact.
- Only the repository owner makes the product PRD or a decision `active`.
- The product PRD says what, why and for whom. Schemas, signatures and technology choices
  belong in a design or a decision.
- When a document and the code disagree, stop and report it; do not guess which is right.
