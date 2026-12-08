-- Version 2 (FEAT-002/WP-014): closing a team, and why a worker stopped, for `status` and the
-- waiting view.

-- When the team was closed, in seconds since the Unix epoch; NULL while it is open. A closed
-- team takes no call, and keeps its record, mail and participants.
ALTER TABLE team ADD COLUMN closed_at INTEGER;

-- Why a worker last stopped, in words; NULL for the Human and for a worker that never stopped.
ALTER TABLE participant ADD COLUMN stopped_why TEXT;

-- `status` reads a team's latest refusals, of calls and of an agent's tools, through this,
-- however long the record grows.
CREATE INDEX record_refusal ON record (team, id) WHERE kind IN ('refusal', 'permission_denied');
