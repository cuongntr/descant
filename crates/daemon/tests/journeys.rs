//! FEAT-004's journey "Delegate, verify and accept one assignment" with stand-in agents
//! (WP-016), under the shipped `slp` and `lead-reviewer`: a coordinator creates a writable
//! assignment at an exact base and dispatches it; the writer is told in its next turn, asks one
//! question and is told the answer in its next turn; it commits in its copy and hands back; the
//! deciding role is told in its next turn, has Descant verify the candidate with the definition
//! committed at the base, is told the result, and accepts. The record shows the same commit at
//! handback, verification and acceptance, and after the team is closed and its copies removed the
//! candidate is still reachable by its ref in the team's repository.
//!
//! No agent runs: each worker's stand-in completes its turns, and the test makes the calls its
//! agent would make, with the worker's credential. `cargo xtask offline` runs this target with no
//! network (REQ-027); the same journey with the real agents is in `real_journeys.rs`.

use std::path::{Path, PathBuf};
use std::process::Command;

use descant_domain::ids::{MailId, RunId};
use descant_domain::mail::MailState;
use descant_protocol::StateDir;
use descant_store::Store;
use serde_json::{Value, json};

mod common;

use common::{Connection, Daemon, eventually, given, plan_roles};

/// Not a test of its own: the daemon, or a stand-in worker, when this binary is run by
/// [`Daemon::start`].
#[test]
fn daemon_helper() {
    common::run_if_helper();
}

/// The word the writer must ask for, and the verification checks.
const WORD: &str = "marigold";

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

/// A state directory and the team's repository, whose one commit defines the verification: the
/// file `src/word.txt` holds [`WORD`].
struct World {
    _dir: tempfile::TempDir,
    state: StateDir,
    project: PathBuf,
    base: String,
}

impl Drop for World {
    /// A failed test shows what the daemon reported.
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
        std::fs::create_dir_all(project.join(".descant")).unwrap();
        git(&project, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(project.join("README.md"), "# Project\n").unwrap();
        std::fs::write(
            project.join(".descant/verification.toml"),
            format!("command = [\"grep\", \"-qx\", \"{WORD}\", \"src/word.txt\"]\n"),
        )
        .unwrap();
        git(&project, &["add", "--all"]);
        git(&project, &["commit", "--quiet", "--message=base"]);
        let base = git(&project, &["rev-parse", "HEAD"]);
        Self {
            _dir: dir,
            state,
            project,
            base,
        }
    }

    fn store(&self) -> Store {
        Store::open(&self.state.database()).unwrap()
    }

    fn team(&self) -> u64 {
        self.store().teams().unwrap()[0].id.get()
    }

    fn credential(&self, worker: u64) -> String {
        std::fs::read_to_string(self.state.workers().join(format!("{worker}.credential")))
            .unwrap()
            .trim()
            .to_owned()
    }

    /// Every mail the stand-in of `worker` was given, in order.
    fn given(&self, worker: u64) -> Vec<Value> {
        given(&self.state, worker)
            .iter()
            .filter_map(|line| {
                let text = line["message"]["content"].as_str()?;
                serde_json::from_str::<Vec<Value>>(&text[text.find('[').unwrap()..]).ok()
            })
            .flatten()
            .collect()
    }

    /// Mail `mail` as the stand-in of `worker` was given it, once its turn acknowledged it.
    fn given_to(&self, worker: u64, mail: u64) -> Value {
        eventually(&format!("mail {mail} acknowledged by {worker}"), || {
            let row = self.store().mail(MailId::new(mail)).unwrap().unwrap().row();
            matches!(row.state, MailState::Acknowledged(_))
        });
        self.given(worker)
            .into_iter()
            .find(|m| m["mail"] == mail)
            .unwrap_or_else(|| panic!("mail {mail} was not given to {worker}"))
    }
}

/// A participant making calls: the Human by its credential and the team's name, or a worker by
/// its credential alone.
struct Caller {
    id: u64,
    credential: String,
    team: Option<&'static str>,
}

impl Caller {
    fn call(&self, c: &mut Connection, method: &str, mut args: Value) -> Value {
        args["credential"] = json!(self.credential);
        if let Some(team) = self.team {
            args["team"] = json!(team);
        }
        let answer = c.call(method, &args);
        assert!(answer.get("result").is_some(), "{method}: {answer}");
        answer["result"].clone()
    }

    fn start(&self, c: &mut Connection, world: &World, role: &str) -> Caller {
        let id = self.call(c, "start", json!({"role": role}))["participant"]
            .as_u64()
            .unwrap();
        Caller {
            id,
            credential: world.credential(id),
            team: None,
        }
    }
}

/// The one notice of a transition's `answer` to `to`.
fn notice_to(answer: &Value, to: u64) -> u64 {
    // A dispatch answers with its one notice and its assignee.
    if answer["to"] == to {
        return answer["notice"].as_u64().unwrap();
    }
    answer["notices"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .find(|n| n["to"] == to)
        .and_then(|n| n["mail"].as_u64())
        .unwrap_or_else(|| panic!("no notice to {to}: {answer}"))
}

/// Who plays each part of the journey in one team.
struct Cast {
    human: Caller,
    /// Creates, dispatches and answers.
    lead: Caller,
    /// Verifies and decides.
    decider: Caller,
    writer: Caller,
}

/// Founds team `crew` from the shipped `score` in the world's repository, the Human founding it.
fn found(c: &mut Connection, daemon: &Daemon, world: &World, score: &str) {
    let text = descant_score::shipped(score).unwrap();
    let answer = c.call(
        "team.found",
        &json!({"credential": daemon.human_credential(), "score": score, "score_text": text,
                "prompts": common::shipped_prompts(score), "directory": world.project,
                "name": "crew"}),
    );
    assert!(answer["result"].is_object(), "{answer}");
}

fn human(daemon: &Daemon) -> Caller {
    Caller {
        id: 1,
        credential: daemon.human_credential(),
        team: Some("crew"),
    }
}

/// The journey, the team founded and its cast started: the assignment's number.
fn delegate_verify_and_accept(world: &World, c: &mut Connection, cast: &Cast) -> u64 {
    let Cast {
        human,
        lead,
        decider,
        writer,
    } = cast;
    let team = world.team();

    // The coordinator creates the assignment at the exact base, with a scope, and dispatches it.
    let created = lead.call(
        c,
        "create_assignment",
        json!({"outcome": "Write src/word.txt: the word to write is the answer to your question.",
               "base": world.base, "writable": true, "scope": ["src"]}),
    );
    let a = created["assignment"].as_u64().unwrap();
    let dispatched = lead.call(
        c,
        "dispatch",
        json!({"assignment": a, "to": writer.id.to_string()}),
    );
    let task = world.given_to(writer.id, notice_to(&dispatched, writer.id));
    assert_eq!(task["kind"], "task", "{task}");
    let branch = format!("descant/{team}/{a}");
    assert!(task["text"].as_str().unwrap().contains(&branch), "{task}");
    let tree = world.state.copy(team, writer.id).join("tree");
    assert_eq!(git(&tree, &["rev-parse", "HEAD"]), world.base);
    assert_eq!(git(&tree, &["branch", "--show-current"]), branch);

    // One question; the answer arrives as mail in the writer's next turn.
    let asked = writer.call(
        c,
        "ask",
        json!({"assignment": a, "text": "Which word do I write?"}),
    );
    let question = notice_to(&asked, lead.id);
    if lead.id == human.id {
        let inbox = human.call(c, "inbox", json!({}));
        let mail = inbox["mails"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["mail"] == question)
            .unwrap_or_else(|| panic!("the question is not in the inbox: {inbox}"));
        assert_eq!(mail["kind"], "ask", "{mail}");
    } else {
        let given = world.given_to(lead.id, question);
        assert_eq!(given["kind"], "ask", "{given}");
    }
    let answered = lead.call(
        c,
        "answer",
        json!({"assignment": a, "text": format!("Write {WORD}.")}),
    );
    let answer = world.given_to(writer.id, notice_to(&answered, writer.id));
    assert!(answer["text"].as_str().unwrap().contains(WORD), "{answer}");

    // The writer commits in its copy and hands back; Descant reads the commit and its paths.
    std::fs::create_dir_all(tree.join("src")).unwrap();
    std::fs::write(tree.join("src/word.txt"), format!("{WORD}\n")).unwrap();
    git(&tree, &["add", "src/word.txt"]);
    git(&tree, &["commit", "--quiet", "--message=word"]);
    let commit = git(&tree, &["rev-parse", "HEAD"]);
    let handed = writer.call(c, "hand_back", json!({"assignment": a}));
    assert_eq!(handed["candidate"], 1, "{handed}");
    // The deciding role is told in the turn where that mail is delivered.
    let handback = world.given_to(decider.id, notice_to(&handed, decider.id));
    assert_eq!(handback["kind"], "handback", "{handback}");
    assert!(
        handback["text"].as_str().unwrap().contains(&commit),
        "{handback}"
    );

    // It has Descant verify that candidate, and is told the result.
    let queued = decider.call(c, "verify", json!({"assignment": a}));
    assert_eq!(queued["commit"], commit, "{queued}");
    let run = queued["run"].as_u64().unwrap();
    eventually("the run's result", || {
        let run = world.store().run(RunId::new(run)).unwrap().unwrap();
        !matches!(run.run.state.as_str(), "queued" | "running")
    });
    let told = format!("run {run} of assignment {a}, on commit {commit}, ended: passed");
    eventually("the result given to the decider", || {
        world
            .given(decider.id)
            .iter()
            .any(|m| m["text"].as_str().is_some_and(|t| t.contains(&told)))
    });

    let accepted = decider.call(
        c,
        "decide",
        json!({"assignment": a, "decision": "accept", "candidate": 1}),
    );
    assert_eq!(accepted["state"], "accepted", "{accepted}");
    a
}

/// The record, read through `assignments`: the same commit at handback, verification and
/// acceptance, each by whom the cast says; the team's own branch and working tree as they were.
/// The candidate's commit.
fn same_commit_throughout(world: &World, c: &mut Connection, cast: &Cast, a: u64) -> String {
    let shown = cast.human.call(c, "assignments", json!({"assignment": a}));
    let assignment = &shown["assignments"][0];
    assert_eq!(assignment["state"], "accepted", "{shown}");
    assert_eq!(assignment["base"], world.base, "{shown}");
    let events: Vec<(String, u64, Value)> = assignment["history"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["kind"].as_str().unwrap().to_owned(),
                e["actor"].as_u64().unwrap_or(0),
                serde_json::from_str(e["details"].as_str().unwrap()).unwrap(),
            )
        })
        .collect();
    let kinds: Vec<(&str, u64)> = events.iter().map(|(k, by, _)| (k.as_str(), *by)).collect();
    let (lead, decider, writer) = (cast.lead.id, cast.decider.id, cast.writer.id);
    assert_eq!(
        kinds,
        [
            ("created", lead),
            ("dispatched", lead),
            ("asked", writer),
            ("answered", lead),
            ("handed_back", writer),
            ("verification_queued", decider),
            ("verified", 0),
            ("accepted", decider),
        ],
        "{shown}"
    );
    let details = |kind: &str| &events.iter().find(|(k, _, _)| k == kind).unwrap().2;
    let commit = details("handed_back")["commit"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(details("handed_back")["paths"], json!(["src/word.txt"]));
    assert_eq!(details("verified")["commit"], commit);
    assert_eq!(details("verified")["result"], "passed");
    assert_eq!(
        details("accepted"),
        &json!({"candidate": 1, "verified": true}),
        "{shown}"
    );
    let runs = assignment["verifications"].as_array().unwrap();
    assert_eq!(runs.len(), 1, "{shown}");
    assert_eq!(
        (&runs[0]["commit"], &runs[0]["state"]),
        (&json!(commit), &json!("passed"))
    );
    assert_eq!(git(&world.project, &["rev-parse", "HEAD"]), world.base);
    assert_eq!(git(&world.project, &["status", "--porcelain"]), "");
    commit
}

/// The Human closes the team: its copies are removed, and the candidate stays reachable by its
/// ref in the team's repository.
fn reachable_after_the_copies_go(world: &World, c: &mut Connection, human: &Caller, a: u64) {
    let team = world.team();
    let commit = {
        let store = world.store();
        let events = store
            .events(descant_domain::ids::AssignmentId::new(a), 100)
            .unwrap();
        let handed = events.iter().find(|e| e.kind == "handed_back").unwrap();
        let details: Value = serde_json::from_str(handed.details.as_str()).unwrap();
        details["commit"].as_str().unwrap().to_owned()
    };
    assert!(world.state.copies().join(team.to_string()).is_dir());
    human.call(c, "team.close", json!({}));
    eventually("the team's copies removed", || {
        std::fs::symlink_metadata(world.state.copies().join(team.to_string())).is_err()
    });
    let reference = format!("refs/descant/{team}/{a}/{commit}");
    assert_eq!(git(&world.project, &["rev-parse", &reference]), commit);
    assert_eq!(git(&world.project, &["cat-file", "-t", &commit]), "commit");
    assert_eq!(git(&world.project, &["rev-parse", "HEAD"]), world.base);
}

/// Under `slp`: the Human founds the team as the supervisor and starts the lead; the lead starts
/// a peer, creates, dispatches, answers, verifies and accepts; the peer asks and hands back.
#[test]
fn the_delegate_journey_passes_under_slp_with_stand_ins() {
    let world = World::new();
    plan_roles(
        &world.state,
        &[("lead", "completed"), ("peer", "completed")],
    );
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    found(&mut c, &daemon, &world, "slp");
    let supervisor = human(&daemon);
    let lead = supervisor.start(&mut c, &world, "lead");
    let writer = lead.start(&mut c, &world, "peer");
    let cast = Cast {
        human: supervisor,
        decider: Caller {
            id: lead.id,
            credential: lead.credential.clone(),
            team: None,
        },
        lead,
        writer,
    };
    let a = delegate_verify_and_accept(&world, &mut c, &cast);
    same_commit_throughout(&world, &mut c, &cast, a);
    // The supervisor was told nothing of the work.
    let inbox = cast.human.call(&mut c, "inbox", json!({}));
    assert_eq!(inbox["mails"], json!([]), "{inbox}");
    reachable_after_the_copies_go(&world, &mut c, &cast.human, a);
}

/// Under `lead-reviewer`: the Human founds the team as the lead, starts a peer and the reviewer,
/// creates, dispatches and answers; the peer asks and hands back; the reviewer, which requires a
/// passed verification, verifies and accepts.
#[test]
fn the_delegate_journey_passes_under_lead_reviewer_with_stand_ins() {
    let world = World::new();
    plan_roles(
        &world.state,
        &[("peer", "completed"), ("reviewer", "completed")],
    );
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    found(&mut c, &daemon, &world, "lead-reviewer");
    let lead = human(&daemon);
    let writer = lead.start(&mut c, &world, "peer");
    let reviewer = lead.start(&mut c, &world, "reviewer");
    let cast = Cast {
        human: human(&daemon),
        lead,
        decider: reviewer,
        writer,
    };
    let a = delegate_verify_and_accept(&world, &mut c, &cast);
    same_commit_throughout(&world, &mut c, &cast, a);
    reachable_after_the_copies_go(&world, &mut c, &cast.human, a);
}
