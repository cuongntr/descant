-- Version 1 (FEAT-002 design, "Data model and migration"). Columns that later packages fill
-- (credentials, processes, isolation) are created now so that version 1 holds Phase 1.

CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value INTEGER NOT NULL
) STRICT;

-- The Human is one principal across teams; its credential is held here, hashed (SHA-256).
CREATE TABLE human (
    id              INTEGER PRIMARY KEY CHECK (id = 1),
    credential_hash BLOB NOT NULL CHECK (length(credential_hash) = 32)
) STRICT;

-- `score` is the name it was founded from; `score_text` the score itself, as it was then, which
-- every later call in the team is decided by; `directory` where its workers run.
CREATE TABLE team (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE,
    score      TEXT NOT NULL,
    score_text TEXT NOT NULL,
    directory  TEXT NOT NULL
) STRICT;

CREATE TABLE participant (
    id              INTEGER PRIMARY KEY,
    team            INTEGER NOT NULL REFERENCES team (id),
    role            TEXT NOT NULL,
    kind            TEXT NOT NULL CHECK (kind IN ('human', 'worker')),
    agent           TEXT,
    -- The participant that started this worker; NULL for the Human.
    started_by      INTEGER REFERENCES participant (id),
    credential_hash BLOB,
    -- A running worker's process: its pid, start time and boot id (supervisor's `Identity`;
    -- the boot id as 32 hex digits). All three NULL while the worker is stopped.
    pid             INTEGER,
    pid_start       INTEGER,
    pid_boot        TEXT,
    isolation       TEXT,
    CHECK ((pid IS NULL) = (pid_start IS NULL) AND (pid IS NULL) = (pid_boot IS NULL))
) STRICT;

-- A call's credential is looked up by its hash; no two participants share one.
CREATE UNIQUE INDEX participant_credential ON participant (credential_hash)
    WHERE credential_hash IS NOT NULL;

CREATE TABLE turn (
    id          INTEGER PRIMARY KEY,
    participant INTEGER NOT NULL REFERENCES participant (id),
    state       TEXT NOT NULL CHECK (state IN ('open', 'completed', 'unfinished')),
    agent_turn  TEXT,
    reason      TEXT,
    CHECK ((state = 'unfinished') = (reason IS NOT NULL))
) STRICT;

-- At most one open turn per worker, also as a constraint.
CREATE UNIQUE INDEX turn_one_open ON turn (participant) WHERE state = 'open';

CREATE TABLE mail (
    id          INTEGER PRIMARY KEY,
    team        INTEGER NOT NULL REFERENCES team (id),
    sender      INTEGER NOT NULL REFERENCES participant (id),
    recipient   INTEGER NOT NULL REFERENCES participant (id),
    client_id   TEXT NOT NULL,
    body        TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('recorded', 'offered', 'acknowledged')),
    turn        INTEGER REFERENCES turn (id),
    redelivered INTEGER NOT NULL CHECK (redelivered IN (0, 1)),
    CHECK ((state = 'recorded') = (turn IS NULL)),
    UNIQUE (sender, client_id)
) STRICT;

-- The waiting view and status read open states only (REQ-036).
CREATE INDEX mail_pending ON mail (recipient) WHERE state = 'recorded';
CREATE INDEX mail_offered ON mail (turn) WHERE state = 'offered';

-- Every offer of a mail in a turn, and how it ended; `seq` is the order of the offers.
CREATE TABLE delivery (
    seq     INTEGER PRIMARY KEY,
    mail    INTEGER NOT NULL REFERENCES mail (id),
    turn    INTEGER NOT NULL REFERENCES turn (id),
    outcome TEXT CHECK (outcome IN ('acknowledged', 'returned')),
    UNIQUE (mail, turn)
) STRICT;

-- The team record: append-only.
CREATE TABLE record (
    id          INTEGER PRIMARY KEY,
    team        INTEGER NOT NULL REFERENCES team (id),
    participant INTEGER REFERENCES participant (id),
    kind        TEXT NOT NULL,
    detail      TEXT NOT NULL,
    at          INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;

CREATE INDEX record_team ON record (team);

CREATE TRIGGER record_append_only_update BEFORE UPDATE ON record
BEGIN SELECT RAISE (ABORT, 'the team record is append-only'); END;
CREATE TRIGGER record_append_only_delete BEFORE DELETE ON record
BEGIN SELECT RAISE (ABORT, 'the team record is append-only'); END;
