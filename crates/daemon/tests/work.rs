//! Assignments through the control channel (FEAT-004/WP-006): a team with work rules is founded
//! only inside a Git repository; an assignment is created, dispatched to a stand-in worker, whose
//! next turn gets its notice as mail, and listed with its history; refusals are in the team's
//! record; the daemon killed at each step of create and dispatch leaves both the transition and
//! its notice or neither; an alert about a held assignee also goes to its dispatcher. Writers
//! (WP-008) start in copies of their own, and a writable dispatch takes a lease and prepares the
//! writer's copy, leaving the team's own repository as it was. A writer's commit is handed back
//! as a candidate, refused with a code for each cause, and accepted in the store alone (WP-009).
//! Writers at `worktree` hold leases side by side within the writer limit and disjoint scopes,
//! and of concurrent dispatches whose scopes overlap exactly one wins (WP-011). A stopped
//! writer's assignment is reclaimed, refused while it runs, and its handback is then refused
//! `lease_superseded`; the waiting view names each assignment and lease under faults 1 to 5;
//! a killed daemon restarts with its assignments and leases as they were (WP-012).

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
    // Where to read what it asks: the notice carries no outcome.
    assert!(
        text.contains("What it asks your tool `assignments` gives, naming it."),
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

/// A writable assignment is created with its scope. A read-only one takes no scope, and a base
/// Git does not resolve is refused.
#[test]
fn a_writable_assignment_is_created_with_its_scope() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let created = lead.call(
        &mut c,
        "create_assignment",
        json!({"outcome": "Fix it.", "base": "main", "writable": true, "scope": ["src/", "a.txt"]}),
    );
    assert_eq!(created["result"]["assignment"], 1, "{created}");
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

// --- FEAT-004/WP-007: the read-only lifecycle and the workers' tool sets. ---

impl Caller {
    fn ask(&self, c: &mut Connection, assignment: u64, text: &str) -> Value {
        self.call(c, "ask", json!({"assignment": assignment, "text": text}))
    }

    fn answer(&self, c: &mut Connection, assignment: u64, text: &str) -> Value {
        self.call(c, "answer", json!({"assignment": assignment, "text": text}))
    }

    fn hand_back(&self, c: &mut Connection, assignment: u64, text: &str) -> Value {
        self.call(
            c,
            "hand_back",
            json!({"assignment": assignment, "text": text}),
        )
    }

    fn decide(&self, c: &mut Connection, assignment: u64, decision: &str) -> Value {
        let mut args = json!({"assignment": assignment, "decision": decision});
        if decision != "accept" {
            args["reason"] = json!(format!("Because of {decision}."));
        }
        self.call(c, "decide", args)
    }

    fn abandon(&self, c: &mut Connection, assignment: u64) -> Value {
        self.call(
            c,
            "abandon",
            json!({"assignment": assignment, "reason": "Not needed now."}),
        )
    }
}

/// The result of a transition, or a panic with its answer.
fn done(answer: &Value) -> &Value {
    answer
        .get("result")
        .unwrap_or_else(|| panic!("not done: {answer}"))
}

/// A transition's notices, as `(recipient, mail)`, in its answer.
fn notices(answer: &Value) -> Vec<(u64, u64)> {
    done(answer)["notices"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .map(|n| (n["to"].as_u64().unwrap(), n["mail"].as_u64().unwrap()))
        .collect()
}

/// The one notice of a transition, to `to`.
fn notice_to(answer: &Value, to: u64) -> u64 {
    let all = notices(answer);
    assert_eq!(all.len(), 1, "one notice: {answer}");
    assert_eq!(all[0].0, to, "{answer}");
    all[0].1
}

/// Mail `mail` as worker `worker`'s stand-in was given it, once acknowledged by its completed
/// turn.
fn given_to(world: &World, worker: u64, mail: u64) -> Value {
    eventually("the notice acknowledged", || {
        acknowledged(&world.mail(mail))
    });
    world
        .batches(worker)
        .into_iter()
        .flatten()
        .find(|m| m["mail"] == mail)
        .unwrap_or_else(|| panic!("mail {mail} was not given to {worker}"))
}

/// Mail `mail` in the Human's inbox.
fn in_inbox(c: &mut Connection, daemon: &Daemon, mail: u64) -> Value {
    let inbox = c.call("inbox", &json!({"credential": daemon.human_credential()}));
    inbox["result"]["mails"]
        .as_array()
        .unwrap_or_else(|| panic!("{inbox}"))
        .iter()
        .find(|m| m["mail"] == mail)
        .cloned()
        .unwrap_or_else(|| panic!("mail {mail} is not in the inbox: {inbox}"))
}

/// The kinds of assignment `n`'s events, with their actors.
fn history(c: &mut Connection, caller: &Caller, n: u64) -> Vec<(String, u64)> {
    let shown = caller.call(c, "assignments", json!({"assignment": n}));
    shown["result"]["assignments"][0]["history"]
        .as_array()
        .unwrap_or_else(|| panic!("{shown}"))
        .iter()
        .map(|e| {
            assert!(e["at"].as_i64().unwrap() > 0, "{e}");
            (
                e["kind"].as_str().unwrap().to_owned(),
                e["actor"].as_u64().unwrap(),
            )
        })
        .collect()
}

/// Asserts that every refusal of `expected`, by code and method, is in the team's record.
fn recorded(world: &World, expected: &[(&str, &str)]) {
    let refusals = world.records(RecordKind::Refusal);
    for (code, method) in expected {
        let prefix = format!("{code}: {method}: ");
        assert!(
            refusals.iter().any(|r| r.starts_with(&prefix)),
            "{prefix}: {refusals:?}"
        );
    }
}

/// AC-002, AC-014, AC-025 and the notices' folding under the shipped `slp`, through the control
/// channel: the lead worker creates, dispatches, answers and decides; the peer worker asks and
/// hands back; the supervisor, the Human, is refused every transition, and a peer every one but
/// asking and handing back, each refusal in the team's record. A question reaches the lead once,
/// though it is both the dispatcher and the role that answers; no notice goes to its actor.
/// Each notice has its kind and its reply; the history lists every transition with its actor.
#[test]
fn ac_002_ac_014_the_read_only_lifecycle_under_slp() {
    let world = World::new();
    plan_roles(
        &world.state,
        &[("lead", "completed"), ("peer", "completed")],
    );
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let slp = descant_score::shipped("slp").unwrap();
    assert!(found(&mut c, &daemon, "slp", slp, &world.project)["result"].is_object());
    let supervisor = human(&daemon);
    let lead_id = supervisor.start(&mut c, "lead");
    let lead = worker(&world, lead_id);
    let peer_id = lead.start(&mut c, "peer");
    let peer = worker(&world, peer_id);

    assert_eq!(
        lead.create(&mut c, "Why is the batch late?")["result"]["assignment"],
        1
    );
    // A role without work rights takes no assignment: the supervisor lists no work tool.
    let answer = lead.dispatch(&mut c, 1, "supervisor");
    assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");
    let dispatched = lead.dispatch(&mut c, 1, "peer");
    let task = dispatched["result"]["notice"].as_u64().unwrap();
    given_to(&world, peer_id, task);

    // Only the assignee asks: the supervisor and the lead are refused.
    for caller in [&supervisor, &lead] {
        let answer = caller.ask(&mut c, 1, "Which file?");
        assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");
    }
    let asked = peer.ask(&mut c, 1, "Which log, the daemon's or the worker's?");
    assert_eq!(done(&asked)["state"], "dispatched");
    // The dispatcher and the role that answers are one participant: one notice, of kind `ask`.
    let ask_notice = notice_to(&asked, lead_id);
    let given = given_to(&world, lead_id, ask_notice);
    assert_eq!(
        (&given["kind"], &given["from"]),
        (&json!("ask"), &json!(peer_id))
    );
    assert!(given.get("reply_to").is_none(), "{given}");
    let text = given["text"].as_str().unwrap();
    assert!(text.starts_with("A question on assignment 1."), "{text}");
    assert!(
        text.contains("Which log, the daemon's or the worker's?"),
        "{text}"
    );

    // Only a role with `answer`: the supervisor and the peer are refused.
    for caller in [&supervisor, &peer] {
        let answer = caller.answer(&mut c, 1, "The daemon's.");
        assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");
    }
    let answered = lead.answer(&mut c, 1, "The daemon's.");
    let answer_notice = notice_to(&answered, peer_id);
    let given = given_to(&world, peer_id, answer_notice);
    // In reply to the question's notice the lead received.
    assert_eq!(
        (&given["kind"], &given["reply_to"]),
        (&json!("note"), &json!(ask_notice))
    );

    // Only the assignee hands back.
    for caller in [&supervisor, &lead] {
        let answer = caller.hand_back(&mut c, 1, "It is late.");
        assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");
    }
    let handed = peer.hand_back(&mut c, 1, "The writer waits on the pid file.");
    assert_eq!(done(&handed)["state"], "handed_back");
    let handback = notice_to(&handed, lead_id);
    let given = given_to(&world, lead_id, handback);
    assert_eq!(given["kind"], "handback");
    // Handed back twice: the second is in the wrong state, and mails nothing.
    let answer = peer.hand_back(&mut c, 1, "Again.");
    assert_eq!(refusal(&answer), "wrong_state", "{answer}");

    // Only a role with `decide`: the supervisor and the peer are refused; a send back needs its
    // reason.
    for caller in [&supervisor, &peer] {
        let answer = caller.decide(&mut c, 1, "accept");
        assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");
    }
    let answer = lead.call(
        &mut c,
        "decide",
        json!({"assignment": 1, "decision": "send_back"}),
    );
    assert_eq!(answer["error"]["code"], -32602, "{answer}");
    let sent_back = lead.decide(&mut c, 1, "send_back");
    assert_eq!(done(&sent_back)["state"], "dispatched");
    let rework = notice_to(&sent_back, peer_id);
    let given = given_to(&world, peer_id, rework);
    assert_eq!(
        (&given["kind"], &given["reply_to"]),
        (&json!("rework"), &json!(handback))
    );
    let handed = peer.hand_back(&mut c, 1, "The writer waits on the pid file, line 40.");
    let handback = notice_to(&handed, lead_id);
    given_to(&world, lead_id, handback);
    let accepted = lead.decide(&mut c, 1, "accept");
    assert_eq!(done(&accepted)["state"], "accepted");
    let note = notice_to(&accepted, peer_id);
    let given = given_to(&world, peer_id, note);
    assert_eq!(
        (&given["kind"], &given["reply_to"]),
        (&json!("note"), &json!(handback))
    );
    // A final assignment takes no more transitions.
    let answer = lead.abandon(&mut c, 1);
    assert_eq!(refusal(&answer), "wrong_state", "{answer}");

    // Abandon: the supervisor and the peer are refused; the lead abandons a dispatched one,
    // and its assignee is told; the assignee's handback then is in the wrong state.
    assert_eq!(
        lead.create(&mut c, "Count the retries.")["result"]["assignment"],
        2
    );
    assert!(lead.dispatch(&mut c, 2, "peer").get("result").is_some());
    for caller in [&supervisor, &peer] {
        let answer = caller.abandon(&mut c, 2);
        assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");
    }
    let abandoned = lead.abandon(&mut c, 2);
    assert_eq!(done(&abandoned)["state"], "abandoned");
    let note = notice_to(&abandoned, peer_id);
    let given = given_to(&world, peer_id, note);
    assert_eq!(given["kind"], "note");
    assert!(given.get("reply_to").is_none(), "{given}");
    let text = given["text"].as_str().unwrap();
    assert!(text.starts_with("Assignment 2 was abandoned."), "{text}");
    assert!(text.contains("Not needed now."), "{text}");
    let answer = peer.hand_back(&mut c, 2, "Done anyway.");
    assert_eq!(refusal(&answer), "wrong_state", "{answer}");
    // Created and abandoned before any dispatch: no one to tell.
    assert_eq!(
        lead.create(&mut c, "Never mind.")["result"]["assignment"],
        3
    );
    assert_eq!(notices(&lead.abandon(&mut c, 3)), Vec::new());
    // A number the team has not is `unknown_assignment`, for a role that may act.
    let answer = lead.answer(&mut c, 9, "x");
    assert_eq!(refusal(&answer), "unknown_assignment", "{answer}");
    // An empty text is no question.
    assert_eq!(lead.create(&mut c, "Once more.")["result"]["assignment"], 4);
    assert!(lead.dispatch(&mut c, 4, "peer").get("result").is_some());
    let answer = peer.ask(&mut c, 4, "  ");
    assert_eq!(answer["error"]["code"], -32602, "{answer}");

    // The history: every transition, with its actor.
    let lead_ = |kind: &str| (kind.to_owned(), lead_id);
    let peer_ = |kind: &str| (kind.to_owned(), peer_id);
    assert_eq!(
        history(&mut c, &supervisor, 1),
        [
            lead_("created"),
            lead_("dispatched"),
            peer_("asked"),
            lead_("answered"),
            peer_("handed_back"),
            lead_("sent_back"),
            peer_("handed_back"),
            lead_("accepted"),
        ]
    );
    assert_eq!(
        history(&mut c, &peer, 2),
        [lead_("created"), lead_("dispatched"), lead_("abandoned")]
    );
    recorded(
        &world,
        &[
            ("work_not_allowed", "dispatch"),
            ("work_not_allowed", "ask"),
            ("work_not_allowed", "answer"),
            ("work_not_allowed", "hand_back"),
            ("work_not_allowed", "decide"),
            ("work_not_allowed", "abandon"),
            ("wrong_state", "hand_back"),
            ("wrong_state", "abandon"),
            ("unknown_assignment", "answer"),
        ],
    );
    // The record names acts and states, never a text the participants wrote.
    let refusals = world.records(RecordKind::Refusal);
    assert!(
        refusals
            .iter()
            .all(|r| !r.contains("Which file") && !r.contains("It is late")),
        "{refusals:?}"
    );
    // The supervisor was told nothing of the work.
    let inbox = c.call("inbox", &json!({"credential": daemon.human_credential()}));
    assert!(
        inbox["result"]["mails"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["kind"] != "ask" && m["kind"] != "handback"),
        "{inbox}"
    );
}

/// AC-014 under the shipped `lead-reviewer`, through the control channel: the lead, the Human,
/// creates, dispatches, answers and abandons what it created, but does not decide; a peer asks
/// and hands back; the reviewer decides and abandons, but neither creates, dispatches nor
/// answers. A handback reaches the dispatcher and the reviewer, one notice each; a decision the
/// assignee and the dispatcher, never the decider. AC-025 for the notices the Human gets.
#[test]
fn ac_014_each_role_of_lead_reviewer_makes_exactly_its_transitions() {
    let world = World::new();
    plan_roles(
        &world.state,
        &[("peer", "completed"), ("reviewer", "completed")],
    );
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let text = descant_score::shipped("lead-reviewer").unwrap();
    let answer = c.call(
        "team.found",
        &json!({"credential": daemon.human_credential(), "score": "lead-reviewer",
                "score_text": text, "prompts": common::shipped_prompts("lead-reviewer"),
                "directory": world.project, "name": "crew"}),
    );
    assert_eq!(answer["result"]["role"], "lead", "{answer}");
    let lead = human(&daemon);
    let lead_id = 1;
    let peer_id = lead.start(&mut c, "peer");
    let peer = worker(&world, peer_id);
    let reviewer_id = lead.start(&mut c, "reviewer");
    let reviewer = worker(&world, reviewer_id);

    // Only the lead creates and dispatches.
    for caller in [&peer, &reviewer] {
        let answer = caller.create(&mut c, "x");
        assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");
    }
    assert_eq!(
        lead.create(&mut c, "Review the parser.")["result"]["assignment"],
        1
    );
    for caller in [&peer, &reviewer] {
        let answer = caller.dispatch(&mut c, 1, "peer");
        assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");
    }
    let dispatched = lead.dispatch(&mut c, 1, "peer");
    given_to(
        &world,
        peer_id,
        dispatched["result"]["notice"].as_u64().unwrap(),
    );

    // The peer asks; the lead, the dispatcher and the one who may answer, is told once.
    let asked = peer.ask(&mut c, 1, "Which grammar?");
    let ask_notice = notice_to(&asked, lead_id);
    let shown = in_inbox(&mut c, &daemon, ask_notice);
    assert_eq!(shown["kind"], "ask", "{shown}");
    let answer = reviewer.answer(&mut c, 1, "The new one.");
    assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");
    let answered = lead.answer(&mut c, 1, "The new one.");
    let given = given_to(&world, peer_id, notice_to(&answered, peer_id));
    assert_eq!(given["reply_to"], ask_notice, "{given}");

    // The peer hands back: the dispatcher and the reviewer each get one notice.
    let handed = peer.hand_back(&mut c, 1, "Two rules overlap.");
    let mut told = notices(&handed);
    told.sort_unstable();
    assert_eq!(
        told.iter().map(|(to, _)| *to).collect::<Vec<_>>(),
        [lead_id, reviewer_id],
        "{handed}"
    );
    let to_lead = told[0].1;
    let to_reviewer = told[1].1;
    assert_eq!(in_inbox(&mut c, &daemon, to_lead)["kind"], "handback");
    assert_eq!(
        given_to(&world, reviewer_id, to_reviewer)["kind"],
        "handback"
    );

    // The lead may not decide; the peer neither. The reviewer sends back, then accepts.
    for caller in [&lead, &peer] {
        let answer = caller.decide(&mut c, 1, "accept");
        assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");
    }
    // A handed-back assignment is abandoned by a decision, not by `abandon`.
    let answer = lead.abandon(&mut c, 1);
    assert_eq!(refusal(&answer), "wrong_state", "{answer}");
    let sent_back = reviewer.decide(&mut c, 1, "send_back");
    let mut told = notices(&sent_back);
    told.sort_unstable();
    assert_eq!(
        told.iter().map(|(to, _)| *to).collect::<Vec<_>>(),
        [lead_id, peer_id],
        "the assignee and the dispatcher, not the decider: {sent_back}"
    );
    let rework = in_inbox(&mut c, &daemon, told[0].1);
    // The Human's notice names the handback notice the reviewer received.
    assert_eq!(
        (&rework["kind"], &rework["reply_to"]),
        (&json!("rework"), &json!(to_reviewer))
    );
    let given = given_to(&world, peer_id, told[1].1);
    assert_eq!(
        (&given["kind"], &given["reply_to"]),
        (&json!("rework"), &json!(to_reviewer))
    );
    let handed = peer.hand_back(&mut c, 1, "Two rules overlap; the second wins.");
    assert_eq!(notices(&handed).len(), 2, "{handed}");
    let accepted = reviewer.decide(&mut c, 1, "accept");
    assert_eq!(done(&accepted)["state"], "accepted");
    assert_eq!(notices(&accepted).len(), 2, "{accepted}");

    // Abandon: the lead its own dispatched one, by `create`; the reviewer any, by `decide`;
    // never a peer.
    for n in [2, 3] {
        assert_eq!(lead.create(&mut c, "More.")["result"]["assignment"], n);
        assert!(lead.dispatch(&mut c, n, "peer").get("result").is_some());
    }
    let answer = peer.abandon(&mut c, 2);
    assert_eq!(refusal(&answer), "work_not_allowed", "{answer}");
    let abandoned = lead.abandon(&mut c, 2);
    assert_eq!(notice_to(&abandoned, peer_id), notices(&abandoned)[0].1);
    let abandoned = reviewer.abandon(&mut c, 3);
    let mut told = notices(&abandoned);
    told.sort_unstable();
    assert_eq!(
        told.iter().map(|(to, _)| *to).collect::<Vec<_>>(),
        [lead_id, peer_id]
    );
    // Read-only work goes to the reviewer too, whose role has rights; it hands back.
    assert_eq!(
        lead.create(&mut c, "Check the release notes.")["result"]["assignment"],
        4
    );
    assert!(lead.dispatch(&mut c, 4, "reviewer").get("result").is_some());
    let handed = reviewer.hand_back(&mut c, 4, "They are complete.");
    assert_eq!(
        notices(&handed)
            .iter()
            .map(|(to, _)| *to)
            .collect::<Vec<_>>(),
        [lead_id],
        "the reviewer, its actor, is not told: {handed}"
    );
    recorded(
        &world,
        &[
            ("work_not_allowed", "create_assignment"),
            ("work_not_allowed", "dispatch"),
            ("work_not_allowed", "answer"),
            ("work_not_allowed", "decide"),
            ("work_not_allowed", "abandon"),
            ("wrong_state", "abandon"),
        ],
    );
}

/// AC-001 for workers: each worker lists the work tools of its role, chosen at its launch: under
/// `slp` the lead the coordinator's, a peer asking, handing back and the list, and in a
/// conversation-only team none. That team, founded inside a repository, made no repository
/// record, ref, copy, assignment or lease.
#[test]
fn ac_001_a_workers_tools_are_chosen_from_its_role_and_a_conversation_only_team_has_no_work() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let slp = descant_score::shipped("slp").unwrap();
    assert!(found(&mut c, &daemon, "slp", slp, &world.project)["result"].is_object());
    let supervisor = human(&daemon);
    let lead_id = supervisor.start(&mut c, "lead");
    let peer_id = worker(&world, lead_id).start(&mut c, "peer");
    let talk = descant_score::shipped("lead-peer").unwrap();
    let answer = c.call(
        "team.found",
        &json!({"credential": daemon.human_credential(), "score": "lead-peer",
                "score_text": talk, "prompts": common::shipped_prompts("lead-peer"),
                "directory": world.project, "name": "talk"}),
    );
    assert_eq!(answer["result"]["team"], "talk", "{answer}");
    let talker = Caller {
        credential: daemon.human_credential(),
        team: Some("talk".into()),
    };
    let talk_peer = talker.start(&mut c, "peer");
    let tools = |worker: u64| -> String {
        let mut args = None;
        eventually("the worker started", || {
            args = common::started(&world.state, worker).map(|(_, _, args)| args);
            args.is_some()
        });
        let args = args.unwrap();
        let at = args
            .find("\"--tools\",\"")
            .unwrap_or_else(|| panic!("{args}"));
        let rest = &args[at + "\"--tools\",\"".len()..];
        rest[..rest.find('"').unwrap()].to_owned()
    };
    assert_eq!(
        tools(lead_id),
        "team,send,start,retry,create_assignment,dispatch,ask,answer,hand_back,verify,decide,\
         abandon,reclaim,assignments"
    );
    assert_eq!(
        tools(peer_id),
        "team,send,start,retry,ask,hand_back,assignments"
    );
    assert_eq!(tools(talk_peer), "team,send,start,retry");
    // Every work call in the conversation-only team is refused.
    for (method, args) in [
        ("ask", json!({"assignment": 1, "text": "x"})),
        ("answer", json!({"assignment": 1, "text": "x"})),
        ("hand_back", json!({"assignment": 1, "text": "x"})),
        ("decide", json!({"assignment": 1, "decision": "accept"})),
        ("abandon", json!({"assignment": 1, "reason": "x"})),
        ("reclaim", json!({"assignment": 1})),
    ] {
        let answer = talker.call(&mut c, method, args);
        assert_eq!(refusal(&answer), "work_not_allowed", "{method}: {answer}");
    }
    drop(c);
    drop(daemon);
    let store = world.store();
    let team = store
        .teams()
        .unwrap()
        .into_iter()
        .find(|t| t.name == "talk")
        .unwrap()
        .id;
    assert_eq!(store.team_repository(team).unwrap(), None);
    assert_eq!(store.assignments(team, false, 10).unwrap(), Vec::new());
    assert_eq!(store.holding_leases(team).unwrap(), Vec::new());
    assert_eq!(store.copy_of(ParticipantId::new(talk_peer)).unwrap(), None);
    assert!(!world.state.copy(team.get(), talk_peer).exists());
    // The peer of `slp`, whose role writes, started in a copy of its own (D-011), and the lead,
    // whose role does not, in the team's directory.
    let tree = world.state.copy(slp_team(&store), peer_id).join("tree");
    assert_eq!(
        store.copy_of(ParticipantId::new(peer_id)).unwrap(),
        Some(tree.display().to_string())
    );
    assert_eq!(common::started(&world.state, peer_id).unwrap().1, tree);
    assert_eq!(store.copy_of(ParticipantId::new(lead_id)).unwrap(), None);
    assert_eq!(
        common::started(&world.state, lead_id).unwrap().1,
        world.project
    );
    // The repository has refs of the slp team, which created nothing, and none of the other.
    assert_eq!(git(&world.project, &["for-each-ref", "refs/descant/"]), "");
}

/// What a crash test acts: its method, by whom, and the state the assignment is left in when
/// the act stands.
#[derive(Debug, Clone, Copy)]
enum Step {
    Ask,
    Answer,
    HandBack,
    Accept,
    SendBack,
    DecideAbandon,
    Abandon,
}

impl Step {
    const ALL: [Self; 7] = [
        Self::Ask,
        Self::Answer,
        Self::HandBack,
        Self::Accept,
        Self::SendBack,
        Self::DecideAbandon,
        Self::Abandon,
    ];

    /// The event it records.
    fn kind(self) -> &'static str {
        match self {
            Self::Ask => "asked",
            Self::Answer => "answered",
            Self::HandBack => "handed_back",
            Self::Accept => "accepted",
            Self::SendBack => "sent_back",
            Self::DecideAbandon | Self::Abandon => "abandoned",
        }
    }

    /// The daemon's point after its transaction.
    fn after(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Answer => "answer",
            Self::HandBack => "hand_back",
            Self::Accept | Self::SendBack | Self::DecideAbandon => "decide",
            Self::Abandon => "abandon",
        }
    }

    /// What must be done before it.
    fn before(self, c: &mut Connection, peer: &Caller) {
        match self {
            Self::Answer => assert!(peer.ask(c, 1, "Which?").get("result").is_some()),
            Self::Accept | Self::SendBack | Self::DecideAbandon => {
                assert!(peer.hand_back(c, 1, "Found.").get("result").is_some());
            }
            Self::Ask | Self::HandBack | Self::Abandon => {}
        }
    }

    /// Makes it, by the peer or the Human; `None` when the daemon ends before it answers.
    fn act(self, c: &mut Connection, lead: &Caller, peer: &Caller) -> Option<Value> {
        let (by, method, args) = match self {
            Self::Ask => (peer, "ask", json!({"assignment": 1, "text": "Which?"})),
            Self::Answer => (lead, "answer", json!({"assignment": 1, "text": "That."})),
            Self::HandBack => (
                peer,
                "hand_back",
                json!({"assignment": 1, "text": "Found."}),
            ),
            Self::Accept => (
                lead,
                "decide",
                json!({"assignment": 1, "decision": "accept"}),
            ),
            Self::SendBack => (
                lead,
                "decide",
                json!({"assignment": 1, "decision": "send_back", "reason": "Say more."}),
            ),
            Self::DecideAbandon => (
                lead,
                "decide",
                json!({"assignment": 1, "decision": "abandon", "reason": "Late."}),
            ),
            Self::Abandon => (lead, "abandon", json!({"assignment": 1, "reason": "Late."})),
        };
        by.try_call(c, method, args)
    }

    /// Whether the act changes the assignment's state, so that making it again is refused.
    fn moves(self) -> bool {
        !matches!(self, Self::Ask | Self::Answer)
    }
}

/// Every mail the store holds.
fn mails(world: &World) -> Vec<MailRow> {
    let store = world.store();
    (1..=40)
        .filter_map(|m| store.mail(MailId::new(m)).unwrap())
        .map(|m| m.row())
        .collect()
}

/// AC-003 for ask, answer, hand back, decide and abandon: the daemon killed at each step,
/// inside the store's transaction or after it, leaves after a restart the transition with its
/// notice, or neither; then the act goes on as it would have: made again, it is recorded once
/// more if the first was lost, and a moving one is refused `wrong_state` if the first stands.
#[test]
fn ac_003_a_daemon_killed_at_each_step_of_the_read_only_transitions_leaves_both_or_neither() {
    for step in Step::ALL {
        let mut points: Vec<(&str, &str, bool)> = vec![
            ("DESCANT_TEST_CRASH_POINT", "state", false),
            ("DESCANT_TEST_CRASH_POINT", "event", false),
            ("DESCANT_TEST_CRASH_POINT", "notice", false),
            ("DESCANT_CRASH_AFTER", step.after(), true),
        ];
        if matches!(step, Step::Accept | Step::DecideAbandon | Step::Abandon) {
            points.push(("DESCANT_TEST_CRASH_POINT", "lease", false));
        }
        for (variable, point, stands) in points {
            let at = format!("{step:?} at {point}");
            let world = World::new();
            plan_roles(&world.state, &[("peer", "completed")]);
            let daemon = Daemon::start(&world.state);
            let mut c = daemon.connect();
            assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
            let lead = human(&daemon);
            let peer_id = lead.start(&mut c, "peer");
            assert_eq!(lead.create(&mut c, "Read it.")["result"]["assignment"], 1);
            assert!(lead.dispatch(&mut c, 1, "peer").get("result").is_some());
            step.before(&mut c, &worker(&world, peer_id));
            let before = mails(&world).len();
            drop(c);
            daemon.kill();

            let daemon = Daemon::start_with(&world.state, &[(variable, point)]);
            let mut c = daemon.connect();
            lead.start_again(&mut c, peer_id);
            let peer = worker(&world, peer_id);
            assert_eq!(step.act(&mut c, &lead, &peer), None, "{at}");
            daemon.wait_crashed();

            let daemon = Daemon::start(&world.state);
            let mut c = daemon.connect();
            let events = {
                let store = world.store();
                store.events(AssignmentId::new(1), 20).unwrap()
            };
            let last = events.last().unwrap();
            let after = mails(&world);
            let to = if matches!(step, Step::Ask | Step::HandBack) {
                1
            } else {
                peer_id
            };
            if stands {
                assert_eq!(last.kind, step.kind(), "{at}");
                assert_eq!(after.len(), before + 1, "{at}: one notice");
                let notice = world
                    .store()
                    .notice_of(last.id, ParticipantId::new(to))
                    .unwrap();
                assert!(notice.is_some(), "{at}: the notice of its event");
            } else {
                assert_ne!(last.kind, step.kind(), "{at}");
                assert_eq!(after.len(), before, "{at}: no notice");
            }
            // Made again, it is recorded, or refused for its state if it moved it.
            lead.start_again(&mut c, peer_id);
            let peer = worker(&world, peer_id);
            let again = step.act(&mut c, &lead, &peer).unwrap();
            if stands && step.moves() {
                assert_eq!(refusal(&again), "wrong_state", "{at}: {again}");
                assert_eq!(mails(&world).len(), before + 1, "{at}");
            } else {
                assert_eq!(notices(&again).len(), 1, "{at}: {again}");
                let expected = before + 1 + usize::from(stands);
                assert_eq!(mails(&world).len(), expected, "{at}");
            }
        }
    }
}

// --- Writers' copies, leases and a writable dispatch (FEAT-004/WP-008). ---

/// The id of the team named `crew`.
fn slp_team(store: &Store) -> u64 {
    store
        .teams()
        .unwrap()
        .into_iter()
        .find(|t| t.name == "crew")
        .unwrap()
        .id
        .get()
}

impl World {
    /// The working tree of `worker`'s copy, in the one team.
    fn tree(&self, worker: u64) -> PathBuf {
        let team = self.store().teams().unwrap()[0].id.get();
        self.state.copy(team, worker).join("tree")
    }

    /// The Git directory of `worker`'s copy, in the one team.
    fn copy_git(&self, worker: u64) -> PathBuf {
        let team = self.store().teams().unwrap()[0].id.get();
        self.state.copy(team, worker).join("git")
    }

    /// The events of assignment `n`: each kind with its details.
    fn events(&self, n: u64) -> Vec<(String, Value)> {
        self.store()
            .events(AssignmentId::new(n), 50)
            .unwrap()
            .into_iter()
            .map(|e| (e.kind, serde_json::from_str(e.details.as_str()).unwrap()))
            .collect()
    }

    /// The team's leases that hold their scope, as (assignment, holder, state).
    fn holding(&self) -> Vec<(u64, u64, &'static str)> {
        let store = self.store();
        let team = store.teams().unwrap()[0].id;
        store
            .holding_leases(team)
            .unwrap()
            .into_iter()
            .map(|l| (l.assignment.get(), l.holder.get(), l.state.name()))
            .collect()
    }
}

impl Caller {
    /// Creates a writable assignment of `scope` at `HEAD`; its number.
    fn writable(&self, c: &mut Connection, scope: &[&str]) -> u64 {
        let answer = self.call(
            c,
            "create_assignment",
            json!({"outcome": "Change it.", "base": "HEAD", "writable": true, "scope": scope}),
        );
        answer["result"]["assignment"]
            .as_u64()
            .unwrap_or_else(|| panic!("{answer}"))
    }
}

/// The branch `HEAD` is on in `tree`, or `HEAD` when detached.
fn branch_of(tree: &Path) -> String {
    git(tree, &["rev-parse", "--abbrev-ref", "HEAD"])
}

/// Everything of the team's repository Descant must leave as it was: its Git directory but for
/// `objects/`, `refs/descant/` and `logs/refs/descant/`, and its working tree, each file by its
/// content (design, "Contracts": the AC-006 and AC-008 comparison).
fn repository_snapshot(project: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap().to_owned();
            if [
                ".git/objects",
                ".git/refs/descant",
                ".git/logs/refs/descant",
            ]
            .iter()
            .any(|skip| relative.starts_with(skip))
            {
                continue;
            }
            let kind = std::fs::symlink_metadata(&path).unwrap().file_type();
            if kind.is_dir() {
                out.insert(relative, Vec::new());
                walk(root, &path, out);
            } else {
                out.insert(relative, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(project, project, &mut out);
    out
}

/// D-011 and AC-008 at isolation `none`: each writer starts in a copy of its own, at the
/// repository's `HEAD`; a writable dispatch takes a live lease and puts the writer's copy on the
/// assignment's branch at its base, its notice naming the branch; a second writable dispatch
/// in the team is refused `writer_limit` while the first lease is live, and one to the busy
/// writer `writer_busy`; a refused dispatch moves no copy; and the writer's commit in its copy,
/// like everything else here, leaves the team's own Git directory and working tree as they
/// were but for `objects/` and `refs/descant/`.
#[test]
fn ac_008_a_second_writable_dispatch_at_none_is_refused_and_the_teams_repository_is_unchanged() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "completed")]);
    std::fs::write(world.project.join("wip.txt"), "the Human's own\n").unwrap();
    let before = repository_snapshot(&world.project);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let first = lead.start(&mut c, "peer");
    let second = lead.start(&mut c, "peer");
    for writer in [first, second] {
        let tree = world.tree(writer);
        eventually("the worker started", || {
            common::started(&world.state, writer).is_some()
        });
        assert_eq!(common::started(&world.state, writer).unwrap().1, tree);
        assert_eq!(git(&tree, &["rev-parse", "HEAD"]), world.head());
        assert_eq!(branch_of(&tree), "HEAD", "detached");
        assert_eq!(
            std::fs::read_to_string(tree.join("a.txt")).unwrap(),
            "one\n"
        );
        assert!(!tree.join("wip.txt").exists());
    }
    let team = world.store().teams().unwrap()[0].id.get();

    let a = lead.writable(&mut c, &["src"]);
    let dispatched = lead.dispatch(&mut c, a, &first.to_string());
    let notice = dispatched["result"]["notice"]
        .as_u64()
        .unwrap_or_else(|| panic!("{dispatched}"));
    let branch = format!("descant/{team}/{a}");
    let tree = world.tree(first);
    assert_eq!(branch_of(&tree), branch);
    assert_eq!(git(&tree, &["rev-parse", "HEAD"]), world.head());
    assert_eq!(world.holding(), [(a, first, "live")]);
    let (kind, details) = world.events(a).pop().unwrap();
    assert_eq!(
        (kind.as_str(), details),
        (
            "dispatched",
            json!({"to": first, "branch": branch, "scope": ["src"]})
        )
    );
    eventually("the notice acknowledged", || {
        acknowledged(&world.mail(notice))
    });
    let batches = world.batches(first);
    let given = &batches.last().unwrap()[0];
    assert_eq!(given["kind"], "task");
    assert!(
        given["text"].as_str().unwrap().starts_with(&format!(
            "Assignment {a} is dispatched to you: work on branch `{branch}` in your copy"
        )),
        "{given}"
    );
    // A writer is told to run Git as the commands its launch allows without asking.
    assert!(
        given["text"]
            .as_str()
            .unwrap()
            .contains("as plain `git add` and `git commit`, without `git -C` or `cd … &&`"),
        "{given}"
    );
    assert!(
        given["text"].as_str().unwrap().contains(
            "in your copy, changing only `src`, commit, and hand it back. What it asks your \
             tool `assignments` gives, naming it."
        ),
        "{given}"
    );

    // The other writer's copy has a change of its own, which no refused dispatch touches.
    std::fs::write(world.tree(second).join("mine.txt"), "kept\n").unwrap();
    let other = lead.writable(&mut c, &["docs"]);
    let answer = lead.dispatch(&mut c, other, &second.to_string());
    assert_eq!(refusal(&answer), "writer_limit", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("isolation `none`"), "{answer}");
    assert!(
        message.contains(&format!("participant {first}")),
        "{answer}"
    );
    let answer = lead.dispatch(&mut c, other, &first.to_string());
    assert_eq!(refusal(&answer), "writer_busy", "{answer}");
    assert_eq!(world.holding(), [(a, first, "live")]);
    let untouched = world.tree(second);
    assert_eq!(branch_of(&untouched), "HEAD");
    assert_eq!(
        std::fs::read_to_string(untouched.join("mine.txt")).unwrap(),
        "kept\n"
    );
    assert_eq!(branch_of(&tree), branch);
    assert_eq!(world.events(other).len(), 1, "created, nothing more");
    let refusals = world.records(RecordKind::Refusal);
    for code in ["writer_limit", "writer_busy"] {
        let prefix = format!("{code}: dispatch: ");
        assert!(
            refusals.iter().any(|r| r.starts_with(&prefix)),
            "{refusals:?}"
        );
    }

    // The writer commits on its branch, in its copy.
    std::fs::create_dir(tree.join("src")).unwrap();
    std::fs::write(tree.join("src/new.rs"), "fn main() {}\n").unwrap();
    git(&tree, &["add", "src/new.rs"]);
    git(&tree, &["commit", "--quiet", "--message=work"]);
    assert_ne!(git(&tree, &["rev-parse", "HEAD"]), world.head());
    drop(c);
    drop(daemon);
    assert_eq!(repository_snapshot(&world.project), before);
    assert_eq!(git(&world.project, &["rev-parse", "HEAD"]), world.head());
    assert_eq!(
        git(&world.project, &["for-each-ref", "--format=%(refname)"]),
        format!("refs/descant/{team}/{a}/base\nrefs/descant/{team}/{other}/base\nrefs/heads/main")
    );
}

/// A copy left dirty by a writer whose assignment was abandoned is Descant's: the next dispatch
/// to it discards what is uncommitted, tracked and untracked, and names the discarded paths in
/// its event; a writer restarted keeps its copy.
#[test]
fn a_copy_left_dirty_by_an_abandoned_writer_is_reset_at_the_next_dispatch() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "completed")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let peer = lead.start(&mut c, "peer");
    let first = lead.writable(&mut c, &["."]);
    assert!(lead.dispatch(&mut c, first, "peer").get("result").is_some());
    let tree = world.tree(peer);
    std::fs::write(tree.join("a.txt"), "changed\n").unwrap();
    std::fs::create_dir(tree.join("new")).unwrap();
    std::fs::write(tree.join("new/b.txt"), "new\n").unwrap();
    let answer = lead.call(
        &mut c,
        "abandon",
        json!({"assignment": first, "reason": "Not needed."}),
    );
    assert!(answer.get("result").is_some(), "{answer}");
    assert_eq!(world.holding(), []);
    // Restarted, the writer runs in the same copy, still dirty.
    let answer = lead.call(&mut c, "stop", json!({"participant": peer}));
    assert!(answer.get("result").is_some(), "{answer}");
    lead.start_again(&mut c, peer);
    assert_eq!(common::started(&world.state, peer).unwrap().1, tree);
    assert_eq!(
        std::fs::read_to_string(tree.join("a.txt")).unwrap(),
        "changed\n"
    );

    let next = lead.writable(&mut c, &["src"]);
    assert!(lead.dispatch(&mut c, next, "peer").get("result").is_some());
    let (kind, details) = world.events(next).pop().unwrap();
    assert_eq!(kind, "dispatched");
    assert_eq!(details["discarded"], json!(["a.txt", "new/b.txt"]));
    assert_eq!(
        std::fs::read_to_string(tree.join("a.txt")).unwrap(),
        "one\n"
    );
    assert!(!tree.join("new").exists());
    assert_eq!(git(&tree, &["status", "--porcelain"]), "");
    let team = world.store().teams().unwrap()[0].id.get();
    assert_eq!(branch_of(&tree), format!("descant/{team}/{next}"));
    // The first dispatch found the copy clean: it discarded nothing.
    let first_dispatch = world
        .events(first)
        .into_iter()
        .find(|(kind, _)| kind == "dispatched")
        .unwrap();
    assert!(
        first_dispatch.1.get("discarded").is_none(),
        "{first_dispatch:?}"
    );
}

/// A copy that cannot be prepared releases the lease, with an event naming the cause and no
/// notice, and the dispatch is refused `copy_unusable`; one whose Git settings are not
/// Descant's, `copy_tampered`, likewise. Once the cause is gone, the assignment is dispatched.
#[test]
fn a_copy_that_cannot_be_prepared_releases_the_lease() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "completed")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let peer = lead.start(&mut c, "peer");
    let a = lead.writable(&mut c, &["src"]);
    let guard = world.copy_git(peer).join("index.lock");
    std::fs::write(&guard, "").unwrap();
    let answer = lead.dispatch(&mut c, a, "peer");
    assert_eq!(refusal(&answer), "copy_unusable", "{answer}");
    assert_eq!(world.holding(), []);
    let (kind, details) = world.events(a).pop().unwrap();
    assert_eq!(kind, "lease_released");
    assert!(
        details["cause"]
            .as_str()
            .unwrap()
            .contains("could not be prepared"),
        "{details}"
    );
    let entry = world.store().events(AssignmentId::new(a), 10).unwrap();
    assert_eq!(entry.last().unwrap().actor, None, "Descant released it");
    std::fs::remove_file(&guard).unwrap();

    let config = world.copy_git(peer).join("config");
    let kept = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{kept}[alias]\n\tst = !touch planted\n")).unwrap();
    let answer = lead.dispatch(&mut c, a, "peer");
    assert_eq!(refusal(&answer), "copy_tampered", "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("alias.st"),
        "{answer}"
    );
    assert_eq!(world.holding(), []);
    std::fs::write(&config, kept).unwrap();

    let answer = lead.dispatch(&mut c, a, "peer");
    assert!(answer.get("result").is_some(), "{answer}");
    let kinds: Vec<String> = world.events(a).into_iter().map(|(k, _)| k).collect();
    assert_eq!(
        kinds,
        ["created", "lease_released", "lease_released", "dispatched"]
    );
    assert_eq!(world.holding(), [(a, peer, "live")]);
    // No notice but the dispatch's.
    assert_eq!(mails(&world).len(), 1);
    let refusals = world.records(RecordKind::Refusal);
    for code in ["copy_unusable", "copy_tampered"] {
        let prefix = format!("{code}: dispatch: ");
        assert!(
            refusals.iter().any(|r| r.starts_with(&prefix)),
            "{refusals:?}"
        );
    }
}

/// RISK-001: a dispatch to a writer in a turn moves its copy, clean and with no lease, under it;
/// the worker is not stopped, its turn goes on, and its next turn gets the notice naming the
/// branch, on which it commits.
#[test]
fn risk_001_a_dispatch_to_a_writer_in_a_turn_moves_its_copy_and_the_next_turn_gets_the_notice() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "completed~held,completed")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let peer = lead.start(&mut c, "peer");
    eventually("the worker started", || {
        common::started(&world.state, peer).is_some()
    });
    let (pid, _, _) = common::started(&world.state, peer).unwrap();
    let send = lead.call(
        &mut c,
        "send",
        json!({"to": peer.to_string(), "client_id": "1", "body": "Look around."}),
    );
    assert!(send.get("result").is_some(), "{send}");
    eventually("the turn open", || given(&world.state, peer).len() == 1);

    let a = lead.writable(&mut c, &["src"]);
    let dispatched = lead.dispatch(&mut c, a, "peer");
    let notice = dispatched["result"]["notice"]
        .as_u64()
        .unwrap_or_else(|| panic!("{dispatched}"));
    let team = world.store().teams().unwrap()[0].id.get();
    let branch = format!("descant/{team}/{a}");
    let tree = world.tree(peer);
    assert_eq!(branch_of(&tree), branch, "moved during the turn");
    // The turn is still open, the notice waiting for the next.
    assert!(!acknowledged(&world.mail(notice)));
    assert_eq!(given(&world.state, peer).len(), 1);
    common::release(&world.state, peer, 0);
    eventually("the notice acknowledged", || {
        acknowledged(&world.mail(notice))
    });
    assert_eq!(
        common::started(&world.state, peer).unwrap().0,
        pid,
        "not restarted"
    );
    let batches = world.batches(peer);
    assert_eq!(batches.len(), 2);
    let text = batches[1][0]["text"].as_str().unwrap();
    assert!(
        text.contains(&format!("work on branch `{branch}`")),
        "{text}"
    );
    // It commits on its branch, from the base.
    std::fs::write(tree.join("b.txt"), "two\n").unwrap();
    git(&tree, &["add", "b.txt"]);
    git(&tree, &["commit", "--quiet", "--message=work"]);
    assert_eq!(git(&tree, &["rev-parse", "HEAD^"]), world.head());
    assert_eq!(branch_of(&tree), branch);
}

/// AC-003 for a writable dispatch: the daemon killed at each step of its two transactions, and
/// between them, leaves after a restart either the dispatch with its live lease and its notice,
/// or neither, with any preparing lease released by the start with an event, and the index
/// guard a killed Git left in the copy removed; the dispatch then goes on once.
#[test]
fn ac_003_a_daemon_killed_at_each_step_of_a_writable_dispatch_leaves_both_or_neither() {
    // (how the test asks for the crash, the step, whether the lease was taken, whether the
    // dispatch stands)
    let steps = [
        ("DESCANT_TEST_CRASH_POINT", "take_lease", false, false),
        ("DESCANT_CRASH_AFTER", "lease", true, false),
        ("DESCANT_CRASH_AFTER", "copy", true, false),
        ("DESCANT_TEST_CRASH_POINT", "state", true, false),
        ("DESCANT_TEST_CRASH_POINT", "event", true, false),
        ("DESCANT_TEST_CRASH_POINT", "notice", true, false),
        ("DESCANT_CRASH_AFTER", "dispatch", true, true),
    ];
    for (variable, step, taken, stands) in steps {
        let world = World::new();
        plan_roles(&world.state, &[("peer", "completed")]);
        let daemon = Daemon::start(&world.state);
        let mut c = daemon.connect();
        assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
        let lead = human(&daemon);
        let peer = lead.start(&mut c, "peer");
        let a = lead.writable(&mut c, &["src"]);
        std::fs::write(world.tree(peer).join("left.txt"), "x\n").unwrap();
        drop(c);
        daemon.kill();

        let daemon = Daemon::start_with(&world.state, &[(variable, step)]);
        let mut c = daemon.connect();
        lead.start_again(&mut c, peer);
        let dispatch = json!({"assignment": a, "to": "peer"});
        assert_eq!(lead.try_call(&mut c, "dispatch", dispatch), None, "{step}");
        daemon.wait_crashed();
        // A Git killed in the copy would leave its index guard.
        let guard = world.copy_git(peer).join("index.lock");
        if taken && !stands {
            std::fs::write(&guard, "").unwrap();
        }

        let daemon = Daemon::start(&world.state);
        let mut c = daemon.connect();
        let kinds: Vec<String> = world.events(a).into_iter().map(|(k, _)| k).collect();
        let leases = {
            let store = world.store();
            let team = store.teams().unwrap()[0].id;
            store
                .preparing_leases()
                .unwrap()
                .into_iter()
                .chain(
                    store
                        .holding_leases(team)
                        .unwrap()
                        .into_iter()
                        .map(|l| (team, l)),
                )
                .map(|(_, l)| (l.state.name(), l.holder.get()))
                .collect::<Vec<_>>()
        };
        match (taken, stands) {
            (false, _) => {
                assert_eq!(kinds, ["created"], "{step}");
                assert_eq!(leases, [], "{step}");
                assert_eq!(mails(&world).len(), 0, "{step}");
            }
            (true, false) => {
                assert_eq!(kinds, ["created", "lease_released"], "{step}");
                let (_, details) = world.events(a).pop().unwrap();
                assert_eq!(
                    details["cause"], "the daemon stopped before the dispatch finished",
                    "{step}"
                );
                assert_eq!(leases, [], "{step}");
                assert_eq!(mails(&world).len(), 0, "{step}");
                assert!(!guard.exists(), "{step}: the guard removed at start");
            }
            (true, true) => {
                assert_eq!(kinds, ["created", "dispatched"], "{step}");
                assert_eq!(leases, [("live", peer)], "{step}");
                assert_eq!(mails(&world).len(), 1, "{step}");
            }
        }
        // Whatever was left, the assignment goes on to be dispatched once, the copy reset.
        lead.start_again(&mut c, peer);
        if !stands {
            let answer = lead.dispatch(&mut c, a, "peer");
            assert!(answer.get("result").is_some(), "{step}: {answer}");
        }
        assert_eq!(mails(&world).len(), 1, "{step}");
        eventually("the notice acknowledged", || acknowledged(&world.mail(1)));
        assert_eq!(world.holding(), [(a, peer, "live")], "{step}");
        let tree = world.tree(peer);
        let team = world.store().teams().unwrap()[0].id.get();
        assert_eq!(branch_of(&tree), format!("descant/{team}/{a}"), "{step}");
        assert!(!tree.join("left.txt").exists(), "{step}");
        let (_, details) = world
            .events(a)
            .into_iter()
            .rfind(|(k, _)| k == "dispatched")
            .unwrap();
        // A copy the crashed dispatch prepared was reset then, and the dispatch that stands
        // names what its own preparation discarded.
        let reset_before = taken && !matches!(step, "lease" | "dispatch");
        let discarded = if reset_before {
            Value::Null
        } else {
            json!(["left.txt"])
        };
        assert_eq!(details["discarded"], discarded, "{step}");
        drop(c);
    }
}

/// A copy counts as made only once whole: the daemon killed between the clone and the checkout
/// leaves a clone with an empty tree, which the worker's next start removes and makes again, so
/// it runs at the repository's `HEAD` and its first dispatch discards nothing.
#[test]
fn a_copy_whose_making_was_interrupted_is_made_again_at_the_next_start() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "completed")]);
    let daemon = Daemon::start_with(&world.state, &[("DESCANT_CRASH_AFTER", "clone")]);
    let mut c = daemon.connect();
    assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let start = json!({"role": "peer"});
    assert_eq!(lead.try_call(&mut c, "start", start), None);
    daemon.wait_crashed();
    let peer = 2;
    let tree = world.tree(peer);
    assert!(world.copy_git(peer).join("HEAD").exists(), "cloned");
    assert!(!tree.join("a.txt").exists(), "not checked out");

    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    lead.start_again(&mut c, peer);
    assert_eq!(
        std::fs::read_to_string(tree.join("a.txt")).unwrap(),
        "one\n"
    );
    assert_eq!(git(&tree, &["rev-parse", "HEAD"]), world.head());
    assert_eq!(branch_of(&tree), "HEAD");
    eventually("the worker started", || {
        common::started(&world.state, peer).is_some()
    });
    assert_eq!(common::started(&world.state, peer).unwrap().1, tree);
    let a = lead.writable(&mut c, &["src"]);
    assert!(lead.dispatch(&mut c, a, "peer").get("result").is_some());
    let (kind, details) = world.events(a).pop().unwrap();
    assert_eq!(kind, "dispatched");
    assert!(details.get("discarded").is_none(), "{details}");
}

/// A dispatch removes the files Git ignores too (`git clean -ffdx`): a copy holding only
/// ignored files, which its status does not list, is emptied of them, and its event names
/// nothing discarded.
#[test]
fn a_dispatch_removes_ignored_files_from_the_copy() {
    let world = World::new();
    std::fs::write(world.project.join(".gitignore"), "build/\n.env\n").unwrap();
    git(&world.project, &["add", ".gitignore"]);
    git(&world.project, &["commit", "--quiet", "--message=ignore"]);
    plan_roles(&world.state, &[("peer", "completed")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let peer = lead.start(&mut c, "peer");
    let tree = world.tree(peer);
    std::fs::create_dir(tree.join("build")).unwrap();
    std::fs::write(tree.join("build/out.o"), "stale\n").unwrap();
    std::fs::write(tree.join(".env"), "SECRET=1\n").unwrap();
    assert_eq!(
        git(&tree, &["status", "--porcelain"]),
        "",
        "only ignored files"
    );
    let a = lead.writable(&mut c, &["src"]);
    assert!(lead.dispatch(&mut c, a, "peer").get("result").is_some());
    assert!(!tree.join("build").exists());
    assert!(!tree.join(".env").exists());
    assert!(tree.join(".gitignore").exists());
    let (kind, details) = world.events(a).pop().unwrap();
    assert_eq!(kind, "dispatched");
    assert!(details.get("discarded").is_none(), "{details}");
}

/// An assignment abandoned while its copy is prepared: the dispatch's last transaction finds it
/// moved and is refused `wrong_state`; the abandonment released the lease, and no notice of a
/// dispatch is sent.
#[test]
fn a_dispatch_whose_assignment_is_abandoned_during_its_preparation_is_refused() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "completed")]);
    let hold = world.outside.join("go");
    let daemon = Daemon::start_with(
        &world.state,
        &[("DESCANT_TEST_HOLD_PREPARE", hold.to_str().unwrap())],
    );
    let mut c = daemon.connect();
    assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let peer = lead.start(&mut c, "peer");
    let a = lead.writable(&mut c, &["src"]);
    let state = world.state.clone();
    let credential = lead.credential.clone();
    let dispatching = std::thread::spawn(move || {
        let mut c = common::connect_to(&state);
        c.call(
            "dispatch",
            &json!({"credential": credential, "team": "crew", "assignment": a, "to": "peer"}),
        )
    });
    eventually("the lease preparing", || {
        world.holding() == [(a, peer, "preparing")]
    });
    let answer = lead.call(
        &mut c,
        "abandon",
        json!({"assignment": a, "reason": "Not needed."}),
    );
    assert!(answer.get("result").is_some(), "{answer}");
    std::fs::write(&hold, "").unwrap();
    let answer = dispatching.join().unwrap();
    assert_eq!(refusal(&answer), "wrong_state", "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("abandoned"),
        "{answer}"
    );
    let kinds: Vec<String> = world.events(a).into_iter().map(|(k, _)| k).collect();
    assert_eq!(kinds, ["created", "abandoned"]);
    assert_eq!(world.holding(), []);
    let lease = world
        .store()
        .latest_lease(AssignmentId::new(a), ParticipantId::new(peer))
        .unwrap()
        .unwrap();
    assert_eq!(lease.state.name(), "released");
    assert_eq!(mails(&world).len(), 0);
    let refusals = world.records(RecordKind::Refusal);
    assert!(
        refusals
            .iter()
            .any(|r| r.starts_with("wrong_state: dispatch: ")),
        "{refusals:?}"
    );
}

/// AC-003 for a refused preparation: the daemon killed inside the transaction that releases the
/// lease leaves it preparing, released by the next start; killed after it, the lease stays
/// released with its cause. Either way no notice is sent, and the assignment is then
/// dispatched once the copy is usable.
#[test]
fn ac_003_a_daemon_killed_as_a_refused_preparation_releases_the_lease() {
    for (variable, point, cause) in [
        (
            "DESCANT_TEST_CRASH_POINT",
            "lease",
            "the daemon stopped before the dispatch finished",
        ),
        (
            "DESCANT_CRASH_AFTER",
            "released",
            "the writer's copy could not be prepared",
        ),
    ] {
        let world = World::new();
        plan_roles(&world.state, &[("peer", "completed")]);
        let daemon = Daemon::start(&world.state);
        let mut c = daemon.connect();
        assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
        let lead = human(&daemon);
        let peer = lead.start(&mut c, "peer");
        let a = lead.writable(&mut c, &["src"]);
        let guard = world.copy_git(peer).join("index.lock");
        std::fs::write(&guard, "").unwrap();
        drop(c);
        daemon.kill();

        let daemon = Daemon::start_with(&world.state, &[(variable, point)]);
        let mut c = daemon.connect();
        lead.start_again(&mut c, peer);
        let dispatch = json!({"assignment": a, "to": "peer"});
        assert_eq!(lead.try_call(&mut c, "dispatch", dispatch), None, "{point}");
        daemon.wait_crashed();

        let daemon = Daemon::start(&world.state);
        let mut c = daemon.connect();
        let mut events = world.events(a);
        let (kind, details) = events.pop().unwrap();
        assert_eq!(kind, "lease_released", "{point}");
        assert!(
            details["cause"].as_str().unwrap().starts_with(cause),
            "{point}: {details}"
        );
        assert_eq!(events.len(), 1, "{point}: created, then the release");
        assert_eq!(world.holding(), [], "{point}");
        assert_eq!(mails(&world).len(), 0, "{point}");
        let _ = std::fs::remove_file(&guard);
        lead.start_again(&mut c, peer);
        let answer = lead.dispatch(&mut c, a, "peer");
        assert!(answer.get("result").is_some(), "{point}: {answer}");
        assert_eq!(world.holding(), [(a, peer, "live")], "{point}");
    }
}

// --- Handback of a commit and its acceptance (FEAT-004/WP-009). ---

/// Writes each `(path, content)` in `tree`, removing the path where the content is `None`, and
/// commits everything; the new `HEAD`.
fn commit(tree: &Path, files: &[(&str, Option<&str>)], message: &str) -> String {
    for (path, content) in files {
        let path = tree.join(path);
        match content {
            Some(content) => {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, content).unwrap();
            }
            None => std::fs::remove_file(&path).unwrap(),
        }
    }
    git(tree, &["add", "--all"]);
    git(
        tree,
        &["commit", "--quiet", &format!("--message={message}")],
    );
    git(tree, &["rev-parse", "HEAD"])
}

/// The paths Git itself says differ between `base` and `candidate` in `repository`, renames
/// as both of their paths.
fn gits_own_paths(repository: &Path, base: &str, candidate: &str) -> Vec<String> {
    git(
        repository,
        &["diff", "--name-only", "-z", "--no-renames", base, candidate],
    )
    .split('\0')
    .filter(|p| !p.is_empty())
    .map(str::to_owned)
    .collect()
}

/// The refs Descant keeps in the team's repository for assignment `a`, but for its base.
fn candidate_refs(world: &World, a: u64) -> Vec<String> {
    let team = world.store().teams().unwrap()[0].id.get();
    git(
        &world.project,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            &format!("refs/descant/{team}/{a}/"),
        ],
    )
    .lines()
    .filter(|line| !line.contains("/base "))
    .map(str::to_owned)
    .collect()
}

impl Caller {
    /// A writable handback, with `args` beside the assignment's number.
    fn hand_back_commit(&self, c: &mut Connection, a: u64, mut args: Value) -> Value {
        args["assignment"] = json!(a);
        self.call(c, "hand_back", args)
    }
}

/// A team under `score`, its Human leading, with `writers` workers of role `peer` started.
fn with_writers(world: &World, score: &str, writers: usize) -> (Daemon, Connection, Vec<u64>) {
    plan_roles(&world.state, &[("peer", "completed")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    assert!(found(&mut c, &daemon, "work", score, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let peers = (0..writers).map(|_| lead.start(&mut c, "peer")).collect();
    (daemon, c, peers)
}

/// AC-004: a writable handback is refused, with its code and in the team's record, from a
/// dirty copy (naming ten of its paths), off the assignment's branch, naming a commit that is
/// not the copy's `HEAD`, from a branch rebased onto a commit that does not descend from the
/// recorded base, and for a commit equal to the base or to the previous candidate; a text is
/// not what a writable one is handed back with. Each candidate is fetched into its own ref,
/// named by its commit, and numbered; an abbreviated id names `HEAD`.
#[test]
fn ac_004_each_refusal_of_a_writable_handback_names_its_cause() {
    let world = World::new();
    // A second commit, so that the writer can rebase its work onto the base's parent.
    std::fs::write(world.project.join("a.txt"), "two\n").unwrap();
    git(
        &world.project,
        &["commit", "--quiet", "--all", "--message=second"],
    );
    let parent = git(&world.project, &["rev-parse", "HEAD^"]);
    let base = world.head();
    let (daemon, mut c, peers) = with_writers(&world, SCORE, 1);
    let lead = human(&daemon);
    let peer = peers[0];
    let a = lead.writable(&mut c, &["src"]);
    assert!(lead.dispatch(&mut c, a, "peer").get("result").is_some());
    let writer = worker(&world, peer);
    let tree = world.tree(peer);
    let team = world.store().teams().unwrap()[0].id.get();
    let branch = format!("descant/{team}/{a}");
    let message = |answer: &Value| answer["error"]["message"].as_str().unwrap().to_owned();

    // Nothing committed yet: `HEAD` is the base.
    let answer = writer.hand_back_commit(&mut c, a, json!({}));
    assert_eq!(refusal(&answer), "no_change", "{answer}");
    assert!(message(&answer).contains(&base), "{answer}");
    // A writable assignment takes a commit, not a text.
    let answer = writer.hand_back_commit(&mut c, a, json!({"text": "Done."}));
    assert_eq!(answer["error"]["code"], -32602, "{answer}");
    assert!(message(&answer).contains("commit's message"), "{answer}");

    // Thirteen uncommitted paths: ten are named.
    for i in 0..12 {
        std::fs::create_dir_all(tree.join("src")).unwrap();
        std::fs::write(tree.join(format!("src/f{i:02}.rs")), "x\n").unwrap();
    }
    std::fs::write(tree.join("a.txt"), "changed\n").unwrap();
    let answer = writer.hand_back_commit(&mut c, a, json!({}));
    assert_eq!(refusal(&answer), "copy_dirty", "{answer}");
    let said = message(&answer);
    let named = said.split(": ").nth(1).unwrap().split(", ").count();
    assert_eq!(named, 10, "{said}");
    assert!(said.contains("a.txt"), "{said}");
    std::fs::remove_dir_all(tree.join("src")).unwrap();
    git(&tree, &["checkout", "--quiet", "--", "a.txt"]);

    let work = commit(&tree, &[("src/x.rs", Some("fn x() {}\n"))], "work");
    // Off the branch: detached, then on another branch.
    git(&tree, &["checkout", "--quiet", "--detach"]);
    let answer = writer.hand_back_commit(&mut c, a, json!({}));
    assert_eq!(refusal(&answer), "wrong_branch", "{answer}");
    assert!(message(&answer).contains(&branch), "{answer}");
    git(&tree, &["checkout", "--quiet", "-b", "mine"]);
    let answer = writer.hand_back_commit(&mut c, a, json!({}));
    assert_eq!(refusal(&answer), "wrong_branch", "{answer}");
    git(&tree, &["checkout", "--quiet", &branch]);

    // A commit named that is not `HEAD`, or that names nothing.
    for named in [base.as_str(), "nothing-such"] {
        let answer = writer.hand_back_commit(&mut c, a, json!({"commit": named}));
        assert_eq!(refusal(&answer), "not_head", "{named}: {answer}");
        assert!(message(&answer).contains(&work), "{answer}");
    }

    // The branch rebased onto the base's parent: the base Descant recorded is not an ancestor.
    git(&tree, &["rebase", "--quiet", "--onto", &parent, &base]);
    let rebased = git(&tree, &["rev-parse", "HEAD"]);
    assert_eq!(git(&tree, &["rev-parse", "HEAD^"]), parent);
    for args in [json!({}), json!({"commit": rebased})] {
        let answer = writer.hand_back_commit(&mut c, a, args);
        assert_eq!(refusal(&answer), "not_descendant", "{answer}");
        assert!(message(&answer).contains(&base), "{answer}");
    }
    git(&tree, &["reset", "--quiet", "--hard", &work]);
    // Nothing was fetched for a refused handback.
    assert_eq!(candidate_refs(&world, a), Vec::<String>::new());
    assert_eq!(world.events(a).len(), 2, "created, dispatched");

    // Named by an abbreviated id, `HEAD` is handed back: candidate 1.
    let answer = writer.hand_back_commit(&mut c, a, json!({"commit": &work[..12]}));
    assert_eq!(done(&answer)["state"], "handed_back", "{answer}");
    assert_eq!(done(&answer)["candidate"], 1, "{answer}");
    assert_eq!(
        candidate_refs(&world, a),
        [format!("refs/descant/{team}/{a}/{work} {work}")]
    );
    // Handed back already.
    let answer = writer.hand_back_commit(&mut c, a, json!({}));
    assert_eq!(refusal(&answer), "wrong_state", "{answer}");

    // Sent back, the same commit again is no change; a new one is candidate 2.
    assert!(done(&lead.decide(&mut c, a, "send_back")).is_object());
    let answer = writer.hand_back_commit(&mut c, a, json!({}));
    assert_eq!(refusal(&answer), "no_change", "{answer}");
    assert!(message(&answer).contains(&work), "{answer}");
    let more = commit(&tree, &[("src/y.rs", Some("fn y() {}\n"))], "more");
    let answer = writer.hand_back_commit(&mut c, a, json!({"commit": more}));
    assert_eq!(done(&answer)["candidate"], 2, "{answer}");
    let latest = world
        .store()
        .assignment(world.store().teams().unwrap()[0].id, AssignmentId::new(a));
    let latest = latest.unwrap().unwrap().latest.unwrap();
    assert_eq!((latest.0, latest.1.as_str()), (2, more.as_str()));
    assert_eq!(candidate_refs(&world, a).len(), 2);
    let (kind, details) = world.events(a).pop().unwrap();
    assert_eq!(kind, "handed_back");
    assert_eq!(
        details,
        json!({"candidate": 2, "commit": more, "paths": ["src/x.rs", "src/y.rs"],
               "outside": [], "contested": []})
    );
    recorded(
        &world,
        &[
            ("no_change", "hand_back"),
            ("copy_dirty", "hand_back"),
            ("wrong_branch", "hand_back"),
            ("not_head", "hand_back"),
            ("not_descendant", "hand_back"),
            ("wrong_state", "hand_back"),
        ],
    );
    drop(c);
    drop(daemon);
}

/// AC-004's paths and AC-006: the paths a candidate records are Git's own comparison of base
/// and candidate, a rename as both of its paths, those outside the scope marked; then
/// acceptance, refused for a candidate that is not the latest, writes the store only: no
/// branch, index or working tree of the team's repository or of any writer's copy changes, and
/// the record names the candidate, the participant that accepted, no override, and no passed
/// verification. The lease is released; the assignee is told.
#[test]
fn ac_004_ac_006_paths_are_gits_own_and_acceptance_changes_no_branch_index_or_tree() {
    let world = World::new();
    std::fs::create_dir_all(world.project.join("docs")).unwrap();
    std::fs::create_dir_all(world.project.join("lib")).unwrap();
    std::fs::write(world.project.join("docs/old name.md"), "# Old\n").unwrap();
    std::fs::write(world.project.join("lib/gone.rs"), "fn gone() {}\n").unwrap();
    git(&world.project, &["add", "--all"]);
    git(&world.project, &["commit", "--quiet", "--message=more"]);
    let base = world.head();
    let (daemon, mut c, peers) = with_writers(&world, SCORE, 2);
    let lead = human(&daemon);
    let (peer, idle) = (peers[0], peers[1]);
    let a = lead.writable(&mut c, &["src"]);
    assert!(
        lead.dispatch(&mut c, a, &peer.to_string())
            .get("result")
            .is_some()
    );
    let writer = worker(&world, peer);
    let tree = world.tree(peer);
    std::fs::create_dir(tree.join("src")).unwrap();
    git(&tree, &["mv", "docs/old name.md", "src/new name.md"]);
    let candidate = commit(
        &tree,
        &[
            ("a.txt", Some("changed\n")),
            ("lib/gone.rs", None),
            ("src/\u{fc}.rs", Some("fn u() {}\n")),
        ],
        "work",
    );
    let answer = writer.hand_back_commit(&mut c, a, json!({}));
    let handed = done(&answer);
    assert_eq!(handed["candidate"], 1, "{answer}");

    let expected = gits_own_paths(&world.project, &base, &candidate);
    assert!(
        expected.contains(&"docs/old name.md".to_owned())
            && expected.contains(&"src/new name.md".to_owned()),
        "a rename is both paths: {expected:?}"
    );
    let (kind, details) = world.events(a).pop().unwrap();
    assert_eq!(kind, "handed_back");
    assert_eq!(details["paths"], json!(expected));
    assert_eq!(
        details["outside"],
        json!(["a.txt", "docs/old name.md", "lib/gone.rs"])
    );
    assert_eq!(details["contested"], json!([]));
    // The Human, dispatcher and decider, is told, with the paths outside the scope.
    let notice = notice_to(&answer, 1);
    let body = in_inbox(&mut c, &daemon, notice)["body"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        body.contains(r#""outside":["a.txt","docs/old name.md","lib/gone.rs"]"#),
        "{body}"
    );

    // Before the decision: the team's repository, every copy, and every ref.
    let copies = world
        .tree(peer)
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    let before = (
        repository_snapshot(&world.project),
        repository_snapshot(&copies),
        git(&world.project, &["for-each-ref"]),
    );
    for named in [json!(null), json!(2)] {
        let answer = lead.call(
            &mut c,
            "decide",
            json!({"assignment": a, "decision": "accept", "candidate": named}),
        );
        assert_eq!(refusal(&answer), "not_latest", "{answer}");
    }
    let answer = lead.call(
        &mut c,
        "decide",
        json!({"assignment": a, "decision": "accept", "candidate": 1,
               "reason": "Looks right."}),
    );
    assert_eq!(done(&answer)["state"], "accepted", "{answer}");
    notice_to(&answer, peer);
    let after = (
        repository_snapshot(&world.project),
        repository_snapshot(&copies),
        git(&world.project, &["for-each-ref"]),
    );
    assert!(before == after, "acceptance changed a repository or a copy");
    assert_eq!(
        branch_of(&tree),
        format!("descant/{}/{a}", slp_team(&world.store()))
    );
    assert_eq!(branch_of(&world.tree(idle)), "HEAD");
    let (kind, details) = world.events(a).pop().unwrap();
    assert_eq!(kind, "accepted");
    // A reason without an override overrides nothing, and is not recorded.
    assert_eq!(details, json!({"candidate": 1, "verified": false}));
    let entry = world.store().events(AssignmentId::new(a), 20).unwrap();
    assert_eq!(entry.last().unwrap().actor, Some(ParticipantId::new(1)));
    assert_eq!(world.holding(), []);
    recorded(&world, &[("not_latest", "decide")]);
}

/// The lead decides, and requires a passed verification of what it accepts.
const WORKTREE_SCORE: &str = r#"descant_score = 1
founder = "lead"

[roles.lead]
may_message = ["peer"]
may_start = ["peer"]
work = ["create", "dispatch", "answer", "decide"]
require_verification = true

[roles.peer]
max_instances = 4
may_message = ["lead"]
work = ["write"]
isolation = "worktree"
"#;

/// AC-011's report and AC-007's refusal: a path changed outside the lease's scope is contested
/// when it is inside another live lease's scope or among another open candidate's paths, and
/// the handback notice lists the outside paths and the contested ones. Acceptance of a
/// candidate with contested paths, or without the passed verification the deciding role
/// requires, is refused `override_needed` naming both; an override needs a reason, and with one
/// the record names what it covered.
#[test]
fn contested_paths_are_reported_and_acceptance_needs_an_override_with_a_reason() {
    let world = World::new();
    let (daemon, mut c, peers) = with_writers(&world, WORKTREE_SCORE, 2);
    let lead = human(&daemon);
    let first = lead.writable(&mut c, &["src"]);
    let second = lead.writable(&mut c, &["docs"]);
    assert!(
        lead.dispatch(&mut c, first, &peers[0].to_string())
            .get("result")
            .is_some()
    );
    assert!(
        lead.dispatch(&mut c, second, &peers[1].to_string())
            .get("result")
            .is_some()
    );
    assert_eq!(world.holding().len(), 2);

    // The first writer changes a path the second holds, and one nobody holds.
    commit(
        &world.tree(peers[0]),
        &[
            ("src/x.rs", Some("x\n")),
            ("docs/shared.md", Some("first\n")),
            ("lib/free.md", Some("first\n")),
        ],
        "first",
    );
    let answer = worker(&world, peers[0]).hand_back_commit(&mut c, first, json!({}));
    let (_, details) = world.events(first).pop().unwrap();
    assert_eq!(details["outside"], json!(["docs/shared.md", "lib/free.md"]));
    assert_eq!(details["contested"], json!(["docs/shared.md"]));
    let body = in_inbox(&mut c, &daemon, notice_to(&answer, 1))["body"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(body.contains(r#""contested":["docs/shared.md"]"#), "{body}");

    // The second changes a path of the first's open candidate.
    commit(
        &world.tree(peers[1]),
        &[
            ("docs/y.md", Some("y\n")),
            ("lib/free.md", Some("second\n")),
        ],
        "second",
    );
    worker(&world, peers[1]).hand_back_commit(&mut c, second, json!({}));
    let (_, details) = world.events(second).pop().unwrap();
    assert_eq!(details["outside"], json!(["lib/free.md"]));
    assert_eq!(details["contested"], json!(["lib/free.md"]));

    let accept = |c: &mut Connection, args: Value| {
        let mut call = json!({"assignment": first, "decision": "accept", "candidate": 1});
        for (k, v) in args.as_object().unwrap() {
            call[k] = v.clone();
        }
        lead.call(c, "decide", call)
    };
    let answer = accept(&mut c, json!({}));
    assert_eq!(refusal(&answer), "override_needed", "{answer}");
    let said = answer["error"]["message"].as_str().unwrap();
    assert!(said.contains("contested paths: docs/shared.md"), "{said}");
    assert!(said.contains("no passed verification"), "{said}");
    let answer = accept(&mut c, json!({"override": true}));
    assert_eq!(answer["error"]["code"], -32602, "{answer}");
    let answer = accept(
        &mut c,
        json!({"override": true, "reason": "Agreed with docs."}),
    );
    assert_eq!(done(&answer)["state"], "accepted", "{answer}");
    let (kind, details) = world.events(first).pop().unwrap();
    assert_eq!(kind, "accepted");
    assert_eq!(
        details,
        json!({"candidate": 1, "verified": false,
               "override_covers": ["contested", "unverified"],
               "override_reason": "Agreed with docs."})
    );
    recorded(&world, &[("override_needed", "decide")]);
}

/// AC-003 for a writable handback: the daemon killed after the fetch, inside the transaction
/// that records the candidate, or after it, leaves after a restart either the candidate with
/// its event and notice, or none of them; a retry then fetches into the same ref, named by its
/// commit, and there is one candidate.
#[test]
fn ac_003_a_daemon_killed_at_each_step_of_a_writable_handback_leaves_both_or_neither() {
    for (variable, point, stands) in [
        ("DESCANT_CRASH_AFTER", "fetch", false),
        ("DESCANT_TEST_CRASH_POINT", "candidate", false),
        ("DESCANT_TEST_CRASH_POINT", "state", false),
        ("DESCANT_TEST_CRASH_POINT", "event", false),
        ("DESCANT_TEST_CRASH_POINT", "notice", false),
        ("DESCANT_CRASH_AFTER", "hand_back", true),
    ] {
        let world = World::new();
        let (daemon, mut c, peers) = with_writers(&world, SCORE, 1);
        let lead = human(&daemon);
        let peer = peers[0];
        let a = lead.writable(&mut c, &["src"]);
        assert!(lead.dispatch(&mut c, a, "peer").get("result").is_some());
        let work = commit(&world.tree(peer), &[("src/x.rs", Some("x\n"))], "work");
        let before = mails(&world).len();
        drop(c);
        daemon.kill();

        let daemon = Daemon::start_with(&world.state, &[(variable, point)]);
        let mut c = daemon.connect();
        lead.start_again(&mut c, peer);
        let call = json!({"assignment": a, "commit": work});
        assert_eq!(
            worker(&world, peer).try_call(&mut c, "hand_back", call),
            None,
            "{point}"
        );
        daemon.wait_crashed();

        let daemon = Daemon::start(&world.state);
        let mut c = daemon.connect();
        let kinds: Vec<String> = world.events(a).into_iter().map(|(k, _)| k).collect();
        let team = world.store().teams().unwrap()[0].id;
        let latest = world
            .store()
            .assignment(team, AssignmentId::new(a))
            .unwrap()
            .unwrap()
            .latest;
        let fetched = vec![format!("refs/descant/{}/{a}/{work} {work}", team.get())];
        assert_eq!(
            candidate_refs(&world, a),
            fetched,
            "{point}: the ref, fetched"
        );
        if stands {
            assert_eq!(kinds, ["created", "dispatched", "handed_back"], "{point}");
            assert_eq!(latest.map(|(n, _)| n), Some(1), "{point}");
            assert_eq!(mails(&world).len(), before + 1, "{point}");
        } else {
            assert_eq!(kinds, ["created", "dispatched"], "{point}");
            assert_eq!(latest, None, "{point}");
            assert_eq!(mails(&world).len(), before, "{point}");
        }
        // Retried: the same ref, and one candidate.
        lead.start_again(&mut c, peer);
        let again = worker(&world, peer).hand_back_commit(&mut c, a, json!({"commit": work}));
        if stands {
            assert_eq!(refusal(&again), "wrong_state", "{point}: {again}");
        } else {
            assert_eq!(done(&again)["candidate"], 1, "{point}: {again}");
        }
        assert_eq!(candidate_refs(&world, a), fetched, "{point}");
        let kinds: Vec<String> = world.events(a).into_iter().map(|(k, _)| k).collect();
        assert_eq!(kinds, ["created", "dispatched", "handed_back"], "{point}");
        assert_eq!(mails(&world).len(), before + 1, "{point}");
        drop(c);
    }
}

/// AC-003 for the acceptance of a candidate: killed inside its transaction or after it, the
/// daemon leaves the acceptance with its released lease and its notice, or none of them; made
/// again, it is recorded once.
#[test]
fn ac_003_a_daemon_killed_at_each_step_of_an_acceptance_leaves_both_or_neither() {
    for (variable, point, stands) in [
        ("DESCANT_TEST_CRASH_POINT", "state", false),
        ("DESCANT_TEST_CRASH_POINT", "lease", false),
        ("DESCANT_TEST_CRASH_POINT", "event", false),
        ("DESCANT_TEST_CRASH_POINT", "notice", false),
        ("DESCANT_CRASH_AFTER", "decide", true),
    ] {
        let world = World::new();
        let (daemon, mut c, peers) = with_writers(&world, SCORE, 1);
        let lead = human(&daemon);
        let peer = peers[0];
        let a = lead.writable(&mut c, &["src"]);
        assert!(lead.dispatch(&mut c, a, "peer").get("result").is_some());
        commit(&world.tree(peer), &[("src/x.rs", Some("x\n"))], "work");
        let handed = worker(&world, peer).hand_back_commit(&mut c, a, json!({}));
        assert_eq!(done(&handed)["candidate"], 1);
        let before = mails(&world).len();
        drop(c);
        daemon.kill();

        let daemon = Daemon::start_with(&world.state, &[(variable, point)]);
        let mut c = daemon.connect();
        let accept = json!({"assignment": a, "decision": "accept", "candidate": 1});
        assert_eq!(
            lead.try_call(&mut c, "decide", accept.clone()),
            None,
            "{point}"
        );
        daemon.wait_crashed();

        let daemon = Daemon::start(&world.state);
        let mut c = daemon.connect();
        let (kind, _) = world.events(a).pop().unwrap();
        if stands {
            assert_eq!(kind, "accepted", "{point}");
            assert_eq!(world.holding(), [], "{point}");
            assert_eq!(mails(&world).len(), before + 1, "{point}");
        } else {
            assert_eq!(kind, "handed_back", "{point}");
            assert_eq!(world.holding(), [(a, peer, "live")], "{point}");
            assert_eq!(mails(&world).len(), before, "{point}");
        }
        let again = lead.call(&mut c, "decide", accept);
        if stands {
            assert_eq!(refusal(&again), "wrong_state", "{point}: {again}");
        } else {
            assert_eq!(done(&again)["state"], "accepted", "{point}: {again}");
        }
        assert_eq!(world.holding(), [], "{point}");
        assert_eq!(mails(&world).len(), before + 1, "{point}");
        drop(c);
    }
}

/// RISK-003: the Human prunes the team's repository with `git gc --prune=now`, its reflogs
/// expired, while the base of a dispatched assignment is on no branch of it any more; the
/// base, kept by its ref, survives, the writer's copy still reads it through its alternates,
/// and the handback is checked and fetched whole.
#[test]
fn risk_003_a_pruned_repository_keeps_what_a_handback_needs() {
    let world = World::new();
    git(&world.project, &["checkout", "--quiet", "-b", "topic"]);
    std::fs::write(world.project.join("t.txt"), "topic\n").unwrap();
    git(&world.project, &["add", "t.txt"]);
    git(&world.project, &["commit", "--quiet", "--message=topic"]);
    let base = world.head();
    git(&world.project, &["checkout", "--quiet", "main"]);
    let (daemon, mut c, peers) = with_writers(&world, SCORE, 1);
    let lead = human(&daemon);
    let peer = peers[0];
    let answer = lead.call(
        &mut c,
        "create_assignment",
        json!({"outcome": "Change it.", "base": "topic", "writable": true, "scope": ["src"]}),
    );
    let a = done(&answer)["assignment"].as_u64().unwrap();
    assert!(lead.dispatch(&mut c, a, "peer").get("result").is_some());
    let tree = world.tree(peer);
    let work = commit(&tree, &[("src/x.rs", Some("x\n"))], "work");

    // The branch is gone, the reflogs expired, everything unreachable pruned.
    git(&world.project, &["branch", "--quiet", "-D", "topic"]);
    git(
        &world.project,
        &["reflog", "expire", "--expire=now", "--all"],
    );
    git(&world.project, &["gc", "--quiet", "--prune=now"]);
    git(
        &world.project,
        &["cat-file", "-e", &format!("{base}^{{commit}}")],
    );
    assert_eq!(git(&tree, &["rev-parse", "HEAD^"]), base);
    git(&tree, &["log", "--oneline"]);

    let answer = worker(&world, peer).hand_back_commit(&mut c, a, json!({}));
    assert_eq!(done(&answer)["candidate"], 1, "{answer}");
    git(
        &world.project,
        &["cat-file", "-e", &format!("{work}^{{commit}}")],
    );
    let (_, details) = world.events(a).pop().unwrap();
    assert_eq!(details["paths"], json!(["src/x.rs"]));
    assert_eq!(gits_own_paths(&world.project, &base, &work), ["src/x.rs"]);
}

/// Two paths that differ only in bytes that are not UTF-8 read as one text, recorded once:
/// the handback succeeds with that one path.
#[cfg(unix)]
#[test]
fn paths_that_are_not_utf8_and_read_alike_are_recorded_once() {
    use std::os::unix::ffi::OsStrExt;
    let world = World::new();
    let (daemon, mut c, peers) = with_writers(&world, SCORE, 1);
    let lead = human(&daemon);
    let peer = peers[0];
    let a = lead.writable(&mut c, &["src"]);
    assert!(lead.dispatch(&mut c, a, "peer").get("result").is_some());
    let tree = world.tree(peer);
    std::fs::create_dir(tree.join("src")).unwrap();
    for name in [&b"src/a\xff"[..], &b"src/a\xfe"[..]] {
        std::fs::write(tree.join(std::ffi::OsStr::from_bytes(name)), "x\n").unwrap();
    }
    git(&tree, &["add", "--all"]);
    git(&tree, &["commit", "--quiet", "--message=bytes"]);
    let answer = worker(&world, peer).hand_back_commit(&mut c, a, json!({}));
    assert_eq!(done(&answer)["candidate"], 1, "{answer}");
    let (_, details) = world.events(a).pop().unwrap();
    assert_eq!(details["paths"], json!(["src/a\u{fffd}"]));
    assert_eq!(details["outside"], json!([]));
}

// --- Parallel writers at `worktree` (FEAT-004/WP-011). ---

impl Caller {
    /// Starts a worker of `role`, whose start answers with `level`; its participant id.
    fn start_at(&self, c: &mut Connection, role: &str, level: &str) -> u64 {
        let answer = self.call(c, "start", json!({"role": role}));
        // AC-010: the control channel's answer about a worker names its level.
        assert_eq!(answer["result"]["isolation"], level, "{answer}");
        answer["result"]["participant"].as_u64().unwrap()
    }
}

/// The team's holding leases, sorted, as (assignment, holder, state).
fn holding_sorted(world: &World) -> Vec<(u64, u64, &'static str)> {
    let mut holding = world.holding();
    holding.sort_unstable();
    holding
}

/// The level `status` shows for each of `workers`, as the Human reads it (AC-010).
fn levels_in_status(c: &mut Connection, daemon: &Daemon, workers: &[u64]) -> Vec<String> {
    let status = c.call("status", &json!({"credential": daemon.human_credential()}));
    let participants = status["result"]["teams"][0]["participants"]
        .as_array()
        .unwrap_or_else(|| panic!("{status}"));
    workers
        .iter()
        .map(|w| {
            let p = participants
                .iter()
                .find(|p| p["participant"] == *w)
                .unwrap_or_else(|| panic!("{status}"));
            p["isolation"].as_str().unwrap().to_owned()
        })
        .collect()
}

/// AC-009's dispatches, by `dispatcher` to three writers at `worktree`: two with disjoint
/// scopes hold live leases at once, each in its own copy on its assignment's branch at the
/// exact base; a third whose scope overlaps the first's is refused `scope_conflict` naming both
/// paths and the first assignment, before anything starts; then both hand back a commit while
/// the other's lease is live. The two assignments' numbers.
fn two_disjoint_writers_and_an_overlapping_third(
    world: &World,
    c: &mut Connection,
    dispatcher: &Caller,
    peers: &[u64],
) -> (u64, u64) {
    let base = world.head();
    let team = world.store().teams().unwrap()[0].id.get();
    let first = dispatcher.writable(c, &["src"]);
    let second = dispatcher.writable(c, &["docs"]);
    let third = dispatcher.writable(c, &["src/parser"]);
    let third_before = (branch_of(&world.tree(peers[2])), world.events(third));
    for (a, peer) in [(first, peers[0]), (second, peers[1])] {
        done(&dispatcher.dispatch(c, a, &peer.to_string()));
    }
    assert_eq!(
        holding_sorted(world),
        [(first, peers[0], "live"), (second, peers[1], "live")]
    );
    for (a, peer) in [(first, peers[0]), (second, peers[1])] {
        let tree = world.tree(peer);
        assert_eq!(branch_of(&tree), format!("descant/{team}/{a}"));
        assert_eq!(git(&tree, &["rev-parse", "HEAD"]), base);
    }
    assert_ne!(world.tree(peers[0]), world.tree(peers[1]));

    let answer = dispatcher.dispatch(c, third, &peers[2].to_string());
    assert_eq!(refusal(&answer), "scope_conflict", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(
        message.contains(&format!(
            "scope path `src/parser` overlaps `src`, which assignment {first} holds"
        )),
        "{answer}"
    );
    // Nothing started: no lease, no event, the third writer's copy where it was.
    assert_eq!(holding_sorted(world).len(), 2);
    assert_eq!(
        (branch_of(&world.tree(peers[2])), world.events(third)),
        third_before
    );

    // Both write and hand back, side by side.
    commit(
        &world.tree(peers[0]),
        &[
            ("src/lib.rs", Some("first\n")),
            ("lib/free.md", Some("first\n")),
        ],
        "first",
    );
    commit(
        &world.tree(peers[1]),
        &[
            ("docs/guide.md", Some("second\n")),
            ("lib/free.md", Some("second\n")),
        ],
        "second",
    );
    for (a, peer) in [(first, peers[0]), (second, peers[1])] {
        let answer = worker(world, peer).hand_back_commit(c, a, json!({}));
        assert_eq!(done(&answer)["state"], "handed_back", "{answer}");
        assert_eq!(done(&answer)["candidate"], 1, "{answer}");
    }
    (first, second)
}

/// AC-009 under the shipped `slp`, with stand-in writers, and AC-011: the lead, started by the
/// supervisor, starts peers at `worktree` and dispatches two disjoint assignments that work at
/// once and hand back, and an overlapping third is refused naming the path. A path outside the
/// first's scope that no one else holds or changed is reported and accepted without override;
/// the same path in the second's candidate is contested by the first's open candidate, and its
/// acceptance needs an override with a reason. The control channel shows each worker's level.
#[test]
fn ac_009_ac_011_parallel_writers_under_slp() {
    let world = World::new();
    plan_roles(
        &world.state,
        &[("lead", "completed"), ("peer", "completed")],
    );
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let slp = descant_score::shipped("slp").unwrap();
    assert!(found(&mut c, &daemon, "slp", slp, &world.project)["result"].is_object());
    let lead_id = human(&daemon).start_at(&mut c, "lead", "none");
    let lead = worker(&world, lead_id);
    let peers: Vec<u64> = (0..3)
        .map(|_| lead.start_at(&mut c, "peer", "worktree"))
        .collect();
    assert_eq!(
        levels_in_status(&mut c, &daemon, &[lead_id, peers[0], peers[1], peers[2]]),
        ["none", "worktree", "worktree", "worktree"]
    );

    let (first, second) =
        two_disjoint_writers_and_an_overlapping_third(&world, &mut c, &lead, &peers);
    let (_, details) = world.events(first).pop().unwrap();
    assert_eq!(details["outside"], json!(["lib/free.md"]));
    assert_eq!(details["contested"], json!([]));
    let (_, details) = world.events(second).pop().unwrap();
    assert_eq!(details["outside"], json!(["lib/free.md"]));
    assert_eq!(details["contested"], json!(["lib/free.md"]));

    // Uncontested: accepted without an override.
    let accept = |c: &mut Connection, a: u64, extra: Value| {
        let mut args = json!({"assignment": a, "decision": "accept", "candidate": 1});
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        lead.call(c, "decide", args)
    };
    let answer = accept(&mut c, first, json!({}));
    assert_eq!(done(&answer)["state"], "accepted", "{answer}");
    let (_, details) = world.events(first).pop().unwrap();
    assert!(details.get("override_covers").is_none(), "{details}");
    // Contested: refused until an override with a reason.
    let answer = accept(&mut c, second, json!({}));
    assert_eq!(refusal(&answer), "override_needed", "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("contested paths: lib/free.md"),
        "{answer}"
    );
    let answer = accept(
        &mut c,
        second,
        json!({"override": true, "reason": "Both agree."}),
    );
    assert_eq!(done(&answer)["state"], "accepted", "{answer}");
    let (_, details) = world.events(second).pop().unwrap();
    assert_eq!(details["override_covers"], json!(["contested"]));
    assert_eq!(world.holding(), Vec::<(u64, u64, &str)>::new());
}

/// AC-009 under the shipped `lead-reviewer`, with stand-in writers: the lead, the Human,
/// dispatches two disjoint assignments to peers at `worktree`, which work at once and both hand
/// back; an overlapping third is refused naming the path.
#[test]
fn ac_009_parallel_writers_under_lead_reviewer() {
    let world = World::new();
    plan_roles(
        &world.state,
        &[("peer", "completed"), ("reviewer", "completed")],
    );
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let text = descant_score::shipped("lead-reviewer").unwrap();
    let answer = c.call(
        "team.found",
        &json!({"credential": daemon.human_credential(), "score": "lead-reviewer",
                "score_text": text, "prompts": common::shipped_prompts("lead-reviewer"),
                "directory": world.project, "name": "crew"}),
    );
    assert_eq!(answer["result"]["role"], "lead", "{answer}");
    let lead = human(&daemon);
    let peers: Vec<u64> = (0..3)
        .map(|_| lead.start_at(&mut c, "peer", "worktree"))
        .collect();
    let reviewer = lead.start_at(&mut c, "reviewer", "none");
    assert_eq!(
        levels_in_status(&mut c, &daemon, &[peers[0], reviewer]),
        ["worktree", "none"]
    );
    let (first, second) =
        two_disjoint_writers_and_an_overlapping_third(&world, &mut c, &lead, &peers);
    for a in [first, second] {
        let (kind, _) = world.events(a).pop().unwrap();
        assert_eq!(kind, "handed_back");
    }
    assert_eq!(world.holding().len(), 2, "kept while their candidates wait");
}

/// AC-009's limit: in `slp` with a writer limit of two, a third disjoint dispatch while two
/// writers are live is refused `writer_limit` naming the limit, and nothing starts.
#[test]
fn ac_009_a_third_disjoint_writer_is_refused_naming_the_limit_of_two() {
    let world = World::new();
    plan_roles(
        &world.state,
        &[("lead", "completed"), ("peer", "completed")],
    );
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let slp = descant_score::shipped("slp").unwrap();
    assert!(slp.contains("max_writers = 3\n"));
    let two = slp.replace("max_writers = 3\n", "max_writers = 2\n");
    assert!(found(&mut c, &daemon, "slp", &two, &world.project)["result"].is_object());
    let lead_id = human(&daemon).start_at(&mut c, "lead", "none");
    let lead = worker(&world, lead_id);
    let peers: Vec<u64> = (0..3)
        .map(|_| lead.start_at(&mut c, "peer", "worktree"))
        .collect();
    let scopes: [&[&str]; 3] = [&["src"], &["docs"], &["lib"]];
    let assignments: Vec<u64> = scopes.iter().map(|s| lead.writable(&mut c, s)).collect();
    for i in 0..2 {
        done(&lead.dispatch(&mut c, assignments[i], &peers[i].to_string()));
    }
    let answer = lead.dispatch(&mut c, assignments[2], &peers[2].to_string());
    assert_eq!(refusal(&answer), "writer_limit", "{answer}");
    assert!(
        answer["error"]["message"].as_str().unwrap().contains(
            "the team has 2 writers already, as many as its score's `max_writers` allows"
        ),
        "{answer}"
    );
    assert_eq!(holding_sorted(&world).len(), 2);
    assert_eq!(branch_of(&world.tree(peers[2])), "HEAD");
    assert_eq!(
        world.events(assignments[2]).len(),
        1,
        "created, nothing more"
    );
}

/// Writers at `worktree` beside a writer at `none`.
const MIXED_SCORE: &str = r#"descant_score = 1
founder = "lead"

[roles.lead]
may_message = ["peer", "solo"]
may_start = ["peer", "solo"]
work = ["create", "dispatch", "answer", "decide"]

[roles.peer]
max_instances = 4
may_message = ["lead"]
work = ["write"]
isolation = "worktree"

[roles.solo]
may_message = ["lead"]
work = ["write"]
"#;

/// AC-009 with the levels mixed, as the design says: writers at `worktree` hold leases side by
/// side, but a writer at `none` excludes every other: its dispatch is refused `writer_limit`
/// naming a holder while one at `worktree` holds a lease, and once it holds one, a dispatch to
/// a writer at `worktree` is refused naming it.
#[test]
fn ac_009_a_writer_at_none_excludes_writers_at_worktree_and_they_it() {
    let world = World::new();
    plan_roles(
        &world.state,
        &[("peer", "completed"), ("solo", "completed")],
    );
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    assert!(found(&mut c, &daemon, "mixed", MIXED_SCORE, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let peers = [
        lead.start_at(&mut c, "peer", "worktree"),
        lead.start_at(&mut c, "peer", "worktree"),
    ];
    let solo = lead.start_at(&mut c, "solo", "none");
    assert_eq!(
        levels_in_status(&mut c, &daemon, &[peers[0], peers[1], solo]),
        ["worktree", "worktree", "none"]
    );
    let src = lead.writable(&mut c, &["src"]);
    let docs = lead.writable(&mut c, &["docs"]);
    let lib = lead.writable(&mut c, &["lib"]);
    done(&lead.dispatch(&mut c, src, &peers[0].to_string()));
    done(&lead.dispatch(&mut c, docs, &peers[1].to_string()));

    let answer = lead.dispatch(&mut c, lib, &solo.to_string());
    assert_eq!(refusal(&answer), "writer_limit", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(
        message.contains(&format!(
            "a writer at isolation `none` excludes every other, and participant {} holds a lease",
            peers[0]
        )),
        "{answer}"
    );
    assert_eq!(branch_of(&world.tree(solo)), "HEAD");

    for a in [src, docs] {
        done(&lead.abandon(&mut c, a));
    }
    assert_eq!(world.holding(), Vec::<(u64, u64, &str)>::new());
    done(&lead.dispatch(&mut c, lib, &solo.to_string()));
    let tests = lead.writable(&mut c, &["tests"]);
    let answer = lead.dispatch(&mut c, tests, &peers[0].to_string());
    assert_eq!(refusal(&answer), "writer_limit", "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains(&format!("participant {solo} holds a lease")),
        "{answer}"
    );
    assert_eq!(world.holding(), [(lib, solo, "live")]);
}

/// Writable dispatches whose scopes overlap, sent at once on connections of their own to four
/// writers: exactly one wins, every other is refused `scope_conflict`, and no loser's copy
/// moves; repeated, each round after the winner's assignment is abandoned.
#[test]
fn of_concurrent_dispatches_whose_scopes_overlap_exactly_one_wins() {
    const ROUNDS: usize = 6;
    let world = World::new();
    plan_roles(&world.state, &[("peer", "completed")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let text = descant_score::shipped("lead-reviewer").unwrap();
    let answer = c.call(
        "team.found",
        &json!({"credential": daemon.human_credential(), "score": "lead-reviewer",
                "score_text": text, "prompts": common::shipped_prompts("lead-reviewer"),
                "directory": world.project, "name": "crew"}),
    );
    assert!(answer["result"].is_object(), "{answer}");
    let lead = human(&daemon);
    let peers: Vec<u64> = (0..4)
        .map(|_| lead.start_at(&mut c, "peer", "worktree"))
        .collect();
    // Any two of these overlap.
    let scopes: [&[&str]; 4] = [&["src"], &["src/a"], &["src/a/b"], &["src/a/b/c.rs"]];
    let mut winners = std::collections::BTreeSet::new();
    for round in 0..ROUNDS {
        let assignments: Vec<u64> = scopes.iter().map(|s| lead.writable(&mut c, s)).collect();
        let before: Vec<String> = peers.iter().map(|p| branch_of(&world.tree(*p))).collect();
        let barrier = std::sync::Barrier::new(peers.len());
        let answers: Vec<Value> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..peers.len())
                .map(|i| {
                    let mut c = daemon.connect();
                    let lead = human(&daemon);
                    let (a, to, barrier) = (assignments[i], peers[i], &barrier);
                    s.spawn(move || {
                        barrier.wait();
                        lead.dispatch(&mut c, a, &to.to_string())
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let won: Vec<usize> = (0..peers.len())
            .filter(|i| answers[*i].get("result").is_some())
            .collect();
        assert_eq!(won.len(), 1, "round {round}: {answers:?}");
        let winner = won[0];
        winners.insert(winner);
        for (i, answer) in answers.iter().enumerate() {
            if i != winner {
                assert_eq!(refusal(answer), "scope_conflict", "round {round}: {answer}");
                assert_eq!(branch_of(&world.tree(peers[i])), before[i], "round {round}");
            }
        }
        assert_eq!(
            world.holding(),
            [(assignments[winner], peers[winner], "live")],
            "round {round}"
        );
        done(&lead.abandon(&mut c, assignments[winner]));
        assert_eq!(
            world.holding(),
            Vec::<(u64, u64, &str)>::new(),
            "round {round}"
        );
    }
    eprintln!("winners over {ROUNDS} rounds: {winners:?}");
}

/// The team `crew`'s waiting items, as `status` gives them to the Human.
fn waiting_items(c: &mut Connection, lead: &Caller) -> Vec<Value> {
    let answer = lead.call(c, "status", json!({}));
    answer["result"]["teams"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .find(|t| t["name"] == "crew")
        .unwrap_or_else(|| panic!("{answer}"))["waiting"]
        .as_array()
        .unwrap()
        .clone()
}

/// The item of the waiting view about `subject` (`assignment`, `lease` or `worker`) `id`.
fn item_about<'a>(items: &'a [Value], subject: &str, id: u64) -> Option<&'a Value> {
    items
        .iter()
        .find(|item| item["subject"] == subject && item[subject] == id)
}

/// How long the waiting view may take to show a fault (AC-013).
const WITHIN: Duration = Duration::from_secs(60);

/// Polls the waiting view until the item about assignment `a` has `reason`, and the item about
/// `lease`, if one is expected, has its; gives the items. Fails past [`WITHIN`] from `since`.
fn wait_work(
    c: &mut Connection,
    lead: &Caller,
    since: std::time::Instant,
    a: (u64, &str),
    lease: Option<(u64, &str)>,
) -> Vec<Value> {
    loop {
        let items = waiting_items(c, lead);
        let shown = item_about(&items, "assignment", a.0).is_some_and(|i| i["reason"] == a.1)
            && lease.is_none_or(|(id, reason)| {
                item_about(&items, "lease", id).is_some_and(|i| i["reason"] == reason)
            });
        if shown {
            return items;
        }
        assert!(
            since.elapsed() < WITHIN,
            "assignment {a:?} and lease {lease:?} not shown within {WITHIN:?}: {items:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A team under [`SCORE`] with one writer playing `plan`, its daemon run with `env`, and a
/// writable assignment of `src` the Human dispatched to it: the daemon, the connection, the
/// Human, the writer, the assignment and its lease.
fn writer_holding(world: &World, plan: &str, env: &[(&str, &str)]) -> Holding {
    writer_holding_after(world, plan, env, None)
}

/// As [`writer_holding`], with the Human's mail of `first`, if given, sent to the writer before
/// the dispatch.
fn writer_holding_after(
    world: &World,
    plan: &str,
    env: &[(&str, &str)],
    first: Option<&str>,
) -> Holding {
    plan_roles(&world.state, &[("peer", plan)]);
    let daemon = Daemon::start_with(&world.state, env);
    let mut c = daemon.connect();
    assert!(found(&mut c, &daemon, "work", SCORE, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let peer = lead.start(&mut c, "peer");
    if let Some(body) = first {
        let sent = lead.call(
            &mut c,
            "send",
            json!({"to": peer.to_string(), "client_id": "first", "body": body}),
        );
        assert!(sent.get("result").is_some(), "{sent}");
    }
    let a = lead.writable(&mut c, &["src"]);
    done(&lead.dispatch(&mut c, a, "peer"));
    let lease = lease_of(world, a);
    Holding {
        daemon,
        c,
        lead,
        peer,
        a,
        lease,
    }
}

/// What [`writer_holding`] made; its daemon runs while it is kept.
struct Holding {
    daemon: Daemon,
    c: Connection,
    lead: Caller,
    peer: u64,
    a: u64,
    lease: u64,
}

/// The ids of the acknowledged mails.
fn acknowledged_mails(world: &World) -> Vec<u64> {
    let store = world.store();
    (1..=40)
        .filter(|&m| {
            store
                .mail(MailId::new(m))
                .unwrap()
                .is_some_and(|mail| acknowledged(&mail.row()))
        })
        .collect()
}

/// The id of the lease assignment `a` holds.
fn lease_of(world: &World, a: u64) -> u64 {
    let store = world.store();
    let team = store.teams().unwrap()[0].id;
    store
        .holding_leases(team)
        .unwrap()
        .into_iter()
        .find(|l| l.assignment.get() == a)
        .unwrap_or_else(|| panic!("assignment {a} holds no lease"))
        .id
        .get()
}

/// Checks the item about assignment `a` names its lease, why it waits, and that the roles with
/// `dispatch` must act; and the lease's item likewise, naming its assignment.
fn waits_on_dispatchers(items: &[Value], a: u64, lease: u64, roles: &[&str]) {
    let item = item_about(items, "assignment", a).unwrap();
    assert_eq!(item["lease"], lease, "{item}");
    assert_eq!(item["reason"], "holder_stopped", "{item}");
    assert!(
        item["detail"].as_str().unwrap().contains("reclaim"),
        "{item}"
    );
    assert_eq!(item["right"], "dispatch", "{item}");
    assert_eq!(item["roles"], json!(roles), "{item}");
    assert!(item.get("party").is_none(), "{item}");
    let item = item_about(items, "lease", lease).unwrap();
    assert_eq!(item["assignment"], a, "{item}");
    assert_eq!(item["reason"], "lease_holder_stopped", "{item}");
    assert_eq!(item["right"], "dispatch", "{item}");
    assert_eq!(item["roles"], json!(roles), "{item}");
}

/// AC-013, fault 1: the writer holding an assignment and its lease crashes mid-turn. Within 60
/// seconds the waiting view names the assignment and the lease, each waiting on the roles with
/// `dispatch`, who may reclaim it.
#[test]
fn ac_013_fault_1_a_crashed_writers_assignment_and_lease_wait_on_the_dispatchers() {
    let world = World::new();
    let Holding {
        daemon: _daemon,
        mut c,
        lead,
        a,
        lease,
        ..
    } = writer_holding(&world, "process-ended", &[]);
    let since = std::time::Instant::now();
    let items = wait_work(
        &mut c,
        &lead,
        since,
        (a, "holder_stopped"),
        Some((lease, "lease_holder_stopped")),
    );
    waits_on_dispatchers(&items, a, lease, &["coord", "lead"]);
}

/// AC-013, fault 2: the writer never reports the end of its turn. The assignment waits on it,
/// naming its lease, and beside it the writer's turn is shown silent, waiting on its starter.
#[test]
fn ac_013_fault_2_a_silent_writers_assignment_waits_on_it_beside_its_silent_turn() {
    let world = World::new();
    // One of the view's seconds is 20 ms: silent after 0.9 s.
    let Holding {
        daemon: _daemon,
        mut c,
        lead,
        peer,
        a,
        lease,
        ..
    } = writer_holding(&world, "silent", &[("DESCANT_TEST_SECOND_MS", "20")]);
    let since = std::time::Instant::now();
    let items = loop {
        let items = wait_work(&mut c, &lead, since, (a, "being_worked_on"), None);
        if item_about(&items, "worker", peer).is_some_and(|i| i["reason"] == "silent") {
            break items;
        }
        assert!(since.elapsed() < WITHIN, "{items:?}");
        std::thread::sleep(Duration::from_millis(50));
    };
    let item = item_about(&items, "assignment", a).unwrap();
    assert_eq!(item["lease"], lease, "{item}");
    assert_eq!(item["party"], peer, "{item}");
    assert_eq!(item_about(&items, "worker", peer).unwrap()["party"], 1);
    // A live lease of a running holder waits on its assignment, which names it.
    assert!(item_about(&items, "lease", lease).is_none(), "{items:?}");
}

/// AC-013, fault 3: the writer's turn is interrupted. The dispatch notice is offered again in
/// its next turn, and the assignment waits on the writer, naming its lease.
#[test]
fn ac_013_fault_3_an_interrupted_writers_assignment_waits_on_it() {
    let world = World::new();
    let Holding {
        daemon: _daemon,
        mut c,
        lead,
        peer,
        a,
        lease,
        ..
    } = writer_holding(&world, "interrupted-before-output,completed~held", &[]);
    let since = std::time::Instant::now();
    eventually("the notice offered again", || {
        let row = world.mail(1);
        row.redelivered && matches!(row.state, MailState::Offered(_))
    });
    let items = wait_work(&mut c, &lead, since, (a, "being_worked_on"), None);
    let item = item_about(&items, "assignment", a).unwrap();
    assert_eq!(item["lease"], lease, "{item}");
    assert_eq!(item["party"], peer, "{item}");
    let worker = item_about(&items, "worker", peer).unwrap();
    assert_eq!(worker["reason"], "working", "{worker}");
    common::release(&world.state, peer, 1);
}

/// AC-013, fault 4: the writer stops reading its input, as the Human's long mail before the
/// dispatch shows. It is stopped for it, and its assignment and lease wait on the roles with
/// `dispatch`.
#[test]
fn ac_013_fault_4_a_writer_that_stops_reading_leaves_its_work_to_the_dispatchers() {
    let world = World::new();
    let Holding {
        daemon: _daemon,
        mut c,
        lead,
        a,
        lease,
        ..
    } = writer_holding_after(&world, "mute", &[], Some(&"x".repeat(200_000)));
    let since = std::time::Instant::now();
    let items = wait_work(
        &mut c,
        &lead,
        since,
        (a, "holder_stopped"),
        Some((lease, "lease_holder_stopped")),
    );
    waits_on_dispatchers(&items, a, lease, &["coord", "lead"]);
}

/// AC-013, fault 5, and AC-017 for assignments and leases: the daemon is killed without
/// warning while a writer is in its turn on an assignment, another assignment is created, and
/// a third's dispatch is preparing its writer's copy. After a restart, `assignments` reports
/// each as before, the preparing lease is released with its cause, no mail is newly
/// acknowledged, and within 60 seconds the waiting view names the swept writer's assignment
/// and lease, waiting on the roles with `dispatch`.
#[test]
fn ac_013_ac_017_a_killed_daemon_restarts_with_its_work_as_it_was() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "completed~held")]);
    let hold = world.outside.join("go");
    std::fs::write(&hold, "").unwrap();
    let daemon = Daemon::start_with(
        &world.state,
        &[("DESCANT_TEST_HOLD_PREPARE", hold.to_str().unwrap())],
    );
    let mut c = daemon.connect();
    let score = WORKTREE_SCORE;
    assert!(found(&mut c, &daemon, "work", score, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let peer = lead.start_at(&mut c, "peer", "worktree");
    let other = lead.start_at(&mut c, "peer", "worktree");
    let a = lead.writable(&mut c, &["src"]);
    done(&lead.dispatch(&mut c, a, &peer.to_string()));
    let lease = lease_of(&world, a);
    let created = lead.writable(&mut c, &["docs"]);
    let preparing = lead.writable(&mut c, &["tests"]);
    eventually("the notice offered", || {
        matches!(world.mail(1).state, MailState::Offered(_))
    });
    std::fs::remove_file(&hold).unwrap();
    let state = world.state.clone();
    let credential = lead.credential.clone();
    let dispatching = std::thread::spawn(move || {
        let mut c = common::connect_to(&state);
        c.try_call(
            "dispatch",
            &json!({"credential": credential, "team": "crew", "assignment": preparing,
                    "to": other.to_string()}),
        )
    });
    eventually("the third lease preparing", || {
        world.holding().contains(&(preparing, other, "preparing"))
    });
    let list = |c: &mut Connection| lead.call(c, "assignments", json!({"all": true}));
    let before = list(&mut c);
    let histories: Vec<Value> = [a, created, preparing]
        .iter()
        .map(|n| lead.call(&mut c, "assignments", json!({"assignment": n})))
        .collect();
    let acknowledged = acknowledged_mails(&world);
    drop(c);
    daemon.kill();
    let _ = dispatching.join();

    let since = std::time::Instant::now();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    // Everything reported as before: the list whole, and the history of each assignment but
    // the one whose dispatch the kill cut, which gains the release of its lease.
    assert_eq!(list(&mut c), before);
    for (n, history) in [a, created, preparing].iter().zip(&histories) {
        let now = lead.call(&mut c, "assignments", json!({"assignment": n}));
        if *n == preparing {
            let events = now["result"]["assignments"][0]["history"]
                .as_array()
                .unwrap();
            let old = history["result"]["assignments"][0]["history"]
                .as_array()
                .unwrap();
            assert_eq!(events[..old.len()], old[..], "{now}");
            assert_eq!(events.len(), old.len() + 1, "{now}");
            assert_eq!(events[old.len()]["kind"], "lease_released", "{now}");
            assert!(events[old.len()].get("actor").is_none(), "{now}");
        } else {
            assert_eq!(&now, history, "assignment {n}");
        }
    }
    assert_eq!(world.holding(), [(a, peer, "live")]);
    let (_, details) = world.events(preparing).pop().unwrap();
    assert_eq!(
        details["cause"],
        "the daemon stopped before the dispatch finished"
    );
    let now = acknowledged_mails(&world);
    assert_eq!(now, acknowledged, "no mail newly acknowledged");
    assert!(!acknowledged.contains(&1), "the cut turn's notice is not");
    let items = wait_work(
        &mut c,
        &lead,
        since,
        (a, "holder_stopped"),
        Some((lease, "lease_holder_stopped")),
    );
    waits_on_dispatchers(&items, a, lease, &["lead"]);
    let item = item_about(&items, "assignment", created).unwrap();
    assert_eq!(item["reason"], "not_dispatched", "{item}");
    assert_eq!(item["right"], "dispatch", "{item}");
    let item = item_about(&items, "assignment", preparing).unwrap();
    assert_eq!(item["reason"], "not_dispatched", "{item}");
    assert!(item.get("lease").is_none(), "{item}");
}

/// A dispatch whose writer's copy is still being made when its team closes: the close finds no
/// copy to remove, and the dispatch, once its copy is made, is refused as a call naming a closed
/// team, not answered with an internal error, and removes the copies of the closed team itself.
#[test]
fn a_dispatch_preparing_when_its_team_closes_is_refused_and_removes_its_copy() {
    let world = World::new();
    let hold = world.outside.join("go");
    std::fs::write(&hold, "").unwrap();
    let daemon = Daemon::start_with(
        &world.state,
        &[("DESCANT_TEST_HOLD_PREPARE", hold.to_str().unwrap())],
    );
    let mut c = daemon.connect();
    let score = WORKTREE_SCORE;
    assert!(found(&mut c, &daemon, "work", score, &world.project)["result"].is_object());
    let lead = human(&daemon);
    let peer = lead.start_at(&mut c, "peer", "worktree");
    let a = lead.writable(&mut c, &["src"]);
    let team = world.store().teams().unwrap()[0].id.get();
    let copies = world.state.copies().join(team.to_string());
    // The copy not made yet when the dispatch takes its queue, as at a first dispatch.
    std::fs::remove_dir_all(world.state.copy(team, peer)).unwrap();
    std::fs::remove_file(&hold).unwrap();
    let state = world.state.clone();
    let credential = lead.credential.clone();
    let dispatching = std::thread::spawn(move || {
        let mut c = common::connect_to(&state);
        c.try_call(
            "dispatch",
            &json!({"credential": credential, "team": "crew", "assignment": a,
                    "to": peer.to_string()}),
        )
    });
    eventually("the lease preparing", || {
        world.holding().contains(&(a, peer, "preparing"))
    });

    let closed = lead.call(&mut c, "team.close", json!({}));
    assert!(closed.get("result").is_some(), "{closed}");
    assert!(world.store().teams().unwrap()[0].closed);
    std::fs::write(&hold, "").unwrap();
    let answer = dispatching
        .join()
        .unwrap()
        .expect("the dispatch is answered");
    // The refusal of a call naming a closed team: its code is `not_a_member`, its words say
    // the team is closed.
    assert_eq!(refusal(&answer), "not_a_member", "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("is closed"),
        "{answer}"
    );
    assert!(
        std::fs::symlink_metadata(&copies).is_err(),
        "the closed team's copies are removed"
    );
    assert_eq!(world.holding(), []);
    let (kind, _) = world.events(a).pop().unwrap();
    assert_eq!(kind, "abandoned");
}

impl Caller {
    fn reclaim(&self, c: &mut Connection, assignment: u64) -> Value {
        self.call(c, "reclaim", json!({"assignment": assignment}))
    }

    fn stop(&self, c: &mut Connection, worker: u64) {
        let answer = self.call(c, "stop", json!({"participant": worker}));
        assert!(answer.get("result").is_some(), "{answer}");
    }
}

/// AC-012: reclaiming a running writer's assignment is refused `holder_running`; once the
/// writer is stopped, the reclaim supersedes its lease and returns the assignment to created,
/// with a notice to the writer, and leaves its copy as it was; started again, the writer's
/// handback is refused `lease_superseded`, naming the lease. The assignment is then dispatched
/// again, with a new lease.
#[test]
fn ac_012_a_running_writer_keeps_its_lease_and_a_stopped_ones_handback_is_refused_once_reclaimed() {
    let world = World::new();
    let Holding {
        daemon: _daemon,
        mut c,
        lead,
        peer,
        a,
        lease,
        ..
    } = writer_holding(&world, "completed", &[]);
    eventually("the notice acknowledged", || acknowledged(&world.mail(1)));
    let answer = lead.reclaim(&mut c, a);
    assert_eq!(refusal(&answer), "holder_running", "{answer}");
    assert_eq!(world.holding(), [(a, peer, "live")]);
    // The writer commits its work on the branch, then is stopped.
    let tree = world.tree(peer);
    let work = commit(&tree, &[("src/x.txt", Some("x\n"))], "work");
    let branch = branch_of(&tree);
    lead.stop(&mut c, peer);
    // A peer may not reclaim: the right is `dispatch`.
    let answer = lead.reclaim(&mut c, 99);
    assert_eq!(refusal(&answer), "unknown_assignment", "{answer}");
    let answer = lead.reclaim(&mut c, a);
    assert_eq!(done(&answer)["state"], "created", "{answer}");
    // The Human dispatched it and reclaims it: the stopped writer alone gets the notice.
    let notice = notice_to(&answer, peer);
    assert_eq!(world.holding(), []);
    let old = world
        .store()
        .latest_lease(AssignmentId::new(a), ParticipantId::new(peer))
        .unwrap()
        .unwrap();
    assert_eq!((old.id.get(), old.state.name()), (lease, "superseded"));
    let (kind, details) = world.events(a).pop().unwrap();
    assert_eq!(kind, "reclaimed");
    assert_eq!(details["superseded_lease"], lease);
    // Its copy stays as it was.
    assert_eq!(branch_of(&tree), branch);
    assert_eq!(git(&tree, &["rev-parse", "HEAD"]), work);
    // Reclaimed again, or reclaimed from no one: refused for its state.
    let answer = lead.reclaim(&mut c, a);
    assert_eq!(refusal(&answer), "wrong_state", "{answer}");

    lead.start_again(&mut c, peer);
    let given = given_to(&world, peer, notice);
    assert!(
        given["text"].as_str().unwrap().contains("was reclaimed"),
        "{given}"
    );
    let answer = worker(&world, peer).hand_back_commit(&mut c, a, json!({}));
    assert_eq!(refusal(&answer), "lease_superseded", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains(&lease.to_string()), "{message}");
    assert!(
        world
            .records(RecordKind::Refusal)
            .iter()
            .any(|r| r.starts_with("lease_superseded: hand_back: ")),
    );
    assert_eq!(world.events(a).last().unwrap().0, "reclaimed");
    // Dispatched again, to the same writer: a new lease, its copy reset to the base.
    done(&lead.dispatch(&mut c, a, "peer"));
    let again = lease_of(&world, a);
    assert_ne!(again, lease);
    assert_eq!(world.holding(), [(a, peer, "live")]);
    assert_eq!(git(&tree, &["rev-parse", "HEAD"]), world.head());
}

/// AC-012: a reclaim racing a `start` of the stopped writer has one consistent outcome. Either
/// the reclaim comes first, and the lease is superseded while the writer starts; or the start
/// does, and the reclaim is refused `holder_running` with the lease live. Never both, nor a
/// reclaimed assignment whose lease is still live.
#[test]
fn ac_012_a_reclaim_racing_a_start_has_one_consistent_outcome() {
    let world = World::new();
    let Holding {
        daemon: _daemon,
        mut c,
        lead,
        peer,
        a: first,
        ..
    } = writer_holding(&world, "completed", &[]);
    let mut outcomes = Vec::new();
    let mut a = first;
    // The reclaim is sent after the start by a delay that grows, so that either may come
    // first; whichever does, the outcome is one of the two.
    for (round, delay) in [0, 0, 20, 60, 150, 400].into_iter().enumerate() {
        if round > 0 {
            a = lead.writable(&mut c, &["src"]);
            done(&lead.dispatch(&mut c, a, "peer"));
        }
        let lease = lease_of(&world, a);
        lead.stop(&mut c, peer);
        let race = |method: &'static str, args: Value, delay: u64| {
            let state = world.state.clone();
            let mut args = args;
            args["credential"] = json!(lead.credential);
            args["team"] = json!("crew");
            std::thread::spawn(move || {
                let mut c = common::connect_to(&state);
                std::thread::sleep(Duration::from_millis(delay));
                c.call(method, &args)
            })
        };
        let starting = race("start", json!({"participant": peer}), 0);
        let reclaiming = race("reclaim", json!({"assignment": a}), delay);
        let started = starting.join().unwrap();
        let reclaimed = reclaiming.join().unwrap();
        assert!(started.get("result").is_some(), "{started}");
        let state = world
            .store()
            .assignment(world.store().teams().unwrap()[0].id, AssignmentId::new(a))
            .unwrap()
            .unwrap()
            .state;
        let latest = world
            .store()
            .latest_lease(AssignmentId::new(a), ParticipantId::new(peer))
            .unwrap()
            .unwrap();
        assert_eq!(latest.id.get(), lease);
        if reclaimed.get("result").is_some() {
            assert_eq!(state.name(), "created", "round {round}");
            assert_eq!(latest.state.name(), "superseded", "round {round}");
            assert_eq!(world.holding(), [], "round {round}");
            let answer = worker(&world, peer).hand_back_commit(&mut c, a, json!({}));
            assert_eq!(
                refusal(&answer),
                "lease_superseded",
                "round {round}: {answer}"
            );
            outcomes.push("reclaimed");
        } else {
            assert_eq!(
                refusal(&reclaimed),
                "holder_running",
                "round {round}: {reclaimed}"
            );
            assert_eq!(state.name(), "dispatched", "round {round}");
            assert_eq!(world.holding(), [(a, peer, "live")], "round {round}");
            // Freed for the next round.
            done(&lead.abandon(&mut c, a));
            outcomes.push("refused");
        }
    }
    eprintln!("outcomes of the races: {outcomes:?}");
}

/// AC-003 for a reclaim: the daemon killed at each step of its transaction leaves, after a
/// restart, the assignment dispatched with its lease live and no notice; killed after it, the
/// reclaim stands with its superseded lease and its one notice. Either way the old holder's
/// handback is refused, by its state or as superseded, once the reclaim is made.
#[test]
fn ac_003_a_daemon_killed_at_each_step_of_a_reclaim_leaves_both_or_neither() {
    for (variable, point, stands) in [
        ("DESCANT_TEST_CRASH_POINT", "state", false),
        ("DESCANT_TEST_CRASH_POINT", "lease", false),
        ("DESCANT_TEST_CRASH_POINT", "event", false),
        ("DESCANT_TEST_CRASH_POINT", "notice", false),
        ("DESCANT_CRASH_AFTER", "reclaim", true),
    ] {
        let world = World::new();
        let Holding {
            daemon,
            mut c,
            lead,
            peer,
            a,
            lease,
        } = writer_holding(&world, "completed", &[]);
        eventually("the notice acknowledged", || acknowledged(&world.mail(1)));
        lead.stop(&mut c, peer);
        let before = mails(&world).len();
        drop(c);
        drop(daemon);

        let daemon = Daemon::start_with(&world.state, &[(variable, point)]);
        let mut c = daemon.connect();
        assert_eq!(
            lead.try_call(&mut c, "reclaim", json!({"assignment": a})),
            None,
            "{point}"
        );
        daemon.wait_crashed();

        let daemon = Daemon::start(&world.state);
        let mut c = daemon.connect();
        let kinds: Vec<String> = world.events(a).into_iter().map(|(k, _)| k).collect();
        let latest = world
            .store()
            .latest_lease(AssignmentId::new(a), ParticipantId::new(peer))
            .unwrap()
            .unwrap();
        assert_eq!(latest.id.get(), lease, "{point}");
        if stands {
            assert_eq!(kinds, ["created", "dispatched", "reclaimed"], "{point}");
            assert_eq!(latest.state.name(), "superseded", "{point}");
            assert_eq!(mails(&world).len(), before + 1, "{point}");
        } else {
            assert_eq!(kinds, ["created", "dispatched"], "{point}");
            assert_eq!(latest.state.name(), "live", "{point}");
            assert_eq!(mails(&world).len(), before, "{point}");
            done(&lead.reclaim(&mut c, a));
            assert_eq!(mails(&world).len(), before + 1, "{point}");
        }
        lead.start_again(&mut c, peer);
        let answer = worker(&world, peer).hand_back_commit(&mut c, a, json!({}));
        assert_eq!(refusal(&answer), "lease_superseded", "{point}: {answer}");
        drop(c);
    }
}
