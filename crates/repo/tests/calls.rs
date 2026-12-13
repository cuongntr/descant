//! Each call of `repo` against the real `git` in temporary repositories (FEAT-004/WP-004): the
//! version check, finding a repository, a shared clone with a separate Git directory, checkout
//! through the alternates, status, reset and clean, rev-parse, ancestry, a fetch into
//! `refs/descant/` that changes nothing else, a diff with a rename, and reading a file at a
//! commit.

mod common;

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use common::{Fixture, run, write};
use descant_repo::{CommitId, Error, Git, MIN_VERSION, Version, WorkingCopy};

#[test]
fn the_installed_git_is_recent_enough() {
    let found = Git::default().check_version().unwrap();
    assert!(found >= MIN_VERSION, "{found}");
}

#[test]
fn an_old_git_is_refused_naming_its_version() {
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("git");
    write(&fake, "#!/bin/sh\necho 'git version 2.31.8'\n");
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Another test's thread may fork while the script is still open for writing, which makes
    // it busy for a moment: ask again then.
    let err = loop {
        match Git::new(&fake).check_version().unwrap_err() {
            Error::Io(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            err => break err,
        }
    };
    let Error::TooOld { found } = err else {
        panic!("{err:?}");
    };
    assert_eq!(
        found,
        Version {
            major: 2,
            minor: 31,
            patch: 8
        }
    );
    assert!(err_text(&Error::TooOld { found }).contains("2.31.8"));
}

#[test]
fn a_missing_git_is_unavailable() {
    let err = Git::new("/nonexistent/descant/git")
        .check_version()
        .unwrap_err();
    assert!(matches!(err, Error::Unavailable { .. }), "{err:?}");
}

#[test]
fn versions_are_read_as_git_prints_them() {
    let read = |text| Version::parse(text).map(|v| v.to_string());
    assert_eq!(read("git version 2.39.5").as_deref(), Some("2.39.5"));
    assert_eq!(
        read("git version 2.39.5 (Apple Git-154)").as_deref(),
        Some("2.39.5")
    );
    assert_eq!(
        read("git version 2.45.windows.1").as_deref(),
        Some("2.45.0")
    );
    assert_eq!(read("git version 2.50.0.rc1").as_deref(), Some("2.50.0"));
    assert_eq!(read("hello"), None);
}

#[test]
fn a_repository_is_found_from_a_directory_inside_it() {
    let fx = Fixture::new();
    let inner = fx.repo.toplevel().join("deep/er");
    std::fs::create_dir_all(&inner).unwrap();
    let found = fx.git.repository_of(&inner).unwrap();
    assert_eq!(found.toplevel(), fx.root().join("team"));
    assert_eq!(found.git_dir(), fx.root().join("team/.git"));
}

#[test]
fn a_directory_outside_any_repository_is_not_a_repository() {
    let dir = tempfile::tempdir().unwrap();
    let err = Git::default().repository_of(dir.path()).unwrap_err();
    assert!(matches!(err, Error::NotARepository { .. }), "{err:?}");
    let missing = dir.path().join("missing");
    let err = Git::default().repository_of(&missing).unwrap_err();
    assert!(matches!(err, Error::NotARepository { .. }), "{err:?}");
}

#[test]
fn relative_paths_are_refused() {
    assert!(matches!(
        WorkingCopy::new("git", "/tree"),
        Err(Error::InvalidArgument(_))
    ));
    assert!(matches!(
        descant_repo::Repository::new("/top", ".git"),
        Err(Error::InvalidArgument(_))
    ));
}

#[test]
fn a_copy_borrows_the_teams_objects_and_checks_out_the_base_through_them() {
    let fx = Fixture::new();
    let alternates =
        std::fs::read_to_string(fx.copy.git_dir().join("objects/info/alternates")).unwrap();
    assert_eq!(
        alternates.trim(),
        fx.repo.git_dir().join("objects").to_str().unwrap()
    );
    assert!(
        loose_and_packed(&fx.copy.git_dir().join("objects")).is_empty(),
        "the copy holds objects of its own"
    );
    let dot_git = std::fs::read_to_string(fx.copy.tree().join(".git")).unwrap();
    assert_eq!(
        dot_git.trim(),
        format!("gitdir: {}", fx.copy.git_dir().display())
    );
    assert_eq!(
        std::fs::read_to_string(fx.copy.tree().join("a.txt")).unwrap(),
        "one\n"
    );
    assert_eq!(fx.git.current_branch(&fx.copy).unwrap(), None);
    assert_eq!(
        fx.git.resolve_in_copy(&fx.copy, "HEAD").unwrap(),
        Some(fx.base.clone())
    );
    assert_eq!(fx.git.status(&fx.copy).unwrap(), Vec::<PathBuf>::new());
    fx.git.check_copy(&fx.copy).unwrap();
}

#[test]
fn status_names_each_changed_and_untracked_path_and_reset_and_clean_discard_them() {
    let fx = Fixture::new();
    let tree = fx.copy.tree();
    write(&tree.join("a.txt"), "changed\n");
    write(&tree.join("new/dir/b.txt"), "b\n");
    write(&tree.join("with space.txt"), "c\n");
    write(&tree.join("build/out.o"), "ignored\n");
    let mut found = fx.git.status(&fx.copy).unwrap();
    found.sort();
    assert_eq!(
        found,
        [
            PathBuf::from("a.txt"),
            PathBuf::from("new/dir/b.txt"),
            PathBuf::from("with space.txt"),
        ]
    );

    fx.git.reset_hard(&fx.copy).unwrap();
    fx.git.clean(&fx.copy, true).unwrap();
    assert_eq!(fx.git.status(&fx.copy).unwrap(), Vec::<PathBuf>::new());
    assert!(
        tree.join("build/out.o").exists(),
        "-ffd keeps ignored files"
    );
    fx.git.clean(&fx.copy, false).unwrap();
    assert!(!tree.join("build").exists(), "-ffdx removes ignored files");
    assert!(
        tree.join(".git").is_file(),
        "clean removed the copy's .git file"
    );
    assert_eq!(
        std::fs::read_to_string(tree.join("a.txt")).unwrap(),
        "one\n"
    );
}

#[test]
fn a_staged_rename_gives_both_paths() {
    let fx = Fixture::new();
    run(fx.copy.tree(), &["mv", "a.txt", "renamed.txt"]);
    let mut found = fx.git.status(&fx.copy).unwrap();
    found.sort();
    assert_eq!(
        found,
        [PathBuf::from("a.txt"), PathBuf::from("renamed.txt")]
    );
}

#[test]
fn a_branch_is_made_at_the_base_and_ancestry_is_read() {
    let fx = Fixture::new();
    fx.git
        .checkout_branch(&fx.copy, "descant/t1/a1", &fx.base)
        .unwrap();
    assert_eq!(
        fx.git.current_branch(&fx.copy).unwrap().as_deref(),
        Some("descant/t1/a1")
    );
    write(&fx.copy.tree().join("c.txt"), "c\n");
    let head = fx.commit_in_copy("work");
    assert_eq!(
        fx.git.resolve_in_copy(&fx.copy, "HEAD").unwrap(),
        Some(head.clone())
    );
    assert!(fx.git.is_ancestor(&fx.copy, &fx.base, &head).unwrap());
    assert!(fx.git.is_ancestor(&fx.copy, &head, &head).unwrap());
    assert!(!fx.git.is_ancestor(&fx.copy, &head, &fx.base).unwrap());

    // -B moves an existing branch back to the base.
    fx.git
        .checkout_branch(&fx.copy, "descant/t1/a1", &fx.base)
        .unwrap();
    assert_eq!(
        fx.git.resolve_in_copy(&fx.copy, "HEAD").unwrap(),
        Some(fx.base.clone())
    );
    assert!(matches!(
        fx.git.checkout_branch(&fx.copy, "-f", &fx.base),
        Err(Error::InvalidArgument(_))
    ));
}

#[test]
fn a_revision_that_names_no_commit_resolves_to_none_and_is_never_an_option() {
    let fx = Fixture::new();
    assert_eq!(fx.git.resolve(&fx.repo, "no-such-branch").unwrap(), None);
    assert_eq!(fx.git.resolve(&fx.repo, "HEAD:a.txt").unwrap(), None);
    let out = fx.root().join("written");
    let option = format!("--output={}", out.display());
    assert_eq!(fx.git.resolve(&fx.repo, &option).unwrap(), None);
    assert_eq!(fx.git.resolve_in_copy(&fx.copy, &option).unwrap(), None);
    assert!(!out.exists());
    assert_eq!(
        fx.git.resolve(&fx.repo, "main").unwrap(),
        Some(fx.base.clone())
    );
    assert_eq!(
        fx.git.resolve(&fx.repo, &fx.base.as_str()[..10]).unwrap(),
        Some(fx.base.clone())
    );
}

#[test]
fn commit_ids_are_full_lower_case_hex() {
    assert!(CommitId::parse(&"a".repeat(40)).is_some());
    assert!(CommitId::parse(&"0".repeat(64)).is_some());
    assert!(CommitId::parse(&"A".repeat(40)).is_none());
    assert!(CommitId::parse(&"a".repeat(39)).is_none());
    assert!(CommitId::parse("--all").is_none());
}

#[test]
fn a_candidate_is_fetched_by_its_id_and_its_diff_gives_both_paths_of_a_rename() {
    let fx = Fixture::new();
    fx.git
        .checkout_branch(&fx.copy, "descant/t1/a1", &fx.base)
        .unwrap();
    run(fx.copy.tree(), &["mv", "a.txt", "b.txt"]);
    write(&fx.copy.tree().join("src/new.rs"), "fn main() {}\n");
    let candidate = fx.commit_in_copy("rename");
    let reference = format!("refs/descant/t1/a1/{candidate}");
    assert_eq!(fx.git.resolve(&fx.repo, candidate.as_str()).unwrap(), None);

    fx.git
        .fetch_into(&fx.repo, &fx.copy, &candidate, &reference)
        .unwrap();
    assert_eq!(
        fx.git.resolve(&fx.repo, &reference).unwrap(),
        Some(candidate.clone())
    );
    // A retry writes the same ref again.
    fx.git
        .fetch_into(&fx.repo, &fx.copy, &candidate, &reference)
        .unwrap();

    let mut paths = fx
        .git
        .changed_paths(&fx.repo, &fx.base, &candidate)
        .unwrap();
    paths.sort();
    assert_eq!(
        paths,
        [
            PathBuf::from("a.txt"),
            PathBuf::from("b.txt"),
            PathBuf::from("src/new.rs")
        ]
    );
}

#[test]
fn a_fetch_outside_refs_descant_is_refused() {
    let fx = Fixture::new();
    for reference in [
        "refs/heads/main",
        "refs/descant",
        "refs/descant/a:refs/heads/main",
        "refs/descant/*",
        "refs/descant/a..b",
        "+refs/descant/a",
    ] {
        let err = fx
            .git
            .fetch_into(&fx.repo, &fx.copy, &fx.base, reference)
            .unwrap_err();
        assert!(
            matches!(err, Error::InvalidArgument(_)),
            "{reference}: {err:?}"
        );
    }
}

#[test]
fn a_fetch_changes_nothing_in_the_team_repository_but_objects_and_its_ref() {
    let fx = Fixture::new();
    let team = fx.repo.toplevel();
    // The Human has work of their own in progress: a staged and an unstaged change.
    write(&team.join("staged.txt"), "staged\n");
    run(team, &["add", "staged.txt"]);
    write(&team.join("a.txt"), "the Human's edit\n");

    fx.git
        .checkout_branch(&fx.copy, "descant/t1/a1", &fx.base)
        .unwrap();
    write(&fx.copy.tree().join("c.txt"), "c\n");
    let candidate = fx.commit_in_copy("candidate");

    let git_before = listing(fx.repo.git_dir(), &skipped_in_git_dir);
    let tree_before = listing(team, &|path| path.starts_with(".git"));
    let branch_before = run(team, &["symbolic-ref", "HEAD"]);

    let reference = format!("refs/descant/t1/a1/{candidate}");
    fx.git
        .fetch_into(&fx.repo, &fx.copy, &candidate, &reference)
        .unwrap();

    assert_eq!(listing(fx.repo.git_dir(), &skipped_in_git_dir), git_before);
    assert_eq!(listing(team, &|path| path.starts_with(".git")), tree_before);
    assert_eq!(run(team, &["symbolic-ref", "HEAD"]), branch_before);
    assert!(!fx.repo.git_dir().join("FETCH_HEAD").exists());
    assert_eq!(
        run(team, &["rev-parse", &reference]).trim(),
        candidate.as_str()
    );
    let changed: Vec<PathBuf> = listing(fx.repo.git_dir(), &|_| false)
        .into_keys()
        .filter(|path| !git_before.contains_key(path))
        .filter(|path| !path.starts_with("objects"))
        .collect();
    for path in &changed {
        assert!(
            path.starts_with("refs/descant") || path.starts_with("logs/refs/descant"),
            "the fetch made {}",
            path.display()
        );
    }
}

#[test]
fn a_file_is_read_at_a_commit_as_stored() {
    let fx = Fixture::new();
    let team = fx.repo.toplevel();
    write(
        &team.join(".descant/verification.toml"),
        "command = [\"true\"]\n",
    );
    run(team, &["add", ".descant"]);
    run(team, &["commit", "--quiet", "--message=verification"]);
    let head = fx.git.resolve(&fx.repo, "HEAD").unwrap().unwrap();
    write(
        &team.join(".descant/verification.toml"),
        "changed on disk\n",
    );

    let read = |commit: &CommitId, path: &str| {
        fx.git.show_file(&fx.repo, commit, Path::new(path)).unwrap()
    };
    assert_eq!(
        read(&head, ".descant/verification.toml").as_deref(),
        Some(&b"command = [\"true\"]\n"[..])
    );
    assert_eq!(read(&fx.base, ".descant/verification.toml"), None);
    assert_eq!(read(&head, ".descant"), None, "a directory is not a file");
    assert_eq!(read(&head, "*.toml"), None, "a path is never a pattern");
    assert_eq!(read(&head, "a.txt").as_deref(), Some(&b"one\n"[..]));
}

/// Every file, directory and symbolic link under `root` with what it holds, except the paths
/// `skip` names (relative to `root`, and everything under them).
fn listing(root: &Path, skip: &dyn Fn(&Path) -> bool) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap().to_owned();
            if skip(&relative) {
                continue;
            }
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let content = if meta.is_dir() {
                pending.push(path.clone());
                b"<dir>".to_vec()
            } else if meta.file_type().is_symlink() {
                std::fs::read_link(&path)
                    .unwrap()
                    .into_os_string()
                    .into_encoded_bytes()
            } else {
                std::fs::read(&path).unwrap()
            };
            found.insert(relative, content);
        }
    }
    found
}

/// What a fetch into `refs/descant/` may change in a Git directory.
fn skipped_in_git_dir(path: &Path) -> bool {
    path.starts_with("objects")
        || path.starts_with("refs/descant")
        || path.starts_with("logs/refs/descant")
}

/// Every object file in an objects directory, loose or packed.
fn loose_and_packed(objects: &Path) -> Vec<PathBuf> {
    listing(objects, &|path| path.starts_with("info"))
        .into_iter()
        .filter(|(_, content)| content != b"<dir>")
        .map(|(path, _)| path)
        .collect()
}

fn err_text(err: &Error) -> String {
    err.to_string()
}

#[test]
fn a_kept_ref_names_its_commit_and_changes_nothing_else() {
    let fx = Fixture::new();
    let team = fx.repo.toplevel();
    let git_before = listing(fx.repo.git_dir(), &skipped_in_git_dir);
    let tree_before = listing(team, &|path| path.starts_with(".git"));
    let reference = "refs/descant/1/1/base";
    fx.git.keep_ref(&fx.repo, reference, &fx.base).unwrap();
    // Again: the same commit, nothing more.
    fx.git.keep_ref(&fx.repo, reference, &fx.base).unwrap();
    assert_eq!(
        run(team, &["rev-parse", reference]).trim(),
        fx.base.as_str()
    );
    assert_eq!(listing(team, &|path| path.starts_with(".git")), tree_before);
    let changed: Vec<PathBuf> = listing(fx.repo.git_dir(), &|_| false)
        .into_keys()
        .filter(|path| !git_before.contains_key(path))
        .filter(|path| !path.starts_with("objects"))
        .collect();
    assert_ne!(changed, Vec::<PathBuf>::new());
    for path in &changed {
        assert!(
            path.starts_with("refs/descant") || path.starts_with("logs/refs/descant"),
            "the ref made {}",
            path.display()
        );
    }
    for outside in ["refs/heads/kept", "refs/descant/a..b"] {
        let err = fx.git.keep_ref(&fx.repo, outside, &fx.base).unwrap_err();
        assert!(
            matches!(err, Error::InvalidArgument(_)),
            "{outside}: {err:?}"
        );
    }
}
