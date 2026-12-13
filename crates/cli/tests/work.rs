//! Assignments as the Human meets them from the terminal, and as a worker's tools reach them
//! (FEAT-004/WP-006): `descant team found` refuses a score with work rules outside a Git
//! repository, and `descant assignment create|dispatch|list|show` and the work tools of `descant
//! mcp` create, dispatch and list read-only assignments, refused with the same codes.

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

/// A worker's `descant mcp`, with its credential file.
fn serve(home: &Home, worker: u64) -> Mcp {
    let mut command = Command::new(env!("CARGO_BIN_EXE_descant"));
    command
        .args(["mcp", "--credential-file"])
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

    // A writable one is created with its scope, and its dispatch refused for now.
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
    let said = home.refused(&["assignment", "dispatch", "2", "--to", "peer"]);
    assert!(
        said.contains("work_not_allowed") && said.contains("not available yet"),
        "{said}"
    );

    // The peer's tools: it lists, and may neither create nor dispatch, with the CLI's codes.
    let mut tools = serve(&home, peer);
    let listed = tools.call("assignments", &json!({})).unwrap();
    let states: Vec<&str> = listed["assignments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["state"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["created", "dispatched"], "{listed}");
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
    let mut tools = serve(&home, coord);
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
        json!({"assignment": 3, "to": peer, "notice": 2})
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
