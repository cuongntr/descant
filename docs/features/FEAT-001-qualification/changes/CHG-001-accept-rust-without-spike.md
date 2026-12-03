---
type: change
status: archived
owner: Repository owner
summary: The owner accepts D-001 (Rust kernel) without the five-day spike; WP-001 is dropped and the spike's checks move to the first Phase 1 design.
feature: FEAT-001
---

# CHG-001 — Accept Rust without the spike

## What changes

- **D-001** is in force as proposed: Rust for the kernel, TypeScript for the in-agent adapters,
  one wire schema from which both sides' types are generated. Its validation spike is no longer
  a condition of acceptance.
- **REQ-101, AC-001 and WP-001** are dropped from this feature.
- The spike's five checks (process supervision, a crash-consistent store with illegal
  transitions that do not compile, a single install step, generated adapter types, an
  operating-system sandbox) become checks that the first Phase 1 design must prove early, as
  D-001 now states.

## Why

The owner chooses Rust as the long-term language and will learn it alongside the work. What
matters to them is a structure that is sound and easy to extend over years, not a
reversibility test. The turn-event qualification (WP-002 to WP-004) found nothing that depends
on the kernel language.

## Effect on work

- WP-001 is removed from the plan and its work item is closed as dropped by this change.
- FEAT-001 closes with WP-002 to WP-004.
- The first Phase 1 design carries the five checks among its earliest work packages.

## Approval

- Approved by: Repository owner, in conversation, 2026-12-03
- Decision: approved
