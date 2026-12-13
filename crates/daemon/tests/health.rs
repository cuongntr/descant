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

/// A score with work rules: the Human dispatches, peers write.
const WORK_SCORE: &str = r#"descant_score = 1
founder = "lead"

[roles.lead]
may_message = ["peer"]
may_start = ["peer"]
work = ["create", "dispatch", "answer", "decide"]

[roles.peer]
may_message = ["lead"]
work = ["write"]
isolation = "worktree"
"#;

/// A score with no work rules.
const TALK_SCORE: &str = r#"descant_score = 1
founder = "lead"

[roles.lead]
may_message = ["peer"]
may_start = ["peer"]

[roles.peer]
may_message = ["lead"]
"#;

/// A state directory beside a Git repository, a team `crew` founded in it with work rules, and
/// a conversation-only team `talk`; the daemon stopped.
fn work_world(dir: &std::path::Path) -> (StateDir, std::path::PathBuf) {
    let root = dir.canonicalize().unwrap();
    let state = StateDir::at(root.join("state"));
    let (project, _) = common::work_project(&root);
    let daemon = Daemon::start(&state);
    let mut c = daemon.connect();
    let credential = daemon.human_credential();
    let found = c.call(
        "team.found",
        &json!({"credential": credential, "score": "work", "score_text": WORK_SCORE,
                "directory": project, "name": "crew"}),
    );
    assert!(found["result"].is_object(), "{found}");
    let found = c.call(
        "team.found",
        &json!({"credential": credential, "score": "talk", "name": "talk",
                "score_text": TALK_SCORE, "directory": "/"}),
    );
    assert!(found["result"].is_object(), "{found}");
    // Only a team with work rules needs Git, so `health` names Git once there is one.
    let health = c.call("health", &json!({"credential": credential}));
    let git = &health["result"]["git"];
    assert!(git["version"].is_string(), "{health}");
    assert!(git.get("problem").is_none(), "{health}");
    assert!(
        health["result"]["teams"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["problem"].is_null()),
        "{health}"
    );
    drop(c);
    drop(daemon);
    (state, project)
}

/// The health of the daemon of `state`, started with `env`.
fn health_with(state: &StateDir, env: &[(&str, &str)]) -> serde_json::Value {
    let daemon = Daemon::start_with(state, env);
    let mut c = daemon.connect();
    let answer = c.call("health", &json!({"credential": daemon.human_credential()}));
    answer["result"].clone()
}

/// WP-015: a Git that is missing or too old is named, with its fix, once a team has work rules.
#[test]
fn a_missing_or_too_old_git_is_named_with_its_fix() {
    let dir = tempfile::tempdir().unwrap();
    let (state, _) = work_world(dir.path());
    let stand_ins = common::beside(&state);

    // A `PATH` with the stand-in agents and no Git.
    let health = health_with(&state, &[("PATH", stand_ins.to_str().unwrap())]);
    let git = &health["git"];
    assert!(git.get("version").is_none(), "{health}");
    let what = git["problem"]["what"].as_str().unwrap();
    assert!(what.starts_with("Git cannot be run"), "{health}");
    let fix = git["problem"]["fix"].as_str().unwrap();
    assert!(fix.contains("install Git 2.32.0 or later"), "{health}");

    // A Git older than Descant runs.
    let old = dir.path().join("old-git");
    std::fs::create_dir(&old).unwrap();
    std::fs::write(old.join("git"), "#!/bin/sh\necho 'git version 2.25.1'\n").unwrap();
    std::fs::set_permissions(
        old.join("git"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let path = format!("{}:{}", old.display(), stand_ins.display());
    let health = health_with(&state, &[("PATH", &path)]);
    let git = &health["git"];
    assert_eq!(git["version"], "2.25.1", "{health}");
    assert_eq!(
        git["problem"]["what"],
        "Git 2.25.1 is too old for a team's work: Descant needs 2.32.0 or later",
        "{health}"
    );
}

/// WP-015: a team whose repository is gone is named, with its fix; the conversation-only team
/// beside it is not.
#[test]
fn a_team_whose_repository_is_gone_is_named_with_its_fix() {
    let dir = tempfile::tempdir().unwrap();
    let (state, project) = work_world(dir.path());
    std::fs::rename(&project, dir.path().join("moved")).unwrap();
    let health = health_with(&state, &[]);
    let teams = health["teams"].as_array().unwrap();
    let crew = teams.iter().find(|t| t["name"] == "crew").unwrap();
    let what = crew["problem"]["what"].as_str().unwrap();
    assert!(
        what.starts_with("its repository is gone: ") && what.contains("work-project"),
        "{health}"
    );
    let fix = crew["problem"]["fix"].as_str().unwrap();
    assert!(fix.contains("descant team close crew"), "{health}");
    let talk = teams.iter().find(|t| t["name"] == "talk").unwrap();
    assert!(talk["problem"].is_null(), "{health}");
}

/// G-008: with conversation-only teams alone, `health` says nothing of Git.
#[test]
fn conversation_only_teams_hear_nothing_of_git() {
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::at(dir.path().join("state"));
    let daemon = Daemon::start(&state);
    let mut c = daemon.connect();
    let credential = daemon.human_credential();
    let found = c.call(
        "team.found",
        &json!({"credential": credential, "score": "talk", "name": "talk",
                "score_text": TALK_SCORE, "directory": "/"}),
    );
    assert!(found["result"].is_object(), "{found}");
    let health = c.call("health", &json!({"credential": credential}));
    assert!(health["result"].get("git").is_none(), "{health}");
    let status = c.call("status", &json!({"credential": credential}));
    assert!(
        status["result"]["teams"][0].get("work").is_none(),
        "{status}"
    );
}
