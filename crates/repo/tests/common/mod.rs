//! A team's repository and a writer's copy of it in a temporary directory, made with the real
//! `git`, and the tests' own Git calls, which stand for what a writer or the Human does.

#![allow(dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use descant_repo::{CommitId, Git, Repository, WorkingCopy};
use tempfile::TempDir;

/// A team's repository at one commit, and a copy of it checked out at that commit.
pub struct Fixture {
    pub dir: TempDir,
    pub git: Git,
    pub repo: Repository,
    pub copy: WorkingCopy,
    pub base: CommitId,
}

impl Fixture {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let team = root.join("team");
        std::fs::create_dir(&team).unwrap();
        run(&team, &["init", "--quiet", "--initial-branch=main"]);
        write(&team.join("a.txt"), "one\n");
        write(&team.join(".gitignore"), "build/\n");
        run(&team, &["add", "--all"]);
        run(&team, &["commit", "--quiet", "--message=base"]);

        let git = Git::default();
        let repo = git.repository_of(&team).unwrap();
        let copy =
            WorkingCopy::new(root.join("copies/t/w/git"), root.join("copies/t/w/tree")).unwrap();
        git.make_copy(&repo, &copy).unwrap();
        let base = git.resolve(&repo, "HEAD").unwrap().unwrap();
        git.checkout_detached(&copy, &base).unwrap();
        Self {
            dir,
            git,
            repo,
            copy,
            base,
        }
    }

    pub fn root(&self) -> PathBuf {
        self.repo.toplevel().parent().unwrap().to_owned()
    }

    /// Commits everything in the copy as its writer would, and returns the new commit.
    pub fn commit_in_copy(&self, message: &str) -> CommitId {
        run(self.copy.tree(), &["add", "--all"]);
        run(
            self.copy.tree(),
            &["commit", "--quiet", &format!("--message={message}")],
        );
        let id = run(self.copy.tree(), &["rev-parse", "HEAD"]);
        CommitId::parse(id.trim()).unwrap()
    }

    /// Sets `key` in the copy's own configuration, as a writer can.
    pub fn plant(&self, key: &str, value: &str) {
        let config = self.copy.git_dir().join("config");
        let config = config.to_str().unwrap();
        run(self.copy.tree(), &["config", "--file", config, key, value]);
    }
}

/// Runs the test's own `git` in `cwd`, with no system or global configuration, a fixed author,
/// and none of the `GIT_*` variables the test inherited; returns what it printed. Panics when it
/// fails.
pub fn run(cwd: &Path, args: &[&str]) -> String {
    let out = command(cwd, args).output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        cwd.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// The test's own `git` call, not yet run.
pub fn command(cwd: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args);
    command
}

pub fn write(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, text).unwrap();
}

/// A program that creates `marker` when run, and does nothing else; the planted tests detect a
/// run by the marker.
pub fn planted_program(dir: &Path, name: &str) -> (PathBuf, PathBuf) {
    let program = dir.join(format!("{name}.sh"));
    let marker = dir.join(format!("{name}.ran"));
    write(
        &program,
        &format!("#!/bin/sh\ntouch '{}'\ncat\n", marker.display()),
    );
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    (program, marker)
}
