//! Assignments as the Human meets them from the terminal, and as a worker's tools reach them
//! (FEAT-004/WP-006, WP-007): `descant team found` refuses a score with work rules outside a Git
//! repository, and `descant assignment create|dispatch|answer|decide|abandon|reclaim|list|show`
//! and the work tools of `descant mcp` carry read-only assignments through their lifecycle,
//! refused with the same codes; a writable one is dispatched (WP-008); `descant assignment verify` queues a
//! run and `descant verification log` prints its result, with its commit, and its log (WP-010).

#![allow(clippy::too_many_lines)]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;

mod common;

use common::mcp::Mcp;
use common::{Home, stderr};

/// The Human leads; a coordinator creates and dispatches too; peers write.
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
may_message = ["lead"]
work = ["write"]
"#;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", stderr(&out));
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A repository with one commit, beside the Home's state directory; and the score's file.
fn repository(home: &Home) -> (PathBuf, PathBuf) {
    let root = home.state.parent().unwrap();
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "--quiet", "--message=base"]);
    let score = root.join("work.toml");
    std::fs::write(&score, SCORE).unwrap();
    (repo.canonicalize().unwrap(), score)
}

/// Every tool a worker may list: a server serving them all shows what the daemon itself refuses.
const ALL_TOOLS: &str = "team,send,start,retry,create_assignment,dispatch,ask,answer,hand_back,\
                         verify,decide,abandon,reclaim,assignments";

/// A worker's `descant mcp`, with its credential file, serving `tools`.
fn serve(home: &Home, worker: u64, tools: &str) -> Mcp {
    let mut command = Command::new(env!("CARGO_BIN_EXE_descant"));
    command
        .args(["mcp", "--tools", tools, "--credential-file"])
        .arg(home.state.join(format!("workers/{worker}.credential")))
        .env("DESCANT_STATE_DIR", &home.state);
    Mcp::spawn(command)
}

#[test]
fn a_score_with_work_rules_founds_only_inside_a_repository() {
    let home = Home::new();
    let outside = tempfile::tempdir().unwrap();
    let out = home.descant_in(outside.path(), &["team", "found", "slp"]);
    assert!(!out.status.success());
    let said = stderr(&out);
    assert!(said.contains("not_a_repository"), "{said}");
    assert!(said.contains("found the team from inside one"), "{said}");
    // A conversation-only score founds there; the refused one left nothing.
    let out = home.descant_in(outside.path(), &["team", "found", "lead-peer"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let status = home.ok(&["daemon", "status"]);
    assert!(!status.contains("slp"), "{status}");
    // Inside a repository, it founds.
    let (repo, _) = repository(&home);
    let out = home.descant_in(&repo, &["team", "found", "slp"]);
    assert!(out.status.success(), "{}", stderr(&out));
}

#[test]
fn the_human_creates_dispatches_lists_and_shows_assignments_and_a_worker_uses_its_tools() {
    let home = Home::new();
    let (repo, score) = repository(&home);
    let base = git(&repo, &["rev-parse", "HEAD"]);
    let out = home.descant_in(&repo, &["team", "found", score.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));
    let peer = home.start(&["peer"]);
    let coord = home.start(&["coord"]);
    // `descant: <code>: <message>`
    let code = |args: &[&str]| home.refused(args).split(": ").nth(1).unwrap().to_owned();

    assert_eq!(
        home.ok(&["assignment", "create", "Find where the batch is written."]),
        format!("assignment 1, base {base}\n")
    );
    assert_eq!(
        home.ok(&["assignment", "dispatch", "1", "--to", "peer"]),
        format!("assignment 1 dispatched to participant {peer}, notice mail 1\n")
    );
    assert_eq!(
        code(&["assignment", "dispatch", "1", "--to", "peer"]),
        "wrong_state"
    );
    assert_eq!(
        code(&["assignment", "dispatch", "9", "--to", "peer"]),
        "unknown_assignment"
    );
    assert_eq!(
        home.ok(&["assignment", "list"]),
        format!(
            "assignment 1 dispatched (read-only, assignee {peer}): Find where the batch is \
             written.\n"
        )
    );
    let shown = home.ok(&["assignment", "show", "1"]);
    for line in [
        format!("  base {base}, created by participant 1"),
        "  dispatched by participant 1".to_owned(),
        "    Find where the batch is written.".to_owned(),
        "created by participant 1 {}".to_owned(),
        format!("dispatched by participant 1 {{\"to\":{peer}}}"),
    ] {
        assert!(shown.contains(&line), "{line}: {shown}");
    }
    assert_eq!(code(&["assignment", "show", "9"]), "unknown_assignment");
    // The base is any revision Git resolves; one it does not is refused before anything.
    let said = home.refused(&["assignment", "create", "--base", "nope", "x"]);
    assert!(said.contains("`nope` names no commit"), "{said}");

    // A writable one is created with its scope, and dispatched to the peer, whose copy is put
    // on its branch (FEAT-004/WP-008).
    assert_eq!(
        home.ok(&[
            "assignment",
            "create",
            "--writable",
            "--scope",
            "src",
            "Fix it."
        ]),
        format!("assignment 2, base {base}\n")
    );
    assert_eq!(
        home.ok(&["assignment", "dispatch", "2", "--to", "peer"]),
        format!("assignment 2 dispatched to participant {peer}, notice mail 2\n")
    );
    let shown = home.ok(&["assignment", "show", "2"]);
    assert!(shown.contains(r#""branch":"descant/1/2""#), "{shown}");

    // The peer's tools: it lists, and may neither create nor dispatch, with the CLI's codes.
    let mut tools = serve(&home, peer, ALL_TOOLS);
    let listed = tools.call("assignments", &json!({})).unwrap();
    let states: Vec<&str> = listed["assignments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["state"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["dispatched", "dispatched"], "{listed}");
    let shown = tools
        .call("assignments", &json!({"assignment": 1}))
        .unwrap();
    assert_eq!(
        shown["assignments"][0]["history"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        tools.refused(
            "create_assignment",
            &json!({"outcome": "x", "base": "HEAD"})
        ),
        "work_not_allowed"
    );
    assert_eq!(
        tools.refused("dispatch", &json!({"assignment": 2, "to": "peer"})),
        "work_not_allowed"
    );
    // The coordinator's: it creates and dispatches.
    let mut tools = serve(&home, coord, ALL_TOOLS);
    let created = tools
        .call(
            "create_assignment",
            &json!({"outcome": "Read the log.", "base": "main"}),
        )
        .unwrap();
    assert_eq!(created, json!({"assignment": 3, "base": base}));
    let dispatched = tools
        .call(
            "dispatch",
            &json!({"assignment": 3, "to": peer.to_string()}),
        )
        .unwrap();
    assert_eq!(
        dispatched,
        json!({"assignment": 3, "to": peer, "notice": 3})
    );

    // Each refusal is in the team's record, shown by `status`.
    let shown_status = home.ok(&["status"]);
    for refused in [
        "wrong_state: dispatch",
        "unknown_assignment: assignments",
        "work_not_allowed: create_assignment",
        "work_not_allowed: dispatch",
    ] {
        assert!(shown_status.contains(refused), "{refused}: {shown_status}");
    }
}

/// The read-only lifecycle from the terminal and a worker's tools: the peer asks and hands
/// back through `descant mcp`; the Human answers, sends back, accepts, abandons and reclaims
/// with `descant assignment`, each answered with the notices it mailed, and refused with the
/// codes the tools get.
#[test]
fn the_human_answers_decides_and_abandons_and_a_worker_asks_and_hands_back() {
    let home = Home::new();
    let (repo, score) = repository(&home);
    let out = home.descant_in(&repo, &["team", "found", score.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));
    let peer = home.start(&["peer"]);
    let code = |args: &[&str]| home.refused(args).split(": ").nth(1).unwrap().to_owned();
    home.ok(&["assignment", "create", "Find where the batch is written."]);
    home.ok(&["assignment", "dispatch", "1", "--to", "peer"]);
    // The peer's tools, as the daemon chose them for its role.
    let mut tools = serve(
        &home,
        peer,
        "team,send,start,retry,ask,hand_back,assignments",
    );

    let asked = tools
        .call("ask", &json!({"assignment": 1, "text": "Which writer?"}))
        .unwrap();
    assert_eq!(asked["state"], "dispatched", "{asked}");
    assert_eq!(asked["notices"][0]["to"], 1, "{asked}");
    let answered = home.ok(&["assignment", "answer", "1", "The daemon's."]);
    assert!(
        answered.starts_with("assignment 1 dispatched, event ")
            && answered.ends_with(&format!(" to participant {peer}\n")),
        "{answered}"
    );
    let handed = tools
        .call(
            "hand_back",
            &json!({"assignment": 1, "text": "In delivery.rs."}),
        )
        .unwrap();
    assert_eq!(handed["state"], "handed_back", "{handed}");
    // The Human's inbox shows the handback, by its kind.
    let inbox = home.ok(&["inbox"]);
    assert!(inbox.contains("In delivery.rs."), "{inbox}");

    // A send back needs its reason.
    let said = home.refused(&["assignment", "decide", "1", "send-back"]);
    assert!(said.contains("give a reason"), "{said}");
    let sent_back = home.ok(&[
        "assignment",
        "decide",
        "1",
        "send-back",
        "--reason",
        "Name the line.",
    ]);
    assert!(
        sent_back.starts_with("assignment 1 dispatched, event "),
        "{sent_back}"
    );
    tools
        .call("hand_back", &json!({"assignment": 1, "text": "Line 40."}))
        .unwrap();
    let accepted = home.ok(&["assignment", "decide", "1", "accept"]);
    assert!(
        accepted.starts_with("assignment 1 accepted, event "),
        "{accepted}"
    );
    assert_eq!(
        code(&["assignment", "decide", "1", "accept"]),
        "wrong_state"
    );
    // The peer may not decide, and its server does not even list it.
    let listed = tools.request("tools/list", &json!({}));
    assert!(!listed.to_string().contains("\"decide\""), "{listed}");

    // Abandoned before any dispatch: no one to tell.
    home.ok(&["assignment", "create", "Never mind."]);
    assert_eq!(
        home.ok(&["assignment", "abandon", "2", "Not needed."])
            .split("; ")
            .nth(1),
        Some("no notice\n")
    );
    assert_eq!(
        code(&["assignment", "abandon", "9", "x"]),
        "unknown_assignment"
    );
    assert_eq!(code(&["assignment", "answer", "2", "x"]), "wrong_state");
    let shown = home.ok(&["assignment", "show", "1"]);
    for kind in [
        "asked by participant",
        "answered by participant 1",
        "handed_back by participant",
        "sent_back by participant 1",
        "accepted by participant 1",
    ] {
        assert!(shown.contains(kind), "{kind}: {shown}");
    }
    // The peer's own calls, refused by the daemon whatever its server lists.
    let mut all = serve(&home, peer, ALL_TOOLS);
    assert_eq!(
        all.refused("answer", &json!({"assignment": 1, "text": "x"})),
        "work_not_allowed"
    );
    assert_eq!(
        all.refused("abandon", &json!({"assignment": 1, "reason": "x"})),
        "work_not_allowed"
    );
    assert_eq!(
        all.refused("reclaim", &json!({"assignment": 1})),
        "work_not_allowed"
    );

    // Reclaimed from the terminal (WP-012): refused for an accepted one, and while its
    // assignee runs; once it is stopped, the assignment is created again, its assignee told.
    assert_eq!(code(&["assignment", "reclaim", "1"]), "wrong_state");
    assert_eq!(code(&["assignment", "reclaim", "9"]), "unknown_assignment");
    home.ok(&["assignment", "create", "Look again."]);
    home.ok(&["assignment", "dispatch", "3", "--to", "peer"]);
    assert_eq!(code(&["assignment", "reclaim", "3"]), "holder_running");
    home.ok(&["stop", &peer.to_string()]);
    let reclaimed = home.ok(&["assignment", "reclaim", "3"]);
    assert!(
        reclaimed.starts_with("assignment 3 created, event ")
            && reclaimed.ends_with(&format!(" to participant {peer}\n")),
        "{reclaimed}"
    );
}

/// A writable assignment from the terminal and a writer's tools (FEAT-004/WP-009): the peer
/// commits in its copy and hands back through `descant mcp`, refused `copy_dirty` before it
/// commits; the Human accepts the candidate by its number with `descant assignment decide
/// --candidate`, refused `not_latest` for another; `--override` needs `--reason`.
#[test]
fn the_human_accepts_a_writers_candidate_by_its_number() {
    let home = Home::new();
    let (repo, score) = repository(&home);
    let out = home.descant_in(&repo, &["team", "found", score.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));
    let peer = home.start(&["peer"]);
    let code = |args: &[&str]| home.refused(args).split(": ").nth(1).unwrap().to_owned();
    home.ok(&[
        "assignment",
        "create",
        "--writable",
        "--scope",
        "src",
        "Add the parser.",
    ]);
    home.ok(&["assignment", "dispatch", "1", "--to", "peer"]);
    let tree = home.state.join(format!("copies/1/{peer}/tree"));
    std::fs::create_dir(tree.join("src")).unwrap();
    std::fs::write(tree.join("src/parse.rs"), "fn parse() {}\n").unwrap();
    let mut tools = serve(
        &home,
        peer,
        "team,send,start,retry,ask,hand_back,assignments",
    );
    assert_eq!(
        tools.refused("hand_back", &json!({"assignment": 1})),
        "copy_dirty"
    );
    git(&tree, &["add", "src/parse.rs"]);
    git(&tree, &["commit", "--quiet", "--message=parser"]);
    let handed = tools.call("hand_back", &json!({"assignment": 1})).unwrap();
    assert_eq!(handed["state"], "handed_back", "{handed}");
    assert_eq!(handed["candidate"], 1, "{handed}");

    assert_eq!(
        code(&["assignment", "decide", "1", "accept", "--candidate", "2"]),
        "not_latest"
    );
    let said = home.refused(&["assignment", "decide", "1", "accept", "--override"]);
    assert!(said.contains("--reason"), "{said}");
    let accepted = home.ok(&["assignment", "decide", "1", "accept", "--candidate", "1"]);
    assert!(
        accepted.starts_with("assignment 1 accepted, event "),
        "{accepted}"
    );
    let shown = home.ok(&["assignment", "show", "1"]);
    assert!(
        shown.contains(r#"accepted by participant 1 {"candidate":1,"verified":false}"#),
        "{shown}"
    );
    assert!(shown.contains(r#""paths":["src/parse.rs"]"#), "{shown}");
}

/// `descant assignment verify` queues a run of the latest candidate; `descant verification log`
/// prints its result with the commit it ran on, then its log; `descant assignment show` lists
/// each run with its commit (FEAT-004/WP-010, AC-005).
#[test]
fn the_human_verifies_a_candidate_and_reads_its_log() {
    let home = Home::new();
    let (repo, score) = repository(&home);
    std::fs::write(
        &score,
        SCORE.replace(
            r#"work = ["create", "dispatch", "answer", "decide"]"#,
            r#"work = ["create", "dispatch", "answer", "decide", "verify"]"#,
        ),
    )
    .unwrap();
    std::fs::create_dir(repo.join(".descant")).unwrap();
    std::fs::write(
        repo.join(".descant/verification.toml"),
        "command = [\"sh\", \"-c\", \"echo hello-from-the-log\"]\n",
    )
    .unwrap();
    git(&repo, &["add", ".descant"]);
    git(&repo, &["commit", "--quiet", "--message=verification"]);
    let out = home.descant_in(&repo, &["team", "found", score.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));
    // The trust it asks for is said as the team is founded (design, "Security").
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains("verification runs the command this repository names")
            && said.contains("as you"),
        "{said}"
    );
    let peer = home.start(&["peer"]);
    home.ok(&[
        "assignment",
        "create",
        "--writable",
        "--scope",
        ".",
        "Add b.",
    ]);
    home.ok(&["assignment", "dispatch", "1", "--to", "peer"]);
    let tree = home.state.join(format!("copies/1/{peer}/tree"));
    std::fs::write(tree.join("b.txt"), "b\n").unwrap();
    git(&tree, &["add", "b.txt"]);
    git(&tree, &["commit", "--quiet", "--message=b"]);
    let commit = git(&tree, &["rev-parse", "HEAD"]);
    let mut tools = serve(
        &home,
        peer,
        "team,send,start,retry,ask,hand_back,assignments",
    );
    tools.call("hand_back", &json!({"assignment": 1})).unwrap();

    assert_eq!(
        home.ok(&["assignment", "verify", "1"]),
        format!(
            "verification run 1 of assignment 1 queued, on commit {commit}; the result comes as \
             a notice\n"
        )
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let log = loop {
        let log = home.ok(&["verification", "log", "1"]);
        if !log.contains(": queued") && !log.contains(": running") {
            break log;
        }
        assert!(std::time::Instant::now() < deadline, "{log}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert_eq!(
        log,
        format!(
            "run 1 on commit {commit}: passed, exit code 0, ignored files removed\n--- log ---\n\
             hello-from-the-log\n"
        )
    );
    let shown = home.ok(&["assignment", "show", "1"]);
    assert!(
        shown.contains(&format!(
            "verifications:\n    run 1 on commit {commit}: passed"
        )),
        "{shown}"
    );
    let said = home.refused(&["verification", "log", "9"]);
    assert!(said.contains("no verification run 9"), "{said}");
}

/// AC-010 for `start` and `status` (FEAT-004/WP-011): a writer of the shipped `lead-reviewer`
/// starts at `worktree`, and `start` says in plain words what that level does not prevent;
/// `status` shows each worker's level; no text calls a level containment.
#[test]
fn start_shows_a_writers_level_and_what_worktree_does_not_prevent() {
    let home = Home::new();
    let (repo, _) = repository(&home);
    let out = home.descant_in(&repo, &["team", "found", "lead-reviewer"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let said = home.ok(&["start", "peer"]);
    let (first, rest) = said.split_once('\n').unwrap();
    let peer = first
        .strip_prefix("participant ")
        .and_then(|rest| rest.strip_suffix(", isolation worktree"))
        .unwrap_or_else(|| panic!("{said}"));
    assert_eq!(
        rest.trim_end(),
        "isolation `worktree` contains nothing: the writer works in a copy of its own but can \
         write anywhere you can, the team's repository and other copies included; a lease and a \
         scope prevent collisions between cooperating writers, and the checks at handback \
         detect what a writer changed in its own copy, not elsewhere."
    );
    let reviewer = home.start(&["reviewer"]);
    let status = home.ok(&["status"]);
    assert!(
        status.contains(&format!(
            "    {peer} peer: claude-code, running, isolation worktree"
        )),
        "{status}"
    );
    assert!(
        status.contains(&format!(
            "    {reviewer} reviewer: claude-code, running, isolation none"
        )),
        "{status}"
    );
    for text in [&said, &status] {
        assert!(!text.to_lowercase().contains("containment"), "{text}");
    }
}
