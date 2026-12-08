//! AC-017 as the Human sees it (FEAT-002/WP-003): `descant daemon start` shows the downgrade
//! notice while the database is still exactly as this binary's version left it, and only then
//! does the daemon migrate; a database newer than the binary is refused. The upgrade is to a
//! test-only version one past the shipped ones (`DESCANT_TEST_MIGRATION`), and the daemon is
//! held before it migrates (`DESCANT_TEST_HOLD_MIGRATION`) so that the test can look at the
//! database meanwhile.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod common;

use common::{Home, stderr};

const VERSION_2: &str = "CREATE TABLE test_v2 (id INTEGER PRIMARY KEY) STRICT;";

/// Every file of the database, by name, byte for byte.
fn database_files(state: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(state)
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.file_name().to_string_lossy().starts_with("descant.db"))
        .filter(|e| !e.file_name().to_string_lossy().ends_with(".bak"))
        // The shared-memory index holds no data (FEAT-002 design, "Data model and migration").
        .filter(|e| !e.file_name().to_string_lossy().ends_with("-shm"))
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (name, std::fs::read(e.path()).unwrap())
        })
        .collect();
    files.sort();
    files
}

fn backups(state: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(state)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "bak"))
        .collect()
}

fn eventually(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_notice_is_shown_before_the_database_changes() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    home.ok(&["daemon", "stop"]);
    let version_1 = database_files(&home.state);
    assert_eq!(version_1.len(), 1, "a clean stop leaves the file alone");

    let scratch = tempfile::tempdir().unwrap();
    let migration = scratch.path().join("0002.sql");
    std::fs::write(&migration, VERSION_2).unwrap();
    let release = scratch.path().join("release");
    let mut start = Command::new(env!("CARGO_BIN_EXE_descant"))
        .args(["daemon", "start"])
        .env("DESCANT_STATE_DIR", &home.state)
        .env("PATH", home.path())
        .env("DESCANT_TEST_MIGRATION", &migration)
        .env("DESCANT_TEST_HOLD_MIGRATION", &release)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(start.stderr.take().unwrap());
    let mut first = String::new();
    said.read_line(&mut first).unwrap();
    assert!(
        first.starts_with("notice: upgrading the state database"),
        "{first}"
    );
    let (from, to) = versions(&first);
    assert_eq!(to, from + 1, "{first}");
    assert!(first.contains("cannot be downgraded"), "{first}");

    // The daemon has made its copy and holds before migrating: the notice is out, and the
    // database is still version 1's, byte for byte.
    eventually("the copy", || backups(&home.state).len() == 1);
    assert_eq!(database_files(&home.state), version_1);

    std::fs::write(&release, "").unwrap();
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut said, &mut rest).unwrap();
    let out = start.wait_with_output().unwrap();
    assert!(out.status.success(), "{first}{rest}");
    let copy = backups(&home.state).remove(0);
    assert!(
        rest.contains(&format!(
            "notice: the copy at version {from} is {}",
            copy.display()
        )),
        "{rest}"
    );
    assert_eq!(
        rest.matches("upgrading the state database").count(),
        0,
        "{rest}"
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("the daemon is running"));
    home.ok(&["daemon", "stop"]);
    assert_ne!(database_files(&home.state), version_1, "migrated");

    // The binary at version 1 refuses the upgraded file, and says why.
    let upgraded = database_files(&home.state);
    let refused = home.refused(&["daemon", "start"]);
    assert!(refused.contains("newer"), "{refused}");
    assert!(!refused.contains("notice:"), "{refused}");
    assert_eq!(database_files(&home.state), upgraded);
}

/// A start with nothing to upgrade shows no notice.
#[test]
fn a_current_database_needs_no_notice() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    home.ok(&["daemon", "stop"]);
    let out = home.descant(&["daemon", "start"]);
    assert!(out.status.success());
    assert!(!stderr(&out).contains("notice:"), "{}", stderr(&out));
    home.ok(&["daemon", "stop"]);
    assert_eq!(backups(&home.state), Vec::<PathBuf>::new());
}

/// Whether an upgrade is due cannot be read: the daemon is not started, so it cannot migrate
/// without the notice.
#[test]
fn a_database_that_cannot_be_read_is_not_started_on() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    home.ok(&["daemon", "stop"]);
    let database = home.state.join("descant.db");
    common::chmod(&database, 0o000);
    let out = home.descant(&["daemon", "start"]);
    common::chmod(&database, 0o600);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("refusing to start the daemon"),
        "{}",
        stderr(&out)
    );
    let log = std::fs::read_to_string(home.state.join("daemon.log")).unwrap();
    assert_eq!(log.matches("serving on").count(), 1, "{log}");
}

/// A migration that fails: the start fails with where the copy is and why, and the notice
/// shown before is not repeated.
#[test]
fn a_failed_migration_reports_the_copy_without_repeating_the_notice() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    home.ok(&["daemon", "stop"]);
    let version_1 = database_files(&home.state);
    let scratch = tempfile::tempdir().unwrap();
    let migration = scratch.path().join("0002.sql");
    std::fs::write(&migration, "INSERT INTO no_such_table VALUES (1);").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_descant"))
        .args(["daemon", "start"])
        .env("DESCANT_STATE_DIR", &home.state)
        .env("PATH", home.path())
        .env("DESCANT_TEST_MIGRATION", &migration)
        .output()
        .unwrap();
    let said = stderr(&out);
    assert!(!out.status.success(), "{said}");
    assert_eq!(
        said.matches("upgrading the state database").count(),
        1,
        "{said}"
    );
    let (from, _) = versions(&said);
    assert!(
        said.contains(&format!("the copy at version {from} is")),
        "{said}"
    );
    assert!(said.contains("no_such_table"), "{said}");
    assert_eq!(database_files(&home.state), version_1);
}

/// The versions a downgrade notice in `said` upgrades from and to.
fn versions(said: &str) -> (u32, u32) {
    let (_, rest) = said.split_once("from version ").expect(said);
    let mut words = rest.split_whitespace();
    let from = words.next().unwrap().parse().unwrap();
    assert_eq!(words.next(), Some("to"), "{said}");
    let to = words.next().unwrap().trim_end_matches('.').parse().unwrap();
    (from, to)
}
