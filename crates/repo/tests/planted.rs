//! The planted-configuration test of the FEAT-004 design ("Security"): a writer plants in its
//! copy, one at a time, a hook, an fsmonitor, a pager, an external diff, an alias, a clean and a
//! smudge filter selected by `.gitattributes`, an `alternateRefsCommand`, a `core.worktree` and
//! a rewritten `.git` file. None of them runs a program or redirects a `repo` call; each
//! configuration key outside the allowlist is refused as `CopyTampered`, naming the key.
//!
//! Each planted program creates a marker file when it runs, so a run is seen even when the call
//! that ran it succeeded.

mod common;

use std::path::{Path, PathBuf};

use common::{Fixture, command, planted_program, run, write};
use descant_repo::{Error, Tampering};

/// Every call `repo` makes on a copy, each run once; the results in the order called.
fn every_call(fx: &Fixture) -> Vec<(&'static str, Result<(), Error>)> {
    let git = &fx.git;
    let copy = &fx.copy;
    let reference = format!("refs/descant/t1/a1/{}", fx.base);
    vec![
        ("status", git.status(copy).map(drop)),
        ("reset_hard", git.reset_hard(copy)),
        ("clean", git.clean(copy, false)),
        ("clean keep_ignored", git.clean(copy, true)),
        ("checkout_detached", git.checkout_detached(copy, &fx.base)),
        (
            "checkout_branch",
            git.checkout_branch(copy, "descant/t1/a1", &fx.base),
        ),
        ("current_branch", git.current_branch(copy).map(drop)),
        (
            "resolve_in_copy",
            git.resolve_in_copy(copy, "HEAD").map(drop),
        ),
        (
            "is_ancestor",
            git.is_ancestor(copy, &fx.base, &fx.base).map(drop),
        ),
        (
            "fetch_into",
            git.fetch_into(&fx.repo, copy, &fx.base, &reference),
        ),
        ("check_copy", git.check_copy(copy)),
    ]
}

/// Plants `key = value` and checks that every call is refused naming `key`, and that `marker`
/// was never made.
fn refused_naming(fx: &Fixture, key: &str, value: &str, marker: &Path) {
    fx.plant(key, value);
    refused(fx, key, marker);
}

/// Checks that every call is refused naming `key`, and that `marker` was never made.
fn refused(fx: &Fixture, key: &str, marker: &Path) {
    for (call, result) in every_call(fx) {
        match result {
            Err(Error::CopyTampered(Tampering::Key(found))) => {
                assert_eq!(found, key.to_ascii_lowercase(), "{call}");
            }
            other => panic!("{call} with {key} planted: {other:?}"),
        }
    }
    assert!(!marker.exists(), "a call ran the program planted as {key}");
}

/// Gives the copy something for a planted program to act on: a changed tracked file and an
/// untracked one.
fn dirty(fx: &Fixture) {
    write(&fx.copy.tree().join("a.txt"), "changed\n");
    write(&fx.copy.tree().join("untracked.txt"), "new\n");
}

#[test]
fn a_planted_hook_never_runs() {
    let fx = Fixture::new();
    let (program, marker) = planted_program(&fx.root(), "hook");
    let hooks = fx.copy.git_dir().join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    for hook in [
        "post-checkout",
        "reference-transaction",
        "post-index-change",
        "pre-auto-gc",
        "post-rewrite",
        "pre-commit",
    ] {
        std::os::unix::fs::symlink(&program, hooks.join(hook)).unwrap();
    }
    // A hook is not configuration: the calls go ahead, and must not run it.
    dirty(&fx);
    for (call, result) in every_call(&fx) {
        result.unwrap_or_else(|err| panic!("{call}: {err}"));
    }
    assert!(!marker.exists(), "a call ran a planted hook");

    // The hooks are live: the writer's own Git runs them.
    run(fx.copy.tree(), &["checkout", "--quiet", "--detach", "HEAD"]);
    assert!(marker.exists(), "the planted hook is not one Git runs");
}

#[test]
fn a_planted_fsmonitor_is_refused() {
    let fx = Fixture::new();
    let (program, marker) = planted_program(&fx.root(), "fsmonitor");
    dirty(&fx);
    refused_naming(&fx, "core.fsmonitor", program.to_str().unwrap(), &marker);
}

#[test]
fn a_planted_pager_is_refused() {
    let fx = Fixture::new();
    let (program, marker) = planted_program(&fx.root(), "pager");
    refused_naming(&fx, "core.pager", program.to_str().unwrap(), &marker);
}

#[test]
fn a_planted_external_diff_is_refused() {
    let fx = Fixture::new();
    let (program, marker) = planted_program(&fx.root(), "diff");
    dirty(&fx);
    refused_naming(&fx, "diff.external", program.to_str().unwrap(), &marker);
}

#[test]
fn a_planted_alias_is_refused() {
    let fx = Fixture::new();
    let (program, marker) = planted_program(&fx.root(), "alias");
    let value = format!("!{}", program.display());
    refused_naming(&fx, "alias.status", &value, &marker);
}

#[test]
fn a_clean_and_a_smudge_filter_selected_by_gitattributes_are_refused() {
    let fx = Fixture::new();
    let (clean, clean_ran) = planted_program(&fx.root(), "clean");
    let (smudge, smudge_ran) = planted_program(&fx.root(), "smudge");
    // The writer commits a `.gitattributes` that selects the filter for every file, then
    // defines the filter in its configuration.
    write(&fx.copy.tree().join(".gitattributes"), "* filter=planted\n");
    fx.commit_in_copy("attributes");
    dirty(&fx);

    fx.plant("filter.planted.clean", clean.to_str().unwrap());
    fx.plant("filter.planted.smudge", smudge.to_str().unwrap());
    refused(&fx, "filter.planted.clean", &clean_ran);
    assert!(!smudge_ran.exists(), "a call ran the planted smudge filter");

    // The filters are live: the writer's own Git runs them.
    run(fx.copy.tree(), &["status", "--porcelain"]);
    assert!(
        clean_ran.exists(),
        "the planted clean filter is not one Git runs"
    );
}

#[test]
fn a_planted_alternate_refs_command_is_refused() {
    let fx = Fixture::new();
    let (program, marker) = planted_program(&fx.root(), "alternate-refs");
    refused_naming(
        &fx,
        "core.alternateRefsCommand",
        program.to_str().unwrap(),
        &marker,
    );
}

#[test]
fn a_planted_core_worktree_is_refused() {
    let fx = Fixture::new();
    let elsewhere = fx.root().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    fx.plant("core.worktree", elsewhere.to_str().unwrap());
    for (call, result) in every_call(&fx) {
        assert!(
            matches!(
                &result,
                Err(Error::CopyTampered(Tampering::Key(key))) if key == "core.worktree"
            ),
            "{call}: {result:?}"
        );
    }
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
}

#[test]
fn info_attributes_is_refused() {
    let fx = Fixture::new();
    write(
        &fx.copy.git_dir().join("info/attributes"),
        "* filter=planted\n",
    );
    for (call, result) in every_call(&fx) {
        assert!(
            matches!(&result, Err(Error::CopyTampered(Tampering::InfoAttributes))),
            "{call}: {result:?}"
        );
    }
}

#[test]
fn an_include_is_refused_without_being_followed() {
    let fx = Fixture::new();
    let (program, marker) = planted_program(&fx.root(), "included");
    let included = fx.root().join("included.config");
    write(
        &included,
        &format!("[core]\n\tfsmonitor = {}\n", program.display()),
    );
    dirty(&fx);
    refused_naming(&fx, "include.path", included.to_str().unwrap(), &marker);
}

#[test]
fn a_rewritten_dot_git_file_redirects_no_call() {
    let fx = Fixture::new();
    // A decoy repository at another commit, with a hook and an fsmonitor of its own.
    let decoy = fx.root().join("decoy");
    std::fs::create_dir(&decoy).unwrap();
    run(&decoy, &["init", "--quiet", "--initial-branch=decoy"]);
    write(&decoy.join("decoy.txt"), "decoy\n");
    run(&decoy, &["add", "--all"]);
    run(&decoy, &["commit", "--quiet", "--message=decoy"]);
    let decoy_head = run(&decoy, &["rev-parse", "HEAD"]);
    let (program, marker) = planted_program(&fx.root(), "decoy");
    run(
        &decoy,
        &["config", "core.fsmonitor", program.to_str().unwrap()],
    );
    let hooks = decoy.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    std::os::unix::fs::symlink(&program, hooks.join("post-checkout")).unwrap();
    std::os::unix::fs::symlink(&program, hooks.join("reference-transaction")).unwrap();

    let dot_git = fx.copy.tree().join(".git");
    write(
        &dot_git,
        &format!("gitdir: {}\n", decoy.join(".git").display()),
    );
    dirty(&fx);

    assert_eq!(
        fx.git.resolve_in_copy(&fx.copy, "HEAD").unwrap(),
        Some(fx.base.clone())
    );
    let mut status = fx.git.status(&fx.copy).unwrap();
    status.sort();
    assert_eq!(
        status,
        [PathBuf::from("a.txt"), PathBuf::from("untracked.txt")]
    );
    for (call, result) in every_call(&fx) {
        result.unwrap_or_else(|err| panic!("{call}: {err}"));
    }
    assert_eq!(
        fx.git.current_branch(&fx.copy).unwrap().as_deref(),
        Some("descant/t1/a1")
    );
    assert!(
        !marker.exists(),
        "a call ran a program of the decoy repository"
    );
    assert_eq!(run(&decoy, &["rev-parse", "HEAD"]), decoy_head);
    let decoy_branch = command(&decoy, &["symbolic-ref", "HEAD"]).output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&decoy_branch.stdout).trim(),
        "refs/heads/decoy"
    );
    assert!(!decoy.join("a.txt").exists());
}

/// A writer that turns its copy into a partial clone whose origin runs a program as its
/// upload-pack, and removes the alternates so that objects are missing: a lazy fetch would run
/// the program. Each key is refused, and no call runs it.
#[test]
fn a_lazy_fetch_from_a_planted_remote_never_runs() {
    for key in [
        "remote.origin.uploadpack",
        "remote.origin.promisor",
        "remote.origin.vcs",
    ] {
        let fx = Fixture::new();
        let (program, marker) = planted_program(&fx.root(), "upload-pack");
        let origin = fx.root().join("origin");
        std::fs::create_dir(&origin).unwrap();
        run(&origin, &["init", "--quiet", "--bare"]);
        fx.plant("remote.origin.url", origin.to_str().unwrap());
        let value = match key {
            "remote.origin.uploadpack" => {
                fx.plant("remote.origin.promisor", "true");
                program.to_str().unwrap().to_owned()
            }
            "remote.origin.promisor" => {
                fx.plant("remote.origin.uploadpack", program.to_str().unwrap());
                "true".to_owned()
            }
            _ => program.to_str().unwrap().to_owned(),
        };
        let _ = std::fs::remove_file(fx.copy.git_dir().join("objects/info/alternates"));
        fx.plant(key, &value);
        for (call, result) in every_call(&fx) {
            assert!(
                matches!(result, Err(Error::CopyTampered(Tampering::Key(_)))),
                "{call} with {key} planted: {result:?}"
            );
        }
        assert!(
            !marker.exists(),
            "a call ran the program planted with {key}"
        );
    }
}
