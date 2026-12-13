//! Assignments through the control channel (FEAT-004/WP-006): a team with work rules is founded
//! only inside a Git repository; an assignment is created, dispatched to a stand-in worker, whose
//! next turn gets its notice as mail, and listed with its history; refusals are in the team's
//! record; the daemon killed at each step of create and dispatch leaves both the transition and
//! its notice or neither; an alert about a held assignee also goes to its dispatcher.

#![allow(clippy::too_many_lines)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use descant_domain::batch::MailRow;
use descant_domain::ids::{AssignmentId, MailId, ParticipantId};
use descant_domain::mail::MailState;
use descant_protocol::StateDir;
use descant_store::{RecordKind, Store};
use serde_json::{Value, json};

mod common;

use common::{Connection, Daemon, eventually, given, plan_roles};

/// Not a test of its own: the daemon, or a stand-in worker, when this binary is run by
/// [`Daemon::start`].
#[test]
fn daemon_helper() {
    common::run_if_helper();
}

/// The Human leads and starts a coordinator and peers; the coordinator creates and dispatches
/// too, so that an assignee's dispatcher and starter can differ.
const SCORE: &str = r#"descant_score = 1
founder = "lead"

[roles.lead]
may_message = ["coord", "peer"]
may_start = ["coord", "peer"]
work = ["create", "dispatch", "answer", "decide"]

[roles.coord]
may_message = ["lead"]
work = ["create", "dispatch"]

[roles.peer]
max_instances = 4
may_message = ["lead"]
work = ["write"]
"#;

/// Runs the test's own `git` in `dir`, with no global or system configuration.
fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A state directory, a repository for the team, with one commit, and a directory in none.
struct World {
    _dir: tempfile::TempDir,
    state: StateDir,
    project: PathBuf,
    outside: PathBuf,
}

impl Drop for World {
    /// A failed test shows what the daemon and its workers reported.
    fn drop(&mut self) {
        if std::thread::panicking() {
            let mut text = std::fs::read_to_string(self.state.log()).unwrap_or_default();
            let beside = common::beside(&self.state).join("daemon.log");
            text.push_str(&std::fs::read_to_string(beside).unwrap_or_default());
            let tail: Vec<&str> = text.lines().rev().take(40).collect();
            eprintln!("daemon.log, last lines:");
            for line in tail.into_iter().rev() {
                eprintln!("  {line}");
            }
        }
    }
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let state = StateDir::at(root.join("state"));
        let project = root.join("project");
        let outside = root.join("outside");
        std::fs::create_dir(&project).unwrap();
        std::fs::create_dir(&outside).unwrap();
        git(&project, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(project.join("a.txt"), "one\n").unwrap();
        git(&project, &["add", "a.txt"]);
        git(&project, &["commit", "--quiet", "--message=base"]);
        Self {
            _dir: dir,
            state,
            project,
            outside,
        }
    }

    fn head(&self) -> String {
        git(&self.project, &["rev-parse", "HEAD"])
    }

    fn store(&self) -> Store {
        Store::open(&self.state.database()).unwrap()
    }

    fn mail(&self, id: u64) -> MailRow {
        self.store().mail(MailId::new(id)).unwrap().unwrap().row()
    }

    fn credential(&self, worker: u64) -> String {
        std::fs::read_to_string(self.state.workers().join(format!("{worker}.credential")))
            .unwrap()
            .trim()
            .to_owned()
    }

    /// The mails of each batch the stand-in of `worker` was given, in order.
    fn batches(&self, worker: u64) -> Vec<Vec<Value>> {
        given(&self.state, worker)
            .iter()
            .filter_map(|line| {
                let text = line["message"]["content"].as_str()?;
                Some(serde_json::from_str(&text[text.find('[').unwrap()..]).unwrap())
            })
            .collect()
    }

    /// The team's record entries of `kind`.
    fn records(&self, kind: RecordKind) -> Vec<String> {
        let store = self.store();
        let team = store.teams().unwrap()[0].id;
        store
            .records(team)
            .unwrap()
            .into_iter()
            .filter(|r| r.kind == kind)
            .map(|r| r.detail)
            .collect()
    }

    fn held(&self, worker: u64) -> bool {
        let state = self.store().hold_of(ParticipantId::new(worker)).unwrap();
        state.held.is_some()
    }
}

/// A caller in the team: the Human by its credential and the team's name, or a worker by its
/// credential alone.
struct Caller {
    credential: String,
    team: Option<String>,
}

impl Caller {
    fn call(&self, c: &mut Connection, method: &str, mut args: Value) -> Value {
        args["credential"] = json!(self.credential);
        if let Some(team) = &self.team {
            args["team"] = json!(team);
        }
        c.call(method, &args)
    }

    /// The call, when the daemon answers before it ends.
    fn try_call(&self, c: &mut Connection, method: &str, mut args: Value) -> Option<Value> {
        args["credential"] = json!(self.credential);
        if let Some(team) = &self.team {
            args["team"] = json!(team);
        }
        c.try_call(method, &args)
    }

    fn start(&self, c: &mut Connection, role: &str) -> u64 {
        let answer = self.call(c, "start", json!({"role": role}));
        answer["result"]["participant"]
            .as_u64()
            .unwrap_or_else(|| panic!("{answer}"))
    }

    fn create(&self, c: &mut Connection, outcome: &str) -> Value {
        self.call(
            c,
            "create_assignment",
            json!({"outcome": outcome, "base": "HEAD"}),
        )
    }

    fn dispatch(&self, c: &mut Connection, assignment: u64, to: &str) -> Value {
        self.call(c, "dispatch", json!({"assignment": assignment, "to": to}))
    }
}

fn refusal(answer: &Value) -> &str {
    answer["error"]["data"]["refusal"]
        .as_str()
        .unwrap_or_else(|| panic!("{answer}"))
}

fn found(c: &mut Connection, daemon: &Daemon, score: &str, text: &str, dir: &Path) -> Value {
    let prompts = if score == "slp" {
        common::shipped_prompts("slp")
    } else {
        json!({})
    };
    c.call(
        "team.found",
        &json!({"credential": daemon.human_credential(), "score": score, "score_text": text,
                "directory": dir, "name": "crew", "prompts": prompts}),
    )
}

fn human(daemon: &Daemon) -> Caller {
    Caller {
        credential: daemon.human_credential(),
        team: Some("crew".into()),
    }
}

fn worker(world: &World, id: u64) -> Caller {
    Caller {
        credential: world.credential(id),
        team: None,
    }
}

fn acknowledged(row: &MailRow) -> bool {
    matches!(row.state, MailState::Acknowledged(_))
}

#[test]
fn a_team_with_work_rules_is_founded_only_inside_a_repository_and_records_it() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let slp = descant_score::shipped("slp").unwrap();
    let answer = found(&mut c, &daemon, "slp", slp, &world.outside);
    assert_eq!(refusal(&answer), "not_a_repository", "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("in no Git repository"),
        "{answer}"
    );
    // A conversation-only score founds there, with no repository.
    let lead_peer = descant_score::shipped("lead-peer").unwrap();
    let answer = c.call(
        "team.found",
        &json!({"credential": daemon.human_credential(), "score": "lead-peer",
                "score_text": lead_peer, "prompts": common::shipped_prompts("lead-peer"),
                "directory": world.outside, "name": "talk"}),
    );
    assert_eq!(answer["result"]["team"], "talk", "{answer}");
    // From a directory inside the repository: its top and Git directory are recorded.
    let inside = world.project.join("src");
    std::fs::create_dir(&inside).unwrap();
    let answer = found(&mut c, &daemon, "slp", slp, &inside);
    assert_eq!(answer["result"]["team"], "crew", "{answer}");
    drop(c);
    drop(daemon);
    let store = world.store();
    let teams = store.teams().unwrap();
    assert_eq!(teams.len(), 2, "nothing of the refused team is kept");
    let repository = |name: &str| {
        let team = teams.iter().find(|t| t.name == name).unwrap().id;
        store.team_repository(team).unwrap()
    };
    assert_eq!(repository("talk"), None);
    let git_dir = world.project.join(".git");
    assert_eq!(
        repository("crew"),
        Some((
            world.project.display().to_string(),
            git_dir.display().to_string()
        ))
    );
}

/// A SHA-256 repository cannot hold a team's work in this phase: its found is refused as
/// `not_a_repository`, naming its object format, and nothing of the team is kept (design,
/// "Security").
#[test]
fn a_team_with_work_rules_is_not_founded_in_a_sha256_repository() {
    let world = World::new();
    let sha256 = world.outside.join("sha256");
    std::fs::create_dir(&sha256).unwrap();
    git(&sha256, &["init", "--quiet", "--object-format=sha256"]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let slp = descant_score::shipped("slp").unwrap();
    let answer = found(&mut c, &daemon, "slp", slp, &sha256);
    assert_eq!(refusal(&answer), "not_a_repository", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("object format is sha256"), "{answer}");
    drop(c);
    drop(daemon);
    assert_eq!(world.store().teams().unwrap(), Vec::new());
}

/// AC-002 and AC-025 for create and dispatch under the shipped `slp`: the lead creates and
/// dispatches to a peer, whose next turn gets the notice, of kind `task`, and acknowledges it by
/// completing; `assignments` lists the assignment with its history; the supervisor and the peer,
/// whose roles have no such right, are refused, and the refusals are in the team's record.
#[test]
fn ac_002_an_assignment_created_by_the_lead_of_slp_is_dispatched_to_a_peer_and_listed() {
    let world = World::new();
    plan_roles(
        &world.state,
        &[("lead", "completed"), ("peer", "completed")],
    );
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let slp = descant_score::shipped("slp").unwrap();
    let answer = found(&mut c, &daemon, "slp", slp, &world.project);
    assert_eq!(answer["result"]["role"], "supervisor", "{answer}");
    let supervisor = human(&daemon);
    let lead_id = supervisor.start(&mut c, "lead");
    let lead = worker(&world, lead_id);
    let peer_id = lead.start(&mut c, "peer");
    let peer = worker(&world, peer_id);

    // The supervisor has no work right.
    let answer = supervisor.create(&mut c, "Plan the release.");
    assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");

    let outcome = "Find where the batch is written, and say why.";
    let created = lead.create(&mut c, outcome);
    assert_eq!(
        created["result"],
        json!({"assignment": 1, "base": world.head()}),
        "{created}"
    );
    // Its base is kept reachable in the team's repository.
    let team = world.store().teams().unwrap()[0].id.get();
    assert_eq!(
        git(
            &world.project,
            &["rev-parse", &format!("refs/descant/{team}/1/base")]
        ),
        world.head()
    );
    // A peer may not dispatch, nor name an assignment the team does not have.
    let answer = peer.dispatch(&mut c, 1, &peer_id.to_string());
    assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");
    let answer = lead.dispatch(&mut c, 7, "peer");
    assert_eq!(refusal(&answer), "unknown_assignment", "{answer}");

    let dispatched = lead.dispatch(&mut c, 1, "peer");
    let notice = dispatched["result"]["notice"]
        .as_u64()
        .unwrap_or_else(|| panic!("{dispatched}"));
    assert_eq!(
        dispatched["result"],
        json!({"assignment": 1, "to": peer_id, "notice": notice})
    );
    // Dispatched twice: the second is in the wrong state.
    let answer = lead.dispatch(&mut c, 1, "peer");
    assert_eq!(refusal(&answer), "wrong_state", "{answer}");

    // The peer's next turn gets the notice, from the lead, of kind `task`, and completes.
    eventually("the notice acknowledged", || {
        acknowledged(&world.mail(notice))
    });
    let batches = world.batches(peer_id);
    let given = &batches.last().unwrap()[0];
    assert_eq!(given["mail"], notice, "{given}");
    assert_eq!(given["from"], lead_id);
    assert_eq!(given["kind"], "task");
    assert!(given.get("reply_to").is_none(), "{given}");
    let text = given["text"].as_str().unwrap();
    assert!(
        text.starts_with("Assignment 1 is dispatched to you: answer it with hand_back."),
        "{text}"
    );
    let details: Value = serde_json::from_str(text.lines().nth(1).unwrap()).unwrap();
    assert_eq!(details["kind"], "dispatched");
    assert_eq!(details["by"], lead_id);
    assert_eq!(details["details"]["to"], peer_id);

    // Listed, by any participant of the team, and shown with its history.
    for caller in [&supervisor, &lead, &peer] {
        let listed = caller.call(&mut c, "assignments", json!({}));
        let all = listed["result"]["assignments"].as_array().unwrap();
        assert_eq!(all.len(), 1, "{listed}");
        assert_eq!(
            all[0],
            json!({"assignment": 1, "state": "dispatched", "outcome": outcome,
                   "base": world.head(), "writable": false, "creator": lead_id,
                   "assignee": peer_id, "dispatcher": lead_id,
                   "created_at": all[0]["created_at"]})
        );
    }
    let shown = peer.call(&mut c, "assignments", json!({"assignment": 1}));
    let history = shown["result"]["assignments"][0]["history"]
        .as_array()
        .unwrap_or_else(|| panic!("{shown}"));
    let events: Vec<(&str, u64)> = history
        .iter()
        .map(|e| (e["kind"].as_str().unwrap(), e["actor"].as_u64().unwrap()))
        .collect();
    assert_eq!(events, [("created", lead_id), ("dispatched", lead_id)]);
    for event in history {
        assert!(event["at"].as_i64().unwrap() > 0, "{event}");
    }
    assert_eq!(
        serde_json::from_str::<Value>(history[1]["details"].as_str().unwrap()).unwrap(),
        json!({"to": peer_id})
    );
    let answer = peer.call(&mut c, "assignments", json!({"assignment": 9}));
    assert_eq!(refusal(&answer), "unknown_assignment", "{answer}");

    // Every refusal is in the team's record, by its code and method, naming no text.
    let refusals = world.records(RecordKind::Refusal);
    for (code, method) in [
        ("work_not_allowed", "create_assignment"),
        ("work_not_allowed", "dispatch"),
        ("unknown_assignment", "dispatch"),
        ("wrong_state", "dispatch"),
        ("unknown_assignment", "assignments"),
    ] {
        let prefix = format!("{code}: {method}: ");
        assert!(
            refusals.iter().any(|r| r.starts_with(&prefix)),
            "{prefix}: {refusals:?}"
        );
    }
    assert!(
        refusals.iter().all(|r| !r.contains("Plan the release")),
        "{refusals:?}"
    );
}

/// A writable assignment is created with its scope, but not dispatched yet: a writable dispatch,
/// with a copy and a lease, comes with FEAT-004/WP-008. A read-only one takes no scope, and a
/// base Git does not resolve is refused.
#[test]
fn a_writable_assignment_is_created_and_its_dispatch_refused_for_now() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "completed")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let peer = lead.start(&mut c, "peer");
    let created = lead.call(
        &mut c,
        "create_assignment",
        json!({"outcome": "Fix it.", "base": "main", "writable": true, "scope": ["src/", "a.txt"]}),
    );
    assert_eq!(created["result"]["assignment"], 1, "{created}");
    let answer = lead.dispatch(&mut c, 1, &peer.to_string());
    assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not available yet"),
        "{answer}"
    );
    let listed = lead.call(&mut c, "assignments", json!({}));
    let a = &listed["result"]["assignments"][0];
    assert_eq!(
        (&a["state"], &a["writable"], &a["scope"]),
        (&json!("created"), &json!(true), &json!(["a.txt", "src"]))
    );
    for args in [
        json!({"outcome": "x", "base": "no-such-branch"}),
        // An option, a path, a tree, a blob, a control character: none names a commit.
        json!({"outcome": "x", "base": "--all"}),
        json!({"outcome": "x", "base": "a.txt"}),
        json!({"outcome": "x", "base": "HEAD^{tree}"}),
        json!({"outcome": "x", "base": "HEAD:a.txt"}),
        json!({"outcome": "x", "base": "HEAD\u{0}"}),
        json!({"outcome": "x", "base": "HEAD\nmain"}),
        json!({"outcome": "x", "base": ""}),
        json!({"outcome": "x", "base": "HEAD", "scope": ["src"]}),
        json!({"outcome": "x", "base": "HEAD", "writable": true}),
        json!({"outcome": "x", "base": "HEAD", "writable": true, "scope": ["../up"]}),
        json!({"outcome": " ", "base": "HEAD"}),
    ] {
        let answer = lead.call(&mut c, "create_assignment", args.clone());
        assert_eq!(answer["error"]["code"], -32602, "{args}: {answer}");
    }
    let listed = lead.call(&mut c, "assignments", json!({"all": true}));
    assert_eq!(
        listed["result"]["assignments"].as_array().unwrap().len(),
        1,
        "{listed}"
    );
}

/// In a conversation-only team every work method is `work_not_allowed`.
#[test]
fn a_conversation_only_team_refuses_every_work_method() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let text = descant_score::shipped("lead-peer").unwrap();
    let answer = c.call(
        "team.found",
        &json!({"credential": daemon.human_credential(), "score": "lead-peer",
                "score_text": text, "prompts": common::shipped_prompts("lead-peer"),
                "directory": world.outside, "name": "crew"}),
    );
    assert_eq!(answer["result"]["team"], "crew", "{answer}");
    let lead = human(&daemon);
    for (method, args) in [
        ("create_assignment", json!({"outcome": "x", "base": "HEAD"})),
        ("dispatch", json!({"assignment": 1, "to": "1"})),
        ("assignments", json!({})),
    ] {
        let answer = lead.call(&mut c, method, args);
        assert_eq!(refusal(&answer), "work_not_allowed", "{method}: {answer}");
    }
}

/// AC-003 for create and dispatch: the daemon killed at each step, inside the store's
/// transaction or after it, leaves after a restart the transition with its notice, or neither.
#[test]
fn ac_003_a_daemon_killed_at_each_step_of_create_and_dispatch_leaves_both_or_neither() {
    // (how the test asks for the crash, the step, and whether the step's write stands)
    let steps = [
        ("DESCANT_TEST_CRASH_POINT", "assignment", false),
        ("DESCANT_CRASH_AFTER", "create", true),
        ("DESCANT_TEST_CRASH_POINT", "state", false),
        ("DESCANT_TEST_CRASH_POINT", "event", false),
        ("DESCANT_TEST_CRASH_POINT", "notice", false),
        ("DESCANT_CRASH_AFTER", "dispatch", true),
    ];
    for (variable, step, stands) in steps {
        let world = World::new();
        plan_roles(&world.state, &[("peer", "completed")]);
        let creating = matches!(step, "assignment" | "create");
        // Create, then dispatch, with the crash asked for at the step's call only.
        let daemon = if creating {
            Daemon::start_with(&world.state, &[(variable, step)])
        } else {
            Daemon::start(&world.state)
        };
        let mut c = daemon.connect();
        assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
        let lead = human(&daemon);
        let peer = lead.start(&mut c, "peer");
        let daemon = if creating {
            let create = json!({"outcome": "Read it.", "base": "HEAD"});
            let answer = lead.try_call(&mut c, "create_assignment", create);
            assert_eq!(answer, None, "{step}");
            daemon.wait_crashed();
            Daemon::start(&world.state)
        } else {
            assert_eq!(lead.create(&mut c, "Read it.")["result"]["assignment"], 1);
            drop(c);
            daemon.kill();
            let daemon = Daemon::start_with(&world.state, &[(variable, step)]);
            let mut c = daemon.connect();
            lead.start_again(&mut c, peer);
            let dispatch = json!({"assignment": 1, "to": "peer"});
            assert_eq!(lead.try_call(&mut c, "dispatch", dispatch), None, "{step}");
            daemon.wait_crashed();
            Daemon::start(&world.state)
        };
        let mut c = daemon.connect();
        let store = world.store();
        let team = store.teams().unwrap()[0].id;
        let a = store.assignment(team, AssignmentId::new(1)).unwrap();
        let events: Vec<String> = a
            .as_ref()
            .map(|a| {
                store
                    .events(a.id, 10)
                    .unwrap()
                    .into_iter()
                    .map(|e| e.kind)
                    .collect()
            })
            .unwrap_or_default();
        let notices: Vec<MailRow> = (1..=5)
            .filter_map(|m| store.mail(MailId::new(m)).unwrap())
            .map(|m| m.row())
            .collect();
        drop(store);
        match (creating, stands) {
            (true, false) => {
                assert_eq!(a, None, "{step}");
                assert_eq!(events, Vec::<String>::new(), "{step}");
                assert_eq!(lead.create(&mut c, "Read it.")["result"]["assignment"], 1);
            }
            (true, true) => {
                assert_eq!(events, ["created"], "{step}");
            }
            (false, false) => {
                assert_eq!(events, ["created"], "{step}");
                assert_eq!(notices.len(), 0, "{step}: {notices:?}");
            }
            (false, true) => {
                assert_eq!(events, ["created", "dispatched"], "{step}");
                assert_eq!(notices.len(), 1, "{step}: {notices:?}");
                assert_eq!(notices[0].recipient, ParticipantId::new(peer));
            }
        }
        // Whatever was left, the assignment goes on to be dispatched once, its notice given
        // to the peer and acknowledged by its completed turn.
        lead.start_again(&mut c, peer);
        if events.len() < 2 {
            let answer = lead.dispatch(&mut c, 1, "peer");
            assert!(answer.get("result").is_some(), "{step}: {answer}");
        }
        let notice = 1;
        eventually("the notice acknowledged", || {
            acknowledged(&world.mail(notice))
        });
        let store = world.store();
        let events = store.events(AssignmentId::new(1), 10).unwrap();
        assert_eq!(events.len(), 2, "{step}");
        assert!(store.mail(MailId::new(2)).unwrap().is_none(), "{step}");
        // The dispatch kept the base reachable, whenever the create could not.
        let team = store.teams().unwrap()[0].id.get();
        assert_eq!(
            git(
                &world.project,
                &["rev-parse", &format!("refs/descant/{team}/1/base")]
            ),
            world.head(),
            "{step}"
        );
    }
}

impl Caller {
    fn start_again(&self, c: &mut Connection, worker: u64) {
        let answer = self.call(c, "start", json!({"participant": worker}));
        assert!(answer.get("result").is_some(), "{answer}");
    }
}

/// The alerts saying `worker` is held in the Human's inbox, by their text.
fn human_alerts(c: &mut Connection, daemon: &Daemon, worker: u64) -> Vec<String> {
    let inbox = c.call("inbox", &json!({"credential": daemon.human_credential()}));
    inbox["result"]["mails"]
        .as_array()
        .unwrap_or_else(|| panic!("{inbox}"))
        .iter()
        .filter(|m| m["kind"] == "alert" && m["from"] == worker)
        .map(|m| m["body"].as_str().unwrap().to_owned())
        .filter(|body| body.contains(") is held:"))
        .collect()
}

/// The alerts saying `worker` is held that the stand-in of `recipient` was given, by their text.
fn given_alerts(world: &World, recipient: u64, worker: u64) -> Vec<String> {
    world
        .batches(recipient)
        .into_iter()
        .flatten()
        .filter(|m| m["kind"] == "alert" && m["from"] == worker)
        .map(|m| m["text"].as_str().unwrap().to_owned())
        .filter(|text| text.contains(") is held:"))
        .collect()
}

/// An alert about a held assignee goes to its starter and also to the assignment's dispatcher,
/// one each, and names the assignment.
#[test]
fn an_alert_about_a_held_assignee_also_goes_to_its_dispatcher_and_names_the_assignment() {
    let world = World::new();
    plan_roles(
        &world.state,
        &[("coord", "completed"), ("peer", "provider-overloaded")],
    );
    let daemon = Daemon::start_with(&world.state, &[("DESCANT_TEST_SECOND_MS", "20")]);
    let mut c = daemon.connect();
    assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let coord_id = lead.start(&mut c, "coord");
    let peer = lead.start(&mut c, "peer");
    let coord = worker(&world, coord_id);
    assert_eq!(coord.create(&mut c, "Read it.")["result"]["assignment"], 1);
    let answer = coord.dispatch(&mut c, 1, &peer.to_string());
    assert!(answer.get("result").is_some(), "{answer}");
    eventually("the peer held", || world.held(peer));
    eventually("the dispatcher's alert given", || {
        !given_alerts(&world, coord_id, peer).is_empty()
    });
    std::thread::sleep(Duration::from_millis(300));
    let to_human = human_alerts(&mut c, &daemon, peer);
    let to_coord = given_alerts(&world, coord_id, peer);
    assert_eq!(
        (to_human.len(), to_coord.len()),
        (1, 1),
        "the starter and the dispatcher"
    );
    for body in to_human.iter().chain(&to_coord) {
        assert!(
            body.contains("It is the assignee of assignment 1, and it waits on it."),
            "{body}"
        );
    }
}

/// Under `slp` the lead both started and dispatched to the held peer: it gets one alert.
#[test]
fn an_alert_to_a_starter_that_dispatched_too_is_one() {
    let world = World::new();
    plan_roles(
        &world.state,
        &[("lead", "completed"), ("peer", "provider-overloaded")],
    );
    let daemon = Daemon::start_with(&world.state, &[("DESCANT_TEST_SECOND_MS", "20")]);
    let mut c = daemon.connect();
    let slp = descant_score::shipped("slp").unwrap();
    assert!(found(&mut c, &daemon, "slp", slp, &world.project)["result"].is_object());
    let lead_id = human(&daemon).start(&mut c, "lead");
    let lead = worker(&world, lead_id);
    let peer = lead.start(&mut c, "peer");
    assert_eq!(lead.create(&mut c, "Read it.")["result"]["assignment"], 1);
    assert!(lead.dispatch(&mut c, 1, "peer").get("result").is_some());
    eventually("the peer held", || world.held(peer));
    eventually("the lead's alert given", || {
        !given_alerts(&world, lead_id, peer).is_empty()
    });
    std::thread::sleep(Duration::from_millis(300));
    let alerts = given_alerts(&world, lead_id, peer);
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    assert!(alerts[0].contains("assignee of assignment 1"), "{alerts:?}");
    assert_eq!(human_alerts(&mut c, &daemon, peer), Vec::<String>::new());
}
