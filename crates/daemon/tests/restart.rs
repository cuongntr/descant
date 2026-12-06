//! A killed daemon starts again on what the store holds (WP-004).
//!
//! The daemon runs in this test binary (`common`), so the test can kill it with SIGKILL like
//! any process.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use descant_protocol::StateDir;
use serde_json::json;

mod common;

use common::Daemon;

/// Not a test of its own: the daemon, when this binary is run by [`Daemon::start`].
#[test]
fn daemon_helper() {
    common::run_if_helper();
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_killed_daemon_starts_again_on_what_the_store_holds() {
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::at(dir.path().join("state"));

    let first = Daemon::start(&state);
    let credential = first.human_credential();
    assert_eq!(mode(state.root()), 0o700);
    for file in [state.socket(), state.database(), state.human_credential()] {
        assert_eq!(mode(&file), 0o600, "{}", file.display());
    }
    first.kill();
    // What the store holds: a team, written while no daemon runs.
    let mut store = descant_store::Store::open(&state.database()).unwrap();
    store.create_team("kept", "pair", "", "/").unwrap();
    drop(store);

    // The killed daemon left its socket file; the lock it held went with it.
    assert!(state.socket().exists());
    let second = Daemon::start(&state);
    let after = second
        .connect()
        .call("daemon.status", &json!({"credential": credential}));
    assert_eq!(after["result"]["pid"], second.child.id(), "{after}");
    assert_eq!(after["result"]["teams"][0]["name"], "kept", "{after}");
    assert_eq!(after["result"]["teams"].as_array().unwrap().len(), 1);
    assert_eq!(
        second.human_credential(),
        credential,
        "the Human's credential is the same after a restart"
    );
}
