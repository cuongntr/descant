//! Verification runs through the control channel (FEAT-004/WP-010): `verify` queues a run that
//! reads `.descant/verification.toml` at the assignment's base and runs it in the team's
//! verification copy at the candidate, its output in a log alone; its result is bound to the
//! commit and announced to the requester; acceptance under `require_verification` needs a
//! passed run of that exact commit or an override; a run killed at its timeout, ended by a
//! signal or over the log cap is untrustworthy; one run per team at a time, in order, and a
//! daemon killed during a run leaves an orphan the next start kills before any queued run.
//! Closing a team with work ends its work in the transaction that closes it, its running run
//! killed and its queued ones cancelled, then removes its copies without following a link out
//! of them, which the next start finishes if the daemon was killed between the two (WP-012).

#![allow(clippy::too_many_lines)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use descant_domain::ids::{AssignmentId, MailId, RunId};
use descant_protocol::StateDir;
use descant_store::{RunEntry, Store};
use serde_json::{Value, json};

mod common;

use common::{Connection, Daemon, eventually, plan_roles};

/// Not a test of its own: the daemon, or a stand-in worker, when this binary is run by
/// [`Daemon::start`].
#[test]
fn daemon_helper() {
    common::run_if_helper();
}

/// The Human leads, verifies and decides, and requires a passed verification of what it
/// accepts; peers write.
const SCORE: &str = r#"descant_score = 1
founder = "lead"

[roles.lead]
may_message = ["peer"]
may_start = ["peer"]
work = ["create", "dispatch", "answer", "decide", "verify"]
require_verification = true

[roles.peer]
max_instances = 4
may_message = ["lead"]
work = ["write"]
isolation = "worktree"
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
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            &format!("--message={message}"),
        ],
    );
    git(tree, &["rev-parse", "HEAD"])
}

/// A state directory, a repository for the team with one commit, and a scratch directory the
/// verification commands write to.
struct World {
    _dir: tempfile::TempDir,
    state: StateDir,
    project: PathBuf,
    scratch: PathBuf,
}

impl Drop for World {
    /// A failed test shows what the daemon reported.
    fn drop(&mut self) {
        if std::thread::panicking() {
            let text = std::fs::read_to_string(common::beside(&self.state).join("daemon.log"))
                .unwrap_or_default();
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
        let scratch = root.join("scratch");
        std::fs::create_dir(&project).unwrap();
        std::fs::create_dir(&scratch).unwrap();
        git(&project, &["init", "--quiet", "--initial-branch=main"]);
        commit(&project, &[("a.txt", Some("one\n"))], "base");
        Self {
            _dir: dir,
            state,
            project,
            scratch,
        }
    }

    /// Commits `definition` as the project's verification file; the new `HEAD`.
    fn define(&self, definition: &str) -> String {
        commit(
            &self.project,
            &[(".descant/verification.toml", Some(definition))],
            "verification",
        )
    }

    fn store(&self) -> Store {
        Store::open(&self.state.database()).unwrap()
    }

    fn team(&self) -> u64 {
        self.store().teams().unwrap()[0].id.get()
    }

    fn tree(&self, worker: u64) -> PathBuf {
        self.state.copy(self.team(), worker).join("tree")
    }

    fn credential(&self, worker: u64) -> String {
        std::fs::read_to_string(self.state.workers().join(format!("{worker}.credential")))
            .unwrap()
            .trim()
            .to_owned()
    }

    fn run(&self, run: u64) -> RunEntry {
        self.store().run(RunId::new(run)).unwrap().unwrap()
    }

    /// Run `run` once it has ended.
    fn ended(&self, run: u64) -> RunEntry {
        eventually(&format!("run {run} to end"), || {
            !matches!(self.run(run).run.state.as_str(), "queued" | "running")
        });
        self.run(run)
    }

    /// The events of assignment `n`: each kind with its details.
    fn events(&self, n: u64) -> Vec<(String, Value)> {
        self.store()
            .events(AssignmentId::new(n), 100)
            .unwrap()
            .into_iter()
            .map(|e| (e.kind, serde_json::from_str(e.details.as_str()).unwrap()))
            .collect()
    }

    /// The `verified` events of assignment `n`, by their details.
    fn results(&self, n: u64) -> Vec<Value> {
        self.events(n)
            .into_iter()
            .filter(|(kind, _)| kind == "verified")
            .map(|(_, details)| details)
            .collect()
    }

    /// The bodies of the notices of `verified` events, to the Human, who asked for the runs.
    fn result_notices(&self) -> Vec<String> {
        self.store()
            .human_mail()
            .unwrap()
            .into_iter()
            .map(|m| m.body.as_str().to_owned())
            .filter(|body| body.starts_with("Descant's verification run"))
            .collect()
    }
}

/// The Human, by its credential and the team's name.
struct Lead {
    credential: String,
}

impl Lead {
    fn call(&self, c: &mut Connection, method: &str, mut args: Value) -> Value {
        args["credential"] = json!(self.credential);
        args["team"] = json!("crew");
        c.call(method, &args)
    }

    fn try_call(&self, c: &mut Connection, method: &str, mut args: Value) -> Option<Value> {
        args["credential"] = json!(self.credential);
        args["team"] = json!("crew");
        c.try_call(method, &args)
    }

    /// A writable assignment of the whole repository at `base`; its number.
    fn writable(&self, c: &mut Connection, base: &str) -> u64 {
        let answer = self.call(
            c,
            "create_assignment",
            json!({"outcome": "Change it.", "base": base, "writable": true, "scope": ["."]}),
        );
        answer["result"]["assignment"]
            .as_u64()
            .unwrap_or_else(|| panic!("{answer}"))
    }

    /// `verify` of assignment `a`; the run's number.
    fn verify(&self, c: &mut Connection, a: u64) -> u64 {
        let answer = self.call(c, "verify", json!({"assignment": a}));
        answer["result"]["run"]
            .as_u64()
            .unwrap_or_else(|| panic!("{answer}"))
    }

    fn accept(&self, c: &mut Connection, a: u64, n: u32, more: &Value) -> Value {
        let mut args = json!({"assignment": a, "decision": "accept", "candidate": n});
        for (k, v) in more.as_object().unwrap() {
            args[k] = v.clone();
        }
        self.call(c, "decide", args)
    }
}

fn refusal(answer: &Value) -> &str {
    answer["error"]["data"]["refusal"]
        .as_str()
        .unwrap_or_else(|| panic!("{answer}"))
}

/// A team under [`SCORE`], the Human leading, with `writers` peers started.
fn team(
    world: &World,
    env: &[(&str, &str)],
    writers: usize,
) -> (Daemon, Connection, Lead, Vec<u64>) {
    plan_roles(&world.state, &[("peer", "completed")]);
    let daemon = Daemon::start_with(&world.state, env);
    let mut c = daemon.connect();
    let found = c.call(
        "team.found",
        &json!({"credential": daemon.human_credential(), "score": "work", "score_text": SCORE,
                "directory": world.project, "name": "crew"}),
    );
    assert!(found["result"].is_object(), "{found}");
    let lead = Lead {
        credential: daemon.human_credential(),
    };
    let peers = (0..writers)
        .map(|_| {
            let answer = lead.call(&mut c, "start", json!({"role": "peer"}));
            answer["result"]["participant"]
                .as_u64()
                .unwrap_or_else(|| panic!("{answer}"))
        })
        .collect();
    (daemon, c, lead, peers)
}

/// Assignment `a`, dispatched to `peer`, whose copy commits `files` and hands it back; the
/// candidate's commit.
fn handed_back(
    world: &World,
    c: &mut Connection,
    lead: &Lead,
    a: u64,
    peer: u64,
    files: &[(&str, Option<&str>)],
) -> String {
    let answer = lead.call(
        c,
        "dispatch",
        json!({"assignment": a, "to": peer.to_string()}),
    );
    assert!(answer.get("result").is_some(), "{answer}");
    hand_back(world, c, a, peer, files)
}

/// `peer`'s copy commits `files` and hands assignment `a` back; the candidate's commit.
fn hand_back(
    world: &World,
    c: &mut Connection,
    a: u64,
    peer: u64,
    files: &[(&str, Option<&str>)],
) -> String {
    let candidate = commit(&world.tree(peer), files, "work");
    let answer = c.call(
        "hand_back",
        &json!({"credential": world.credential(peer), "assignment": a}),
    );
    assert!(answer["result"]["candidate"].is_u64(), "{answer}");
    candidate
}

/// Sends assignment `a` back to its writer.
fn send_back(c: &mut Connection, lead: &Lead, a: u64) {
    let answer = lead.call(
        c,
        "decide",
        json!({"assignment": a, "decision": "send_back", "reason": "Again."}),
    );
    assert_eq!(answer["result"]["state"], "dispatched", "{answer}");
}

/// Abandons handed-back assignment `a`, releasing its writer.
fn abandon(c: &mut Connection, lead: &Lead, a: u64) {
    let answer = lead.call(
        c,
        "decide",
        json!({"assignment": a, "decision": "abandon", "reason": "Done with it."}),
    );
    assert_eq!(answer["result"]["state"], "abandoned", "{answer}");
}

/// A TOML basic string of `text`.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap()
}

/// A definition running `script` with `sh -c`, `$1` the scratch directory.
fn sh(world: &World, script: &str, more: &str) -> String {
    format!(
        "command = [\"sh\", \"-c\", {}, \"sh\", {}]\n{more}",
        quoted(script),
        quoted(world.scratch.to_str().unwrap())
    )
}

/// AC-005 and the announcement: a run passes or fails by its command's exit; its output goes to
/// its log alone, 0600, never to the store or the daemon's log; its command runs with the
/// daemon's environment less the agents' session variables, tagged with its run; its result is
/// an event bound to the candidate's commit, sent to the requester as Descant's notice, and
/// `assignments` shows it with that commit.
#[test]
fn ac_005_a_run_passes_or_fails_by_its_exit_and_its_result_is_shown_with_its_commit() {
    let world = World::new();
    let base = world.define(&sh(
        &world,
        "echo out-0b1c; echo err-0b1c >&2; env > \"$1/env\"; test -e pass",
        "",
    ));
    let env = [
        ("CLAUDECODE", "1"),
        ("PI_SESSION_ID", "s"),
        ("DESCANT_TEST_KEPT", "kept"),
    ];
    let (daemon, mut c, lead, peers) = team(&world, &env, 1);
    let a = lead.writable(&mut c, &base);
    let first = handed_back(
        &world,
        &mut c,
        &lead,
        a,
        peers[0],
        &[("b.txt", Some("b\n"))],
    );
    let queued = lead.call(&mut c, "verify", json!({"assignment": a}));
    assert_eq!(queued["result"]["commit"], first, "{queued}");
    let run = queued["result"]["run"].as_u64().unwrap();
    let ended = world.ended(run);
    assert_eq!(ended.run.state, "failed");
    assert_eq!(ended.exit_code, Some(1));
    assert_eq!(ended.run.commit.as_str(), first);
    assert_eq!(ended.keep_ignored, Some(false));

    // The log, and only the log, holds the output.
    let log_path = world.state.verification_log(run);
    assert_eq!(ended.log.as_deref(), log_path.to_str());
    let log = std::fs::read_to_string(&log_path).unwrap();
    assert!(
        log.contains("out-0b1c") && log.contains("err-0b1c"),
        "{log}"
    );
    let mode = std::fs::metadata(&log_path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    for file in [
        world.state.database(),
        common::beside(&world.state).join("daemon.log"),
    ] {
        let bytes = std::fs::read(&file).unwrap_or_default();
        assert!(
            !bytes.windows(8).any(|w| w == b"out-0b1c"),
            "{} holds the output",
            file.display()
        );
    }
    // The daemon's environment, less the agents' session variables, with the run's tag.
    let env = std::fs::read_to_string(world.scratch.join("env")).unwrap();
    assert!(env.contains("DESCANT_TEST_KEPT=kept"), "{env}");
    assert!(
        !env.contains("CLAUDECODE=") && !env.contains("PI_SESSION_ID="),
        "{env}"
    );
    assert!(
        env.lines()
            .any(|l| l.starts_with("DESCANT_VERIFICATION=") && l.ends_with(&format!("-{run}"))),
        "{env}"
    );
    assert!(!env.contains("DESCANT_WORKER="), "{env}");

    // The result: an event with its commit, and Descant's notice to the requester.
    assert_eq!(
        world.results(a),
        [json!({"run": run, "commit": first, "result": "failed"})]
    );
    eventually("the result's notice", || world.result_notices().len() == 1);
    let notice = &world.result_notices()[0];
    assert!(notice.contains(&format!("on commit {first}")), "{notice}");
    assert!(notice.contains("ended: failed"), "{notice}");

    // The writer is sent back, and its second candidate passes.
    send_back(&mut c, &lead, a);
    let second = hand_back(&world, &mut c, a, peers[0], &[("pass", Some(""))]);
    let run = lead.verify(&mut c, a);
    assert_eq!(world.ended(run).run.state, "passed");
    let shown = lead.call(&mut c, "assignments", json!({"assignment": a}));
    let runs = &shown["result"]["assignments"][0]["verifications"];
    assert_eq!(runs[0]["commit"], first, "{shown}");
    assert_eq!(runs[0]["state"], "failed", "{shown}");
    assert_eq!(runs[0]["exit_code"], 1, "{shown}");
    assert_eq!(runs[1]["commit"], second, "{shown}");
    assert_eq!(runs[1]["state"], "passed", "{shown}");
    // A result is in no list without its commit.
    for r in runs.as_array().unwrap() {
        assert!(r["commit"].as_str().is_some_and(|c| c.len() == 40), "{r}");
    }

    // The log is the Human's to read; a worker is refused.
    let log = c.call(
        "verification.log",
        &json!({"credential": daemon.human_credential(), "run": run}),
    );
    assert_eq!(log["result"]["commit"], second, "{log}");
    assert_eq!(log["result"]["state"], "passed", "{log}");
    let refused = c.call(
        "verification.log",
        &json!({"credential": world.credential(peers[0]), "run": run}),
    );
    assert_eq!(refusal(&refused), "not_registered", "{refused}");
    let refused = c.call(
        "verify",
        &json!({"credential": world.credential(peers[0]), "assignment": a}),
    );
    assert_eq!(refusal(&refused), "work_not_allowed", "{refused}");
}

/// AC-007: under `require_verification`, accepting a candidate with no run, with a failed run,
/// with an untrustworthy one (ended by a signal), or with a passed run of an earlier candidate
/// only, is refused; with an override and a reason it is accepted and the record names the
/// override; a passed run of the exact commit accepts it with `verified` true.
#[test]
fn ac_007_acceptance_needs_a_passed_run_of_that_exact_commit_or_an_override() {
    let world = World::new();
    let base = world.define(&sh(
        &world,
        "if [ -e pass ]; then exit 0; elif [ -e die ]; then kill -KILL $$; else exit 1; fi",
        "",
    ));
    let (_daemon, mut c, lead, peers) = team(&world, &[], 1);
    let a = lead.writable(&mut c, &base);
    handed_back(&world, &mut c, &lead, a, peers[0], &[("pass", Some(""))]);
    let unverified = |answer: &Value| {
        assert_eq!(refusal(answer), "override_needed", "{answer}");
        let said = answer["error"]["message"].as_str().unwrap();
        assert!(said.contains("no passed verification"), "{said}");
    };
    // None run.
    unverified(&lead.accept(&mut c, a, 1, &json!({})));
    let run = lead.verify(&mut c, a);
    assert_eq!(world.ended(run).run.state, "passed");

    // A second candidate that fails: the earlier pass does not cover it.
    send_back(&mut c, &lead, a);
    hand_back(&world, &mut c, a, peers[0], &[("pass", None)]);
    unverified(&lead.accept(&mut c, a, 2, &json!({})));
    let run = lead.verify(&mut c, a);
    assert_eq!(world.ended(run).run.state, "failed");
    unverified(&lead.accept(&mut c, a, 2, &json!({})));

    // A third ended by a signal: untrustworthy.
    send_back(&mut c, &lead, a);
    hand_back(&world, &mut c, a, peers[0], &[("die", Some(""))]);
    let run = lead.verify(&mut c, a);
    let ended = world.ended(run);
    assert_eq!(ended.run.state, "untrustworthy");
    assert!(
        ended
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("signal 9")),
        "{ended:?}"
    );
    unverified(&lead.accept(&mut c, a, 3, &json!({})));
    let answer = lead.accept(
        &mut c,
        a,
        3,
        &json!({"override": true, "reason": "Checked by hand."}),
    );
    assert_eq!(answer["result"]["state"], "accepted", "{answer}");
    let (kind, details) = world.events(a).pop().unwrap();
    assert_eq!(kind, "accepted");
    assert_eq!(
        details,
        json!({"candidate": 3, "verified": false, "override_covers": ["unverified"],
               "override_reason": "Checked by hand."})
    );

    // A passed run of the exact commit accepts without an override.
    let b = lead.writable(&mut c, &base);
    handed_back(
        &world,
        &mut c,
        &lead,
        b,
        peers[0],
        &[("pass", Some("")), ("x", Some(""))],
    );
    let run = lead.verify(&mut c, b);
    assert_eq!(world.ended(run).run.state, "passed");
    let answer = lead.accept(&mut c, b, 1, &json!({}));
    assert_eq!(answer["result"]["state"], "accepted", "{answer}");
    let (_, details) = world.events(b).pop().unwrap();
    assert_eq!(details, json!({"candidate": 1, "verified": true}));
}

/// AC-005: a run killed at its timeout, with what it left running, and a run whose log goes
/// over the cap of 64 MiB are untrustworthy; the log keeps the cap and no more.
#[test]
fn ac_005_a_run_killed_at_its_timeout_or_over_the_log_cap_is_untrustworthy() {
    let world = World::new();
    let base = world.define(&sh(
        &world,
        "if [ -e big ]; then head -c 67108865 /dev/zero; exit 0; fi; \
         sleep 300 & echo $! > \"$1/left.part\"; mv \"$1/left.part\" \"$1/left\"; wait",
        "timeout_minutes = 3\n",
    ));
    // A minute of the definition is a second here.
    let (_daemon, mut c, lead, peers) = team(&world, &[("DESCANT_TEST_MINUTE_MS", "1000")], 1);
    let a = lead.writable(&mut c, &base);
    handed_back(
        &world,
        &mut c,
        &lead,
        a,
        peers[0],
        &[("b.txt", Some("b\n"))],
    );
    let began = std::time::Instant::now();
    let run = lead.verify(&mut c, a);
    let ended = world.ended(run);
    assert!(began.elapsed() >= std::time::Duration::from_secs(3));
    assert_eq!(ended.run.state, "untrustworthy");
    assert!(
        ended
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("timeout of 3 minute")),
        "{ended:?}"
    );
    let left: u32 = std::fs::read_to_string(world.scratch.join("left"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    eventually("what the run left to be killed", || !common::alive(left));

    send_back(&mut c, &lead, a);
    hand_back(&world, &mut c, a, peers[0], &[("big", Some(""))]);
    let run = lead.verify(&mut c, a);
    let ended = world.ended(run);
    assert_eq!(ended.run.state, "untrustworthy", "{ended:?}");
    assert!(
        ended
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("cap of 64 MiB")),
        "{ended:?}"
    );
    let size = std::fs::metadata(world.state.verification_log(run))
        .unwrap()
        .len();
    assert_eq!(size, 64 * 1024 * 1024);
    let refused = lead.accept(&mut c, a, 2, &json!({}));
    assert_eq!(refusal(&refused), "override_needed", "{refused}");
}

/// AC-005 and D-013: a candidate that changes the verification file is run by the definition at
/// its base; a base without the file, or with one that does not parse, gives `undefined` with
/// the reason, and no log.
#[test]
fn ac_005_the_definition_is_read_at_the_base_and_a_missing_or_broken_one_is_undefined() {
    let world = World::new();
    let none = git(&world.project, &["rev-parse", "HEAD"]);
    let broken = world.define("command = \"make\n");
    let good = world.define(&sh(&world, "test ! -e bad", ""));
    let (_daemon, mut c, lead, peers) = team(&world, &[], 1);

    let a = lead.writable(&mut c, &good);
    handed_back(
        &world,
        &mut c,
        &lead,
        a,
        peers[0],
        &[
            ("bad", Some("")),
            (".descant/verification.toml", Some("command = [\"true\"]\n")),
        ],
    );
    let run = lead.verify(&mut c, a);
    let ended = world.ended(run);
    assert_eq!(
        ended.run.state, "failed",
        "the base's definition ran: {ended:?}"
    );
    abandon(&mut c, &lead, a);

    for (base, why) in [
        (&none, "has no .descant/verification.toml"),
        (&broken, "not TOML"),
    ] {
        let a = lead.writable(&mut c, base);
        handed_back(
            &world,
            &mut c,
            &lead,
            a,
            peers[0],
            &[("c.txt", Some("c\n"))],
        );
        let run = lead.verify(&mut c, a);
        let ended = world.ended(run);
        assert_eq!(ended.run.state, "undefined", "{ended:?}");
        assert!(
            ended.detail.as_deref().is_some_and(|d| d.contains(why)),
            "{ended:?}"
        );
        assert_eq!(ended.log, None);
        assert_eq!(
            world.results(a),
            [
                json!({"run": run, "commit": world.run(run).run.commit.as_str(),
                    "result": "undefined"})
            ]
        );
        let refused = lead.accept(&mut c, a, 1, &json!({}));
        assert_eq!(refusal(&refused), "override_needed", "{refused}");
        abandon(&mut c, &lead, a);
    }
}

/// D-013's `keep_ignored`: kept, an ignored file a run made is there for the next run of the
/// copy, and the run records it; by default ignored files are removed, and recorded so. An
/// untracked file that is not ignored is removed either way.
#[test]
fn keep_ignored_keeps_ignored_files_between_runs_and_is_recorded() {
    let world = World::new();
    commit(
        &world.project,
        &[(".gitignore", Some("target/\n"))],
        "ignore",
    );
    let script = "if [ -e untracked ]; then exit 7; fi; if [ -e target/stamp ]; then exit 0; fi; \
                  mkdir -p target; touch target/stamp untracked; exit 1";
    let kept = world.define(&sh(&world, script, "keep_ignored = true\n"));
    let removed = world.define(&sh(&world, script, ""));
    let (_daemon, mut c, lead, peers) = team(&world, &[], 1);
    for (base, keep, second) in [(&kept, true, "passed"), (&removed, false, "failed")] {
        let a = lead.writable(&mut c, base);
        handed_back(
            &world,
            &mut c,
            &lead,
            a,
            peers[0],
            &[("d.txt", Some("d\n"))],
        );
        let first = lead.verify(&mut c, a);
        let ended = world.ended(first);
        assert_eq!(ended.run.state, "failed", "{keep}: {ended:?}");
        assert_eq!(ended.keep_ignored, Some(keep));
        let run = lead.verify(&mut c, a);
        let ended = world.ended(run);
        assert_eq!(ended.run.state, second, "{keep}: {ended:?}");
        assert_eq!(ended.keep_ignored, Some(keep));
        abandon(&mut c, &lead, a);
    }
}

/// One run per team at a time, in the order they were queued.
#[test]
fn a_teams_runs_go_one_at_a_time_in_order() {
    let world = World::new();
    let base = world.define(&sh(
        &world,
        "echo start ${DESCANT_VERIFICATION##*-} >> \"$1/order\"; sleep 0.3; \
         echo end ${DESCANT_VERIFICATION##*-} >> \"$1/order\"",
        "",
    ));
    let (_daemon, mut c, lead, peers) = team(&world, &[], 1);
    let a = lead.writable(&mut c, &base);
    handed_back(
        &world,
        &mut c,
        &lead,
        a,
        peers[0],
        &[("b.txt", Some("b\n"))],
    );
    let runs: Vec<u64> = (0..3).map(|_| lead.verify(&mut c, a)).collect();
    for &run in &runs {
        assert_eq!(world.ended(run).run.state, "passed");
    }
    let order = std::fs::read_to_string(world.scratch.join("order")).unwrap();
    let expected: Vec<String> = runs
        .iter()
        .flat_map(|run| [format!("start {run}"), format!("end {run}")])
        .collect();
    assert_eq!(order.lines().collect::<Vec<_>>(), expected);
}

/// The definition of [`ac_017_*`]'s runs: the first leaves its process running, as `sleep`, and
/// writes its pid; a later one passes only if that process is gone.
fn orphan_definition(world: &World) -> String {
    sh(
        world,
        "if [ ! -e \"$1/orphan\" ]; then echo $$ > \"$1/orphan.part\"; mv \"$1/orphan.part\" \"$1/orphan\"; exec sleep 300; fi; \
         if kill -0 \"$(cat \"$1/orphan\")\" 2>/dev/null; then exit 3; fi; exit 0",
        "",
    )
}

/// AC-017 for verification: the daemon killed during a run leaves its process running; the
/// next start kills it before any queued run starts, records the run untrustworthy with a
/// notice, and keeps the queued run, which then runs and passes.
#[test]
fn ac_017_a_run_cut_by_a_killed_daemon_is_untrustworthy_and_its_orphan_dies_first() {
    let world = World::new();
    let base = world.define(&orphan_definition(&world));
    let (daemon, mut c, lead, peers) = team(&world, &[], 1);
    let a = lead.writable(&mut c, &base);
    let commit = handed_back(
        &world,
        &mut c,
        &lead,
        a,
        peers[0],
        &[("b.txt", Some("b\n"))],
    );
    let first = lead.verify(&mut c, a);
    let orphan = world.scratch.join("orphan");
    eventually("the first run's process", || orphan.exists());
    let second = lead.verify(&mut c, a);
    drop(c);
    daemon.kill();
    let pid: u32 = std::fs::read_to_string(&orphan)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(common::alive(pid), "the run outlives its killed daemon");
    assert_eq!(world.run(first).run.state, "running");
    assert_eq!(world.run(second).run.state, "queued");

    let _daemon = Daemon::start(&world.state);
    let ended = world.ended(first);
    assert_eq!(ended.run.state, "untrustworthy");
    assert!(
        ended
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("daemon")),
        "{ended:?}"
    );
    assert_eq!(
        world.ended(second).run.state,
        "passed",
        "the orphan died first"
    );
    assert!(!common::alive(pid));
    assert_eq!(
        world.results(a),
        [
            json!({"run": first, "commit": commit, "result": "untrustworthy"}),
            json!({"run": second, "commit": commit, "result": "passed"}),
        ]
    );
    eventually("both results' notices", || {
        world.result_notices().len() == 2
    });
}

/// AC-003 for a run's record: the daemon killed while it queues a run, after queuing it, once
/// the run is marked running, once its command is started, while its result is written, and
/// after; after a restart the run and its event are both there or neither, a run whose end was
/// not seen is untrustworthy, and each result has its one notice.
#[test]
fn ac_003_a_daemon_killed_at_each_step_of_a_runs_record_leaves_both_or_neither() {
    for (variable, point, queued, result) in [
        ("DESCANT_TEST_CRASH_POINT", "event", false, None),
        ("DESCANT_CRASH_AFTER", "verify", true, Some("passed")),
        (
            "DESCANT_CRASH_AFTER",
            "run_started",
            true,
            Some("untrustworthy"),
        ),
        (
            "DESCANT_CRASH_AFTER",
            "run_spawned",
            true,
            Some("untrustworthy"),
        ),
        (
            "DESCANT_TEST_CRASH_POINT",
            "notice",
            true,
            Some("untrustworthy"),
        ),
        ("DESCANT_CRASH_AFTER", "verified", true, Some("passed")),
    ] {
        let world = World::new();
        let base = world.define(&sh(&world, "sleep 0.5", ""));
        let (daemon, mut c, lead, peers) = team(&world, &[], 1);
        let a = lead.writable(&mut c, &base);
        let commit = handed_back(
            &world,
            &mut c,
            &lead,
            a,
            peers[0],
            &[("b.txt", Some("b\n"))],
        );
        drop(c);
        daemon.kill();

        let daemon = Daemon::start_with(&world.state, &[(variable, point)]);
        let mut c = daemon.connect();
        // The call is answered before a later step's kill, or not at all.
        let _ = lead.try_call(&mut c, "verify", json!({"assignment": a}));
        daemon.wait_crashed();

        let _daemon = Daemon::start(&world.state);
        let kinds: Vec<String> = world.events(a).into_iter().map(|(k, _)| k).collect();
        let runs = world.store().runs_of(AssignmentId::new(a)).unwrap();
        if !queued {
            assert_eq!(runs, [], "{point}");
            assert_eq!(
                kinds.last().map(String::as_str),
                Some("handed_back"),
                "{point}"
            );
            continue;
        }
        assert_eq!(runs.len(), 1, "{point}");
        let run = runs[0].run.id.get();
        let ended = world.ended(run);
        assert_eq!(Some(ended.run.state.as_str()), result, "{point}: {ended:?}");
        assert_eq!(
            world.results(a),
            [json!({"run": run, "commit": commit, "result": result.unwrap()})],
            "{point}"
        );
        eventually("one notice of the result", || {
            world.result_notices().len() == 1
        });
    }
}

/// A daemon stopped while a run runs kills the run's processes and records it untrustworthy;
/// a queued run stays queued and runs at the next start.
#[test]
fn a_daemon_that_stops_kills_its_run_and_keeps_the_queued_ones() {
    let world = World::new();
    let base = world.define(&orphan_definition(&world));
    let (daemon, mut c, lead, peers) = team(&world, &[], 1);
    let a = lead.writable(&mut c, &base);
    handed_back(
        &world,
        &mut c,
        &lead,
        a,
        peers[0],
        &[("b.txt", Some("b\n"))],
    );
    let first = lead.verify(&mut c, a);
    let orphan = world.scratch.join("orphan");
    eventually("the first run's process", || orphan.exists());
    let second = lead.verify(&mut c, a);
    drop(c);
    drop(daemon);
    let pid: u32 = std::fs::read_to_string(&orphan)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(!common::alive(pid));
    let ended = world.run(first);
    assert_eq!(ended.run.state, "untrustworthy");
    assert!(
        ended
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("daemon stopped")),
        "{ended:?}"
    );
    assert_eq!(world.run(second).run.state, "queued");
    let _daemon = Daemon::start(&world.state);
    assert_eq!(world.ended(second).run.state, "passed");
}

impl Lead {
    /// A writable assignment of `scope` at `base`; its number.
    fn writable_in(&self, c: &mut Connection, base: &str, scope: &[&str]) -> u64 {
        let answer = self.call(
            c,
            "create_assignment",
            json!({"outcome": "Change it.", "base": base, "writable": true, "scope": scope}),
        );
        answer["result"]["assignment"]
            .as_u64()
            .unwrap_or_else(|| panic!("{answer}"))
    }

    fn dispatch(&self, c: &mut Connection, a: u64, to: u64) {
        let answer = self.call(
            c,
            "dispatch",
            json!({"assignment": a, "to": to.to_string()}),
        );
        assert!(answer.get("result").is_some(), "{answer}");
    }

    fn close(&self, c: &mut Connection) -> Value {
        self.call(c, "team.close", json!({}))
    }
}

impl World {
    /// How many mails the store holds.
    fn mail_count(&self) -> usize {
        let store = self.store();
        (1..=200)
            .filter(|&m| store.mail(MailId::new(m)).unwrap().is_some())
            .count()
    }

    /// The kinds of assignment `n`'s events.
    fn kinds(&self, n: u64) -> Vec<String> {
        self.events(n).into_iter().map(|(kind, _)| kind).collect()
    }

    /// The team's leases that hold their scope, as (assignment, holder, state).
    fn holding(&self) -> Vec<(u64, u64, &'static str)> {
        let store = self.store();
        let team = store.teams().unwrap()[0].id;
        let mut holding: Vec<_> = store
            .holding_leases(team)
            .unwrap()
            .into_iter()
            .map(|l| (l.assignment.get(), l.holder.get(), l.state.name()))
            .collect();
        holding.sort_unstable();
        holding
    }

    /// The team's own directory of copies.
    fn copies(&self) -> PathBuf {
        self.state.copies().join(self.team().to_string())
    }

    fn closed(&self) -> bool {
        self.store().teams().unwrap()[0].closed
    }
}

/// Closing a team with work (FEAT-004 design, "Closing a team with work"): with a verification
/// running, another queued, a handed-back writer's lease and a dispatched writer's lease live,
/// and an assignment created, `team.close` abandons every open assignment with the reason "team
/// closed" and no notice, releases both leases, cancels the queued run and records the running
/// one untrustworthy, its process killed, all in the transaction that closes the team; then it
/// removes the team's copies. A symbolic link out of a copy, to a directory that must survive,
/// is removed and not followed, as is one put beside the copies; refs and logs stay.
#[test]
fn closing_a_team_with_work_ends_its_work_in_one_transaction_then_removes_its_copies() {
    let world = World::new();
    let base = world.define(&orphan_definition(&world));
    let (_daemon, mut c, lead, peers) = team(&world, &[], 2);
    let handed = lead.writable_in(&mut c, &base, &["a"]);
    handed_back(
        &world,
        &mut c,
        &lead,
        handed,
        peers[0],
        &[("a/x.txt", Some("x\n"))],
    );
    let first = lead.verify(&mut c, handed);
    let orphan = world.scratch.join("orphan");
    eventually("the first run's process", || orphan.exists());
    let second = lead.verify(&mut c, handed);
    let dispatched = lead.writable_in(&mut c, &base, &["b"]);
    lead.dispatch(&mut c, dispatched, peers[1]);
    let created = lead.writable_in(&mut c, &base, &["c"]);
    assert_eq!(
        world.holding(),
        [(handed, peers[0], "live"), (dispatched, peers[1], "live")]
    );
    // A directory outside the state directory, which links out of a copy and beside the
    // copies name.
    let outside = world.scratch.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("keep.txt"), "keep\n").unwrap();
    std::os::unix::fs::symlink(&outside, world.tree(peers[1]).join("out")).unwrap();
    std::os::unix::fs::symlink(&outside, world.copies().join("out")).unwrap();
    let team = world.team();
    let refs = git(
        &world.project,
        &["for-each-ref", &format!("refs/descant/{team}/")],
    );
    assert_ne!(refs, "");
    let pid: u32 = std::fs::read_to_string(&orphan)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mails = world.mail_count();

    let answer = lead.close(&mut c);
    assert_eq!(answer["result"]["workers"], 2, "{answer}");
    assert!(world.closed());
    for a in [handed, dispatched, created] {
        let (kind, details) = world.events(a).pop().unwrap();
        assert_eq!(
            (kind.as_str(), &details),
            ("abandoned", &json!({"reason": "team closed"})),
            "{a}"
        );
        let event = world.store().events(AssignmentId::new(a), 100).unwrap();
        assert_eq!(event.last().unwrap().actor, None, "Descant acted");
    }
    assert_eq!(world.mail_count(), mails, "no notice");
    assert_eq!(world.holding(), []);
    for (a, peer) in [(handed, peers[0]), (dispatched, peers[1])] {
        let lease = world
            .store()
            .latest_lease(
                AssignmentId::new(a),
                descant_domain::ids::ParticipantId::new(peer),
            )
            .unwrap()
            .unwrap();
        assert_eq!(lease.state.name(), "released");
    }
    let ended = world.run(first);
    assert_eq!(ended.run.state, "untrustworthy");
    assert_eq!(
        ended.detail.as_deref(),
        Some("the team was closed during the run")
    );
    assert!(ended.log.is_some(), "{ended:?}");
    assert!(world.state.verification_log(first).exists());
    assert_eq!(world.run(second).run.state, "cancelled");
    assert!(!common::alive(pid), "the running run is killed");
    assert!(world.kinds(handed).contains(&"verified".to_owned()));
    // Its copies are gone, what they linked to is not, and refs and logs stay.
    assert!(std::fs::symlink_metadata(world.copies()).is_err());
    assert_eq!(
        std::fs::read_to_string(outside.join("keep.txt")).unwrap(),
        "keep\n"
    );
    assert_eq!(
        git(
            &world.project,
            &["for-each-ref", &format!("refs/descant/{team}/")]
        ),
        refs
    );
    let store = world.store();
    let record = store
        .records(store.teams().unwrap()[0].id)
        .unwrap()
        .into_iter()
        .map(|r| r.detail)
        .find(|d| d.starts_with("the team was closed"))
        .unwrap();
    assert!(
        record.contains(
            "3 assignments abandoned, 2 leases released, 1 queued verification runs cancelled, \
             1 running run ended"
        ),
        "{record}"
    );
}

/// AC-003 for closing a team with work: the daemon killed inside the transaction that closes it
/// leaves the team open with its work as it was, which a later close ends; killed after it,
/// before the copies are removed, leaves the team closed with its work ended, and the next start
/// removes the copies.
#[test]
fn ac_003_a_daemon_killed_at_each_step_of_closing_a_team_with_work_leaves_all_or_nothing() {
    for (variable, point, closed) in [
        ("DESCANT_TEST_CRASH_POINT", "event", false),
        ("DESCANT_TEST_CRASH_POINT", "close_abandoned", false),
        ("DESCANT_TEST_CRASH_POINT", "close", false),
        ("DESCANT_CRASH_AFTER", "closed", true),
    ] {
        let world = World::new();
        let (daemon, mut c, lead, peers) = team(&world, &[], 1);
        let base = git(&world.project, &["rev-parse", "HEAD"]);
        let dispatched = lead.writable_in(&mut c, &base, &["a"]);
        lead.dispatch(&mut c, dispatched, peers[0]);
        let created = lead.writable_in(&mut c, &base, &["b"]);
        drop(c);
        drop(daemon);
        assert!(world.copies().exists());

        let daemon = Daemon::start_with(&world.state, &[(variable, point)]);
        let mut c = daemon.connect();
        assert_eq!(
            lead.try_call(&mut c, "team.close", json!({})),
            None,
            "{point}"
        );
        daemon.wait_crashed();
        assert_eq!(world.closed(), closed, "{point}");
        assert!(world.copies().exists(), "{point}: not yet removed");
        if closed {
            assert_eq!(world.kinds(dispatched).last().unwrap(), "abandoned");
            assert_eq!(world.kinds(created).last().unwrap(), "abandoned");
            assert_eq!(world.holding(), [], "{point}");
        } else {
            assert_eq!(
                world.kinds(dispatched),
                ["created", "dispatched"],
                "{point}"
            );
            assert_eq!(world.kinds(created), ["created"], "{point}");
            assert_eq!(world.holding(), [(dispatched, peers[0], "live")], "{point}");
        }

        let daemon = Daemon::start(&world.state);
        if closed {
            // The start finished the removal.
            assert!(
                std::fs::symlink_metadata(world.copies()).is_err(),
                "{point}"
            );
        } else {
            let mut c = daemon.connect();
            assert!(lead.close(&mut c).get("result").is_some(), "{point}");
            assert!(
                std::fs::symlink_metadata(world.copies()).is_err(),
                "{point}"
            );
            assert_eq!(world.holding(), [], "{point}");
        }
        for a in [dispatched, created] {
            let kinds = world.kinds(a);
            assert_eq!(
                kinds.iter().filter(|k| *k == "abandoned").count(),
                1,
                "{point}: {kinds:?}"
            );
        }
    }
}

/// The team's open assignment in `status` (and `view`, which gives what `status` does).
fn open_assignment(c: &mut Connection, lead: &Lead, method: &str, a: u64) -> Value {
    let answer = c.call(method, &json!({"credential": lead.credential}));
    let team = &answer["result"]["teams"][0];
    team["work"]["assignments"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .find(|x| x["assignment"] == a)
        .cloned()
        .unwrap_or_else(|| panic!("assignment {a} not in {answer}"))
}

/// WP-015: `status` and `view` give each open assignment of a team with work rules with the
/// lease it holds and its holder's level, its latest candidate, and its latest verification run
/// with the commit it ran on; each worker with its level.
#[test]
fn status_and_view_give_each_open_assignment_with_its_lease_candidate_and_run() {
    let world = World::new();
    let base = world.define(&sh(&world, "true", ""));
    let (_daemon, mut c, lead, peers) = team(&world, &[], 1);
    let peer = peers[0];
    let a = lead.writable(&mut c, &base);
    for method in ["status", "view"] {
        let shown = open_assignment(&mut c, &lead, method, a);
        assert_eq!(shown["state"], "created", "{shown}");
        assert!(shown.get("lease").is_none(), "{shown}");
    }
    let answer = lead.call(
        &mut c,
        "dispatch",
        json!({"assignment": a, "to": peer.to_string()}),
    );
    assert!(answer.get("result").is_some(), "{answer}");
    let shown = open_assignment(&mut c, &lead, "status", a);
    assert_eq!(shown["state"], "dispatched", "{shown}");
    assert_eq!(shown["assignee"], peer, "{shown}");
    assert_eq!(shown["lease"]["holder"], peer, "{shown}");
    assert_eq!(shown["lease"]["state"], "live", "{shown}");
    assert_eq!(shown["lease"]["isolation"], "worktree", "{shown}");

    let candidate = hand_back(&world, &mut c, a, peer, &[("b.txt", Some("b\n"))]);
    let run = lead.verify(&mut c, a);
    assert_eq!(world.ended(run).run.state, "passed");
    for method in ["status", "view"] {
        let shown = open_assignment(&mut c, &lead, method, a);
        assert_eq!(shown["state"], "handed_back", "{shown}");
        assert_eq!(shown["candidate"]["candidate"], 1, "{shown}");
        assert_eq!(shown["candidate"]["commit"], candidate, "{shown}");
        assert_eq!(shown["candidate"]["contested"], 0, "{shown}");
        assert_eq!(shown["verification"]["run"], run, "{shown}");
        assert_eq!(shown["verification"]["state"], "passed", "{shown}");
        assert_eq!(shown["verification"]["commit"], candidate, "{shown}");
    }
    let status = c.call("status", &json!({"credential": lead.credential}));
    let writer = &status["result"]["teams"][0]["participants"][1];
    assert_eq!(writer["isolation"], "worktree", "{status}");

    // Accepted, it is final and leaves the list.
    let accepted = lead.accept(&mut c, a, 1, &json!({}));
    assert_eq!(accepted["result"]["state"], "accepted", "{accepted}");
    let status = c.call("status", &json!({"credential": lead.credential}));
    assert_eq!(
        status["result"]["teams"][0]["work"],
        json!({"assignments": []}),
        "{status}"
    );
}
