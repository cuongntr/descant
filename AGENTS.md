# AGENTS.md

## What this repository is

Descant: a standalone local product that coordinates coding agents (pi, Claude Code, Codex) as
teams whose shape is a *score* file, with an acknowledged mailbox and a typed work ledger.
A Rust workspace (`crates/`, one binary `descant`) and a TypeScript extension for pi
(`adapters/pi`); how they fit is in [docs/architecture/overview.md](docs/architecture/overview.md).

## Commands

The stack is set by D-001: Rust for the kernel, TypeScript for the in-agent adapters. The Rust
toolchain is pinned in `rust-toolchain.toml`.

| To | Run |
|---|---|
| verify a change before handing it back (format, clippy pedantic, tests, dependency direction) | `cargo xtask verify` |
| build or test the pi extension alone (Node 24; `verify` runs both and fails when the committed bundle is stale) | `npm ci`, then `npm run generate && npm run build`, `npm test` in `adapters/pi` |
| run the offline scenarios (AC-013) with no network, in an unprivileged namespace; prints `SKIPPED` where the system forbids one (`verify` runs it last) | `cargo xtask offline` |
| run the exit suite of FEAT-002, FEAT-003 and FEAT-004 with the real agents (spends their quota; needs the three `DESCANT_REAL_*` settings, which the workers' `real_*` tests and the real attended tests in `crates/cli/tests/real_attended*.rs` read, plus cargo-dist 0.34.0 and docker for the release's install on a clean container, and `gh` to download release v0.0.2 for `upgrade-check`), recorded under `docs/research/` | `cargo xtask exit` |
| migrate state written by release v0.0.2's own binary with this tree's (part of `exit`) | `cargo xtask upgrade-check` |
| list, make (`--yes`) or take out (`--remove --yes`) the entries that let your own agents' sessions attend teams; use `DESCANT_STATE_DIR` and the agents' home variables to keep your own files out of a trial | `descant setup` |
| check the crate dependency direction alone | `cargo xtask check-deps` (rules in `xtask/src/deps.rs`) |
| test one crate | `cargo test -p descant-<crate>` |
| build the binary | `cargo build -p descant-cli` (produces `descant`) |
| build the release archives and installer locally | `dist build` ([cargo-dist](https://github.com/axodotdev/cargo-dist) 0.34.0; settings in `dist-workspace.toml`) |
| install a built release on a clean Linux container | `sh tools/install-check-container.sh ubuntu:24.04 target/distrib` |
| check the docs (no script: the skill lists the measurements) | follow "Checking the documents" in `<skills>/product-stewardship/references/conventions.md` |
| check for words the glossary rules out | `python3 tools/check_words.py .` |
| see or change work-item status, log a handing-back or check | `python3 <skills>/delivering-work/scripts/work_items.py ready\|set\|log <plan.md> …` |

`<skills>` is the folder your harness installed the skills in (`~/.agents/skills` with
`npx skills`). `work_items.py` is the only script the skills ship; run it from there and do
not copy it into this repository: a copy falls behind the skill's text.

## Work items

No tracker yet: status is in `work-items.md` beside each plan and changes only through the
`delivering-work` skill's `work_items.py`. Change this section when a tracker is chosen.

## What to read

| When you are about to | Open |
|---|---|
| do anything for the first time here | [docs/product/prd.md](docs/product/prd.md) §1–4 and [docs/product/glossary.md](docs/product/glossary.md) |
| change the code | [docs/architecture/overview.md](docs/architecture/overview.md) and [docs/invariants.md](docs/invariants.md) |
| propose or rely on a structural choice | [docs/decisions.md](docs/decisions.md) |
| pick or order what comes next | [docs/roadmap.md](docs/roadmap.md) |
| find out what is settled | each document's `status`; `draft` is not a basis for work, and each draft opens with the decisions it needs from the owner |
| work on a feature | that feature's folder under `docs/features/`; `archived` ones are history |
| work on adapters, turns or acknowledgement | `docs/research/turn-events-*.md` and `spike-attended-*.md`: what each coding agent actually signals and accepts |
| rely on any other research result | `docs/research/`: dated evidence, not rules |
| change what Descant runs to verify a candidate of this repository | `.descant/verification.toml` (D-013): `cargo xtask verify`, read at each assignment's base |

## Rules

- Documents are written in English and follow the conventions of the `product-stewardship`,
  `shaping-work` and `delivering-work` skills (`references/conventions.md` in each): frontmatter
  on every file under `docs/`, the three statuses, the registered identifiers, one home per fact.
- Only the repository owner makes the product PRD or a decision `active`.
- The product PRD says what, why and for whom. Schemas, signatures and technology choices
  belong in a design or a decision.
- When a document and the code disagree, stop and report it; do not guess which is right.
