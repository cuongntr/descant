-- Version 7 (FEAT-004/WP-020): every column of CHG-001, at once (FEAT-004 design, "Data model
-- and migration"). No table is rebuilt; a version-6 file gains NULL columns and zero counts.

-- A mail's kind and the mail it replies to (CHG-001, "Mail kinds and replies"); NULL for none.
-- `alert` is written by Descant alone.
ALTER TABLE mail ADD COLUMN kind TEXT
    CHECK (kind IN ('task', 'handback', 'rework', 'ask', 'note', 'alert'));
ALTER TABLE mail ADD COLUMN reply_to INTEGER REFERENCES mail (id);

-- The role cards a team was founded with, as JSON text: the prompt files' texts by name, read
-- by the founding client (CHG-001, "Role cards"). NULL for a team founded without any.
ALTER TABLE team ADD COLUMN prompts TEXT;

-- A held worker (CHG-001, "Failed turns reported upward"): the turn whose failure held it, NULL
-- when not held; and the retries since its last completed turn.
ALTER TABLE participant ADD COLUMN held INTEGER REFERENCES turn (id);
ALTER TABLE participant ADD COLUMN retries INTEGER NOT NULL DEFAULT 0 CHECK (retries >= 0);
