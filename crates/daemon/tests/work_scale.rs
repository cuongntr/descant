//! AC-018 of FEAT-004 on the control channel (WP-015): with 100,000 recorded mails and 5,000
//! assignments, 250 of them open and handed back with a candidate and a verification run each,
//! `status` and `view` answer within the time left of 500 ms once the answer is drawn. The
//! drawing of an answer of that size is timed in `descant-tui`'s and `descant`'s own tests,
//! which cannot reach the store.
//!
//! In a test binary of its own, so no other test of the daemon runs beside the timing.

use std::time::{Duration, Instant};

use descant_domain::ids::ParticipantKind;
use descant_domain::ids::{ParticipantId, TeamId};
use descant_protocol::StateDir;
use descant_store::Store;
use serde_json::json;

mod common;

use common::Daemon;

/// Not a test of its own: the daemon, when this binary is run by [`Daemon::start`].
#[test]
fn daemon_helper() {
    common::run_if_helper();
}

/// A score with work rules: the Human dispatches and decides, peers write.
const SCORE: &str = r#"descant_score = 1
founder = "lead"

[roles.lead]
may_message = ["peer"]
may_start = ["peer"]
work = ["create", "dispatch", "answer", "decide", "verify"]

[roles.peer]
max_instances = 4
may_message = ["lead"]
work = ["write"]
isolation = "worktree"
"#;

/// The most a call may take: 500 ms less what the drawing tests allow.
const CALL_BUDGET: Duration = Duration::from_millis(400);

#[test]
fn ac_018_status_and_view_answer_quickly_with_100000_mails_and_5000_assignments() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let state = StateDir::at(root.join("state"));
    let (project, _) = common::work_project(&root);
    let daemon = Daemon::start(&state);
    let mut c = daemon.connect();
    let found = c.call(
        "team.found",
        &json!({"credential": daemon.human_credential(), "score": "work", "score_text": SCORE,
                "directory": project, "name": "crew"}),
    );
    assert!(found["result"].is_object(), "{found}");
    drop(c);
    drop(daemon);

    let mut store = Store::open(&state.database()).unwrap();
    let team: TeamId = store.teams().unwrap()[0].id;
    let human = ParticipantId::new(1);
    let peer = store
        .add_participant(team, "peer", ParticipantKind::Worker)
        .unwrap();
    store.record_history(team, human, peer, 100_000).unwrap();
    store
        .record_assignments(team, human, peer, 5_000, 20)
        .unwrap();
    assert_eq!(store.record_handbacks(team, human).unwrap(), 250);
    drop(store);

    let daemon = Daemon::start(&state);
    let mut c = daemon.connect();
    let credential = daemon.human_credential();
    let mut took = Vec::new();
    for method in ["status", "view"] {
        for _ in 0..10 {
            let asked = Instant::now();
            let answer = c.call(method, &json!({"credential": credential}));
            took.push((method, asked.elapsed()));
            let team = &answer["result"]["teams"][0];
            let open = team["work"]["assignments"]
                .as_array()
                .unwrap_or_else(|| panic!("{answer}"));
            assert_eq!(open.len(), 250);
            assert_eq!(open[0]["candidate"]["contested_paths"], json!(["shared"]));
            assert_eq!(open[0]["verification"]["state"], "passed");
            let waiting = team["waiting"].as_array().unwrap();
            assert_eq!(
                waiting
                    .iter()
                    .filter(|w| w["subject"] == "assignment")
                    .count(),
                250
            );
        }
    }
    let slowest = took.iter().map(|(_, t)| *t).max().unwrap();
    eprintln!("AC-018 (FEAT-004): the calls took {took:?}");
    assert!(slowest < CALL_BUDGET, "{took:?}");
}
