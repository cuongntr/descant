//! Workers run by the daemon (FEAT-002/WP-019): started through `supervisor` in their team's
//! directory, given their pending mail as one batch, which only a completed turn acknowledges
//! and any other end gives again; stopped, started again, and swept after a killed daemon.
//!
//! The workers are stand-ins that play WP-010's recorded Claude Code streams back (`common`),
//! each role its own plan through the Human's `config.toml`.

#![allow(clippy::too_many_lines)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use descant_domain::batch::{MailRow, TurnRow};
use descant_domain::ids::{AgentTurnId, TurnId};
use descant_domain::ids::{MailId, ParticipantId};
use descant_domain::mail::MailState;
use descant_protocol::StateDir;
use descant_store::{RecordKind, Store};
use serde_json::{Value, json};
use sha2::Digest;

mod common;

use common::{Connection, Daemon, alive, eventually, given, plan_roles, release, started};

/// Not a test of its own: the daemon, or a stand-in worker, when this binary is run by
/// [`Daemon::start`].
#[test]
fn daemon_helper() {
    common::run_if_helper();
}

/// The Human leads; peers complete turns and may start peers; `stuck` is for a worker that
/// stops reading.
const SCORE: &str = "descant_score = 1\nfounder = \"lead\"\n[limits]\nmax_participants = 40\n\
    [roles.lead]\nmay_message = [\"peer\", \"stuck\"]\nmay_start = [\"peer\", \"stuck\"]\n\
    [roles.peer]\nmax_instances = 30\nmay_message = [\"lead\"]\nmay_start = [\"peer\"]\n\
    [roles.stuck]\nmay_message = [\"lead\"]\n";

/// A state directory and a project directory for the team to run in.
struct World {
    _dir: tempfile::TempDir,
    state: StateDir,
    project: PathBuf,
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
        let state = StateDir::at(dir.path().join("state"));
        let project = dir.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let project = project.canonicalize().unwrap();
        Self {
            _dir: dir,
            state,
            project,
        }
    }

    fn store(&self) -> Store {
        Store::open(&self.state.database()).unwrap()
    }

    fn mail(&self, id: u64) -> MailRow {
        self.store().mail(MailId::new(id)).unwrap().unwrap().row()
    }

    /// Waits until mail `id` is as `ready` says, and returns it.
    fn wait_mail(&self, id: u64, what: &str, ready: fn(&MailRow) -> bool) -> MailRow {
        eventually(&format!("mail {id} {what}"), || ready(&self.mail(id)));
        self.mail(id)
    }

    fn running(&self, worker: u64) -> bool {
        let worker = self.store().worker(ParticipantId::new(worker)).unwrap();
        worker.unwrap().process.is_some()
    }

    fn credential_file(&self, worker: u64) -> PathBuf {
        self.state.workers().join(format!("{worker}.credential"))
    }

    /// The mails of each batch the stand-in of `worker` was given, in order: Claude Code's
    /// user messages, or Codex's `turn/start` requests.
    fn batches(&self, worker: u64) -> Vec<Vec<Value>> {
        given(&self.state, worker)
            .iter()
            .filter_map(|line| {
                let text = if line["method"] == "turn/start" {
                    line["params"]["input"][0]["text"].as_str()?
                } else if line["type"] == "prompt" {
                    line["message"].as_str()?
                } else {
                    line["message"]["content"].as_str()?
                };
                Some(serde_json::from_str(&text[text.find('[').unwrap()..]).unwrap())
            })
            .collect()
    }

    /// The team's record entries of `kind`.
    fn records(&self, team: &str, kind: RecordKind) -> Vec<String> {
        let store = self.store();
        let team = store
            .teams()
            .unwrap()
            .into_iter()
            .find(|t| t.name == team)
            .unwrap()
            .id;
        store
            .records(team)
            .unwrap()
            .into_iter()
            .filter(|r| r.kind == kind)
            .map(|r| r.detail)
            .collect()
    }
}

/// The Human's calls in one team.
struct Human {
    credential: String,
    team: String,
}

impl Human {
    fn found(c: &mut Connection, daemon: &Daemon, team: &str, project: &Path) -> Self {
        let credential = daemon.human_credential();
        let answer = c.call(
            "team.found",
            &json!({"credential": credential, "score": "crew", "score_text": SCORE,
                "directory": project, "name": team}),
        );
        assert_eq!(answer["result"]["team"], team, "{answer}");
        Self {
            credential,
            team: team.to_owned(),
        }
    }

    fn params(&self, mut args: Value) -> Value {
        args["credential"] = json!(self.credential);
        args["team"] = json!(self.team);
        args
    }

    fn start(&self, c: &mut Connection, role: &str) -> u64 {
        participant(&c.call("start", &self.params(json!({"role": role}))))
    }

    fn start_again(&self, c: &mut Connection, worker: u64) -> u64 {
        participant(&c.call("start", &self.params(json!({"participant": worker}))))
    }

    fn stop(&self, c: &mut Connection, worker: u64) {
        let answer = c.call("stop", &self.params(json!({"participant": worker})));
        assert!(answer.get("result").is_some(), "{answer}");
    }

    fn send(&self, c: &mut Connection, to: u64, client_id: &str, body: &str) -> u64 {
        let args = json!({"to": to.to_string(), "client_id": client_id, "body": body});
        let answer = c.call("send", &self.params(args));
        answer["result"]["mail"]
            .as_u64()
            .unwrap_or_else(|| panic!("{answer}"))
    }
}

fn participant(answer: &Value) -> u64 {
    answer["result"]["participant"]
        .as_u64()
        .unwrap_or_else(|| panic!("{answer}"))
}

fn refusal(answer: &Value) -> &str {
    answer["error"]["data"]["refusal"]
        .as_str()
        .unwrap_or_else(|| panic!("{answer}"))
}

fn acknowledged(row: &MailRow) -> bool {
    matches!(row.state, MailState::Acknowledged(_))
}

/// Back to pending after a turn that did not complete, to be given again.
fn pending_again(row: &MailRow) -> bool {
    row.state == MailState::Recorded && row.redelivered
}

fn offered(row: &MailRow) -> bool {
    matches!(row.state, MailState::Offered(_))
}

/// The stand-in of `worker` as it last started: process id, directory, arguments.
fn wait_started(state: &StateDir, worker: u64) -> (u32, PathBuf, String) {
    eventually(&format!("worker {worker} to start"), || {
        started(state, worker).is_some()
    });
    started(state, worker).unwrap()
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_started_worker_runs_in_its_teams_directory_and_its_completed_turn_acknowledges_its_mail() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);

    let peer = human.start(&mut c, "peer");
    let (pid, directory, args) = wait_started(&world.state, peer);
    assert_eq!(directory, world.project);
    for arg in [
        "-p --input-format stream-json --output-format stream-json",
        "--permission-prompts none",
    ] {
        assert!(args.contains(arg), "{args}");
    }
    assert!(world.running(peer));
    assert_eq!(mode(&world.credential_file(peer)), 0o600);
    assert_eq!(mode(&world.state.workers()), 0o700);

    let mail = human.send(&mut c, peer, "1", "hello");
    let row = world.wait_mail(mail, "acknowledged", acknowledged);
    assert!(!row.redelivered);
    let batches = world.batches(peer);
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0][0]["mail"], mail);
    assert_eq!(batches[0][0]["from_role"], "lead");
    assert_eq!(batches[0][0]["text"], "hello");
    assert_eq!(batches[0][0]["given_again"], false);

    // Stopped: its process gone, its credential with it.
    human.stop(&mut c, peer);
    assert!(!alive(pid));
    assert!(!world.running(peer));
    assert!(!world.credential_file(peer).exists());
    let stops = world.records("crew", RecordKind::Stop);
    assert!(
        stops.iter().any(|d| d.contains("it was stopped")),
        "{stops:?}"
    );

    // The daemon stops every worker when it stops.
    let other = human.start(&mut c, "peer");
    let (other_pid, _, _) = wait_started(&world.state, other);
    drop(c);
    drop(daemon);
    assert!(!alive(other_pid));
    assert!(!world.running(other));
    assert!(!world.credential_file(other).exists());
}

#[test]
fn mail_to_a_stopped_worker_is_delivered_when_it_is_started_again() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);

    let peer = human.start(&mut c, "peer");
    let (first_pid, _, _) = wait_started(&world.state, peer);
    human.stop(&mut c, peer);
    let mail = human.send(&mut c, peer, "1", "while you were out");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(world.mail(mail).state, MailState::Recorded);

    assert_eq!(human.start_again(&mut c, peer), peer);
    eventually("a new process", || {
        started(&world.state, peer).is_some_and(|(pid, _, _)| pid != first_pid)
    });
    let (pid, _, _) = started(&world.state, peer).unwrap();
    world.wait_mail(mail, "acknowledged", acknowledged);
    assert_eq!(world.batches(peer)[0][0]["mail"], mail);
    // Started again while it runs: the same process goes on.
    assert_eq!(human.start_again(&mut c, peer), peer);
    assert_eq!(started(&world.state, peer).unwrap().0, pid);
    // Once more counts once against the role's limit: nothing was added.
    assert_eq!(
        world
            .store()
            .members(world.store().teams().unwrap()[0].id)
            .unwrap()
            .len(),
        2
    );
}

/// The agent a stand-in's arguments show it is.
fn agent_of(args: &str) -> &'static str {
    if args.starts_with("app-server") {
        "codex"
    } else if args.contains("--mode rpc") {
        "pi"
    } else {
        assert!(args.contains("--input-format stream-json"), "{args}");
        "claude-code"
    }
}

/// The Human names a new worker's agent and model (WP-026): it runs them whatever `config.toml`
/// sets for its role, and again when started again after `config.toml` changed; a worker with
/// none named follows `config.toml` at each start. Each stand-in plays the model as its plan.
#[test]
fn a_worker_runs_the_agent_and_model_the_human_named_at_its_start() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "pi:silent")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let start =
        |c: &mut Connection, args: Value| participant(&c.call("start", &human.params(args)));
    let codex = start(
        &mut c,
        json!({"role": "peer", "agent": "codex", "model": "completed"}),
    );
    let claude = start(
        &mut c,
        json!({"role": "peer", "agent": "claude-code", "model": "completed"}),
    );
    // A model alone is for the agent `config.toml` sets: pi here.
    let pi = start(&mut c, json!({"role": "peer", "model": "completed"}));
    let configured = human.start(&mut c, "peer");
    let expected = [
        (codex, "codex"),
        (claude, "claude-code"),
        (pi, "pi"),
        (configured, "pi"),
    ];
    let check = |expected: &[(u64, &str)]| {
        for &(worker, agent) in expected {
            let (_, _, args) = wait_started(&world.state, worker);
            assert_eq!(agent_of(&args), agent, "worker {worker}: {args}");
        }
    };
    check(&expected);
    let (_, _, args) = wait_started(&world.state, pi);
    assert!(args.contains("--model completed"), "{args}");
    // Each named model is played: the mail is acknowledged; the configured worker stays silent.
    for (n, worker) in [codex, claude, pi].into_iter().enumerate() {
        let mail = human.send(&mut c, worker, &n.to_string(), "hello");
        world.wait_mail(mail, "acknowledged", acknowledged);
    }
    let status = c.call("status", &json!({"credential": human.credential}));
    let agents: Vec<&str> = status["result"]["teams"][0]["participants"]
        .as_array()
        .unwrap_or_else(|| panic!("{status}"))
        .iter()
        .skip(1)
        .map(|p| p["agent"].as_str().unwrap())
        .collect();
    assert_eq!(agents, ["codex", "claude-code", "pi", "pi"], "{status}");

    // `config.toml` now says Codex: only the worker with nothing named follows it.
    plan_roles(&world.state, &[("peer", "codex:completed")]);
    for (worker, _) in expected {
        let (pid, _, _) = wait_started(&world.state, worker);
        human.stop(&mut c, worker);
        assert_eq!(human.start_again(&mut c, worker), worker);
        eventually("a new process", || {
            started(&world.state, worker).is_some_and(|(again, _, _)| again != pid)
        });
    }
    check(&[
        (codex, "codex"),
        (claude, "claude-code"),
        (pi, "pi"),
        (configured, "codex"),
    ]);
    // `status` shows the agent each worker's latest start ran (WP-028).
    let status = c.call("status", &json!({"credential": human.credential}));
    let agents: Vec<&str> = status["result"]["teams"][0]["participants"]
        .as_array()
        .unwrap_or_else(|| panic!("{status}"))
        .iter()
        .skip(1)
        .map(|p| p["agent"].as_str().unwrap())
        .collect();
    assert_eq!(agents, ["codex", "claude-code", "pi", "codex"], "{status}");
}

/// Each worker's agent gets its role card added to its own instructions (AC-020, D-015): Claude
/// Code and pi read it from a 0600 file their launch names, Codex is given it as
/// `developerInstructions` when its thread starts; the card's text is never in an argument.
#[test]
fn ac_020_each_worker_is_given_its_role_card_without_it_in_its_arguments() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "silent")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let start =
        |c: &mut Connection, args: Value| participant(&c.call("start", &human.params(args)));
    let opening =
        |worker: u64| format!("You are participant {worker} in role `peer` of team `crew`");
    for (agent, flag) in [
        ("claude-code", "--append-system-prompt-file"),
        ("pi", "--append-system-prompt"),
    ] {
        let worker = start(
            &mut c,
            json!({"role": "peer", "agent": agent, "model": "completed"}),
        );
        let (_, _, args) = wait_started(&world.state, worker);
        let file = world.state.worker_card(worker);
        let named = format!("{flag} {}", std::path::absolute(&file).unwrap().display());
        assert!(args.contains(&named), "{agent}: {args}");
        assert_eq!(mode(&file), 0o600, "{agent}");
        let card = std::fs::read_to_string(&file).unwrap();
        assert!(card.contains(&opening(worker)), "{agent}: {card}");
        assert!(!args.contains("You are participant"), "{agent}: {args}");
        // Gone with its worker, as the credential is.
        human.stop(&mut c, worker);
        assert!(!file.exists(), "{agent}");
    }
    let codex = start(
        &mut c,
        json!({"role": "peer", "agent": "codex", "model": "completed"}),
    );
    let (_, _, args) = wait_started(&world.state, codex);
    assert!(!args.contains("You are participant"), "{args}");
    eventually("Codex's thread to start", || {
        given(&world.state, codex)
            .iter()
            .any(|m| m["method"] == "thread/start")
    });
    let thread = given(&world.state, codex)
        .into_iter()
        .find(|m| m["method"] == "thread/start")
        .unwrap();
    let instructions = thread["params"]["developerInstructions"].as_str().unwrap();
    assert!(instructions.contains(&opening(codex)), "{thread}");
    let file = world.state.worker_card(codex);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), instructions);
    assert_eq!(mode(&file), 0o600);
}

/// Only the Human names an agent or a model, only for a new worker, and only one Descant knows;
/// each other case is a fault of the call, which starts nothing.
#[test]
fn a_named_agent_is_refused_from_a_worker_for_a_start_again_or_when_unknown() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "silent")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    wait_started(&world.state, peer);
    let credential = std::fs::read_to_string(world.credential_file(peer))
        .unwrap()
        .trim()
        .to_owned();
    let members = || {
        world
            .store()
            .members(world.store().teams().unwrap()[0].id)
            .unwrap()
            .len()
    };
    let before = members();
    let fault = |answer: &Value, words: &str| {
        assert_eq!(answer["error"]["code"], -32602, "{answer}");
        let message = answer["error"]["message"].as_str().unwrap();
        assert!(message.contains(words), "{answer}");
    };

    let answer = c.call(
        "start",
        &human.params(json!({"role": "peer", "agent": "gemini"})),
    );
    fault(&answer, "the agents are claude-code, codex, pi");
    // A model is one argument of the agent's command: never an option.
    for model in ["", "--dangerously-skip-permissions"] {
        let answer = c.call(
            "start",
            &human.params(json!({"role": "peer", "agent": "pi", "model": model})),
        );
        fault(&answer, "is not a model name");
    }
    for named in [json!({"agent": "codex"}), json!({"model": "completed"})] {
        let mut args = named.clone();
        args["role"] = json!("peer");
        args["credential"] = json!(credential);
        fault(&c.call("start", &args), "only the Human names");
        let mut args = named;
        args["participant"] = json!(peer);
        fault(&c.call("start", &human.params(args)), "first start");
    }
    assert_eq!(members(), before, "nothing was added");
}

#[test]
fn a_worker_is_stopped_and_started_again_by_the_human_or_by_the_worker_that_started_it() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "silent")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let first = human.start(&mut c, "peer");
    let second = human.start(&mut c, "peer");
    let credential = |worker: u64| {
        std::fs::read_to_string(world.credential_file(worker))
            .unwrap()
            .trim()
            .to_owned()
    };
    let (first_credential, second_credential) = (credential(first), credential(second));
    let as_worker = |credential: &str, args: Value| {
        let mut args = args;
        args["credential"] = json!(credential);
        args
    };

    // The first peer starts a third, with its own credential file.
    let third = participant(&c.call(
        "start",
        &as_worker(&first_credential, json!({"role": "peer"})),
    ));
    wait_started(&world.state, third);
    // Another peer may neither stop it nor start it again.
    for method in ["stop", "start"] {
        let answer = c.call(
            method,
            &as_worker(&second_credential, json!({"participant": third})),
        );
        assert_eq!(refusal(&answer), "start_not_allowed", "{method}: {answer}");
    }
    assert!(world.running(third));
    // Its starter may do both; so may the Human.
    let answer = c.call(
        "stop",
        &as_worker(&first_credential, json!({"participant": third})),
    );
    assert!(answer.get("result").is_some(), "{answer}");
    assert!(!world.running(third));
    let answer = c.call(
        "start",
        &as_worker(&first_credential, json!({"participant": third})),
    );
    assert_eq!(participant(&answer), third);
    eventually("the third peer to run", || world.running(third));
    human.stop(&mut c, third);
    assert_eq!(human.start_again(&mut c, third), third);
    // A credential belongs to one process of a worker: the stopped one's no longer counts.
    human.stop(&mut c, first);
    let answer = c.call(
        "start",
        &as_worker(&first_credential, json!({"role": "peer"})),
    );
    assert_eq!(refusal(&answer), "not_registered", "{answer}");
    // Both a role and a participant, or neither: the call is malformed.
    for args in [json!({"role": "peer", "participant": first}), json!({})] {
        let answer = c.call("start", &human.params(args));
        assert_eq!(answer["error"]["code"], -32602, "{answer}");
    }
    // An id that is no participant of the team.
    let answer = c.call("stop", &human.params(json!({"participant": 999})));
    assert_eq!(refusal(&answer), "unknown_recipient", "{answer}");
}

/// AC-010 for Claude Code: each way a turn ends other than completing leaves its batch to be
/// given again, marked, and only the completed turn that follows acknowledges it.
#[test]
fn a_turn_that_does_not_complete_gives_its_batch_again() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);

    // An interrupt that reaches the agent after its turn completed changes nothing.
    plan_roles(&world.state, &[("peer", "interrupted")]);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "late", "late");
    let row = world.wait_mail(mail, "acknowledged", acknowledged);
    assert!(!row.redelivered);
    assert_eq!(world.batches(peer).len(), 1);

    // Ended by the agent: interrupted before any output, and during a tool call.
    for first in ["interrupted-before-output", "interrupted-in-tool-allow"] {
        plan_roles(&world.state, &[("peer", &format!("{first},completed"))]);
        let peer = human.start(&mut c, "peer");
        let mail = human.send(&mut c, peer, first, first);
        let row = world.wait_mail(mail, "acknowledged", acknowledged);
        assert!(row.redelivered, "{first}");
        let batches = world.batches(peer);
        assert_eq!(batches.len(), 2, "{first}");
        assert_eq!(batches[0][0]["given_again"], false, "{first}");
        assert_eq!(batches[1][0]["mail"], mail, "{first}");
        assert_eq!(batches[1][0]["given_again"], true, "{first}");
    }
    let abandoned = world.records("crew", RecordKind::Abandoned);
    assert_eq!(abandoned.len(), 2, "{abandoned:?}");

    // The process ends mid-turn: the worker is stopped, and its mail waits for it.
    plan_roles(&world.state, &[("peer", "process-ended")]);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "ended", "ended");
    world.wait_mail(mail, "pending again", pending_again);
    eventually("the worker to be stopped", || !world.running(peer));
    plan_roles(&world.state, &[("peer", "completed")]);
    human.start_again(&mut c, peer);
    world.wait_mail(mail, "acknowledged", acknowledged);
    assert_eq!(world.batches(peer)[1][0]["given_again"], true);

    // The process is killed mid-turn.
    plan_roles(&world.state, &[("peer", "silent")]);
    let peer = human.start(&mut c, "peer");
    let (pid, _, _) = wait_started(&world.state, peer);
    let mail = human.send(&mut c, peer, "killed", "killed");
    world.wait_mail(mail, "offered", offered);
    eventually("the batch to be read", || world.batches(peer).len() == 1);
    std::process::Command::new("kill")
        .args(["-KILL", &pid.to_string()])
        .status()
        .unwrap();
    world.wait_mail(mail, "pending again", pending_again);
    eventually("the worker to be stopped", || !world.running(peer));
    plan_roles(&world.state, &[("peer", "completed")]);
    human.start_again(&mut c, peer);
    world.wait_mail(mail, "acknowledged", acknowledged);

    // A tool refused for permission is in the record; the turn still completes.
    plan_roles(&world.state, &[("peer", "permission-refused")]);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "refused", "refused");
    let row = world.wait_mail(mail, "acknowledged", acknowledged);
    assert!(!row.redelivered);
    let denied = world.records("crew", RecordKind::PermissionDenied);
    assert!(
        denied.len() == 1 && denied[0].contains("`Bash`"),
        "{denied:?}"
    );
}

/// AC-001 for delivery: the daemon killed right after the offer, after the write, after the
/// bind and after the acknowledgement commits; the daemon killed is the turn's other ending in
/// AC-010.
#[test]
fn a_daemon_killed_at_each_step_of_delivery_starts_again_on_a_state_that_holds() {
    delivery_crashes("completed");
}

/// [`a_daemon_killed_at_each_step_of_delivery_starts_again_on_a_state_that_holds`] for Codex,
/// whose bind comes with the answer to `turn/start`, after the write.
#[test]
fn a_daemon_killed_at_each_step_of_a_codex_delivery_starts_again_on_a_state_that_holds() {
    delivery_crashes("codex:completed");
}

/// [`a_daemon_killed_at_each_step_of_delivery_starts_again_on_a_state_that_holds`] for pi.
#[test]
fn a_daemon_killed_at_each_step_of_a_pi_delivery_starts_again_on_a_state_that_holds() {
    delivery_crashes("pi:completed");
}

fn delivery_crashes(plan: &str) {
    for step in ["offer", "write", "bind", "settle"] {
        let world = World::new();
        plan_roles(&world.state, &[("peer", plan)]);
        let daemon = Daemon::start_with(&world.state, &[("DESCANT_CRASH_AFTER", step)]);
        let mut c = daemon.connect();
        let human = Human::found(&mut c, &daemon, "crew", &world.project);
        let peer = human.start(&mut c, "peer");
        let (pid, _, _) = wait_started(&world.state, peer);
        let old_credential = std::fs::read_to_string(world.credential_file(peer)).unwrap();
        let args = json!({"to": peer.to_string(), "client_id": "1", "body": "hello"});
        // The daemon may die before the reply: then the mail may exist, pending.
        let reply = c.try_call("send", &human.params(args));
        daemon.wait_crashed();
        let mail = 1;
        if let Some(reply) = reply {
            assert_eq!(reply["result"]["mail"], mail, "{step}: {reply}");
        }
        let store = world.store();
        let team = store.teams().unwrap()[0].id;
        let before = store.members(team).unwrap();
        drop(store);
        assert!(alive(pid), "{step}: the worker outlives its killed daemon");

        let start = Instant::now();
        let daemon = Daemon::start(&world.state);
        assert!(start.elapsed() < Duration::from_secs(10), "{step}");
        eventually("the orphan to be killed", || !alive(pid));
        assert!(!world.running(peer), "{step}");
        assert!(!world.credential_file(peer).exists(), "{step}");
        let after = world.store().members(team).unwrap();
        assert_eq!(after.len(), before.len(), "{step}");
        assert!(
            world.store().running_workers().unwrap().is_empty(),
            "{step}"
        );
        let mut c = daemon.connect();
        let answer = c.call(
            "start",
            &json!({"credential": old_credential.trim(), "role": "peer"}),
        );
        assert_eq!(refusal(&answer), "not_registered", "{step}: {answer}");
        let row = world.mail(mail);
        if step == "settle" {
            assert!(acknowledged(&row), "{step}: {row:?}");
        } else {
            assert!(pending_again(&row), "{step}: {row:?}");
            human.start_again(&mut c, peer);
            world.wait_mail(mail, "acknowledged", acknowledged);
            let batches = world.batches(peer);
            assert_eq!(batches.last().unwrap()[0]["given_again"], true, "{step}");
        }
    }
}

/// A worker that stops reading its input is stopped once a batch has waited 5 seconds to be
/// written, and its batch is given again when it starts again; no send waits for it.
#[test]
fn a_worker_that_stops_reading_is_stopped_and_its_batch_given_again() {
    stops_reading("mute", "completed");
}

/// [`a_worker_that_stops_reading_is_stopped_and_its_batch_given_again`] for Codex, whose
/// worker stops reading once its session started.
#[test]
fn a_codex_worker_that_stops_reading_is_stopped_and_its_batch_given_again() {
    stops_reading("codex:stall", "codex:completed");
}

/// [`a_worker_that_stops_reading_is_stopped_and_its_batch_given_again`] for pi.
#[test]
fn a_pi_worker_that_stops_reading_is_stopped_and_its_batch_given_again() {
    stops_reading("pi:mute", "pi:completed");
}

fn stops_reading(stuck: &str, then: &str) {
    let world = World::new();
    plan_roles(&world.state, &[("stuck", stuck)]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let stuck = human.start(&mut c, "stuck");
    let (pid, _, _) = wait_started(&world.state, stuck);

    // More than a pipe holds, so the write cannot finish.
    let sent = Instant::now();
    let big = human.send(&mut c, stuck, "1", &"x".repeat(200_000));
    let small = human.send(&mut c, stuck, "2", "after");
    assert!(sent.elapsed() < Duration::from_secs(1));
    world.wait_mail(big, "pending again", pending_again);
    assert!(!alive(pid));
    assert!(!world.running(stuck));
    let abandoned = world.records("crew", RecordKind::Abandoned);
    assert!(
        abandoned
            .iter()
            .any(|d| d.contains("did not read its input")),
        "{abandoned:?}"
    );

    plan_roles(&world.state, &[("stuck", then)]);
    human.start_again(&mut c, stuck);
    world.wait_mail(small, "acknowledged", acknowledged);
    let batch = &world.batches(stuck)[0];
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0]["given_again"], true);
    assert_eq!(batch[1]["given_again"], false);
}

/// AC-011: 10 open teams, 30 running workers, one of which has stopped reading; a send
/// returns within 100 ms at the 95th percentile over 1,000 sends, and every mail to a worker
/// that reads is acknowledged.
#[test]
fn sends_stay_fast_with_thirty_workers_and_one_that_stopped_reading() {
    sends_stay_fast("stall", "completed");
}

/// AC-011 for Codex: [`sends_stay_fast_with_thirty_workers_and_one_that_stopped_reading`] with
/// 30 Codex workers.
#[test]
fn sends_stay_fast_with_thirty_codex_workers_and_one_that_stopped_reading() {
    sends_stay_fast("codex:stall", "codex:completed");
}

/// AC-011 for pi: [`sends_stay_fast_with_thirty_workers_and_one_that_stopped_reading`] with
/// 30 pi workers.
#[test]
fn sends_stay_fast_with_thirty_pi_workers_and_one_that_stopped_reading() {
    sends_stay_fast("pi:stall", "pi:completed");
}

fn sends_stay_fast(stuck: &str, peer: &str) {
    let world = World::new();
    plan_roles(&world.state, &[("stuck", stuck), ("peer", peer)]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let mut workers = Vec::new();
    for t in 0..10 {
        let human = Human::found(&mut c, &daemon, &format!("t{t}"), &world.project);
        for w in 0..3 {
            let role = if t == 0 && w == 0 { "stuck" } else { "peer" };
            let worker = human.start(&mut c, role);
            workers.push((t, worker, role));
        }
    }
    let human = |t: usize| Human {
        credential: daemon.human_credential(),
        team: format!("t{t}"),
    };
    // The stuck worker's input is full before the sends are timed.
    let (t, stuck, _) = workers[0];
    let fill = human(t).send(&mut c, stuck, "fill", &"x".repeat(200_000));
    // The stuck worker read the first bytes of the write, then stopped: the write has begun,
    // and cannot finish. What follows is timed while it is blocked.
    let stalled = common::beside(&world.state).join(format!("given/{stuck}.stalled"));
    eventually("the write to begin", || stalled.exists());
    let blocked = Instant::now();

    let mut took = Vec::new();
    let mut mails = Vec::new();
    for n in 0..1000 {
        let (t, worker, role) = workers[n % workers.len()];
        let human = human(t);
        let sent = Instant::now();
        let mail = human.send(&mut c, worker, &n.to_string(), "hello");
        took.push(sent.elapsed());
        if role == "peer" {
            mails.push(mail);
        }
    }
    // Still blocked at the end: the 5 s bound had not yet stopped it.
    let measured = blocked.elapsed();
    assert!(
        measured < Duration::from_secs(4) && offered(&world.mail(fill)),
        "the sends took {measured:?}: not all of them were timed while the write was blocked"
    );
    took.sort();
    let p95 = took[took.len() * 95 / 100];
    assert!(p95 < Duration::from_millis(100), "p95 {p95:?}");
    for mail in mails {
        world.wait_mail(mail, "acknowledged", acknowledged);
    }
}

/// Worker ids are unique only within one state directory: stopping a worker of one daemon
/// leaves the worker of the same id of another daemon running.
#[test]
fn a_stop_kills_no_worker_of_another_state_directory() {
    let worlds = [World::new(), World::new()];
    let daemons: Vec<Daemon> = worlds.iter().map(|w| Daemon::start(&w.state)).collect();
    let mut pids = Vec::new();
    let mut peers = Vec::new();
    for (world, daemon) in worlds.iter().zip(&daemons) {
        let mut c = daemon.connect();
        let human = Human::found(&mut c, daemon, "crew", &world.project);
        let peer = human.start(&mut c, "peer");
        pids.push(wait_started(&world.state, peer).0);
        peers.push((human, peer));
    }
    assert_eq!(peers[0].1, peers[1].1, "the same id in both");
    let (human, peer) = &peers[0];
    human.stop(&mut daemons[0].connect(), *peer);
    assert!(!alive(pids[0]));
    assert!(alive(pids[1]));
    assert!(worlds[1].running(peers[1].1));
}

/// The daemon killed after a starting worker's credential is stored and before its process is:
/// after the restart that credential names no one.
#[test]
fn a_daemon_killed_while_a_worker_starts_leaves_no_credential_that_works() {
    let world = World::new();
    let daemon = Daemon::start_with(&world.state, &[("DESCANT_CRASH_AFTER", "credential")]);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let answer = c.try_call("start", &human.params(json!({"role": "peer"})));
    assert!(answer.is_none(), "{answer:?}");
    daemon.wait_crashed();
    let peer = 2;
    let credential = std::fs::read_to_string(world.credential_file(peer)).unwrap();
    assert!(
        started(&world.state, peer).is_none(),
        "no process was started"
    );

    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let answer = c.call(
        "start",
        &json!({"credential": credential.trim(), "role": "peer"}),
    );
    assert_eq!(refusal(&answer), "not_registered", "{answer}");
    assert!(!world.credential_file(peer).exists());
    // It starts again as itself.
    assert_eq!(human.start_again(&mut c, peer), peer);
    wait_started(&world.state, peer);
}

/// What an end names decides what it settles: an end of a turn that is not the open one
/// changes nothing, and a turn the agent reports failed gives its batch again.
#[test]
fn an_end_settles_only_the_turn_it_names() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);

    plan_roles(&world.state, &[("peer", "completed+failed,completed")]);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "failed", "failed");
    let row = world.wait_mail(mail, "acknowledged", acknowledged);
    assert!(row.redelivered);
    assert_eq!(world.batches(peer)[1][0]["given_again"], true);

    plan_roles(&world.state, &[("peer", "completed+stale")]);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "stale", "stale");
    eventually("the stray end in the record", || {
        !world.records("crew", RecordKind::StrayEnd).is_empty()
    });
    let row = world.mail(mail);
    assert!(offered(&row), "{row:?}");
    assert!(!row.redelivered);
    human.stop(&mut c, peer);
    assert!(pending_again(&world.mail(mail)));
}

/// A worker whose every turn fails is offered its mail again at once, then after a pause that
/// doubles with each further failure (WP-027): a few offers in a few seconds rather than
/// hundreds, and still more later. A second here is 50 ms: pauses of 0, 100, 200, 400, 800 ms.
#[test]
fn a_worker_whose_turns_keep_failing_is_offered_its_mail_again_after_growing_pauses() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "completed+failed")]);
    let daemon = Daemon::start_with(&world.state, &[("DESCANT_TEST_SECOND_MS", "50")]);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    let first = human.send(&mut c, peer, "1", "fails");
    eventually("two offers", || world.batches(peer).len() >= 2);
    let started = Instant::now();
    std::thread::sleep(Duration::from_millis(1200));
    // Mail sent during a pause waits for it: it is offered with the next batch.
    let second = human.send(&mut c, peer, "2", "also fails");
    std::thread::sleep(Duration::from_millis(50));
    assert!(!offered(&world.mail(second)), "offered during a pause");
    let offers = world.batches(peer).len();
    assert!(
        (4..=7).contains(&offers),
        "{offers} offers in {:?}",
        started.elapsed()
    );
    eventually("both mails offered again", || {
        world
            .batches(peer)
            .last()
            .is_some_and(|batch| batch.len() == 2)
    });
    assert!(world.mail(first).redelivered);
}

/// A completed turn ends the pause: after failures, the next mail is offered at once. A second
/// here is 500 ms, so a pause left in place would hold the mail at least 2 seconds.
#[test]
fn a_completed_turn_ends_the_pause_after_failed_ones() {
    let world = World::new();
    plan_roles(
        &world.state,
        &[(
            "peer",
            "completed+failed,completed+failed,completed+failed,completed",
        )],
    );
    let daemon = Daemon::start_with(&world.state, &[("DESCANT_TEST_SECOND_MS", "500")]);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    let first = human.send(&mut c, peer, "1", "fails three times");
    world.wait_mail(first, "acknowledged", acknowledged);
    assert_eq!(world.batches(peer).len(), 4);
    let sent = Instant::now();
    let next = human.send(&mut c, peer, "2", "after a completed turn");
    world.wait_mail(next, "acknowledged", acknowledged);
    assert!(
        sent.elapsed() < Duration::from_secs(1),
        "{:?}",
        sent.elapsed()
    );
}

/// A worker whose process ends while a child it left keeps its output open is still seen to
/// end: its turn ends unfinished and the child is killed.
#[test]
fn a_worker_whose_process_ends_is_seen_to_end_though_its_output_stays_open() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "leave-child")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "1", "hello");
    world.wait_mail(mail, "pending again", pending_again);
    assert!(!world.running(peer));
    let child = common::beside(&world.state).join(format!("given/{peer}.child"));
    let child: u32 = std::fs::read_to_string(child).unwrap().parse().unwrap();
    eventually("the child to be killed", || !alive(child));
}

/// A worker that writes without pause is stopped all the same.
#[test]
fn a_worker_that_floods_its_output_is_still_stopped() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "flood")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    human.send(&mut c, peer, "1", "hello");
    eventually("the batch to be read", || world.batches(peer).len() == 1);
    std::thread::sleep(Duration::from_millis(500));
    let stopping = Instant::now();
    human.stop(&mut c, peer);
    assert!(stopping.elapsed() < Duration::from_secs(5));
    assert!(!world.running(peer));
}

/// Starts and stops of one worker from two callers at once leave it either running with one
/// process or stopped, never both, and a last start delivers its mail.
#[test]
fn starts_and_stops_at_once_leave_one_worker_in_one_state() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "silent")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    let human = &human;
    for _ in 0..15 {
        std::thread::scope(|scope| {
            scope.spawn(|| human.stop(&mut daemon.connect(), peer));
            scope.spawn(|| human.start_again(&mut daemon.connect(), peer));
            scope.spawn(|| human.start_again(&mut daemon.connect(), peer));
        });
        let store = world.store();
        let worker = store.worker(ParticipantId::new(peer)).unwrap().unwrap();
        match worker.process {
            Some(process) => {
                assert!(alive(process.pid));
                assert!(world.credential_file(peer).exists());
                // The stand-in writes its own pid once it runs.
                eventually("the recorded process to be the one running", || {
                    started(&world.state, peer).is_some_and(|(pid, _, _)| pid == process.pid)
                });
            }
            None => assert!(!world.credential_file(peer).exists()),
        }
    }
    plan_roles(&world.state, &[("peer", "completed")]);
    human.stop(&mut c, peer);
    human.start_again(&mut c, peer);
    let mail = human.send(&mut c, peer, "last", "last");
    world.wait_mail(mail, "acknowledged", acknowledged);
}

/// A worker whose earlier run left a process recorded (a stop that failed, or a sweep at
/// daemon start that failed) has that process killed before it starts again.
#[test]
fn a_start_again_first_kills_what_an_earlier_run_left_recorded() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    human.stop(&mut c, peer);

    // A process that carries the worker's tag, recorded as its process, as a failed stop leaves.
    let root = world.state.root().canonicalize().unwrap();
    let digest = sha2::Sha256::digest(root.as_os_str().as_encoded_bytes());
    let scope = digest[..8]
        .iter()
        .fold(String::new(), |text, byte| text + &format!("{byte:02x}"));
    let mut left = std::process::Command::new("sleep")
        .arg("3600")
        .env(descant_supervisor::WORKER_ENV, format!("{scope}-{peer}"))
        .spawn()
        .unwrap();
    let identity = descant_supervisor::identity_of(left.id()).unwrap().unwrap();
    world
        .store()
        .set_process(
            ParticipantId::new(peer),
            descant_store::Process {
                pid: identity.pid,
                start: identity.start,
                boot: identity.boot,
            },
        )
        .unwrap();

    human.start_again(&mut c, peer);
    let killed = (0..250).find_map(|_| {
        let status = left.try_wait().unwrap();
        if status.is_none() {
            std::thread::sleep(Duration::from_millis(20));
        }
        status
    });
    if killed.is_none() {
        let _ = left.kill();
        let _ = left.wait();
    }
    let status = killed.expect("the earlier run's process was not killed");
    assert!(!status.success(), "killed, not ended: {status:?}");
    wait_started(&world.state, peer);
}

/// The turn a mail is offered in, and its binding, read from the store.
fn offered_turn(world: &World, mail: u64) -> (TurnId, TurnRow) {
    let MailState::Offered(turn) = world.mail(mail).state else {
        panic!("mail {mail} is not offered");
    };
    let (_, row) = world.store().turn(turn).unwrap().unwrap();
    (turn, row)
}

fn bound(index: &str) -> TurnRow {
    TurnRow::Open(Some(AgentTurnId::new(index)))
}

/// Each end held until the test has seen the store before it: the batch offered in a turn
/// bound to the index its result will carry; then, after it, what that end decides. A result
/// that repeats an earlier turn's, arriving once the next turn is open, settles nothing.
#[test]
fn each_end_is_seen_against_the_store_before_and_after_it() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);

    // Interrupted during output, then completed.
    plan_roles(
        &world.state,
        &[("peer", "interrupted-during-output~held,completed~held")],
    );
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "1", "first");
    eventually("the batch to be read", || world.batches(peer).len() == 1);
    let (first, row) = offered_turn(&world, mail);
    assert_eq!(row, bound("0"));
    release(&world.state, peer, 0);
    eventually("the second batch to be read", || {
        world.batches(peer).len() == 2
    });
    let (second, row) = offered_turn(&world, mail);
    assert_ne!(second, first);
    assert_eq!(row, bound("1"));
    assert!(world.mail(mail).redelivered);
    assert!(matches!(
        world.store().turn(first).unwrap().unwrap().1,
        TurnRow::Unfinished(_)
    ));
    release(&world.state, peer, 1);
    let row = world.wait_mail(mail, "acknowledged", acknowledged);
    assert_eq!(row.state, MailState::Acknowledged(second));

    // Cancelled during a tool call (Claude Code cancels a turn by an interrupt), then completed.
    plan_roles(
        &world.state,
        &[("peer", "interrupted-in-tool-allow~held,completed")],
    );
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "cancelled", "cancelled");
    eventually("the batch to be read", || world.batches(peer).len() == 1);
    let (cancelled, row) = offered_turn(&world, mail);
    assert_eq!(row, bound("0"));
    assert!(!world.mail(mail).redelivered);
    release(&world.state, peer, 0);
    let row = world.wait_mail(mail, "acknowledged", acknowledged);
    assert!(row.redelivered);
    assert_ne!(row.state, MailState::Acknowledged(cancelled));
    assert!(matches!(
        world.store().turn(cancelled).unwrap().unwrap().1,
        TurnRow::Unfinished(_)
    ));
    assert_eq!(world.batches(peer)[1][0]["given_again"], true);

    // A duplicate of the first turn's result, once the second turn is open.
    plan_roles(&world.state, &[("peer", "completed,late-completed~held")]);
    let peer = human.start(&mut c, "peer");
    let early = human.send(&mut c, peer, "2", "early");
    let early_row = world.wait_mail(early, "acknowledged", acknowledged);
    let strays = world.records("crew", RecordKind::StrayEnd).len();
    let mail = human.send(&mut c, peer, "3", "after");
    eventually("the duplicate in the record", || {
        world.records("crew", RecordKind::StrayEnd).len() == strays + 1
    });
    let (turn, row) = offered_turn(&world, mail);
    assert_eq!(row, bound("1"));
    assert_eq!(world.mail(early), early_row);
    release(&world.state, peer, 1);
    let row = world.wait_mail(mail, "acknowledged", acknowledged);
    assert_eq!(row.state, MailState::Acknowledged(turn));
    assert!(!row.redelivered);
}

/// A sweep that finds a process of the user it cannot check (one that is not dumpable, as a
/// browser's sandboxed process is) names it in the team's record and does not keep the worker
/// from counting as stopped, or from starting again: at a stop, and at a daemon's start.
#[cfg(target_os = "linux")]
#[test]
fn a_process_the_sweep_cannot_check_is_reported_and_blocks_nothing() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "silent")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    wait_started(&world.state, peer);
    // Started after the worker, so it might be the worker's.
    let stranger = common::start_not_dumpable();

    human.stop(&mut c, peer);
    assert!(!world.running(peer));
    let reported = |what: &str, stranger: u32| {
        let stops = world.records("crew", RecordKind::Stop);
        assert!(
            stops
                .last()
                .is_some_and(|d| d.contains("could not check") && d.contains(&stranger.to_string())),
            "{what}: {stops:?}"
        );
    };
    reported("at a stop", stranger.id());
    assert!(alive(stranger.id()), "a stranger is not killed");

    // The daemon killed with the worker running, then started again.
    human.start_again(&mut c, peer);
    let (pid, _, _) = wait_started(&world.state, peer);
    // Started after the worker's new process, so that sweep might take it for the worker's.
    let later = common::start_not_dumpable();
    drop(c);
    daemon.kill();
    let daemon = Daemon::start(&world.state);
    eventually("the orphan to be killed", || !alive(pid));
    assert!(!world.running(peer));
    reported("at the daemon's start", later.id());
    let mut c = daemon.connect();
    assert_eq!(human.start_again(&mut c, peer), peer);

    for mut process in [stranger, later] {
        let _ = process.kill();
        let _ = process.wait();
    }
}

/// Claude Code's row of `health`.
fn agent_row(c: &mut Connection, human: &Human) -> Value {
    row_of(c, human, "claude-code")
}

/// `agent`'s row of `health`, which has one row for each agent, Claude Code's first.
fn row_of(c: &mut Connection, human: &Human, agent: &str) -> Value {
    let answer = c.call("health", &json!({"credential": human.credential}));
    let agents = answer["result"]["agents"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"));
    let names: Vec<&Value> = agents.iter().map(|a| &a["agent"]).collect();
    assert_eq!(
        names,
        [&json!("claude-code"), &json!("codex"), &json!("pi")],
        "{answer}"
    );
    agents.iter().find(|a| a["agent"] == agent).unwrap().clone()
}

/// The stand-ins that have started so far.
fn starts(world: &World) -> usize {
    std::fs::read_dir(common::beside(&world.state).join("given"))
        .unwrap()
        .filter(|entry| {
            let name = entry.as_ref().unwrap().file_name();
            name.to_string_lossy().ends_with(".start")
        })
        .count()
}

/// AC-019 for Claude Code, with the version a stand-in gives: at a tested version a worker
/// starts as it is; at an untested one it starts, and the warning is in the answer and the
/// team's record; at one listed as breaking it does not start, new or again, and the reason is
/// in the answer and the team's record. `health` shows each (AC-004's agent row).
#[test]
fn a_worker_starts_with_a_warning_at_an_untested_version_and_not_at_a_breaking_one() {
    let world = World::new();
    let tested = descant_agents::claude_code::TESTED[0];

    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let answer = c.call("start", &human.params(json!({"role": "peer"})));
    assert!(answer["result"].get("warning").is_none(), "{answer}");
    let first = participant(&answer);
    let row = agent_row(&mut c, &human);
    assert_eq!(
        (&row["version"], &row["standing"], &row["problem"]),
        (&json!(tested), &json!("tested"), &Value::Null),
        "{row}"
    );
    drop(c);
    drop(daemon);

    let daemon = Daemon::start_with(&world.state, &[(common::VERSION_ENV, "9.9.9")]);
    let mut c = daemon.connect();
    let answer = c.call("start", &human.params(json!({"role": "peer"})));
    let warning = answer["result"]["warning"]
        .as_str()
        .unwrap_or_else(|| panic!("{answer}"));
    assert!(
        warning.contains(&format!(
            "Claude Code 9.9.9 is untested with this Descant, which was tested with {tested}"
        )),
        "{warning}"
    );
    let untested = participant(&answer);
    wait_started(&world.state, untested);
    let record = world.records("crew", RecordKind::Start);
    assert!(record.last().unwrap().contains(warning), "{record:?}");
    let row = agent_row(&mut c, &human);
    assert_eq!(
        (&row["version"], &row["standing"], &row["problem"]),
        (&json!("9.9.9"), &json!("untested"), &Value::Null),
        "{row}"
    );
    drop(c);
    drop(daemon);

    let daemon = Daemon::start_with(&world.state, &[("DESCANT_TEST_BREAKING", tested)]);
    let mut c = daemon.connect();
    let before = starts(&world);
    let reason =
        format!("Claude Code {tested} is known to break Descant: a test lists it as breaking");
    for args in [json!({"role": "peer"}), json!({"participant": first})] {
        let answer = c.call("start", &human.params(args));
        let said = answer["error"]["message"].as_str().unwrap_or_default();
        assert!(said.contains(&reason), "{answer}");
        let stops = world.records("crew", RecordKind::Stop);
        let last = stops.last().unwrap();
        assert!(
            last.contains("did not start") && last.contains(&reason),
            "{stops:?}"
        );
    }
    assert!(!world.running(first));
    assert_eq!(starts(&world), before, "no process started");
    let row = agent_row(&mut c, &human);
    assert_eq!(row["standing"], "breaking", "{row}");
    assert!(
        row["problem"]["what"]
            .as_str()
            .is_some_and(|what| what.contains("is known to break Descant"))
            && row["problem"]["fix"]
                .as_str()
                .is_some_and(|fix| fix.contains(tested)),
        "{row}"
    );
}

/// AC-003 for Claude Code, forced: a worker whose session lists a sub-agent tool is stopped
/// before its turn ends, its batch is given again, and `health` names it with the fix until a
/// worker starts a session that lists none; a later turn of a worker that already ran clears
/// nothing, though Claude Code says its tools again with each turn. That the real agent lists
/// none is in `real_claude_code.rs`.
#[test]
fn a_worker_that_lists_a_sub_agent_tool_is_stopped_and_named_by_health() {
    let world = World::new();
    plan_roles(
        &world.state,
        &[("peer", "completed+sub-agents"), ("stuck", "completed")],
    );
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let earlier = human.start(&mut c, "stuck");
    let mail = human.send(&mut c, earlier, "0", "hello");
    world.wait_mail(mail, "acknowledged", acknowledged);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "1", "hello");
    eventually("the worker to be stopped", || !world.running(peer));
    assert!(pending_again(&world.mail(mail)), "{:?}", world.mail(mail));
    let stops = world.records("crew", RecordKind::Stop);
    assert!(
        stops.last().unwrap().contains("it listed a sub-agent tool"),
        "{stops:?}"
    );
    let row = agent_row(&mut c, &human);
    let what = row["problem"]["what"].as_str().unwrap_or_default();
    assert!(
        what.contains(&format!(
            "worker {peer} listed the sub-agent tool(s) `Agent`"
        )),
        "{row}"
    );
    let mail = human.send(&mut c, earlier, "1b", "again");
    world.wait_mail(mail, "acknowledged", acknowledged);
    assert_eq!(world.batches(earlier).len(), 2);
    assert_eq!(agent_row(&mut c, &human)["problem"]["what"], json!(what));

    plan_roles(&world.state, &[("peer", "completed")]);
    let other = human.start(&mut c, "peer");
    let mail = human.send(&mut c, other, "2", "hello");
    world.wait_mail(mail, "acknowledged", acknowledged);
    assert_eq!(agent_row(&mut c, &human)["problem"], Value::Null);
}

/// The `claude` a worker runs is the one whose version was asked for: a relative entry of the
/// daemon's `PATH` counts from the daemon's directory, not from the team's, where another
/// `claude` waits.
#[test]
fn a_worker_runs_the_claude_whose_version_was_asked_for() {
    let world = World::new();
    let marks = common::beside(&world.state).join("given/impostor");
    let impostor = world.project.join("claude");
    std::fs::write(
        &impostor,
        format!("#!/bin/sh\ntouch '{}'\n", marks.display()),
    )
    .unwrap();
    std::fs::set_permissions(&impostor, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(".:{}", std::env::var("PATH").unwrap_or_default());
    let daemon = Daemon::start_with(&world.state, &[("PATH", &path)]);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    wait_started(&world.state, peer);
    assert!(!marks.exists(), "the team's `claude` ran");
}

/// A `claude --version` that fails, or does not end within its bound, is no version: the
/// worker does not start, the reason is in the answer, the team's record and `health`, and
/// nothing of the version's process is left running.
#[test]
fn a_version_that_cannot_be_read_starts_no_worker_and_leaves_no_process() {
    let world = World::new();
    let check = |team: &str, env: &[(&str, &str)], reason: &str| {
        let daemon = Daemon::start_with(&world.state, env);
        let mut c = daemon.connect();
        let human = Human::found(&mut c, &daemon, team, &world.project);
        let before = starts(&world);
        let answer = c.call("start", &human.params(json!({"role": "peer"})));
        let said = answer["error"]["message"].as_str().unwrap_or_default();
        assert!(said.contains(reason), "{answer}");
        assert_eq!(starts(&world), before, "no worker started");
        let stops = world.records(&human.team, RecordKind::Stop);
        assert!(stops.last().unwrap().contains(reason), "{stops:?}");
        let row = agent_row(&mut c, &human);
        assert_eq!(row["version"], Value::Null, "{row}");
        assert!(
            row["problem"]["what"]
                .as_str()
                .is_some_and(|what| what.contains(reason)),
            "{row}"
        );
    };
    check(
        "failed",
        &[("DESCANT_TEST_CLAUDE_VERSION_EXIT", "3")],
        "failed: exit status: 3",
    );
    // It waits for a child that holds its output; or it exits at once, leaving that child.
    for hang in ["wait", "leave"] {
        let hung = common::beside(&world.state).join("given/version-hang.pid");
        let _ = std::fs::remove_file(&hung);
        check(
            hang,
            &[
                ("DESCANT_TEST_CLAUDE_VERSION_HANG", hang),
                ("DESCANT_TEST_VERSION_WAIT_MS", "300"),
            ],
            "did not end within 300ms",
        );
        let pid: u32 = std::fs::read_to_string(hung)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        eventually("the version's child to be killed", || !alive(pid));
    }
}

/// A version's process that exits at once, leaving a child that holds its output, is not reaped
/// until its group is killed: until then its id, which names the group, cannot be given to
/// another process, so the kill reaches no one else.
#[cfg(target_os = "linux")]
#[test]
fn a_version_process_is_not_reaped_before_its_group_is_killed() {
    let world = World::new();
    let daemon = Daemon::start_with(
        &world.state,
        &[
            ("DESCANT_TEST_CLAUDE_VERSION_HANG", "leave"),
            ("DESCANT_TEST_VERSION_WAIT_MS", "2000"),
        ],
    );
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let params = human.params(json!({"role": "peer"}));
    let start = std::thread::spawn(move || c.call("start", &params));
    let given = common::beside(&world.state).join("given");
    let read_pid = |name: &str| -> Option<u32> {
        std::fs::read_to_string(given.join(name))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    eventually("the version's process", || {
        read_pid("version-leader.pid").is_some() && read_pid("version-hang.pid").is_some()
    });
    let (leader, child) = (
        read_pid("version-leader.pid").unwrap(),
        read_pid("version-hang.pid").unwrap(),
    );
    // Its state in `/proc`: `Z` once it has exited and is not reaped; none once it is reaped.
    let state = |pid: u32| {
        let line = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        line.rsplit(')')
            .next()?
            .split_whitespace()
            .next()
            .map(str::to_owned)
    };
    eventually("the version's process to exit", || {
        state(leader).as_deref() == Some("Z")
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        state(leader).as_deref(),
        Some("Z"),
        "reaped before its group was killed"
    );
    assert!(alive(child));

    let answer = start.join().unwrap();
    assert!(
        answer["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("did not end within 2s")),
        "{answer}"
    );
    eventually("the child to be killed", || !alive(child));
    eventually("the process to be reaped", || state(leader).is_none());
}

/// A `claude` on the daemon's `PATH` that the daemon may not run is passed over, as a shell's
/// search passes it over, though its mode has execute bits (another user's).
#[test]
fn a_claude_the_daemon_may_not_run_is_passed_over() {
    let world = World::new();
    let first = common::beside(&world.state).join("not-mine");
    std::fs::create_dir_all(&first).unwrap();
    let theirs = first.join("claude");
    std::fs::write(&theirs, "#!/bin/sh\necho '2.1.337 (Claude Code)'\n").unwrap();
    std::fs::set_permissions(&theirs, std::fs::Permissions::from_mode(0o011)).unwrap();
    let path = format!(
        "{}:{}:{}",
        first.display(),
        common::beside(&world.state).display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let daemon = Daemon::start_with(&world.state, &[("PATH", &path)]);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    wait_started(&world.state, peer);
}

/// A daemon started from a Claude Code session gives its workers none of that session's
/// variables, such as its messaging token, and keeps the Human's own, such as
/// `CLAUDE_CONFIG_DIR`.
#[test]
fn a_worker_inherits_nothing_of_a_claude_code_session() {
    let world = World::new();
    let session: Vec<(&str, &str)> = descant_agents::claude_code::SESSION_VARIABLES
        .iter()
        .map(|name| (*name, "from-the-session"))
        .chain([("CLAUDE_CONFIG_DIR", "/kept")])
        .collect();
    let daemon = Daemon::start_with(&world.state, &session);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    wait_started(&world.state, peer);
    let names =
        std::fs::read_to_string(common::beside(&world.state).join(format!("given/{peer}.env")))
            .unwrap();
    assert_eq!(names, "CLAUDE_CONFIG_DIR");
}

/// A worker reaches Descant's tools through `descant mcp`, named in its MCP configuration with
/// its own credential file and the daemon's state directory, all absolute, and allowed.
#[test]
fn a_worker_is_given_descants_tools_with_its_own_credential_file() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    let (_, _, args) = wait_started(&world.state, peer);
    assert!(args.contains(" --allowedTools mcp__descant"), "{args}");
    let config = args
        .split(" --mcp-config ")
        .nth(1)
        .and_then(|rest| rest.split(" --allowedTools").next())
        .unwrap_or_else(|| panic!("{args}"));
    let config: Value = serde_json::from_str(config).unwrap();
    let state = std::path::absolute(world.state.root()).unwrap();
    let credential = std::path::absolute(world.credential_file(peer)).unwrap();
    assert_eq!(
        config,
        json!({"mcpServers": {"descant": {
            "type": "stdio",
            // This test binary is the daemon; in a release, the `descant` binary is.
            "command": std::env::current_exe().unwrap(),
            // A conversation-only score: no work tool (AC-001).
            "args": ["mcp", "--credential-file", credential, "--tools", "team,send,start,retry"],
            "env": {"DESCANT_STATE_DIR": state},
        }}})
    );
}

/// AC-001 for a worker's send, which its tools make: the daemon killed after the mail is
/// recorded and before the reply. After the restart the mail is pending for the Human, and
/// the worker, started again, sends it again with its client id: it is recorded once.
#[test]
fn a_workers_send_killed_before_its_reply_is_recorded_once() {
    let world = World::new();
    let daemon = Daemon::start_with(&world.state, &[("DESCANT_CRASH_AFTER", "send")]);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    wait_started(&world.state, peer);
    let send = |c: &mut Connection, credential: &str| {
        let args = json!({"credential": credential.trim(), "to": "lead", "client_id": "answer-1",
                          "body": "the answer"});
        c.try_call("send", &args)
    };
    let credential = std::fs::read_to_string(world.credential_file(peer)).unwrap();
    assert_eq!(send(&mut c, &credential), None, "no reply");
    daemon.wait_crashed();

    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let inbox = |c: &mut Connection| c.call("inbox", &json!({"credential": human.credential}));
    let expected = json!({"mails": [{"team": "crew", "mail": 1, "from": peer, "from_role": "peer",
                                     "body": "the answer"}]});
    assert_eq!(inbox(&mut c)["result"], expected);
    human.start_again(&mut c, peer);
    let credential = std::fs::read_to_string(world.credential_file(peer)).unwrap();
    let again = send(&mut c, &credential).unwrap();
    assert_eq!(
        again["result"],
        json!({"mail": 1, "repeated": true}),
        "{again}"
    );
    assert_eq!(inbox(&mut c)["result"], expected);

    // What each may reach: the Human as the score's lead, the worker as a peer; each with its
    // card, which names it.
    let describe = |c: &mut Connection, params: Value| {
        let mut described = c.call("team.describe", &params)["result"].clone();
        let card = described["card"].take();
        let opening = format!(
            "You are participant {} in role `{}` of team `crew`",
            described["participant"],
            described["role"].as_str().unwrap()
        );
        assert!(card.as_str().unwrap().contains(&opening), "{card}");
        described
    };
    assert_eq!(
        describe(&mut c, human.params(json!({}))),
        json!({"team": "crew", "participant": 1, "role": "lead",
               "may_message": [{"participant": peer, "role": "peer"}],
               "may_message_roles": ["peer", "stuck"], "may_start": ["peer", "stuck"],
               "card": null, "roles": [{"role": "lead"}, {"role": "peer"}, {"role": "stuck"}]})
    );
    assert_eq!(
        describe(&mut c, json!({"credential": credential.trim()})),
        json!({"team": "crew", "participant": peer, "role": "peer",
               "may_message": [{"participant": 1, "role": "lead"}],
               "may_message_roles": ["lead"], "may_start": ["peer"],
               "card": null, "roles": [{"role": "lead"}, {"role": "peer"}, {"role": "stuck"}]})
    );
}

/// AC-010 for Codex: a worker of a role the Human set to Codex runs `codex app-server` in its
/// team's directory, with Descant's server and the Human's servers disabled; its batch is given
/// only once its session started, a completed turn acknowledges it, a request for approval is
/// refused and recorded, and a turn that ends otherwise gives its batch again.
#[test]
fn a_codex_worker_completes_its_turns_and_gives_again_what_did_not_complete() {
    let world = World::new();
    std::fs::create_dir_all(common::codex_home(&world.state)).unwrap();
    std::fs::write(
        common::codex_home(&world.state).join("config.toml"),
        "[mcp_servers.humans]\ncommand = \"humans-server\"\n",
    )
    .unwrap();
    plan_roles(&world.state, &[("peer", "codex:completed")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);

    let peer = human.start(&mut c, "peer");
    let (pid, directory, args) = wait_started(&world.state, peer);
    assert_eq!(directory, world.project);
    for arg in [
        "app-server --disable hooks",
        "mcp_servers.humans.enabled=false",
        "mcp_servers.descant.enabled=true",
    ] {
        assert!(args.contains(arg), "{args}");
    }
    for text in ["one", "two"] {
        let mail = human.send(&mut c, peer, text, text);
        let row = world.wait_mail(mail, "acknowledged", acknowledged);
        assert!(!row.redelivered, "{text}");
    }
    let lines = given(&world.state, peer);
    let methods: Vec<&str> = lines.iter().filter_map(|m| m["method"].as_str()).collect();
    assert_eq!(
        methods[..5],
        [
            "initialize",
            "initialized",
            "thread/start",
            "config/read",
            "mcpServerStatus/list"
        ],
        "{lines:?}"
    );
    assert_eq!(lines[2]["params"]["cwd"], world.project.to_str().unwrap());
    assert_eq!(lines[2]["params"]["model"], "completed");
    let batches = world.batches(peer);
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[1][0]["text"], "two");
    human.stop(&mut c, peer);
    assert!(!alive(pid));

    // Ended otherwise: interrupted before any output, during output or during a tool call, or
    // reported failed; given again, then completed.
    for first in [
        "interrupted-before-output",
        "interrupted",
        "interrupted-in-tool",
        "completed+failed",
    ] {
        plan_roles(
            &world.state,
            &[("peer", &format!("codex:{first},completed"))],
        );
        let peer = human.start(&mut c, "peer");
        let mail = human.send(&mut c, peer, first, first);
        let row = world.wait_mail(mail, "acknowledged", acknowledged);
        assert!(row.redelivered, "{first}");
        let batches = world.batches(peer);
        assert_eq!(batches[1][0]["given_again"], true, "{first}");
    }

    // A request for approval is refused, recorded, and the turn still completes.
    plan_roles(&world.state, &[("peer", "codex:approval-declined")]);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "approval", "approval");
    let row = world.wait_mail(mail, "acknowledged", acknowledged);
    assert!(!row.redelivered);
    let denied = world.records("crew", RecordKind::PermissionDenied);
    assert!(!denied.is_empty(), "{denied:?}");
    let answers: Vec<Value> = given(&world.state, peer)
        .into_iter()
        .filter(|m| m.get("method").is_none())
        .map(|m| m["result"]["decision"].clone())
        .collect();
    assert!(answers.contains(&json!("decline")), "{answers:?}");

    // The process ends mid-turn: the worker is stopped, and its mail waits for it.
    plan_roles(&world.state, &[("peer", "codex:process-ended")]);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "ended", "ended");
    world.wait_mail(mail, "pending again", pending_again);
    eventually("the worker to be stopped", || !world.running(peer));
}

/// A Codex session that is not as Descant launched it stops its worker before any batch is
/// given: sub-agents enabled, a server of the Human's running, or a session that did not start.
#[test]
fn a_codex_worker_whose_session_is_not_as_launched_is_stopped_before_any_batch() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    for (plan, said) in [
        ("start-agents", "agents.enabled"),
        ("start-server", "humans"),
        ("start-refused", "did not start"),
    ] {
        plan_roles(&world.state, &[("peer", &format!("codex:{plan}"))]);
        let peer = human.start(&mut c, "peer");
        let mail = human.send(&mut c, peer, plan, plan);
        eventually(&format!("{plan}: the worker to be stopped"), || {
            !world.running(peer)
        });
        let row = world.mail(mail);
        assert!(
            row.state == MailState::Recorded && !row.redelivered,
            "{plan}: never offered: {row:?}"
        );
        assert!(world.batches(peer).is_empty(), "{plan}");
        let stops = world.records("crew", RecordKind::Stop);
        assert!(stops.iter().any(|d| d.contains(said)), "{plan}: {stops:?}");
    }
}

/// A turn Codex does not start, or starts without an id, ends unfinished: the batch is given
/// again and the worker stopped. So does a turn in which a sub-agent is used.
#[test]
fn a_codex_turn_that_did_not_start_or_used_a_sub_agent_stops_its_worker() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    for plan in ["turn-start-refused", "no-turn-id", "sub-agent"] {
        plan_roles(&world.state, &[("peer", &format!("codex:{plan}"))]);
        let peer = human.start(&mut c, "peer");
        let mail = human.send(&mut c, peer, plan, plan);
        world.wait_mail(mail, "pending again", pending_again);
        eventually(&format!("{plan}: the worker to be stopped"), || {
            !world.running(peer)
        });
        plan_roles(&world.state, &[("peer", "codex:completed")]);
        human.start_again(&mut c, peer);
        world.wait_mail(mail, "acknowledged", acknowledged);
    }
    let abandoned = world.records("crew", RecordKind::Abandoned);
    assert_eq!(abandoned.len(), 3, "{abandoned:?}");
}

/// What a Codex end names decides what it settles: an end of another turn changes nothing, nor
/// does an earlier turn's end given again once the next is open; one held settles when it comes.
#[test]
fn a_codex_end_settles_only_the_turn_it_names() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);

    plan_roles(&world.state, &[("peer", "codex:completed+stale")]);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "stale", "stale");
    eventually("the stray end in the record", || {
        !world.records("crew", RecordKind::StrayEnd).is_empty()
    });
    assert!(offered(&world.mail(mail)));
    human.stop(&mut c, peer);
    assert!(pending_again(&world.mail(mail)));

    plan_roles(
        &world.state,
        &[("peer", "codex:completed,late-completed~held")],
    );
    let peer = human.start(&mut c, "peer");
    let first = human.send(&mut c, peer, "1", "first");
    world.wait_mail(first, "acknowledged", acknowledged);
    let second = human.send(&mut c, peer, "2", "second");
    world.wait_mail(second, "offered", offered);
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        offered(&world.mail(second)),
        "the earlier end settled nothing"
    );
    release(&world.state, peer, 1);
    let row = world.wait_mail(second, "acknowledged", acknowledged);
    assert!(!row.redelivered);
}

/// An answer to `turn/start` read after the turn's ends: they are all settled before the next
/// batch is offered, so an end that names no turn settles nothing and the next batch completes.
#[test]
fn a_codex_turn_whose_ends_come_before_its_bind_settles_before_the_next_batch() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "codex:early-ends~held,completed")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    let first = human.send(&mut c, peer, "1", "first");
    world.wait_mail(first, "offered", offered);
    let second = human.send(&mut c, peer, "2", "second");
    release(&world.state, peer, 0);
    let row = world.wait_mail(first, "acknowledged", acknowledged);
    assert!(!row.redelivered);
    let row = world.wait_mail(second, "acknowledged", acknowledged);
    assert!(!row.redelivered);
    assert!(world.running(peer));
}

/// AC-003 for Codex, forced: `health` names Codex with the fix when a worker's session started
/// with a sub-agent setting on, or a worker used a sub-agent in a turn; a worker whose session
/// starts with them off clears it. Claude Code's row says nothing of it.
#[test]
fn a_codex_worker_with_a_sub_agent_is_named_by_health_until_one_starts_without() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let row = row_of(&mut c, &human, "codex");
    assert_eq!(
        (&row["version"], &row["standing"], &row["problem"]),
        (
            &json!(descant_agents::codex::TESTED[0]),
            &json!("tested"),
            &Value::Null
        ),
        "{row}"
    );
    for (plan, said) in [
        (
            "start-agents",
            "session started with `agents.enabled` not off",
        ),
        ("sub-agent", "used a sub-agent in a turn"),
    ] {
        plan_roles(&world.state, &[("peer", &format!("codex:{plan}"))]);
        let peer = human.start(&mut c, "peer");
        human.send(&mut c, peer, plan, plan);
        eventually(&format!("{plan}: the worker to be stopped"), || {
            !world.running(peer)
        });
        let row = row_of(&mut c, &human, "codex");
        let what = row["problem"]["what"].as_str().unwrap_or_default();
        let fix = row["problem"]["fix"].as_str().unwrap_or_default();
        assert!(
            what.contains(&format!("worker {peer}")) && what.contains(said),
            "{plan}: {row}"
        );
        assert!(fix.contains("keep Codex's sub-agents out"), "{plan}: {row}");
        assert_eq!(agent_row(&mut c, &human)["problem"], Value::Null);

        plan_roles(&world.state, &[("peer", "codex:completed")]);
        let other = human.start(&mut c, "peer");
        let mail = human.send(&mut c, other, &format!("{plan}-after"), "hello");
        world.wait_mail(mail, "acknowledged", acknowledged);
        assert_eq!(row_of(&mut c, &human, "codex")["problem"], Value::Null);
        human.stop(&mut c, other);
    }
}

/// AC-019 for Codex: at a version listed as breaking a worker does not start, and the reason is
/// in the answer, the team's record and `health`.
#[test]
fn a_codex_worker_does_not_start_at_a_breaking_version() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "codex:completed")]);
    let tested = descant_agents::codex::TESTED[0];
    let daemon = Daemon::start_with(&world.state, &[("DESCANT_TEST_BREAKING", tested)]);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let before = starts(&world);
    let answer = c.call("start", &human.params(json!({"role": "peer"})));
    let reason = format!("Codex {tested} is known to break Descant: a test lists it as breaking");
    let said = answer["error"]["message"].as_str().unwrap_or_default();
    assert!(said.contains(&reason), "{answer}");
    let stops = world.records("crew", RecordKind::Stop);
    assert!(stops.last().unwrap().contains(&reason), "{stops:?}");
    assert_eq!(starts(&world), before, "no process started");
    let row = row_of(&mut c, &human, "codex");
    assert_eq!(row["standing"], "breaking", "{row}");
    assert!(
        row["problem"]["fix"]
            .as_str()
            .is_some_and(|fix| fix.contains(tested)),
        "{row}"
    );
    assert_eq!(agent_row(&mut c, &human)["standing"], "tested");
}

/// AC-019 for Codex: at an untested version a worker starts with a warning naming Codex.
#[test]
fn a_codex_worker_starts_with_a_warning_at_an_untested_version() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "codex:completed")]);
    let daemon = Daemon::start_with(&world.state, &[(common::CODEX_VERSION_ENV, "9.9.9")]);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let answer = c.call("start", &human.params(json!({"role": "peer"})));
    let warning = answer["result"]["warning"].as_str().unwrap_or_default();
    let tested = descant_agents::codex::TESTED.join(", ");
    assert!(
        warning.contains(&format!(
            "Codex 9.9.9 is untested with this Descant, which was tested with {tested}"
        )),
        "{answer}"
    );
}

/// AC-010 for pi: a worker of a role the Human set to pi runs `pi --mode rpc` in its team's
/// directory with none of the Human's configuration and Descant's extension, which the daemon
/// wrote from its binary; a completed run acknowledges its batch; a run that ends otherwise
/// (interrupted before any output, during output or during a tool call, or failed by the
/// provider) gives its batch again; a refused tool is answered no, recorded, and the run still
/// completes; a prompt pi starts no run for, or a process that ends mid-run, stops the worker
/// with its batch to be given again.
#[test]
fn a_pi_worker_completes_its_turns_and_gives_again_what_did_not_complete() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "pi:completed")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);

    let peer = human.start(&mut c, "peer");
    let (pid, directory, args) = wait_started(&world.state, peer);
    assert_eq!(directory, world.project);
    let extension = world.state.pi_extension();
    for arg in [
        "--mode rpc --no-session --no-extensions",
        "--no-mcp",
        "--no-approve",
        &format!("-e {}", extension.display()),
        "--model completed",
    ] {
        assert!(args.contains(arg), "{arg}: {args}");
    }
    assert_eq!(
        std::fs::read_to_string(&extension).unwrap(),
        descant_agents::pi::EXTENSION
    );
    assert_eq!(mode(&extension), 0o600);
    let env =
        std::fs::read_to_string(common::beside(&world.state).join(format!("given/{peer}.env")))
            .unwrap();
    let extensions_own = |line: &&str| {
        [
            "DESCANT_CREDENTIAL_FILE=",
            "DESCANT_PERMISSIONS=",
            "DESCANT_STATE_DIR=",
            "DESCANT_TOOLS=",
        ]
        .iter()
        .any(|name| line.starts_with(name))
    };
    assert_eq!(
        env.lines().filter(extensions_own).collect::<Vec<_>>(),
        [
            format!(
                "DESCANT_CREDENTIAL_FILE={}",
                world.credential_file(peer).display()
            ),
            "DESCANT_PERMISSIONS=refuse".to_owned(),
            format!("DESCANT_STATE_DIR={}", world.state.root().display()),
            // A conversation-only score: no work tool (AC-001).
            "DESCANT_TOOLS=team,send,start,retry".to_owned(),
        ]
    );
    assert!(
        args.contains("--tools read,bash,edit,write,team,send,start,retry "),
        "{args}"
    );
    for text in ["one", "two"] {
        let mail = human.send(&mut c, peer, text, text);
        let row = world.wait_mail(mail, "acknowledged", acknowledged);
        assert!(!row.redelivered, "{text}");
    }
    let prompts: Vec<Value> = given(&world.state, peer);
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[0]["type"], "prompt");
    assert_eq!(prompts[1]["id"], "descant-2");
    assert_eq!(world.batches(peer)[1][0]["text"], "two");
    human.stop(&mut c, peer);
    assert!(!alive(pid));

    for first in [
        "interrupted-before-output",
        "interrupted-during-output",
        "interrupted-in-tool",
        "failed",
    ] {
        plan_roles(&world.state, &[("peer", &format!("pi:{first},completed"))]);
        let peer = human.start(&mut c, "peer");
        let mail = human.send(&mut c, peer, first, first);
        let row = world.wait_mail(mail, "acknowledged", acknowledged);
        assert!(row.redelivered, "{first}");
        let batches = world.batches(peer);
        assert_eq!(batches[1][0]["given_again"], true, "{first}");
    }

    // A refused tool: answered no, recorded, and the run still completes.
    plan_roles(&world.state, &[("peer", "pi:refused")]);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "refused", "refused");
    let row = world.wait_mail(mail, "acknowledged", acknowledged);
    assert!(!row.redelivered);
    let denied = world.records("crew", RecordKind::PermissionDenied);
    assert!(
        denied.iter().any(|d| d.contains("tool `bash`")),
        "{denied:?}"
    );
    let answers: Vec<Value> = given(&world.state, peer)
        .into_iter()
        .filter(|m| m["type"] == "extension_ui_response")
        .collect();
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert_eq!(answers[0]["confirmed"], false);

    // pi starts no run: the worker is stopped, its batch to be given again.
    plan_roles(&world.state, &[("peer", "pi:not-started")]);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "not started", "not started");
    world.wait_mail(mail, "pending again", pending_again);
    eventually("the worker to be stopped", || !world.running(peer));
    let stops = world.records("crew", RecordKind::Stop);
    assert!(
        stops
            .iter()
            .any(|d| d.contains("did not start") && d.contains("a test refused it")),
        "{stops:?}"
    );

    // The process ends mid-run: the worker is stopped, and its mail waits for it.
    plan_roles(&world.state, &[("peer", "pi:process-ended")]);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "ended", "ended");
    world.wait_mail(mail, "pending again", pending_again);
    eventually("the worker to be stopped", || !world.running(peer));
}

/// A role that allows permissions starts its pi worker saying so to the extension.
#[test]
fn a_pi_worker_of_a_role_that_allows_is_told_so() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "pi:allowed")]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let score = "descant_score = 1\nfounder = \"lead\"\n[roles.lead]\nmay_message = [\"peer\"]\n\
                 may_start = [\"peer\"]\n[roles.peer]\nmay_message = [\"lead\"]\npermissions = \"allow\"\n";
    let answer = c.call(
        "team.found",
        &json!({"credential": daemon.human_credential(), "score": "allow", "score_text": score,
                "directory": world.project, "name": "crew"}),
    );
    assert_eq!(answer["result"]["team"], "crew", "{answer}");
    let human = Human {
        credential: daemon.human_credential(),
        team: "crew".into(),
    };
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "allowed", "allowed");
    world.wait_mail(mail, "acknowledged", acknowledged);
    let env =
        std::fs::read_to_string(common::beside(&world.state).join(format!("given/{peer}.env")))
            .unwrap();
    assert!(env.contains("DESCANT_PERMISSIONS=allow"), "{env}");
    let denied = world.records("crew", RecordKind::PermissionDenied);
    assert!(denied.is_empty(), "{denied:?}");
}

/// AC-019 for pi, and its `health` row: no worker starts at a breaking version, and `health`
/// names it with the fix; at an untested version a worker starts with a warning naming pi.
#[test]
fn a_pi_worker_does_not_start_at_a_breaking_version_and_is_warned_at_an_untested_one() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "pi:completed")]);
    let tested = descant_agents::pi::TESTED[0];
    let daemon = Daemon::start_with(&world.state, &[("DESCANT_TEST_BREAKING", tested)]);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let before = starts(&world);
    let answer = c.call("start", &human.params(json!({"role": "peer"})));
    let reason = format!("pi {tested} is known to break Descant: a test lists it as breaking");
    let said = answer["error"]["message"].as_str().unwrap_or_default();
    assert!(said.contains(&reason), "{answer}");
    assert_eq!(starts(&world), before, "no process started");
    let row = row_of(&mut c, &human, "pi");
    assert_eq!(row["standing"], "breaking", "{row}");
    assert!(
        row["problem"]["fix"]
            .as_str()
            .is_some_and(|fix| fix.contains(tested)),
        "{row}"
    );
    drop(c);
    drop(daemon);

    let world = World::new();
    plan_roles(&world.state, &[("peer", "pi:completed")]);
    let daemon = Daemon::start_with(&world.state, &[(common::PI_VERSION_ENV, "9.9.9")]);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let answer = c.call("start", &human.params(json!({"role": "peer"})));
    let warning = answer["result"]["warning"].as_str().unwrap_or_default();
    assert!(
        warning.contains(&format!(
            "pi 9.9.9 is untested with this Descant, which was tested with {tested}"
        )),
        "{answer}"
    );
    let row = row_of(&mut c, &human, "pi");
    assert_eq!(
        (
            row["version"].clone(),
            row["standing"].clone(),
            row["problem"].clone()
        ),
        (json!("9.9.9"), json!("untested"), Value::Null),
        "{row}"
    );
}

/// pi gives a worker only the tools its `--tools` names: pi's own, then Descant's.
#[test]
fn a_pi_worker_is_given_its_own_tools_and_descants() {
    assert_eq!(descant_agents::pi::OWN_TOOLS, "read,bash,edit,write");
}

// --- AC-023 and AC-024: failed turns reported upward (FEAT-004/WP-021). ---

impl Human {
    fn retry(&self, c: &mut Connection, worker: u64) -> Value {
        c.call("retry", &self.params(json!({"participant": worker})))
    }
}

impl World {
    fn held(&self, worker: u64) -> bool {
        let state = self.store().hold_of(ParticipantId::new(worker)).unwrap();
        state.held.is_some()
    }

    fn retries(&self, worker: u64) -> u32 {
        self.store()
            .hold_of(ParticipantId::new(worker))
            .unwrap()
            .retries
    }
}

/// The alerts in the Human's inbox: those saying a worker is held, and those saying it waits
/// on its provider.
fn alerts(c: &mut Connection, human: &Human) -> (Vec<Value>, Vec<Value>) {
    let inbox = c.call("inbox", &json!({"credential": human.credential}));
    let alerts: Vec<Value> = inbox["result"]["mails"]
        .as_array()
        .unwrap_or_else(|| panic!("{inbox}"))
        .iter()
        .filter(|m| m["kind"] == "alert")
        .cloned()
        .collect();
    for alert in &alerts {
        let body = alert["body"].as_str().unwrap();
        assert!(
            body.starts_with("This alert is Descant's, not the worker's: ")
                && body.contains("\n{\"agent_error\":"),
            "{alert}"
        );
    }
    alerts
        .into_iter()
        .partition(|m| m["body"].as_str().unwrap().contains(") is held:"))
}

fn waiting_of(c: &mut Connection, human: &Human, key: &str, id: u64) -> Value {
    let status = c.call("status", &json!({"credential": human.credential}));
    status["result"]["teams"][0]["waiting"]
        .as_array()
        .unwrap_or_else(|| panic!("{status}"))
        .iter()
        .find(|item| item[key] == id)
        .cloned()
        .unwrap_or_else(|| panic!("nothing of {key} {id} waits: {status}"))
}

/// A worker whose provider fails two of its turns in a row is held: it is offered nothing
/// more, its mail stays pending, and the Human that started it gets one alert. The hold is kept
/// across a restart of the daemon and a `stop` and `start`. A retry offers the batch again,
/// marked, and the count of failures starts again: one more failure does not hold it, two do.
#[test]
fn ac_023_a_worker_its_provider_fails_twice_is_held_until_it_is_retried() {
    let world = World::new();
    let plan = "provider-overloaded,provider-overloaded,completed";
    plan_roles(&world.state, &[("peer", plan)]);
    let env = [("DESCANT_TEST_SECOND_MS", "20")];
    let daemon = Daemon::start_with(&world.state, &env);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "1", "hello");
    eventually("the worker held", || world.held(peer));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(world.batches(peer).len(), 2, "a third offer");
    assert!(pending_again(&world.mail(mail)));
    assert_eq!(world.records("crew", RecordKind::Held).len(), 1);
    let (held, waiting) = alerts(&mut c, &human);
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0]["from"], peer);
    let body = held[0]["body"].as_str().unwrap();
    assert!(
        body.contains(&format!("worker {peer} (role `peer`) is held"))
            && body.contains("\"agent_error\":\"API Error: 529 Overloaded"),
        "{body}"
    );
    // Claude Code says it waits on its provider before each of these turns fails: one alert
    // for each turn, however often it says so (AC-024).
    assert_eq!(waiting.len(), 2, "{waiting:?}");

    // The waiting view: the worker, held, for the Human to retry; its mail, behind it.
    let item = waiting_of(&mut c, &human, "worker", peer);
    assert_eq!(
        (&item["reason"], &item["party"]),
        (&json!("held"), &json!(1))
    );
    assert!(
        item["detail"].as_str().unwrap().contains("retried 0 times"),
        "{item}"
    );
    let item = waiting_of(&mut c, &human, "mail", mail);
    assert_eq!(item["reason"], "recipient_held", "{item}");

    // Kept across a restart, and a stop and start: started again, it is offered nothing.
    drop(c);
    daemon.kill();
    let daemon = Daemon::start_with(&world.state, &env);
    let mut c = daemon.connect();
    assert!(world.held(peer));
    assert_eq!(human.start_again(&mut c, peer), peer);
    let (pid, _, _) = wait_started(&world.state, peer);
    human.stop(&mut c, peer);
    assert_eq!(human.start_again(&mut c, peer), peer);
    eventually("a new process", || {
        started(&world.state, peer).is_some_and(|(again, _, _)| again != pid)
    });
    std::thread::sleep(Duration::from_millis(500));
    assert!(world.held(peer));
    assert_eq!(world.batches(peer).len(), 2, "offered while held");
    assert!(pending_again(&world.mail(mail)));

    // A retry: the batch is offered again, marked. This process plays its plan from the start,
    // so its first turn fails, which alone holds nothing; its second holds it again.
    let answer = human.retry(&mut c, peer);
    assert_eq!(
        answer["result"],
        json!({"participant": peer, "retries": 1}),
        "{answer}"
    );
    eventually("held again", || {
        world.held(peer) && world.batches(peer).len() == 4
    });
    for batch in &world.batches(peer)[2..] {
        assert_eq!(batch[0]["mail"], mail);
        assert_eq!(batch[0]["given_again"], true);
    }
    let item = waiting_of(&mut c, &human, "worker", peer);
    assert!(
        item["detail"].as_str().unwrap().contains("retried 1 time "),
        "{item}"
    );
    assert_eq!(alerts(&mut c, &human).0.len(), 2);
    assert_eq!(world.records("crew", RecordKind::Retry).len(), 1);

    // A second retry: the turn completes, which ends the count of retries.
    let answer = human.retry(&mut c, peer);
    assert_eq!(answer["result"]["retries"], 2, "{answer}");
    world.wait_mail(mail, "acknowledged", acknowledged);
    assert_eq!(world.retries(peer), 0);
    assert!(!world.held(peer));
}

/// Who may retry: the participant that started the worker, three times without a completed
/// turn, and the Human at any time; another participant is refused as for `stop`, and a worker
/// that is not held cannot be retried. The alert goes to the starter while it runs, and the
/// waiting view names it; once it stops, the Human.
#[test]
fn ac_023_only_the_starter_retries_and_a_worker_three_times_at_most() {
    let world = World::new();
    plan_roles(&world.state, &[("peer", "completed")]);
    let daemon = Daemon::start_with(&world.state, &[("DESCANT_TEST_SECOND_MS", "20")]);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let starter = human.start(&mut c, "peer");
    let other = human.start(&mut c, "peer");
    wait_started(&world.state, starter);
    let credential = |worker: u64| {
        std::fs::read_to_string(world.credential_file(worker))
            .unwrap()
            .trim()
            .to_owned()
    };
    let as_worker = |c: &mut Connection, worker: u64, method: &str, args: Value| {
        let mut args = args;
        args["credential"] = json!(credential(worker));
        c.call(method, &args)
    };
    plan_roles(&world.state, &[("peer", "provider-unreachable")]);
    let held = participant(&as_worker(
        &mut c,
        starter,
        "start",
        json!({"role": "peer"}),
    ));
    let mail = human.send(&mut c, held, "1", "hello");
    eventually("the worker held", || world.held(held));
    // Its starter runs: the alert is its, and so is the retry.
    eventually("the alert given to its starter", || {
        world.batches(starter).iter().flatten().any(|m| {
            m["kind"] == "alert"
                && m["from"] == held
                && m["text"].as_str().unwrap().contains("ECONNREFUSED")
        })
    });
    assert_eq!(alerts(&mut c, &human).0.len(), 0);
    let item = waiting_of(&mut c, &human, "worker", held);
    assert_eq!(item["party"], starter, "{item}");

    let answer = as_worker(&mut c, other, "retry", json!({"participant": held}));
    assert_eq!(refusal(&answer), "start_not_allowed", "{answer}");
    let answer = human.retry(&mut c, starter);
    assert_eq!(refusal(&answer), "not_held", "{answer}");
    for n in 1..=3 {
        let answer = as_worker(&mut c, starter, "retry", json!({"participant": held}));
        assert_eq!(answer["result"]["retries"], n, "{answer}");
        eventually(&format!("held after retry {n}"), || world.held(held));
    }
    let answer = as_worker(&mut c, starter, "retry", json!({"participant": held}));
    assert_eq!(refusal(&answer), "retries_exhausted", "{answer}");
    assert!(world.held(held));
    assert!(pending_again(&world.mail(mail)));

    // Its starter stopped: the Human must act, and may retry it still.
    human.stop(&mut c, starter);
    let item = waiting_of(&mut c, &human, "worker", held);
    assert_eq!(item["party"], 1, "{item}");
    let answer = human.retry(&mut c, held);
    assert_eq!(answer["result"]["retries"], 4, "{answer}");
    let refusals = world.records("crew", RecordKind::Refusal);
    for code in ["start_not_allowed", "not_held", "retries_exhausted"] {
        assert!(refusals.iter().any(|r| r.contains(code)), "{refusals:?}");
    }
}

/// A turn that fails at the account's usage limit is not its provider's: it holds nothing and
/// sends no alert, and the mail is offered again until a turn completes.
#[test]
fn ac_023_a_failure_at_the_usage_limit_holds_nothing() {
    let world = World::new();
    let plan = "codex:completed+usage-limit,completed+usage-limit,completed+usage-limit,completed";
    plan_roles(&world.state, &[("peer", plan)]);
    let daemon = Daemon::start_with(&world.state, &[("DESCANT_TEST_SECOND_MS", "20")]);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, "crew", &world.project);
    let peer = human.start(&mut c, "peer");
    let mail = human.send(&mut c, peer, "1", "hello");
    world.wait_mail(mail, "acknowledged", acknowledged);
    assert_eq!(world.batches(peer).len(), 4);
    assert_eq!(
        world.records("crew", RecordKind::Held),
        Vec::<String>::new()
    );
    let (held, waiting) = alerts(&mut c, &human);
    assert!(
        held.is_empty() && waiting.is_empty(),
        "{held:?} {waiting:?}"
    );
}

/// Each agent's recorded failure of its provider holds the worker at the second (WP-001).
#[test]
fn ac_023_each_agents_failure_of_its_provider_holds_its_worker() {
    for plan in [
        "provider-unreachable",
        "codex:provider-overloaded",
        "pi:provider-overloaded",
        "pi:provider-unreachable",
    ] {
        let world = World::new();
        plan_roles(&world.state, &[("peer", plan)]);
        let daemon = Daemon::start_with(&world.state, &[("DESCANT_TEST_SECOND_MS", "20")]);
        let mut c = daemon.connect();
        let human = Human::found(&mut c, &daemon, "crew", &world.project);
        let peer = human.start(&mut c, "peer");
        let mail = human.send(&mut c, peer, "1", "hello");
        eventually(&format!("{plan}: held"), || world.held(peer));
        assert!(pending_again(&world.mail(mail)), "{plan}");
        assert_eq!(world.batches(peer).len(), 2, "{plan}");
        let (held, _) = alerts(&mut c, &human);
        assert_eq!(held.len(), 1, "{plan}: {held:?}");
    }
}

/// AC-024: an agent that says, in a turn, that it waits on its provider gives one alert for
/// that turn however often it says so, and holds nothing.
#[test]
fn ac_024_an_agent_waiting_on_its_provider_gives_one_alert_a_turn_and_no_hold() {
    for (plan, turns) in [
        ("provider-overloaded,completed", 1),
        ("pi:provider-overloaded,completed", 1),
        ("codex:provider-waiting", 2),
    ] {
        let world = World::new();
        plan_roles(&world.state, &[("peer", plan)]);
        let daemon = Daemon::start_with(&world.state, &[("DESCANT_TEST_SECOND_MS", "20")]);
        let mut c = daemon.connect();
        let human = Human::found(&mut c, &daemon, "crew", &world.project);
        let peer = human.start(&mut c, "peer");
        for n in 0..turns {
            let mail = human.send(&mut c, peer, &n.to_string(), "hello");
            world.wait_mail(mail, "acknowledged", acknowledged);
        }
        let (held, waiting) = alerts(&mut c, &human);
        assert!(held.is_empty(), "{plan}: {held:?}");
        assert_eq!(waiting.len(), turns, "{plan}: {waiting:?}");
        for alert in &waiting {
            let body = alert["body"].as_str().unwrap();
            assert!(
                body.contains(&format!(
                    "worker {peer} (role `peer`) is waiting on its model provider"
                )),
                "{plan}: {body}"
            );
        }
        assert!(!world.held(peer), "{plan}");
        assert_eq!(
            world.records("crew", RecordKind::Held),
            Vec::<String>::new(),
            "{plan}"
        );
    }
}
