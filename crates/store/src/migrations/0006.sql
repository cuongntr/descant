-- Version 6 (FEAT-004/WP-005): accountable work (FEAT-004 design, "Data model and migration").
-- Every table the feature needs, at once: a database is migrated once per release. No table is
-- rebuilt; a version-5 file gains NULL columns and empty tables. Times in seconds since the
-- Unix epoch.

-- A team with work rules: its repository's top directory and common Git directory. NULL for a
-- conversation-only team.
ALTER TABLE team ADD COLUMN repository TEXT;
ALTER TABLE team ADD COLUMN git_dir TEXT;

-- A writer's working copy: the directory holding its `git` and `tree`. NULL for none.
ALTER TABLE participant ADD COLUMN copy TEXT;

-- `outcome` is what the creator asked for, kept like mail text; `base` the full commit id it
-- starts from; `assignee` and `dispatcher` NULL until dispatched, the assignee cleared again by
-- a reclaim.
CREATE TABLE assignment (
    id         INTEGER PRIMARY KEY,
    team       INTEGER NOT NULL REFERENCES team (id),
    creator    INTEGER NOT NULL REFERENCES participant (id),
    outcome    TEXT NOT NULL,
    base       TEXT NOT NULL,
    writable   INTEGER NOT NULL CHECK (writable IN (0, 1)),
    state      TEXT NOT NULL
               CHECK (state IN ('created', 'dispatched', 'handed_back', 'accepted', 'abandoned')),
    assignee   INTEGER REFERENCES participant (id),
    dispatcher INTEGER REFERENCES participant (id),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    closed_at  INTEGER,
    CHECK ((state IN ('accepted', 'abandoned')) = (closed_at IS NOT NULL)),
    CHECK (state NOT IN ('dispatched', 'handed_back') OR assignee IS NOT NULL)
) STRICT;

-- Status and the waiting view read open assignments per team.
CREATE INDEX assignment_open ON assignment (team, id) WHERE closed_at IS NULL;
CREATE INDEX assignment_team ON assignment (team, id);

-- A writable assignment's scope: repository-relative paths, `.` for all.
CREATE TABLE scope_path (
    assignment INTEGER NOT NULL REFERENCES assignment (id),
    path       TEXT NOT NULL,
    PRIMARY KEY (assignment, path)
) STRICT, WITHOUT ROWID;

CREATE TABLE lease (
    id            INTEGER PRIMARY KEY,
    team          INTEGER NOT NULL REFERENCES team (id),
    assignment    INTEGER NOT NULL REFERENCES assignment (id),
    holder        INTEGER NOT NULL REFERENCES participant (id),
    level         TEXT NOT NULL CHECK (level IN ('none', 'worktree')),
    state         TEXT NOT NULL CHECK (state IN ('preparing', 'live', 'released', 'superseded')),
    taken_at      INTEGER NOT NULL DEFAULT (unixepoch()),
    ended_at      INTEGER,
    superseded_by INTEGER REFERENCES lease (id),
    CHECK ((state IN ('preparing', 'live')) = (ended_at IS NULL))
) STRICT;

-- One preparing or live lease per assignment and per holder, also as constraints.
CREATE UNIQUE INDEX lease_holding_assignment ON lease (assignment)
    WHERE state IN ('preparing', 'live');
CREATE UNIQUE INDEX lease_holding_holder ON lease (holder)
    WHERE state IN ('preparing', 'live');
CREATE INDEX lease_holding_team ON lease (team) WHERE state IN ('preparing', 'live');
CREATE INDEX lease_assignment ON lease (assignment, id);

-- A writable handback's commit, numbered from 1 per assignment, and the ref under
-- `refs/descant/` that keeps it reachable in the team's repository.
CREATE TABLE candidate (
    id             INTEGER PRIMARY KEY,
    assignment     INTEGER NOT NULL REFERENCES assignment (id),
    n              INTEGER NOT NULL CHECK (n >= 1),
    commit_id      TEXT NOT NULL,
    ref            TEXT NOT NULL,
    handed_back_at INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE (assignment, n)
) STRICT;

-- Every path a candidate changed from the base.
CREATE TABLE candidate_path (
    candidate INTEGER NOT NULL REFERENCES candidate (id),
    path      TEXT NOT NULL,
    outside   INTEGER NOT NULL CHECK (outside IN (0, 1)),
    contested INTEGER NOT NULL CHECK (contested IN (0, 1)),
    CHECK (outside = 1 OR contested = 0),
    PRIMARY KEY (candidate, path)
) STRICT, WITHOUT ROWID;

-- A verification run of a candidate's commit: queued, running, then how it ended. `requester`
-- gets its result. `log` is the file its output went to; `detail` why a run is undefined or
-- untrustworthy.
CREATE TABLE verification (
    id           INTEGER PRIMARY KEY,
    team         INTEGER NOT NULL REFERENCES team (id),
    candidate    INTEGER NOT NULL REFERENCES candidate (id),
    commit_id    TEXT NOT NULL,
    requester    INTEGER NOT NULL REFERENCES participant (id),
    state        TEXT NOT NULL CHECK (state IN ('queued', 'running', 'passed', 'failed',
                                                'untrustworthy', 'undefined', 'cancelled')),
    exit_code    INTEGER,
    keep_ignored INTEGER CHECK (keep_ignored IN (0, 1)),
    log          TEXT,
    detail       TEXT,
    queued_at    INTEGER NOT NULL DEFAULT (unixepoch()),
    started_at   INTEGER,
    ended_at     INTEGER,
    CHECK ((state IN ('queued', 'running')) = (ended_at IS NULL))
) STRICT;

CREATE INDEX verification_pending ON verification (team, id) WHERE state IN ('queued', 'running');
CREATE INDEX verification_commit ON verification (commit_id, state);
CREATE INDEX verification_candidate ON verification (candidate, id);

-- Every transition of an assignment: who (NULL for Descant), when, what, and its details as
-- JSON text, which may hold what participants wrote and so is never logged. Append-only.
CREATE TABLE assignment_event (
    id         INTEGER PRIMARY KEY,
    assignment INTEGER NOT NULL REFERENCES assignment (id),
    actor      INTEGER REFERENCES participant (id),
    at         INTEGER NOT NULL DEFAULT (unixepoch()),
    kind       TEXT NOT NULL,
    details    TEXT NOT NULL
) STRICT;

CREATE INDEX assignment_event_of ON assignment_event (assignment, id);

CREATE TRIGGER assignment_event_append_only_update BEFORE UPDATE ON assignment_event
BEGIN SELECT RAISE (ABORT, 'assignment events are append-only'); END;
CREATE TRIGGER assignment_event_append_only_delete BEFORE DELETE ON assignment_event
BEGIN SELECT RAISE (ABORT, 'assignment events are append-only'); END;

-- A notice is a mail naming its event (D-014); one per event and recipient.
ALTER TABLE mail ADD COLUMN event INTEGER REFERENCES assignment_event (id);
CREATE UNIQUE INDEX mail_notice ON mail (event, recipient) WHERE event IS NOT NULL;
