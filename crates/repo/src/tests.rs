//! The hardened settings by themselves (FEAT-004 design, "Security", and RISK-007): a writer
//! may change its copy's configuration between the allowlist check and the call, so each call is
//! run here with the check skipped, against a copy with a planted key, and must still run no
//! planted program and act on the Git directory and working tree its caller named.
//!
//! A clean or smudge filter is the one plant these settings do not cover: a filter's name is the
//! writer's to choose, so no fixed `-c` setting can turn it off. Only the allowlist check stops
//! it (tests/planted.rs).

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{CommitId, Git, Repository, WorkingCopy};

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    git: Git,
    repo: Repository,
    copy: WorkingCopy,
    base: CommitId,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let team = root.join("team");
        std::fs::create_dir(&team).unwrap();
        run(&team, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(team.join("a.txt"), "one\n").unwrap();
        run(&team, &["add", "--all"]);
        run(&team, &["commit", "--quiet", "--message=base"]);
        let mut git = Git::default();
        let repo = git.repository_of(&team).unwrap();
        let copy = WorkingCopy::new(root.join("copy/git"), root.join("copy/tree")).unwrap();
        git.make_copy(&repo, &copy).unwrap();
        let base = git.resolve(&repo, "HEAD").unwrap().unwrap();
        git.checkout_detached(&copy, &base).unwrap();
        git.unchecked = true;
        Self {
            _dir: dir,
            root,
            git,
            repo,
            copy,
            base,
        }
    }

    fn plant(&self, key: &str, value: &str) {
        let config = self.copy.git_dir().join("config");
        run(
            self.copy.tree(),
            &["config", "--file", config.to_str().unwrap(), key, value],
        );
    }

    /// A program that creates a marker when it runs; returns both paths.
    fn program(&self, name: &str) -> (PathBuf, PathBuf) {
        let program = self.root.join(format!("{name}.sh"));
        let marker = self.root.join(format!("{name}.ran"));
        std::fs::write(
            &program,
            format!("#!/bin/sh\ntouch '{}'\ncat\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        (program, marker)
    }

    fn dirty(&self) {
        std::fs::write(self.copy.tree().join("a.txt"), "changed\n").unwrap();
        std::fs::write(self.copy.tree().join("untracked.txt"), "new\n").unwrap();
    }

    /// Every call on a copy, each of which must succeed.
    fn every_call(&self) {
        let (git, copy) = (&self.git, &self.copy);
        assert_ne!(git.status(copy).unwrap(), Vec::<PathBuf>::new());
        git.reset_hard(copy).unwrap();
        git.clean(copy, false).unwrap();
        git.checkout_detached(copy, &self.base).unwrap();
        git.checkout_branch(copy, "descant/t1/a1", &self.base)
            .unwrap();
        assert_eq!(
            git.current_branch(copy).unwrap().as_deref(),
            Some("descant/t1/a1")
        );
        assert_eq!(
            git.resolve_in_copy(copy, "HEAD").unwrap(),
            Some(self.base.clone())
        );
        assert!(git.is_ancestor(copy, &self.base, &self.base).unwrap());
        let reference = format!("refs/descant/t1/a1/{}", self.base);
        git.fetch_into(&self.repo, copy, &self.base, &reference)
            .unwrap();
        // A diff on the copy, which Descant does not make, run as hardened as the others.
        self.dirty();
        let out = self
            .git
            .hardened_on(copy)
            .args(["diff", "--no-ext-diff", "--no-textconv"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        // Without `--no-ext-diff`, `-c diff.external=` does not turn the external diff off: Git
        // tries to run an empty command and stops. It runs nothing, which is what matters here.
        let out = self.git.hardened_on(copy).args(["diff"]).output().unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("external diff died"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn run(cwd: &Path, args: &[&str]) -> String {
    let out = command(cwd, args).output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn command(cwd: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
        .current_dir(cwd)
        .stdin(Stdio::null())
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

#[test]
fn a_hook_never_runs() {
    let fx = Fixture::new();
    let (program, marker) = fx.program("hook");
    let hooks = fx.copy.git_dir().join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    for hook in [
        "post-checkout",
        "reference-transaction",
        "post-index-change",
    ] {
        std::os::unix::fs::symlink(&program, hooks.join(hook)).unwrap();
    }
    fx.dirty();
    fx.every_call();
    assert!(!marker.exists());
}

#[test]
fn an_fsmonitor_never_runs() {
    let fx = Fixture::new();
    let (program, marker) = fx.program("fsmonitor");
    fx.plant("core.fsmonitor", program.to_str().unwrap());
    fx.dirty();
    fx.every_call();
    assert!(!marker.exists());
    // The plant is live: the writer's own Git runs it.
    run(fx.copy.tree(), &["status", "--porcelain"]);
    assert!(marker.exists(), "the planted fsmonitor is not one Git runs");
}

#[test]
fn an_external_diff_never_runs() {
    let fx = Fixture::new();
    let (program, marker) = fx.program("diff");
    fx.plant("diff.external", program.to_str().unwrap());
    fx.dirty();
    fx.every_call();
    assert!(!marker.exists());
    run(fx.copy.tree(), &["diff"]);
    assert!(
        marker.exists(),
        "the planted external diff is not one Git runs"
    );
}

#[test]
fn a_pager_an_alias_and_an_alternate_refs_command_never_run() {
    let fx = Fixture::new();
    let (pager, pager_ran) = fx.program("pager");
    let (alias, alias_ran) = fx.program("alias");
    let (alternates, alternates_ran) = fx.program("alternates");
    fx.plant("core.pager", pager.to_str().unwrap());
    fx.plant("pager.status", pager.to_str().unwrap());
    for name in [
        "status",
        "reset",
        "clean",
        "checkout",
        "rev-parse",
        "merge-base",
    ] {
        fx.plant(&format!("alias.{name}"), &format!("!{}", alias.display()));
    }
    fx.plant("core.alternateRefsCommand", alternates.to_str().unwrap());
    fx.dirty();
    fx.every_call();
    for marker in [pager_ran, alias_ran, alternates_ran] {
        assert!(!marker.exists(), "{}", marker.display());
    }
}

#[test]
fn a_core_worktree_redirects_no_call() {
    let fx = Fixture::new();
    let elsewhere = fx.root.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    fx.plant("core.worktree", elsewhere.to_str().unwrap());
    fx.dirty();
    fx.every_call();
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    assert_eq!(
        std::fs::read_to_string(fx.copy.tree().join("a.txt")).unwrap(),
        "changed\n"
    );
}

#[test]
fn an_inherited_git_dir_redirects_no_call() {
    // The daemon's own environment could carry GIT_DIR; every call drops it.
    let fx = Fixture::new();
    let command = fx.git.base(&fx.root);
    let names: Vec<_> = command
        .get_envs()
        .filter(|(_, value)| value.is_none())
        .map(|(name, _)| name.to_owned())
        .collect();
    let inherited: Vec<_> = std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| name.to_string_lossy().starts_with("GIT_"))
        .collect();
    for name in inherited {
        assert!(names.contains(&name), "{name:?} is passed to git");
    }
}

/// With the check skipped, a copy made a partial clone whose origin runs a program as its
/// upload-pack, with its alternates removed so objects are missing: no call fetches lazily, so
/// the program never runs, whatever each call's result.
#[test]
fn a_lazy_fetch_never_runs_a_planted_upload_pack() {
    let fx = Fixture::new();
    let (program, marker) = fx.program("upload-pack");
    let origin = fx.root.join("origin");
    std::fs::create_dir(&origin).unwrap();
    run(&origin, &["init", "--quiet", "--bare"]);
    fx.plant("remote.origin.url", origin.to_str().unwrap());
    fx.plant("remote.origin.promisor", "true");
    fx.plant("remote.origin.uploadpack", program.to_str().unwrap());
    fx.plant("extensions.partialclone", "origin");
    std::fs::remove_file(fx.copy.git_dir().join("objects/info/alternates")).unwrap();
    let (git, copy) = (&fx.git, &fx.copy);
    let _ = git.checkout_detached(copy, &fx.base);
    let _ = git.status(copy);
    let _ = git.reset_hard(copy);
    let _ = git.resolve_in_copy(copy, "HEAD");
    let _ = git.is_ancestor(copy, &fx.base, &fx.base);
    assert!(!marker.exists(), "a lazy fetch ran the planted upload-pack");
}
