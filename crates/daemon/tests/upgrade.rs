//! AC-017 at the daemon's start (FEAT-002/WP-003): state written at the shipped version is
//! backed up, the downgrade notice is shown, and only then is it brought to a test-only version
//! one past it; a daemon of the shipped version then refuses the newer file, leaving it as it
//! is. The real migration from version 1 is tested in the store's upgrade tests.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use descant_daemon::DaemonError;
use descant_protocol::StateDir;
use descant_store::{Schema, Store, StoreError, Upgrade, VERSION};
use serde_json::json;

mod common;

use common::Daemon;

/// Not a test of its own: the daemon, when this binary is run by [`Daemon::start`].
#[test]
fn daemon_helper() {
    common::run_if_helper();
}

const VERSION_2: &str = "CREATE TABLE test_v2 (id INTEGER PRIMARY KEY) STRICT;";

/// The copies of the database in the state directory.
fn backups(state: &StateDir) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(state.root())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "bak"))
        .collect();
    found.sort();
    found
}

fn log(state: &StateDir) -> String {
    std::fs::read_to_string(common::beside(state).join("daemon.log")).unwrap_or_default()
}

fn teams(daemon: &Daemon) -> serde_json::Value {
    let mut c = daemon.connect();
    let status = c.call(
        "daemon.status",
        &json!({"credential": daemon.human_credential()}),
    );
    status["result"]["teams"].clone()
}

/// The database and its WAL, byte for byte.
fn files(state: &StateDir) -> (Vec<u8>, Option<Vec<u8>>) {
    let database = state.database();
    let wal = PathBuf::from(format!("{}-wal", database.display()));
    (std::fs::read(&database).unwrap(), std::fs::read(wal).ok())
}

#[test]
fn state_at_version_1_is_backed_up_and_told_of_before_it_is_brought_to_version_2() {
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::at(dir.path().join("state"));
    let migration = dir.path().join("0002.sql");
    std::fs::write(&migration, VERSION_2).unwrap();
    let version_2 = Schema::with_test_migration(VERSION_2.to_owned());
    let upgrade = [("DESCANT_TEST_MIGRATION", migration.to_str().unwrap())];

    // State written at the shipped version, with a team.
    let daemon = Daemon::start(&state);
    let mut c = daemon.connect();
    let found = c.call(
        "team.found",
        &json!({"credential": daemon.human_credential(), "score": "lead-peer",
                "score_text": include_str!("../../../scores/lead-peer.toml"),
                "prompts": common::shipped_prompts("lead-peer"),
                "directory": dir.path(), "name": "crew"}),
    );
    assert_eq!(found["result"]["team"], "crew", "{found}");
    drop(c);
    let expected_teams = teams(&daemon);
    drop(daemon);
    assert_eq!(
        backups(&state),
        Vec::<PathBuf>::new(),
        "a new file needs no copy"
    );

    // First start of the binary one version on.
    let daemon = Daemon::start_with(&state, &upgrade);
    let said = log(&state);
    let lines: Vec<&str> = said.lines().collect();
    let notice = lines
        .iter()
        .position(|l| l.starts_with("descant daemon: notice: upgrading the state database"))
        .unwrap_or_else(|| panic!("no notice in: {said}"));
    // The notice of this start comes before it serves, as the migrations run in between.
    let serving: Vec<usize> = (0..lines.len())
        .filter(|i| lines[*i].contains("serving on"))
        .collect();
    assert_eq!(serving.len(), 2, "{said}");
    assert!(serving[0] < notice && notice + 1 < serving[1], "{said}");
    let notice_at = notice;
    let notice = lines[notice];
    assert!(
        notice.contains(&format!("from version {VERSION} to {}", VERSION + 1)),
        "{notice}"
    );
    assert!(notice.contains("cannot be downgraded"), "{notice}");
    let copies = backups(&state);
    assert_eq!(copies.len(), 1, "{copies:?}");
    let going_back = format!(
        "descant daemon: notice: the copy at version {VERSION} is {}; to go back to an older Descant, \
         stop the daemon, remove {} and its -wal and -shm files, and put the copy in its place.",
        copies[0].display(),
        state.database().display()
    );
    assert_eq!(lines[notice_at + 1], going_back, "{said}");
    assert_eq!(
        std::fs::metadata(&copies[0]).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        Store::upgrade(&copies[0], &version_2).unwrap(),
        Some(Upgrade {
            from: VERSION,
            to: VERSION + 1
        }),
        "the copy is the state at the shipped version"
    );
    assert_eq!(teams(&daemon), expected_teams, "the team is kept");
    drop(daemon);
    assert_eq!(Store::upgrade(&state.database(), &version_2).unwrap(), None);

    // Started again one version on: nothing to upgrade, no other copy, no other notice.
    let daemon = Daemon::start_with(&state, &upgrade);
    drop(daemon);
    assert_eq!(backups(&state), copies);
    assert_eq!(log(&state).matches(": notice: ").count(), 2);

    // A daemon at the shipped version refuses the file before it opens it, and leaves it as it was.
    let before = files(&state);
    let refused = descant_daemon::run(&state).unwrap_err();
    assert!(
        matches!(
            refused,
            DaemonError::Store(StoreError::NewerDatabase {
                found,
                supported: VERSION
            }) if found == VERSION + 1
        ),
        "{refused}"
    );
    assert_eq!(files(&state), before);
}

/// A copy cannot be made: the daemon does not start, and the database is left as it was.
#[test]
fn no_upgrade_runs_without_its_copy() {
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::at(dir.path().join("state"));
    drop(Daemon::start(&state));
    let migration = dir.path().join("0002.sql");
    std::fs::write(&migration, VERSION_2).unwrap();
    // The state directory may not be written: no copy can be made in it.
    let root: &Path = state.root();
    std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o500)).unwrap();
    let ended = Daemon::refused(
        &state,
        &[("DESCANT_TEST_MIGRATION", migration.to_str().unwrap())],
    );
    std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!ended.success(), "the daemon started without its copy");
    assert!(
        // The helper reports the error the daemon returned, as `Backup(..)`.
        log(&state).contains("Backup(\"creating ") && !log(&state).contains(": notice: "),
        "{}",
        log(&state)
    );
    let version_2 = Schema::with_test_migration(VERSION_2.to_owned());
    assert_eq!(
        Store::upgrade(&state.database(), &version_2).unwrap(),
        Some(Upgrade {
            from: VERSION,
            to: VERSION + 1
        })
    );
}
