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
    let id = home.start(&["builder"]).to_string();
    home.ok(&["send", "--to", "builder", "--client-id", "3", "hello"]);
    // Stopped, then started again as the same participant.
    assert_eq!(
        home.ok(&["stop", &id]).trim(),
        format!("participant {id} stopped")
    );
    assert_eq!(home.start(&["--again", &id]).to_string(), id);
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
    assert!(
        said.contains("slp, lead-reviewer, lead-peer, council, advisor"),
        "{said}"
    );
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
    raw.hello(descant_protocol::PROTOCOL_VERSION);
    let answer = raw.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "send",
        "params": {"to": "peer", "client_id": "1", "body": "hello"}}));
    assert_eq!(
        answer["error"]["data"]["refusal"], "not_registered",
        "{answer}"
    );
    // The CLI without the credential file.
    let file = home.state.join("human.credential");
    let credential = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    assert!(send(Some("lead-peer")).contains("not_registered"));
    // Put back, so that the daemon can be stopped as the Human when the test ends.
    std::fs::write(&file, credential).unwrap();
    common::chmod(&file, 0o600);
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
    // `slp` has work rules: its team is founded inside a Git repository of the test's own.
    let repo = home.state.parent().unwrap().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "--quiet"])
        .current_dir(&repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(init.success());
    for (score, roles, messages, starts) in FOUNDER_ROWS {
        let out = home.descant_in(&repo, &["team", "found", score]);
        assert!(out.status.success(), "{score}: {}", common::stderr(&out));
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

/// `descant status` and `descant team close` as the Human meets them (FEAT-002/WP-014): the
/// team with its participants, each worker's isolation level and what it does not prevent
/// (AC-014), the mail not yet acknowledged and what waits on whom; once closed, the team is a
/// line of its own and takes no call.
#[test]
fn status_shows_a_team_and_a_closed_team_takes_no_call() {
    let home = Home::new();
    home.ok(&["team", "found", "lead-peer"]);
    let peer = home.start(&["peer"]);
    // The stand-in reads and never ends its turn: the mail stays offered.
    home.ok(&["send", "--to", "peer", "--client-id", "1", "hello"]);
    let status = home.ok(&["status"]);
    for expected in [
        "team lead-peer (score lead-peer)".to_owned(),
        "    1 lead: the Human".to_owned(),
        format!("    {peer} peer: claude-code, running, isolation none, started by 1 (the Human)"),
        format!("1 (the Human) -> {peer} (peer)"),
        "  waiting:".to_owned(),
        "isolation `none` prevents nothing".to_owned(),
    ] {
        assert!(status.contains(&expected), "{expected:?} not in\n{status}");
    }

    let closed = home.ok(&["team", "close", "lead-peer"]);
    assert_eq!(
        closed.trim(),
        "team lead-peer closed; 1 worker(s) stopped, 1 mail(s) left unacknowledged"
    );
    assert_eq!(
        home.ok(&["status"]).trim(),
        "team lead-peer (score lead-peer): closed"
    );
    let said = home.refused(&[
        "send",
        "--team",
        "lead-peer",
        "--to",
        "peer",
        "--client-id",
        "2",
        "x",
    ]);
    assert!(
        said.contains("not_a_member") && said.contains("closed"),
        "{said}"
    );
    let said = home.refused(&["send", "--to", "peer", "--client-id", "2", "x"]);
    assert!(said.contains("not_a_member"), "{said}");
    let said = home.refused(&["team", "close", "lead-peer"]);
    assert!(said.contains("closed"), "{said}");
    // `health` leaves the closed team out, and passes.
    assert!(!home.ok(&["health"]).contains("lead-peer"));
}

/// `descant start <role> --agent <agent> --model <model>` (FEAT-002/WP-026): the Human names a
/// new worker's agent and model; an unknown agent is refused with the known ones, and a start
/// again takes neither.
#[test]
fn the_human_names_a_new_workers_agent_and_model() {
    let home = Home::new();
    home.ok(&["team", "found", "lead-peer"]);
    let peer = home.start(&["peer", "--agent", "claude-code", "--model", "haiku"]);
    let status = home.ok(&["status"]);
    assert!(
        status.contains(&format!("    {peer} peer: claude-code, running")),
        "{status}"
    );

    let out = home.descant(&["start", "peer", "--agent", "gemini"]);
    assert!(!out.status.success());
    let said = common::stderr(&out);
    assert!(
        said.contains("no agent `gemini`; the agents are claude-code, codex, pi"),
        "{said}"
    );
    let out = home.descant(&["start", "--again", &peer.to_string(), "--agent", "pi"]);
    assert!(!out.status.success());
    assert!(
        common::stderr(&out).contains("cannot be used with"),
        "{}",
        common::stderr(&out)
    );
}

/// The terminal view (WP-018) needs a terminal: with its output in a pipe it draws nothing and
/// says what to use instead, though a daemon runs with a team to show.
#[test]
fn the_view_refuses_without_a_terminal() {
    let home = Home::new();
    home.ok(&["team", "found", "lead-peer"]);
    let out = home.descant(&["view"]);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty(), "{:?}", out.stdout);
    let said = common::stderr(&out);
    assert!(
        said.contains("`descant view` needs a terminal") && said.contains("descant status"),
        "{said}"
    );
}
