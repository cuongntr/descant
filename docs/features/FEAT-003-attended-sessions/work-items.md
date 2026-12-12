---
type: work-items
status: archived
owner: <owner>
summary: Status of the work packages in plan.md, for a project without a tracker.
feature: FEAT-003
---

Changed only through `work_items.py set`. The plan holds content and order; this file holds status.

| WP | Status | Evidence |
|---|---|---|
| WP-001 | done | done — 39e621f — full verification pass at tree 2060aa18 — check: PASS by Codex GPT-6 (round 4) |
| WP-002 | done | 31a1b45, tree 29a110ab, cargo xtask verify pass; owner fixed the round-3 finding in the package |
| WP-003 | done | a8587c1, tree 7d0e6642, cargo xtask verify pass; owner decided the round-3 findings |
| WP-004 | done | 12621c5 on tree ab8617c86f71da0bcfb4c02317b5c7e1dbb54b51: cargo xtask verify passed; tests in crates/cli/tests/attended_mcp.rs and mcp.rs, pi extension test; three check rounds, the last finding fixed by the owner's choice |
| WP-005 | done | a2313c7 on tree 548687790434f3fb679a0b796ce92ed65266f343: cargo xtask verify passed; cli tests/waking.rs (9), daemon waking unit tests, domain waiting test; three check rounds, the last fixed by the owner's choice |
| WP-006 | done | done — d56b34a — full verification pass at tree e873214d1091bb4ee073954a5941f9f3d21f8bb0 — check: three Codex rounds, round 3 fixed by the owner's choice |
| WP-007 | done | done — 0f36f2e — full verification and the real test pass at tree 559a39a03d1efde9f12727e56cbfbd80d749a275 — check: not required (integration) |
| WP-008 | done | commit 63cf45f; cargo xtask verify pass; Codex check 3 rounds |
| WP-009 | done | commit a191d4c; cargo xtask verify pass; Codex check 3 rounds |
| WP-010 | done | commit feebb56; cargo xtask verify pass; Codex check 2 rounds |
| WP-012 | done | a536619, tree 8bd3e8ed, cargo xtask verify pass, independent check PASS at round 3 |
| WP-013 | done | cd89b27, tree 0f8c884c, cargo xtask verify pass; the five real attended tests pass with the three real agents |
| WP-014 | done | cbad5f5 — full verification pass at tree fb4c3fbb4c43; exit suite recorded in docs/research/exit-suite-2026-12-12.md — check: not required |
| WP-015 | done | done — v0.0.2 at 99519ae — exit suite with real agents pass, release run 48360497748 install check pass on three platforms — draft for the owner to publish |
