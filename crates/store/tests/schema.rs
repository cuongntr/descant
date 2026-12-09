//! The file: the shipped version on creation, constraints that hold even against direct SQL, and a newer
//! file refused untouched.

use descant_domain::ids::ParticipantKind;
use descant_store::{Store, StoreError, VERSION};
use rusqlite::Connection;

fn fresh() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("descant.db");
    drop(Store::open(&path).unwrap());
    (dir, path)
}

#[test]
fn a_new_file_is_at_the_shipped_version_in_wal_mode() {
    let (_dir, path) = fresh();
    assert_eq!(VERSION, 5);
    let conn = Connection::open(&path).unwrap();
    let version: i64 = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(version, VERSION);
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
}

#[test]
fn opening_again_keeps_what_was_stored() {
    let (_dir, path) = fresh();
    let mut store = Store::open(&path).unwrap();
    let team = store.create_team("t", "lead-peer", "", "/").unwrap();
    let worker = store
        .add_participant(team, "lead", ParticipantKind::Worker)
        .unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.participant(worker).unwrap(),
        Some((team, ParticipantKind::Worker))
    );
}

#[test]
fn a_newer_file_is_refused_and_left_as_it_was() {
    let (_dir, path) = fresh();
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE meta SET value = ?1 WHERE key = 'schema_version'",
            [VERSION + 1],
        )
        .unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let refused = Store::open(&path);
    assert!(matches!(
        refused,
        Err(StoreError::NewerDatabase {
            found,
            supported: VERSION
        }) if found == VERSION + 1
    ));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

/// The newer version is committed in the WAL only, as when a newer Descant was killed before a
/// checkpoint: the files are copied while the writer still holds them, so no checkpoint runs.
#[test]
fn a_newer_file_with_its_wal_is_refused_and_both_left_as_they_were() {
    let (_dir, path) = fresh();
    let copy = tempfile::tempdir().unwrap();
    let copied = copy.path().join("descant.db");
    {
        let writer = Connection::open(&path).unwrap();
        writer
            .execute_batch("PRAGMA wal_autocheckpoint = 0")
            .unwrap();
        writer
            .execute(
                "UPDATE meta SET value = ?1 WHERE key = 'schema_version'",
                [VERSION + 1],
            )
            .unwrap();
        std::fs::copy(&path, &copied).unwrap();
        std::fs::copy(
            path.with_extension("db-wal"),
            copied.with_extension("db-wal"),
        )
        .unwrap();
    }
    let wal = copied.with_extension("db-wal");
    let (db_before, wal_before) = (
        std::fs::read(&copied).unwrap(),
        std::fs::read(&wal).unwrap(),
    );
    assert!(
        !wal_before.is_empty(),
        "the WAL must hold the newer version"
    );

    let refused = Store::open(&copied);
    assert!(matches!(
        refused,
        Err(StoreError::NewerDatabase {
            found,
            supported: VERSION
        }) if found == VERSION + 1
    ));
    assert_eq!(
        std::fs::read(&copied).unwrap(),
        db_before,
        "the database changed"
    );
    assert_eq!(
        std::fs::read(&wal).unwrap(),
        wal_before,
        "the WAL changed or was removed"
    );
    let mut names: Vec<String> = std::fs::read_dir(copy.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    // The shared-memory index is the one file SQLite may add (design, "Data model and migration").
    names.retain(|n| n != "descant.db-shm");
    assert_eq!(names, ["descant.db", "descant.db-wal"]);
}

#[test]
fn constraints_hold_against_direct_sql() {
    let (_dir, path) = fresh();
    let mut store = Store::open(&path).unwrap();
    let team = store.create_team("t", "lead-peer", "", "/").unwrap();
    let worker = store.add_participant(team, "lead", ParticipantKind::Worker);
    let w = i64::try_from(worker.unwrap().get()).unwrap();
    drop(store);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    conn.execute(
        "INSERT INTO turn (id, participant, state) VALUES (1, ?1, 'open')",
        [w],
    )
    .unwrap();
    let refused = |sql: &str| conn.execute(sql, []).is_err();
    assert!(
        refused(&format!(
            "INSERT INTO turn (id, participant, state) VALUES (2, {w}, 'open')"
        )),
        "two open turns"
    );
    assert!(
        refused(&format!(
            "INSERT INTO turn (id, participant, state) VALUES (3, {w}, 'unfinished')"
        )),
        "no reason"
    );
    assert!(
        refused(&format!(
            "INSERT INTO mail (team, sender, recipient, client_id, body, state, turn, redelivered)
         VALUES (1, {w}, {w}, 'c', 'b', 'offered', NULL, 0)"
        )),
        "offered without a turn"
    );
    conn.execute(
        "INSERT INTO record (team, kind, detail) VALUES (1, 'start', 'x')",
        [],
    )
    .unwrap();
    assert!(refused("UPDATE record SET detail = 'y'"), "record updated");
    assert!(refused("DELETE FROM record"), "record deleted");
    // Sessions (FEAT-003): one open session per agent and session id, named by its id or its
    // process, attending at most one participant.
    let session = |id: i64, agent: &str, agent_session: &str| {
        format!(
            "INSERT INTO session (id, agent, agent_session, directory, registered_at)
             VALUES ({id}, '{agent}', {agent_session}, '/', 0)"
        )
    };
    conn.execute(&session(1, "codex", "'s1'"), []).unwrap();
    assert!(
        refused(&session(2, "codex", "'s1'")),
        "two open sessions with one id"
    );
    assert!(refused(&session(3, "gemini", "'s3'")), "an unknown agent");
    assert!(
        refused(&session(4, "claude-code", "NULL")),
        "neither an id nor a process"
    );
    conn.execute(&session(5, "pi", "'s5'"), []).unwrap();
    conn.execute(
        "INSERT INTO participant (id, team, role, kind) VALUES (90, 1, 'human', 'human'),
                                                              (91, 1, 'human', 'human')",
        [],
    )
    .unwrap();
    conn.execute("UPDATE participant SET attended_by = 1 WHERE id = 90", [])
        .unwrap();
    assert!(
        refused("UPDATE participant SET attended_by = 1 WHERE id = 91"),
        "one session attending two participants"
    );
    assert!(
        refused("UPDATE participant SET attended_by = 77 WHERE id = 91"),
        "attended by no session"
    );
    conn.execute(
        "UPDATE session SET ended_at = 1, ended_why = 'gone' WHERE id = 1",
        [],
    )
    .unwrap();
    conn.execute(&session(6, "codex", "'s1'"), []).unwrap();
}

#[test]
fn the_human_credential_hash_is_replaced_not_added() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("descant.db");
    let mut store = descant_store::Store::open(&path).unwrap();
    assert_eq!(store.human_credential_hash().unwrap(), None);
    store.set_human_credential_hash(&[1; 32]).unwrap();
    store.set_human_credential_hash(&[2; 32]).unwrap();
    drop(store);
    let store = descant_store::Store::open(&path).unwrap();
    assert_eq!(store.human_credential_hash().unwrap(), Some([2; 32]));
}

#[test]
fn teams_come_back_in_founding_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = descant_store::Store::open(&dir.path().join("descant.db")).unwrap();
    store.create_team("b", "pair", "", "/").unwrap();
    store.create_team("a", "solo", "", "/").unwrap();
    let names: Vec<_> = store.teams().unwrap().into_iter().map(|t| t.name).collect();
    assert_eq!(names, ["b", "a"]);
}
