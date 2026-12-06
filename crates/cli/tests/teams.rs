//! Founding a team and the score's refusals, as the Human meets them through the `descant`
//! binary (FEAT-002/WP-007). The full table of each shipped score, with workers, is in
//! `crates/daemon/tests/enforcement.rs`.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde_json::json;

mod common;

use common::Home;

fn fixture(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
        .display()
        .to_string()
}

#[test]
fn a_score_that_ships_in_no_release_founds_a_team_whose_routes_hold() {
    let home = Home::new();
    let said = home.ok(&["team", "found", &fixture("four-roles.toml")]);
    assert!(
        said.contains("team four-roles founded") && said.contains("role `architect`"),
        "{said}"
    );
    let refused = |args: &[&str], code: &str| {
        let said = home.refused(args);
        assert!(said.contains(code), "{args:?}: {said}");
    };
    // Outside the score's routes.
    refused(
        &["send", "--to", "tester", "--client-id", "1", "hello"],
        "route_not_allowed",
    );
    refused(&["start", "tester"], "start_not_allowed");
    refused(&["start", "ghost"], "unknown_role");
    refused(
        &["send", "--to", "ghost", "--client-id", "2", "hello"],
        "unknown_recipient",
    );
    // Inside them: the route holds, but nobody holds the role until a worker is started.
    refused(
        &["send", "--to", "builder", "--client-id", "3", "hello"],
        "unknown_recipient",
    );
    let started = home.ok(&["start", "builder"]);
    let id = started
        .trim()
        .strip_prefix("participant ")
        .unwrap()
        .to_owned();
    home.ok(&["send", "--to", "builder", "--client-id", "3", "hello"]);
    // Stopped, then started again as the same participant.
    assert_eq!(
        home.ok(&["stop", &id]).trim(),
        format!("participant {id} stopped")
    );
    assert_eq!(
        home.ok(&["start", "--again", &id]).trim(),
        format!("participant {id}")
    );
    let said = home.refused(&["start", "builder", "--again", &id]);
    assert!(said.contains("cannot be used with"), "{said}");
}

#[test]
fn founding_starts_the_daemon_and_names_the_team() {
    let home = Home::new();
    let said = home.ok(&["team", "found", "lead-peer"]);
    assert!(said.contains("the daemon is running"), "{said}");
    assert!(
        said.contains("team lead-peer founded from lead-peer") && said.contains("role `lead`"),
        "{said}"
    );
    // AC-016: the Human's credential is the user's alone.
    let mode = std::fs::metadata(home.state.join("human.credential"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(
        home.ok(&["team", "found", "lead-peer"])
            .contains("team lead-peer-2 founded")
    );
    assert!(
        home.ok(&["team", "found", "advisor", "--name", "mine"])
            .contains("team mine founded from advisor")
    );
    assert!(
        home.refused(&["team", "found", "slp", "--name", "mine"])
            .contains("exists already")
    );
    assert!(
        home.refused(&["team", "found", "slp", "--name", "Mine"])
            .contains("not a team name")
    );
    // A score named at the limit founds once; the next would need a suffix past it.
    let long = home
        .state
        .parent()
        .unwrap()
        .join(format!("a{}.toml", "b".repeat(63)));
    std::fs::copy(fixture("four-roles.toml"), &long).unwrap();
    home.ok(&["team", "found", long.to_str().unwrap()]);
    let said = home.refused(&["team", "found", long.to_str().unwrap()]);
    assert!(said.contains("too long"), "{said}");
    let said = home.refused(&["team", "found", "nowhere.toml"]);
    assert!(said.contains("slp, lead-peer, council, advisor"), "{said}");
    let status = home.ok(&["daemon", "status"]);
    for team in ["lead-peer", "lead-peer-2", "mine"] {
        assert!(status.contains(team), "{status}");
    }
}

#[test]
fn a_score_with_findings_founds_nothing() {
    let home = Home::new();
    let bad = home.state.parent().unwrap().join("bad.toml");
    std::fs::write(
        &bad,
        "descant_score = 1\nfounder = \"lead\"\n[roles.lead]\nmay_start = [\"peer\"]\n",
    )
    .unwrap();
    let out = home.descant(&["team", "found", bad.to_str().unwrap()]);
    assert!(!out.status.success());
    let shown = String::from_utf8_lossy(&out.stdout);
    assert!(shown.contains("bad.toml:4:"), "{shown}");
    // Checked before the daemon is asked: none was started.
    assert!(!home.state.join("daemon.sock").exists());
}

#[test]
fn a_call_needs_the_humans_credential_and_one_of_its_teams() {
    let home = Home::new();
    home.ok(&["team", "found", "lead-peer"]);
    home.ok(&["team", "found", "advisor"]);
    let send = |team: Option<&str>| {
        let mut args = vec!["send", "--to", "peer", "--client-id", "1"];
        if let Some(team) = team {
            args.extend(["--team", team]);
        }
        args.push("hello");
        home.refused(&args)
    };
    let said = send(None);
    assert!(
        said.contains("not_a_member") && said.contains("lead-peer, advisor"),
        "{said}"
    );
    assert!(send(Some("nowhere")).contains("not_a_member"));
    assert!(send(Some("lead-peer")).contains("unknown_recipient"));

    // A call with no credential at all.
    let mut raw = home.raw();
    raw.hello(1);
    let answer = raw.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "send",
        "params": {"to": "peer", "client_id": "1", "body": "hello"}}));
    assert_eq!(
        answer["error"]["data"]["refusal"], "not_registered",
        "{answer}"
    );
    // The CLI without the credential file.
    std::fs::remove_file(home.state.join("human.credential")).unwrap();
    assert!(send(Some("lead-peer")).contains("not_registered"));
}

/// The founder's row of the design's table ("Shipped scores"), written out again here: from the
/// CLI the Human holds the founder's role, so these are the pairs the CLI can try. Every other
/// row, and each at-most count, needs workers: `crates/daemon/tests/enforcement.rs` tries them
/// on the same control channel with workers' credentials.
/// `(score, every role, the roles the founder messages, the roles it starts)`.
type FounderRow = (
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
);

const FOUNDER_ROWS: [FounderRow; 4] = [
    ("slp", &["supervisor", "lead", "peer"], &["lead"], &["lead"]),
    ("lead-peer", &["lead", "peer"], &["peer"], &["peer"]),
    ("council", &["chair", "member"], &["member"], &["member"]),
    (
        "advisor",
        &["principal", "advisor"],
        &["advisor"],
        &["advisor"],
    ),
];

#[test]
fn each_shipped_score_founds_a_team_whose_founder_row_holds() {
    let home = Home::new();
    for (score, roles, messages, starts) in FOUNDER_ROWS {
        home.ok(&["team", "found", score]);
        for role in roles {
            let said = home.refused(&[
                "send",
                "--team",
                score,
                "--to",
                role,
                "--client-id",
                role,
                "hello",
            ]);
            // A route the score allows reaches nobody yet: no worker holds the role.
            let want = if messages.contains(role) {
                "unknown_recipient"
            } else {
                "route_not_allowed"
            };
            assert!(said.contains(want), "{score}: message {role}: {said}");
            if starts.contains(role) {
                home.ok(&["start", "--team", score, role]);
            } else {
                let said = home.refused(&["start", "--team", score, role]);
                assert!(
                    said.contains("start_not_allowed"),
                    "{score}: start {role}: {said}"
                );
            }
        }
    }
}
