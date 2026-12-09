-- Version 5 (FEAT-003/WP-001): attended sessions (FEAT-003 design, "Data model and migration").

-- A coding-agent session of the Human's that Descant's hooks, server or extension registered.
-- `agent_session` is the agent's own session id; NULL only for a Claude Code session its MCP
-- server named by its process before any hook gave the id. The process (pid, start time, boot
-- id as 32 hex digits) is kept for Claude Code and pi, whose process ending ends the session;
-- `codex_home` for Codex. Times in seconds since the Unix epoch.
CREATE TABLE session (
    id            INTEGER PRIMARY KEY,
    agent         TEXT NOT NULL CHECK (agent IN ('claude-code', 'codex', 'pi')),
    agent_session TEXT,
    pid           INTEGER,
    pid_start     INTEGER,
    pid_boot      TEXT,
    directory     TEXT NOT NULL,
    codex_home    TEXT,
    registered_at INTEGER NOT NULL,
    ended_at      INTEGER,
    ended_why     TEXT,
    -- The team a newer session took this one's place in, while this one attends nothing since.
    replaced_in   INTEGER REFERENCES team (id),
    CHECK ((pid IS NULL) = (pid_start IS NULL) AND (pid IS NULL) = (pid_boot IS NULL)),
    CHECK (agent_session IS NOT NULL OR pid IS NOT NULL),
    CHECK ((ended_at IS NULL) = (ended_why IS NULL))
) STRICT;

-- One open session per agent and session id.
CREATE UNIQUE INDEX session_open ON session (agent, agent_session)
    WHERE ended_at IS NULL AND agent_session IS NOT NULL;

-- The session attending a Human's participant; NULL when none. A session attends one team at a
-- time, so at most one participant.
ALTER TABLE participant ADD COLUMN attended_by INTEGER REFERENCES session (id);
CREATE UNIQUE INDEX participant_attended ON participant (attended_by)
    WHERE attended_by IS NOT NULL;

-- The session a turn of the Human's participant was opened for; NULL for a worker's turn.
ALTER TABLE turn ADD COLUMN session INTEGER REFERENCES session (id);
