//! Upgrading the file (FEAT-002/WP-003, AC-017): a file at version 1, the fixture a release at
//! that version would have written, is backed up and brought to a test-only version 2 in one
//! transaction; a file newer than the binary is refused. No earlier release exists, so this
//! shows the mechanism, not a real upgrade.

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use descant_store::{Schema, Store, StoreError, Upgrade};
use rusqlite::Connection;
use rusqlite::types::Value;

/// Version 2, as a later release could add it: a table, and a column on an existing one.
const VERSION_2: &str = "CREATE TABLE test_v2 (id INTEGER PRIMARY KEY) STRICT;
                         ALTER TABLE team ADD COLUMN test_note TEXT;";

fn version_2() -> Schema {
    Schema::with_test_migration(VERSION_2.to_owned())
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
    let conn = Connection::open(path).unwrap();
    let tables = [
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

#[test]
fn a_file_at_version_1_is_backed_up_then_brought_to_version_2() {
    let dir = tempfile::tempdir().unwrap();
    let path = version_1(dir.path());
    let before = rows(&path);
    assert_eq!(before["mail"].len(), 3, "the fixture holds its rows");

    assert_eq!(
        Store::upgrade(&path, &version_2()).unwrap(),
        Some(Upgrade { from: 1, to: 2 })
    );
    let backup = dir.path().join("descant.db.v1.bak");
    Store::back_up(&path, &backup).unwrap();
    assert_eq!(
        std::fs::metadata(&backup).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(rows(&backup), before, "the backup holds version 1 whole");
    assert_eq!(rows(&path), before, "backing up changes nothing");

    let store = Store::open_with(&path, &version_2()).unwrap();
    let teams = store.teams().unwrap();
    assert_eq!(teams[0].name, "lead-peer");
    assert_eq!(store.human_mail().unwrap().len(), 1);
    drop(store);
    assert!(has_table(&path, "test_v2"));
    let mut after = rows(&path);
    after.get_mut("meta").unwrap()[0][1] = Value::Integer(1);
    assert_eq!(after, before, "every row of version 1 is kept");
    assert_eq!(Store::upgrade(&path, &version_2()).unwrap(), None);

    // The backup is still version 1, and the binary of version 1 refuses the upgraded file.
    assert_eq!(
        Store::upgrade(&backup, &version_2()).unwrap(),
        Some(Upgrade { from: 1, to: 2 })
    );
    assert!(matches!(
        Store::open(&path),
        Err(StoreError::NewerDatabase {
            found: 2,
            supported: 1
        })
    ));
    assert!(matches!(
        Store::upgrade(&path, &Schema::shipped()),
        Err(StoreError::NewerDatabase { .. })
    ));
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
        Some(Upgrade { from: 1, to: 2 })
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
        Store::upgrade(&path, &version_2()).unwrap(),
        Some(Upgrade { from: 1, to: 2 })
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
        Store::upgrade(&path, &version_2()).unwrap(),
        Some(Upgrade { from: 1, to: 2 })
    );
    Store::back_up(&path, &dir.path().join("copy.bak")).unwrap();
    assert_eq!(listed(), ["descant.db"]);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}
