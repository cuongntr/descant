-- Version 3 (FEAT-002/WP-026): the agent and model the Human named for a worker at its start,
-- kept so a start again runs the same ones. Both NULL for a worker that follows `config.toml`,
-- which is read again at each of its starts.
ALTER TABLE participant ADD COLUMN chosen_agent TEXT;
ALTER TABLE participant ADD COLUMN chosen_model TEXT
    CHECK (chosen_model IS NULL OR chosen_agent IS NOT NULL);
