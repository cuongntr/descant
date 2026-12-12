//! Upgrading the file (FEAT-002/WP-003, AC-017): a file at version 1, the fixture release
//! v0.0.0 would have written, is backed up and brought to the shipped version (WP-014's
//! migration 2, WP-026's migration 3 and WP-018's migration 4), and to a test-only version past
//! it, in one transaction; a file newer than the binary is refused. A file at version 4, the
//! version v0.0.1 writes, is brought to version 5 (FEAT-003/WP-001) with no session. A file at
//! version 6, with mail, a work notice and work rows, is brought to version 7 (FEAT-004/WP-020)
//! with every row kept.

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use descant_domain::ids::TurnId;
use descant_domain::mail::{Label, MailState};
use descant_store::{Schema, Store, StoreError, Upgrade, VERSION};
use rusqlite::Connection;
use rusqlite::types::Value;

/// The version past the shipped ones, as a later release could add it: a table, and a column
/// on an existing one.
const ONE_MORE: &str = "CREATE TABLE test_v2 (id INTEGER PRIMARY KEY) STRICT;
                         ALTER TABLE team ADD COLUMN test_note TEXT;";

fn one_more() -> Schema {
    Schema::with_test_migration(ONE_MORE.to_owned())
}

/// The upgrade from version `from` to the version past the shipped ones.
fn to_one_more(from: i64) -> Upgrade {
    Upgrade {
        from,
        to: VERSION + 1,
    }
}

/// The fixture at version 1, in WAL mode as the store keeps it.
fn version_1(dir: &Path) -> PathBuf {
    let path = dir.join("descant.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(include_str!("fixtures/v1.sql")).unwrap();
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    path
}

/// Every row of every table version 1 has, in the columns version 1 has.
fn rows(path: &Path) -> BTreeMap<String, Vec<Vec<Value>>> {
    rows_of(path, &V1_TABLES)
}

/// Every row of every table version 5 has, in the columns version 5 has.
fn rows_5(path: &Path) -> BTreeMap<String, Vec<Vec<Value>>> {
    rows_of(
        path,
        &[
            ("meta", "key, value"),
            ("human", "id, credential_hash"),
            ("team", "id, name, score, score_text, directory, closed_at"),
            (
                "participant",
                "id, team, role, kind, agent, started_by, credential_hash, pid, pid_start, \
                 pid_boot, isolation, stopped_why, chosen_agent, chosen_model, attended_by",
            ),
            (
                "turn",
                "id, participant, state, agent_turn, reason, session",
            ),
            (
                "mail",
                "id, team, sender, recipient, client_id, body, state, turn, redelivered",
            ),
            ("delivery", "seq, mail, turn, outcome"),
            ("record", "id, team, participant, kind, detail, at"),
            (
                "session",
                "id, agent, agent_session, pid, pid_start, pid_boot, directory, codex_home, \
                 registered_at, ended_at, ended_why, replaced_in",
            ),
        ],
    )
}

const V1_TABLES: [(&str, &str); 8] = [
    ("meta", "key, value"),
    ("human", "id, credential_hash"),
    ("team", "id, name, score, score_text, directory"),
    (
        "participant",
        "id, team, role, kind, agent, started_by, credential_hash, pid, pid_start, pid_boot, \
             isolation",
    ),
    ("turn", "id, participant, state, agent_turn, reason"),
    (
        "mail",
        "id, team, sender, recipient, client_id, body, state, turn, redelivered",
    ),
    ("delivery", "seq, mail, turn, outcome"),
    ("record", "id, team, participant, kind, detail, at"),
];

fn rows_of(path: &Path, tables: &[(&str, &str)]) -> BTreeMap<String, Vec<Vec<Value>>> {
    let conn = Connection::open(path).unwrap();
    tables
        .iter()
        .map(|(table, columns)| {
            let mut query = conn
                .prepare(&format!("SELECT {columns} FROM {table} ORDER BY 1"))
                .unwrap();
            let count = query.column_count();
            let rows = query
                .query_map([], |row| {
                    (0..count).map(|i| row.get::<_, Value>(i)).collect()
                })
                .unwrap()
                .map(Result::unwrap)
                .collect();
            ((*table).to_owned(), rows)
        })
        .collect()
}

fn has_index(path: &Path, index: &str) -> bool {
    Connection::open(path)
        .unwrap()
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'index' AND name = ?1)",
            [index],
            |row| row.get(0),
        )
        .unwrap()
}

fn has_table(path: &Path, table: &str) -> bool {
    Connection::open(path)
        .unwrap()
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1)",
            [table],
            |row| row.get(0),
        )
        .unwrap()
}

/// The fixture brought to version 4 with the migrations v0.0.1 ships, as v0.0.1 leaves it.
fn version_4(dir: &Path) -> PathBuf {
    let path = version_1(dir);
    let conn = Connection::open(&path).unwrap();
    for sql in [
        include_str!("../src/migrations/0002.sql"),
        include_str!("../src/migrations/0003.sql"),
        include_str!("../src/migrations/0004.sql"),
    ] {
        conn.execute_batch(sql).unwrap();
    }
    conn.execute("UPDATE meta SET value = 4 WHERE key = 'schema_version'", [])
        .unwrap();
    path
}

#[test]
fn a_file_at_version_4_is_brought_to_the_shipped_version_with_no_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = version_4(dir.path());
    let before = rows(&path);
    assert_eq!(
        Store::upgrade(&path, &Schema::shipped()).unwrap(),
        Some(Upgrade {
            from: 4,
            to: VERSION
        })
    );
    let store = Store::open(&path).unwrap();
    let teams = store.teams().unwrap();
    let view = store.team_view(teams[0].id).unwrap();
    for p in &view.participants {
        assert_eq!(store.attended_by(p.id).unwrap(), None, "{p:?}");
    }
    for turn in 1..=2 {
        assert_eq!(store.turn_session(TurnId::new(turn)).unwrap(), None);
    }
    drop(store);
    assert!(has_table(&path, "session"));
    let conn = Connection::open(&path).unwrap();
    let sessions: i64 = conn
        .query_row("SELECT count(*) FROM session", [], |row| row.get(0))
        .unwrap();
    assert_eq!(sessions, 0);
    let mut after = rows(&path);
    after.get_mut("meta").unwrap()[0][1] = Value::Integer(4);
    assert_eq!(after, before, "every row of version 4 is kept");
}

/// The fixture brought to version 5 with the migrations v0.0.2 ships, as v0.0.2 leaves it,
/// with a session that attended a team and the turn it opened.
fn version_5(dir: &Path) -> PathBuf {
    let path = version_4(dir);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(include_str!("../src/migrations/0005.sql"))
        .unwrap();
    conn.execute_batch(
        "INSERT INTO session (agent, agent_session, directory, codex_home, registered_at,
                              ended_at, ended_why)
         VALUES ('codex', 's-1', '/w', '/h', 100, 200, 'ended');
         UPDATE turn SET session = 1 WHERE id = 1;
         UPDATE meta SET value = 5 WHERE key = 'schema_version';",
    )
    .unwrap();
    path
}

#[test]
fn ac_019_a_file_at_version_5_is_backed_up_then_brought_to_version_6_with_every_row_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = version_5(dir.path());
    let before = rows_5(&path);
    for table in ["mail", "delivery", "turn", "session"] {
        assert_ne!(before[table].len(), 0, "the fixture has {table} rows");
    }
    assert_eq!(
        Store::upgrade(&path, &Schema::shipped()).unwrap(),
        Some(Upgrade {
            from: 5,
            to: VERSION
        })
    );
    let backup = dir.path().join("descant.db.v5");
    Store::back_up(&path, &backup).unwrap();
    assert_eq!(rows_5(&backup), before, "the backup holds version 5");
    let store = Store::open(&path).unwrap();
    let teams = store.teams().unwrap();
    for team in &teams {
        assert_eq!(store.team_repository(team.id).unwrap(), None);
        assert_eq!(store.assignments(team.id, false, 10).unwrap().len(), 0);
    }
    drop(store);
    for table in [
        "assignment",
        "scope_path",
        "lease",
        "candidate",
        "candidate_path",
        "verification",
        "assignment_event",
    ] {
        assert!(has_table(&path, table), "{table}");
    }
    for index in ["mail_notice", "lease_holding_holder", "assignment_open"] {
        assert!(has_index(&path, index), "{index}");
    }
    let conn = Connection::open(&path).unwrap();
    let notices: i64 = conn
        .query_row(
            "SELECT count(*) FROM mail WHERE event IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(notices, 0);
    let mut after = rows_5(&path);
    after.get_mut("meta").unwrap()[0][1] = Value::Integer(5);
    assert_eq!(after, before, "every row of version 5 is kept");
}

/// Every row of every table version 6 has, in the columns version 6 has.
fn rows_6(path: &Path) -> BTreeMap<String, Vec<Vec<Value>>> {
    rows_of(
        path,
        &[
            ("meta", "key, value"),
            ("human", "id, credential_hash"),
            (
                "team",
                "id, name, score, score_text, directory, closed_at, repository, git_dir",
            ),
            (
                "participant",
                "id, team, role, kind, agent, started_by, credential_hash, pid, pid_start, \
                 pid_boot, isolation, stopped_why, chosen_agent, chosen_model, attended_by, copy",
            ),
            (
                "turn",
                "id, participant, state, agent_turn, reason, session",
            ),
            (
                "mail",
                "id, team, sender, recipient, client_id, body, state, turn, redelivered, event",
            ),
            ("delivery", "seq, mail, turn, outcome"),
            ("record", "id, team, participant, kind, detail, at"),
            (
                "session",
                "id, agent, agent_session, pid, pid_start, pid_boot, directory, codex_home, \
                 registered_at, ended_at, ended_why, replaced_in",
            ),
            (
                "assignment",
                "id, team, creator, outcome, base, writable, state, assignee, dispatcher, \
                 created_at, closed_at",
            ),
            (
                "assignment_event",
                "id, assignment, actor, at, kind, details",
            ),
        ],
    )
}

/// Version 5 brought to version 6 as WP-005's migration leaves it, with a team with work rules,
/// a dispatched assignment, its event and the notice of it.
fn version_6(dir: &Path) -> PathBuf {
    let path = version_5(dir);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(include_str!("../src/migrations/0006.sql"))
        .unwrap();
    conn.execute_batch(
        "UPDATE team SET repository = '/w', git_dir = '/w/.git' WHERE id = 1;
         INSERT INTO assignment (id, team, creator, outcome, base, writable, state, assignee,
                                 dispatcher, created_at)
         VALUES (1, 1, 1, 'the outcome', 'abc123', 0, 'dispatched', 2, 1, 150);
         INSERT INTO assignment_event (id, assignment, actor, at, kind, details)
         VALUES (1, 1, 1, 160, 'dispatched', '{}');
         INSERT INTO mail (id, team, sender, recipient, client_id, body, state, turn,
                           redelivered, event)
         VALUES (4, 1, 1, 2, 'notice-1', 'assignment 1 is yours', 'recorded', NULL, 0, 1);
         UPDATE meta SET value = 6 WHERE key = 'schema_version';",
    )
    .unwrap();
    path
}

#[test]
fn a_file_at_version_6_is_backed_up_then_brought_to_version_7_with_every_row_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = version_6(dir.path());
    let before = rows_6(&path);
    for table in ["mail", "turn", "assignment", "assignment_event"] {
        assert_ne!(before[table].len(), 0, "the fixture has {table} rows");
    }
    assert_eq!(
        Store::upgrade(&path, &Schema::shipped()).unwrap(),
        Some(Upgrade { from: 6, to: 7 })
    );
    let backup = dir.path().join("descant.db.v6");
    Store::back_up(&path, &backup).unwrap();
    assert_eq!(rows_6(&backup), before, "the backup holds version 6");
    let store = Store::open(&path).unwrap();
    for mail in store.human_mail().unwrap() {
        assert_eq!(mail.label, Label::default());
    }
    drop(store);
    let conn = Connection::open(&path).unwrap();
    let unset: (i64, i64, i64, i64, i64) = conn
        .query_row(
            "SELECT (SELECT count(*) FROM mail WHERE kind IS NOT NULL OR reply_to IS NOT NULL),
                    (SELECT count(*) FROM team WHERE prompts IS NOT NULL),
                    (SELECT count(*) FROM participant WHERE held IS NOT NULL),
                    (SELECT count(*) FROM participant WHERE retries != 0),
                    (SELECT count(*) FROM participant)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    assert_eq!(
        unset,
        (0, 0, 0, 0, 2),
        "the new columns are unset, counts zero"
    );
    let mut after = rows_6(&path);
    after.get_mut("meta").unwrap()[0][1] = Value::Integer(6);
    assert_eq!(after, before, "every row of version 6 is kept");
}

#[test]
fn a_file_at_version_1_is_backed_up_then_brought_past_the_shipped_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = version_1(dir.path());
    let before = rows(&path);
    assert_eq!(before["mail"].len(), 3, "the fixture holds its rows");

    assert_eq!(
        Store::upgrade(&path, &one_more()).unwrap(),
        Some(to_one_more(1))
    );
    let backup = dir.path().join("descant.db.v1.bak");
    Store::back_up(&path, &backup).unwrap();
    assert_eq!(
        std::fs::metadata(&backup).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(rows(&backup), before, "the backup holds version 1 whole");
    assert_eq!(rows(&path), before, "backing up changes nothing");

    let store = Store::open_with(&path, &one_more()).unwrap();
    let teams = store.teams().unwrap();
    assert_eq!(teams[0].name, "lead-peer");
    assert_eq!(store.human_mail().unwrap().len(), 1);
    drop(store);
    assert!(has_table(&path, "test_v2"));
    let mut after = rows(&path);
    after.get_mut("meta").unwrap()[0][1] = Value::Integer(1);
    assert_eq!(after, before, "every row of version 1 is kept");
    assert_eq!(Store::upgrade(&path, &one_more()).unwrap(), None);

    // The backup is still version 1, and the shipped binary refuses the upgraded file.
    assert_eq!(
        Store::upgrade(&backup, &one_more()).unwrap(),
        Some(to_one_more(1))
    );
    assert!(matches!(
        Store::open(&path),
        Err(StoreError::NewerDatabase {
            found,
            supported: VERSION
        }) if found == VERSION + 1
    ));
    assert!(matches!(
        Store::upgrade(&path, &Schema::shipped()),
        Err(StoreError::NewerDatabase { .. })
    ));
}

/// The shipped migrations 2 (WP-014), 3 (WP-026) and 4 (WP-018) keep every row of version 1,
/// leave every team open, no worker with a reason to have stopped and every worker following
/// `config.toml`, and let each team's mail be paged.
#[test]
fn a_file_at_version_1_is_brought_to_the_shipped_version_with_its_teams_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = version_1(dir.path());
    let before = rows(&path);
    assert_eq!(
        Store::upgrade(&path, &Schema::shipped()).unwrap(),
        Some(Upgrade {
            from: 1,
            to: VERSION
        })
    );
    let store = Store::open(&path).unwrap();
    let teams = store.teams().unwrap();
    assert!(teams.iter().all(|team| !team.closed), "{teams:?}");
    assert!(store.human_memberships().unwrap().iter().all(|m| !m.closed));
    assert_eq!(store.human_mail().unwrap().len(), 1);
    let view = store.team_view(teams[0].id).unwrap();
    assert!(view.participants.iter().all(|p| p.stopped_why.is_none()));
    let workers: Vec<_> = view
        .participants
        .iter()
        .filter_map(|p| store.worker(p.id).unwrap())
        .collect();
    assert!(!workers.is_empty(), "the fixture holds workers");
    assert!(workers.iter().all(|w| w.chosen.is_none()), "{workers:?}");
    // Migration 4 (WP-018): the team's mail, newest first, in every state, read through the
    // index it adds.
    let page = store.mail_page(teams[0].id, None).unwrap();
    let mails: Vec<(u64, MailState, bool)> = page
        .mails
        .iter()
        .map(|m| (m.id.get(), m.state, m.redelivered))
        .collect();
    assert_eq!(
        mails,
        [
            (3, MailState::Recorded, false),
            (2, MailState::Recorded, false),
            (1, MailState::Acknowledged(TurnId::new(2)), true),
        ]
    );
    assert!(!page.older);
    drop(store);
    assert!(has_index(&path, "mail_team"));
    let mut after = rows(&path);
    after.get_mut("meta").unwrap()[0][1] = Value::Integer(1);
    assert_eq!(after, before, "every row of version 1 is kept");
}

/// The migrations run in one transaction: one that fails leaves the file at version 1, as it
/// was.
#[test]
fn a_migration_that_fails_leaves_the_file_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let path = version_1(dir.path());
    let before = rows(&path);
    let failing = Schema::with_test_migration(
        "CREATE TABLE test_v2 (id INTEGER PRIMARY KEY) STRICT;
         INSERT INTO no_such_table VALUES (1);"
            .to_owned(),
    );
    assert!(matches!(
        Store::open_with(&path, &failing),
        Err(StoreError::Database(_))
    ));
    assert_eq!(rows(&path), before);
    assert!(!has_table(&path, "test_v2"));
    assert_eq!(
        Store::upgrade(&path, &failing).unwrap(),
        Some(to_one_more(1))
    );
}

/// What the WAL holds and the main file does not yet is in the backup.
#[test]
fn the_backup_holds_what_is_still_in_the_wal() {
    let dir = tempfile::tempdir().unwrap();
    let path = version_1(dir.path());
    let writer = Connection::open(&path).unwrap();
    writer.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    writer
        .execute(
            "INSERT INTO record (team, participant, kind, detail) VALUES (1, 2, 'stop', 'late')",
            [],
        )
        .unwrap();
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    assert!(
        std::fs::metadata(&wal).unwrap().len() > 0,
        "the row is in the WAL"
    );
    let backup = dir.path().join("backup.db");
    Store::back_up(&path, &backup).unwrap();
    let records = &rows(&backup)["record"];
    assert_eq!(records.len(), 3);
    assert_eq!(records[2][4], Value::Text("late".into()));
}

#[test]
fn a_backup_never_replaces_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = version_1(dir.path());
    let backup = dir.path().join("taken");
    std::fs::write(&backup, "kept").unwrap();
    assert!(matches!(
        Store::back_up(&path, &backup),
        Err(StoreError::Backup(_))
    ));
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), "kept");
}

#[test]
fn a_new_or_current_file_needs_no_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("descant.db");
    assert_eq!(Store::upgrade(&path, &Schema::shipped()).unwrap(), None);
    drop(Store::open(&path).unwrap());
    assert_eq!(Store::upgrade(&path, &Schema::shipped()).unwrap(), None);
    assert_eq!(
        Store::upgrade(&path, &one_more()).unwrap(),
        Some(to_one_more(VERSION))
    );
}

/// Reading a file's version, or copying it, puts nothing beside a file whose WAL is checkpointed
/// away, as at every clean stop: the file is left exactly as it was.
#[test]
fn checking_and_copying_a_file_puts_nothing_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("a #dir? 100%");
    std::fs::create_dir(&data).unwrap();
    let path = data.join("descant.db");
    drop(Store::open(&path).unwrap());
    let listed = || {
        let mut names: Vec<String> = std::fs::read_dir(&data)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(listed(), ["descant.db"]);
    let before = std::fs::read(&path).unwrap();
    assert_eq!(
        Store::upgrade(&path, &one_more()).unwrap(),
        Some(to_one_more(VERSION))
    );
    Store::back_up(&path, &dir.path().join("copy.bak")).unwrap();
    assert_eq!(listed(), ["descant.db"]);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}
