//! `health` on the control channel (FEAT-002/WP-008): each team whose kept score no longer
//! checks is named with a fix; a sound one has no problem; no agent is supported yet.

use descant_domain::ids::ParticipantKind;
use descant_protocol::StateDir;
use serde_json::json;

mod common;

use common::Daemon;

/// Not a test of its own: the daemon, when this binary is run by [`Daemon::start`].
#[test]
fn daemon_helper() {
    common::run_if_helper();
}

#[test]
fn a_team_whose_score_no_longer_checks_is_named_with_its_fix() {
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::at(dir.path().join("state"));
    // The store as an older Descant could have left it: a team whose score text this one
    // finds wrong, beside a sound one.
    drop(Daemon::start(&state));
    let mut store = descant_store::Store::open(&state.database()).unwrap();
    store
        .create_team(
            "old",
            "mine",
            "descant_score = 1\nfounder = \"lead\"\n",
            "/",
        )
        .unwrap();
    common::found_shipped(&mut store, "sound", "lead-peer", "lead");
    drop(store);

    let daemon = Daemon::start(&state);
    let credential = daemon.human_credential();
    let answer = daemon
        .connect()
        .call("health", &json!({"credential": credential}));
    let health = &answer["result"];
    assert_eq!(
        health["protocol"],
        descant_protocol::PROTOCOL_VERSION,
        "{answer}"
    );
    // The stand-ins `claude`, `codex` and `pi` give tested versions (AC-004's agent rows).
    assert_eq!(
        health["agents"],
        json!([{"agent": "claude-code", "version": descant_agents::claude_code::TESTED[0],
            "standing": "tested", "problem": null},
            {"agent": "codex", "version": descant_agents::codex::TESTED[0],
            "standing": "tested", "problem": null},
            {"agent": "pi", "version": descant_agents::pi::TESTED[0],
            "standing": "tested", "problem": null}]),
        "{answer}"
    );
    let teams = health["teams"].as_array().unwrap();
    assert_eq!(teams.len(), 2, "{answer}");
    let old = &teams[0]["problem"];
    assert!(
        old["what"]
            .as_str()
            .unwrap()
            .starts_with("its score no longer checks: "),
        "{answer}"
    );
    assert!(
        old["fix"].as_str().unwrap().contains("descant score check"),
        "{answer}"
    );
    assert!(teams[1]["problem"].is_null(), "{answer}");
}

#[test]
fn only_the_human_may_ask() {
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::at(dir.path().join("state"));
    // A registered worker of a team, with a credential the daemon knows: written while the
    // daemon runs, since one that starts takes every worker's credential away.
    let daemon = Daemon::start(&state);
    let mut store = descant_store::Store::open(&state.database()).unwrap();
    let (team, _) = common::found_shipped(&mut store, "lead-peer", "lead-peer", "lead");
    let worker = store
        .add_participant(team, "peer", ParticipantKind::Worker)
        .unwrap();
    let credential = "a-worker-credential";
    store
        .set_credential_hash(worker, &common::hash(credential))
        .unwrap();
    drop(store);
    let mut connection = daemon.connect();
    // The worker is known: it may send within its team.
    let send = connection.call(
        "send",
        &json!({"credential": credential, "to": "lead", "client_id": "1", "body": "hi"}),
    );
    assert!(send.get("result").is_some(), "{send}");
    for caller in [credential.to_owned(), "0".repeat(64)] {
        let answer = connection.call("health", &json!({"credential": caller}));
        assert_eq!(
            answer["error"]["data"]["refusal"], "not_registered",
            "{answer}"
        );
    }
}

#[test]
fn a_team_whose_kept_prompts_are_unreadable_is_named_with_why() {
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::at(dir.path().join("state"));
    drop(Daemon::start(&state));
    let mut store = descant_store::Store::open(&state.database()).unwrap();
    let text = descant_score::shipped("lead-peer").unwrap();
    store
        .found_team_with_prompts("bent", "lead-peer", text, Some("{not json"), "lead", "/")
        .unwrap();
    drop(store);
    let daemon = Daemon::start(&state);
    let mut c = daemon.connect();
    let health = c.call("health", &json!({"credential": daemon.human_credential()}));
    assert!(health.to_string().contains("not readable"), "{health}");
}
