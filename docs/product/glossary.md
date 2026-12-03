---
type: glossary
status: draft
owner: Repository owner
summary: The one word Descant uses for each concept, and the words it avoids.
---

# Glossary

One term per concept. Code, documents, work items and role text all use the term on the left.
This file becomes `active` with the product PRD.

Both prior products use *gate* for different things, so Descant does not use the word at all:
say *verification* for a repository's own check and *enforcement* for a permission check.

| Term | Meaning | Do not say |
|---|---|---|
| Score | The file that declares a team's shape and rules |  |
| Role | A named position in a score with its permissions |  |
| Participant | One seat in a running team: an agent session, a started worker, or the Human |  |
| Mail | A durable message from one participant to another |  |
| Assignment | A typed piece of delegated work with a recorded lifecycle |  |
| Candidate | The immutable commit a writer hands back |  |
| Verification | The repository's own named check, run by Descant against a candidate | gate, check gate |
| Lease | The right to write within a declared scope of one repository | lock |
| Isolation level | What separates a worker from the rest of the machine: `none`, `worktree`, `sandbox` | containment (for `none` and `worktree`) |
| Enforcement | A permission check Descant itself performs against the score | gate |
