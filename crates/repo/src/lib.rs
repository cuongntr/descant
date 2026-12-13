//! Git through the `git` program (FEAT-004 design, "Where the code goes"; decision D-012).
//!
//! Descant reads and changes Git repositories only through this crate, which runs `git` with
//! fixed arguments and no shell, reads `-z` output where Git has it, and returns typed results.
//! It knows two kinds of place:
//!
//! - the team's [`Repository`], the Human's own, where Descant only reads commits and files and
//!   fetches candidates under `refs/descant/`. Calls there run with the repository's own
//!   configuration.
//! - a writer's or the verification's [`WorkingCopy`], a clone Descant made (D-011), whose Git
//!   directory and working tree a writer can change. Every call on a copy names both from its
//!   caller, as `--git-dir` and `--work-tree` and as `GIT_DIR` and `GIT_WORK_TREE`, never from
//!   the copy; first refuses the copy as [`Error::CopyTampered`] when its configuration has a key
//!   outside the allowlist or it has `info/attributes`; and runs with no system or global
//!   configuration and with `-c` settings that turn off every key known to run a program
//!   (FEAT-004 design, "Security").
//!
//! Every call starts from the daemon's environment less every `GIT_*` variable, so nothing the
//! daemon inherited can point a call at another repository.

mod allowlist;

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// The oldest Git Descant runs: 2.32 is the first that reads `GIT_CONFIG_GLOBAL`.
pub const MIN_VERSION: Version = Version {
    major: 2,
    minor: 32,
    patch: 0,
};

/// The prefix of every ref Descant writes in a team's repository.
pub const REF_PREFIX: &str = "refs/descant/";

/// The `-c` settings of every call on a copy: each turns off a key that could run a program
/// whatever the copy's configuration says (FEAT-004 design, "Security").
const COPY_SETTINGS: &[&str] = &[
    "core.fsmonitor=false",
    "core.hooksPath=/dev/null",
    "core.pager=cat",
    "diff.external=",
    "core.sshCommand=false",
    "core.alternateRefsCommand=",
    "core.attributesFile=/dev/null",
    "remote.origin.promisor=false",
];

/// The `-c` settings of a fetch into the team's repository: no garbage collection or maintenance
/// runs there, and no program lists the refs of its alternates.
const FETCH_SETTINGS: &[&str] = &[
    "gc.auto=0",
    "maintenance.auto=false",
    "core.alternateRefsCommand=",
];

/// A version of Git, as `git version` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    /// Reads the version from the output of `git version`, as `git version 2.39.5` or
    /// `git version 2.39.5 (Apple Git-154)`; a missing patch level reads as 0.
    #[must_use]
    pub fn parse(output: &str) -> Option<Self> {
        let word = output
            .strip_prefix("git version ")?
            .split_whitespace()
            .next()?;
        let mut numbers = word.split('.').map(|part| {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            digits.parse::<u32>().ok()
        });
        let major = numbers.next()??;
        let minor = numbers.next()??;
        let patch = numbers.next().flatten().unwrap_or(0);
        Some(Self {
            major,
            minor,
            patch,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// The full id of a commit: 40 hexadecimal digits, or 64 in a SHA-256 repository, in lower case.
///
/// Only a resolved revision or a string of that form makes one, so a commit id passed to Git can
/// never be read as an option, a refspec or a revision expression.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CommitId(String);

impl CommitId {
    /// Takes `text` as a commit id when it is one in form; whether the commit exists is Git's to
    /// say.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let hex = text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        (hex && matches!(text.len(), 40 | 64)).then(|| Self(text.to_owned()))
    }

    /// The id as Git writes it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CommitId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A team's repository: its working tree's top directory and its common Git directory, both
/// absolute, as `git rev-parse` gave them when the team was founded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    toplevel: PathBuf,
    git_dir: PathBuf,
}

impl Repository {
    /// A repository from the paths recorded for it; both must be absolute.
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] when a path is relative.
    pub fn new(toplevel: impl Into<PathBuf>, git_dir: impl Into<PathBuf>) -> Result<Self, Error> {
        let toplevel = absolute(toplevel.into(), "a repository's top directory")?;
        let git_dir = absolute(git_dir.into(), "a repository's Git directory")?;
        Ok(Self { toplevel, git_dir })
    }

    /// The top directory of its working tree.
    #[must_use]
    pub fn toplevel(&self) -> &Path {
        &self.toplevel
    }

    /// Its common Git directory: the one its refs and objects are in, also when it was found
    /// from a linked worktree.
    #[must_use]
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }
}

/// A working copy Descant makes (D-011): a clone with a separate Git directory, both paths
/// absolute and from Descant's state, never read from the copy itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkingCopy {
    git_dir: PathBuf,
    tree: PathBuf,
}

impl WorkingCopy {
    /// A copy at the paths Descant chose for it; both must be absolute.
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] when a path is relative.
    pub fn new(git_dir: impl Into<PathBuf>, tree: impl Into<PathBuf>) -> Result<Self, Error> {
        let git_dir = absolute(git_dir.into(), "a copy's Git directory")?;
        let tree = absolute(tree.into(), "a copy's working tree")?;
        Ok(Self { git_dir, tree })
    }

    /// Its Git directory.
    #[must_use]
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// Its working tree, where its worker runs.
    #[must_use]
    pub fn tree(&self) -> &Path {
        &self.tree
    }
}

fn absolute(path: PathBuf, what: &str) -> Result<PathBuf, Error> {
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(Error::InvalidArgument(format!(
            "{what} must be an absolute path: {}",
            path.display()
        )))
    }
}

/// What a copy holds that Descant refuses to run Git on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tampering {
    /// A key of its configuration outside the allowlist, as `git config --list` names it.
    Key(String),
    /// Its Git directory has `info/attributes`, which could select a filter or a driver.
    InfoAttributes,
}

impl fmt::Display for Tampering {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key(key) => write!(f, "its configuration has the key `{key}`"),
            Self::InfoAttributes => f.write_str("its Git directory has info/attributes"),
        }
    }
}

/// Why a call to Git did not give its result.
#[derive(Debug)]
pub enum Error {
    /// The `git` program could not be started.
    Unavailable { program: PathBuf, source: io::Error },
    /// `git version` printed something that is not a version.
    UnknownVersion(String),
    /// The Git found is older than [`MIN_VERSION`].
    TooOld { found: Version },
    /// The directory is not inside a Git repository with a working tree.
    NotARepository { dir: PathBuf, detail: String },
    /// The copy's Git directory holds what Descant refuses to run Git on.
    CopyTampered(Tampering),
    /// An argument Descant gave is not one this crate passes to Git.
    InvalidArgument(String),
    /// Git ran and did not succeed.
    Failed {
        call: &'static str,
        code: Option<i32>,
        stderr: String,
    },
    /// Git succeeded and printed what the call cannot read.
    Unexpected { call: &'static str, output: String },
    /// A file around the call could not be read or made.
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable { program, source } => {
                write!(f, "cannot run {}: {source}", program.display())
            }
            Self::UnknownVersion(text) => write!(f, "unrecognised `git version` output: {text}"),
            Self::TooOld { found } => {
                write!(
                    f,
                    "Git {found} is too old; Descant needs {MIN_VERSION} or later"
                )
            }
            Self::NotARepository { dir, detail } => {
                write!(f, "{} is not in a Git repository: {detail}", dir.display())
            }
            Self::CopyTampered(what) => write!(f, "the working copy was changed: {what}"),
            Self::InvalidArgument(what) => f.write_str(what),
            Self::Failed { call, code, stderr } => match code {
                Some(code) => write!(f, "git {call} exited with {code}: {}", stderr.trim()),
                None => write!(f, "git {call} was ended by a signal: {}", stderr.trim()),
            },
            Self::Unexpected { call, output } => {
                write!(f, "git {call} printed what was not expected: {output}")
            }
            Self::Io(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Unavailable { source, .. } => Some(source),
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

/// The `git` program and the calls Descant makes with it.
#[derive(Clone, Debug)]
pub struct Git {
    program: PathBuf,
    /// Skips [`Git::check_copy`] before each call on a copy, so the tests can show the hardened
    /// settings hold by themselves.
    #[cfg(test)]
    unchecked: bool,
}

impl Default for Git {
    /// `git`, found on the daemon's `PATH`.
    fn default() -> Self {
        Self::new("git")
    }
}

impl Git {
    /// The Git at `program`, a path or a name found on `PATH`.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            #[cfg(test)]
            unchecked: false,
        }
    }

    /// The version of this Git, refused when it is older than [`MIN_VERSION`].
    ///
    /// # Errors
    /// [`Error::TooOld`] naming the version found, [`Error::UnknownVersion`], or the call's own.
    pub fn check_version(&self) -> Result<Version, Error> {
        let mut command = self.base(Path::new("/"));
        command.arg("version");
        let out = self.output(command, "version")?;
        let text = String::from_utf8_lossy(&out).trim().to_owned();
        let found = Version::parse(&text).ok_or(Error::UnknownVersion(text))?;
        if found < MIN_VERSION {
            return Err(Error::TooOld { found });
        }
        Ok(found)
    }

    /// The repository `dir` is in: its top directory (`--show-toplevel`) and its common Git
    /// directory (`--git-common-dir`), both absolute. Run with the repository's own
    /// configuration, as the Human's own `git` would be.
    ///
    /// # Errors
    /// [`Error::NotARepository`] when `dir` is not inside a repository with a working tree.
    pub fn repository_of(&self, dir: &Path) -> Result<Repository, Error> {
        let mut command = self.base(dir);
        command.args([
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-common-dir",
        ]);
        let not_a_repository = |detail: String| Error::NotARepository {
            dir: dir.to_owned(),
            detail,
        };
        let out = match self.run(command) {
            Ok(out) if out.status.success() => out.stdout,
            Ok(out) => return Err(not_a_repository(stderr_of(&out))),
            Err(Error::Io(err)) => return Err(not_a_repository(err.to_string())),
            Err(err) => return Err(err),
        };
        let mut lines = out
            .strip_suffix(b"\n")
            .unwrap_or(&out)
            .split(|&b| b == b'\n');
        match (lines.next(), lines.next(), lines.next()) {
            (Some(top), Some(git_dir), None) if !top.is_empty() && !git_dir.is_empty() => {
                Repository::new(path_of(top), path_of(git_dir))
            }
            _ => Err(unexpected("rev-parse", &out)),
        }
    }

    /// The object format of `repository`: `sha1`, or `sha256`, which a team's repository may
    /// not have in this phase (FEAT-004 design, "Security").
    ///
    /// # Errors
    /// The call's own.
    pub fn object_format(&self, repository: &Repository) -> Result<String, Error> {
        let mut command = self.on_repository(repository);
        command.args(["rev-parse", "--show-object-format"]);
        let out = self.run(command)?;
        if !out.status.success() {
            return Err(Error::Failed {
                call: "rev-parse",
                code: out.status.code(),
                stderr: stderr_of(&out),
            });
        }
        let format = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if format.is_empty() || !format.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(unexpected("rev-parse", &out.stdout));
        }
        Ok(format)
    }

    /// Makes `copy` from `repository`: `git clone --shared --no-checkout --separate-git-dir`,
    /// so the copy borrows the repository's objects through its alternates and its working tree
    /// stays empty until a checkout. The parents of both of the copy's paths are made as needed.
    ///
    /// # Errors
    /// The call's own, as when either path already holds something.
    pub fn make_copy(&self, repository: &Repository, copy: &WorkingCopy) -> Result<(), Error> {
        for path in [&copy.git_dir, &copy.tree] {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(Error::Io)?;
            }
        }
        let parent = copy.tree.parent().unwrap_or(Path::new("/"));
        let mut command = self.base(parent);
        hardened(&mut command);
        command.args(["clone", "--quiet", "--shared", "--no-checkout"]);
        command.arg("--separate-git-dir").arg(&copy.git_dir);
        command.arg("--").arg(&repository.git_dir).arg(&copy.tree);
        self.output(command, "clone").map(drop)
    }

    /// Puts `copy` at `commit` with a detached `HEAD`.
    ///
    /// # Errors
    /// [`Error::CopyTampered`], or the call's own, as when local changes would be overwritten.
    pub fn checkout_detached(&self, copy: &WorkingCopy, commit: &CommitId) -> Result<(), Error> {
        let mut command = self.on_copy(copy)?;
        command.args(["checkout", "--quiet", "--no-recurse-submodules", "--detach"]);
        command.arg(commit.as_str()).arg("--");
        self.output(command, "checkout").map(drop)
    }

    /// Makes or moves `branch` to `commit` and checks it out in `copy` (`git checkout -B`).
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for a branch name starting with `-`; [`Error::CopyTampered`];
    /// or the call's own, as for a name Git does not take.
    pub fn checkout_branch(
        &self,
        copy: &WorkingCopy,
        branch: &str,
        commit: &CommitId,
    ) -> Result<(), Error> {
        if branch.is_empty() || branch.starts_with('-') {
            return Err(Error::InvalidArgument(format!(
                "not a branch name: {branch:?}"
            )));
        }
        let mut command = self.on_copy(copy)?;
        command.args([
            "checkout",
            "--quiet",
            "--no-recurse-submodules",
            "-B",
            branch,
        ]);
        command.arg(commit.as_str()).arg("--");
        self.output(command, "checkout").map(drop)
    }

    /// The paths in `copy` that differ from its `HEAD` or are untracked, each untracked file
    /// named by itself (`git status --porcelain=v1 -z --untracked-files=all`, without renames,
    /// so a rename gives both of its paths). Ignored files are not listed.
    ///
    /// # Errors
    /// [`Error::CopyTampered`], or the call's own.
    pub fn status(&self, copy: &WorkingCopy) -> Result<Vec<PathBuf>, Error> {
        let mut command = self.on_copy(copy)?;
        command.args([
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
        ]);
        let out = self.output(command, "status")?;
        entries(&out)
            .map(|entry| match entry.get(..3) {
                Some([_, _, b' ']) => Ok(path_of(&entry[3..])),
                _ => Err(unexpected("status", entry)),
            })
            .collect()
    }

    /// Discards every change to tracked files in `copy` (`git reset --hard`).
    ///
    /// # Errors
    /// [`Error::CopyTampered`], or the call's own.
    pub fn reset_hard(&self, copy: &WorkingCopy) -> Result<(), Error> {
        let mut command = self.on_copy(copy)?;
        command.args(["reset", "--quiet", "--hard"]);
        self.output(command, "reset").map(drop)
    }

    /// Removes every untracked file and directory from `copy`, nested repositories included
    /// (`git clean -ffdx`), or all but the ignored ones when `keep_ignored` is true
    /// (`git clean -ffd`).
    ///
    /// # Errors
    /// [`Error::CopyTampered`], or the call's own.
    pub fn clean(&self, copy: &WorkingCopy, keep_ignored: bool) -> Result<(), Error> {
        let mut command = self.on_copy(copy)?;
        command.args([
            "clean",
            "--quiet",
            if keep_ignored { "-ffd" } else { "-ffdx" },
            "--",
        ]);
        self.output(command, "clean").map(drop)
    }

    /// The branch `copy`'s `HEAD` is on, as its short name, or `None` when `HEAD` is detached.
    ///
    /// # Errors
    /// [`Error::CopyTampered`], or the call's own.
    pub fn current_branch(&self, copy: &WorkingCopy) -> Result<Option<String>, Error> {
        let mut command = self.on_copy(copy)?;
        command.args(["symbolic-ref", "--quiet", "HEAD"]);
        let out = self.run(command)?;
        match out.status.code() {
            Some(0) => {
                let text = String::from_utf8_lossy(&out.stdout).trim_end().to_owned();
                match text.strip_prefix("refs/heads/") {
                    Some(name) => Ok(Some(name.to_owned())),
                    None => Err(unexpected("symbolic-ref", &out.stdout)),
                }
            }
            Some(1) => Ok(None),
            _ => Err(failed("symbolic-ref", &out)),
        }
    }

    /// The commit `revision` names in `copy`
    /// (`git rev-parse --verify <revision>^{commit}`), or `None` when it names no commit.
    ///
    /// # Errors
    /// [`Error::CopyTampered`], or the call's own.
    pub fn resolve_in_copy(
        &self,
        copy: &WorkingCopy,
        revision: &str,
    ) -> Result<Option<CommitId>, Error> {
        let command = self.on_copy(copy)?;
        self.resolve_with(command, revision)
    }

    /// The commit `revision` names in `repository`, or `None` when it names no commit.
    ///
    /// # Errors
    /// The call's own.
    pub fn resolve(
        &self,
        repository: &Repository,
        revision: &str,
    ) -> Result<Option<CommitId>, Error> {
        self.resolve_with(self.on_repository(repository), revision)
    }

    fn resolve_with(
        &self,
        mut command: Command,
        revision: &str,
    ) -> Result<Option<CommitId>, Error> {
        command.args(["rev-parse", "--verify", "--quiet", "--end-of-options"]);
        command.arg(format!("{revision}^{{commit}}"));
        let out = self.run(command)?;
        match out.status.code() {
            Some(0) => {
                let text = String::from_utf8_lossy(&out.stdout);
                CommitId::parse(text.trim_end())
                    .map(Some)
                    .ok_or_else(|| unexpected("rev-parse", &out.stdout))
            }
            Some(1) => Ok(None),
            _ => Err(failed("rev-parse", &out)),
        }
    }

    /// Whether `ancestor` is `descendant` or one of its ancestors in `copy`
    /// (`git merge-base --is-ancestor`).
    ///
    /// # Errors
    /// [`Error::CopyTampered`], or the call's own, as for a commit the copy does not have.
    pub fn is_ancestor(
        &self,
        copy: &WorkingCopy,
        ancestor: &CommitId,
        descendant: &CommitId,
    ) -> Result<bool, Error> {
        let mut command = self.on_copy(copy)?;
        command.args([
            "merge-base",
            "--is-ancestor",
            ancestor.as_str(),
            descendant.as_str(),
        ]);
        let out = self.run(command)?;
        match out.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(failed("merge-base", &out)),
        }
    }

    /// Fetches `commit` from `copy`'s Git directory into `repository` as `reference`, which must
    /// be under [`REF_PREFIX`]. The fetch runs in the repository with its own configuration, and
    /// writes no `FETCH_HEAD`, no tags and nothing for submodules, runs no garbage collection or
    /// maintenance, and changes nothing there but objects and that ref. The copy is checked
    /// first as for any call on it.
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for a ref outside [`REF_PREFIX`] or one Git does not take;
    /// [`Error::CopyTampered`]; or the call's own, as when the ref already names another commit
    /// that `commit` does not descend from.
    pub fn fetch_into(
        &self,
        repository: &Repository,
        copy: &WorkingCopy,
        commit: &CommitId,
        reference: &str,
    ) -> Result<(), Error> {
        self.check_ref(reference)?;
        self.check_before_call(copy)?;
        let mut command = self.on_repository(repository);
        for setting in FETCH_SETTINGS {
            command.arg("-c").arg(setting);
        }
        command.args([
            "fetch",
            "--quiet",
            "--no-write-fetch-head",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-prune",
            "--no-auto-maintenance",
            "--",
        ]);
        command.arg(&copy.git_dir);
        command.arg(format!("{commit}:{reference}"));
        self.output(command, "fetch").map(drop)
    }

    /// Points `reference`, which must be under [`REF_PREFIX`], at `commit` in `repository`
    /// (`git update-ref --no-deref`), so the commit stays reachable there; the same commit again
    /// changes nothing. Nothing else in the repository changes.
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for a ref outside [`REF_PREFIX`] or one Git does not take; or
    /// the call's own, as for a commit the repository does not have.
    pub fn keep_ref(
        &self,
        repository: &Repository,
        reference: &str,
        commit: &CommitId,
    ) -> Result<(), Error> {
        self.check_ref(reference)?;
        let mut command = self.on_repository(repository);
        command.args(["update-ref", "--no-deref", reference, commit.as_str()]);
        self.output(command, "update-ref").map(drop)
    }

    /// The paths that differ between `base` and `candidate` in `repository`
    /// (`git diff --name-only -z --no-renames`), so a renamed file gives both of its paths.
    ///
    /// # Errors
    /// The call's own, as for a commit the repository does not have.
    pub fn changed_paths(
        &self,
        repository: &Repository,
        base: &CommitId,
        candidate: &CommitId,
    ) -> Result<Vec<PathBuf>, Error> {
        let mut command = self.on_repository(repository);
        command.args([
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            base.as_str(),
            candidate.as_str(),
            "--",
        ]);
        let out = self.output(command, "diff")?;
        Ok(entries(&out).map(path_of).collect())
    }

    /// The content of the regular file at `path` in `commit` in `repository`, as stored, with no
    /// filter applied; `None` when there is no regular file there. `path` is relative to the
    /// repository's top directory.
    ///
    /// # Errors
    /// The call's own, as for a commit the repository does not have.
    pub fn show_file(
        &self,
        repository: &Repository,
        commit: &CommitId,
        path: &Path,
    ) -> Result<Option<Vec<u8>>, Error> {
        let mut command = self.on_repository(repository);
        command.args(["ls-tree", "-z", "--full-tree", commit.as_str(), "--"]);
        command.arg(path);
        let out = self.output(command, "ls-tree")?;
        let wanted = path.as_os_str().as_bytes();
        let blob = entries(&out).find_map(|entry| {
            let (meta, name) = split_once(entry, b'\t')?;
            let mut fields = meta.split(|&b| b == b' ');
            let (mode, kind, id) = (fields.next()?, fields.next()?, fields.next()?);
            let regular = matches!(mode, b"100644" | b"100755") && kind == b"blob";
            (regular && name == wanted).then(|| String::from_utf8_lossy(id).into_owned())
        });
        let Some(blob) = blob else {
            return Ok(None);
        };
        let mut command = self.on_repository(repository);
        command.args(["cat-file", "blob", &blob]);
        self.output(command, "cat-file").map(Some)
    }

    /// Refuses `copy` when its configuration has a key outside the allowlist or its Git
    /// directory has `info/attributes` (FEAT-004 design, "Security"). Every call on a copy
    /// makes this check first.
    ///
    /// # Errors
    /// [`Error::CopyTampered`] naming what was found, or the reading call's own.
    pub fn check_copy(&self, copy: &WorkingCopy) -> Result<(), Error> {
        match std::fs::symlink_metadata(copy.git_dir.join("info").join("attributes")) {
            Ok(_) => return Err(Error::CopyTampered(Tampering::InfoAttributes)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(Error::Io(err)),
        }
        let mut command = self.hardened_on(copy);
        command.args(["config", "--no-includes", "--file"]);
        command.arg(copy.git_dir.join("config"));
        command.args(["--list", "-z"]);
        let out = self.output(command, "config")?;
        match allowlist::keys(&out).find(|key| !allowlist::allowed(key)) {
            Some(key) => Err(Error::CopyTampered(Tampering::Key(key))),
            None => Ok(()),
        }
    }

    /// Checks that `reference` is under [`REF_PREFIX`] and is a ref name Git takes.
    fn check_ref(&self, reference: &str) -> Result<(), Error> {
        let invalid =
            || Error::InvalidArgument(format!("not a ref under {REF_PREFIX}: {reference:?}"));
        if !reference.starts_with(REF_PREFIX) {
            return Err(invalid());
        }
        let mut command = self.base(Path::new("/"));
        command.args(["check-ref-format", reference]);
        if self.run(command)?.status.success() {
            Ok(())
        } else {
            Err(invalid())
        }
    }

    /// A command for `git` in `cwd`, with the daemon's environment less every `GIT_*` variable,
    /// no terminal prompt, literal pathspecs, the C locale and no pager.
    fn base(&self, cwd: &Path) -> Command {
        let mut command = Command::new(&self.program);
        for (name, _) in std::env::vars_os() {
            if name.as_bytes().starts_with(b"GIT_") {
                command.env_remove(name);
            }
        }
        command
            .current_dir(cwd)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_LITERAL_PATHSPECS", "1")
            .env("LC_ALL", "C")
            .arg("--no-pager")
            .stdin(Stdio::null());
        command
    }

    /// A command on `repository`: in its Git directory, named by `--git-dir`.
    fn on_repository(&self, repository: &Repository) -> Command {
        let mut command = self.base(&repository.git_dir);
        command.arg(dir_arg("--git-dir=", &repository.git_dir));
        command
    }

    /// A command on `copy` after [`Self::check_copy`] passed.
    fn on_copy(&self, copy: &WorkingCopy) -> Result<Command, Error> {
        self.check_before_call(copy)?;
        Ok(self.hardened_on(copy))
    }

    /// [`Self::check_copy`], which only the tests may skip.
    fn check_before_call(&self, copy: &WorkingCopy) -> Result<(), Error> {
        #[cfg(test)]
        if self.unchecked {
            return Ok(());
        }
        self.check_copy(copy)
    }

    /// A command on `copy` with the hardened settings, its Git directory and working tree named
    /// both as options and in the environment; nothing checked.
    fn hardened_on(&self, copy: &WorkingCopy) -> Command {
        let mut command = self.base(&copy.tree);
        hardened(&mut command);
        command
            .env("GIT_DIR", &copy.git_dir)
            .env("GIT_WORK_TREE", &copy.tree)
            .arg(dir_arg("--git-dir=", &copy.git_dir))
            .arg(dir_arg("--work-tree=", &copy.tree));
        command
    }

    /// Runs `command` and returns its result whatever its exit.
    fn run(&self, mut command: Command) -> Result<Output, Error> {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        command.output().map_err(|source| match source.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                if command.get_current_dir().is_none_or(Path::exists) =>
            {
                Error::Unavailable {
                    program: self.program.clone(),
                    source,
                }
            }
            _ => Error::Io(source),
        })
    }

    /// Runs `command` and returns what it printed when it succeeded.
    fn output(&self, command: Command, call: &'static str) -> Result<Vec<u8>, Error> {
        let out = self.run(command)?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(failed(call, &out))
        }
    }
}

/// Adds to `command` the environment and the `-c` settings of a call on a copy.
fn hardened(command: &mut Command) {
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        // A missing object is an error, never a fetch that could run a remote's program. Git
        // before 2.44 ignores it; there the allowlist, which refuses `extensions.*` and every
        // `remote.origin.*` key but `url` and `fetch`, is what stops a lazy fetch.
        .env("GIT_NO_LAZY_FETCH", "1");
    for setting in COPY_SETTINGS {
        command.arg("-c").arg(setting);
    }
}

fn dir_arg(option: &str, path: &Path) -> OsString {
    let mut arg = OsString::from(option);
    arg.push(path);
    arg
}

/// The NUL-terminated entries of `-z` output.
fn entries(out: &[u8]) -> impl Iterator<Item = &[u8]> {
    out.split(|&b| b == 0).filter(|entry| !entry.is_empty())
}

fn split_once(bytes: &[u8], separator: u8) -> Option<(&[u8], &[u8])> {
    let at = bytes.iter().position(|&b| b == separator)?;
    Some((&bytes[..at], &bytes[at + 1..]))
}

fn path_of(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsString::from_vec(bytes.to_vec()))
}

fn stderr_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).trim().to_owned()
}

fn failed(call: &'static str, out: &Output) -> Error {
    Error::Failed {
        call,
        code: out.status.code(),
        stderr: stderr_of(out),
    }
}

fn unexpected(call: &'static str, output: &[u8]) -> Error {
    Error::Unexpected {
        call,
        output: String::from_utf8_lossy(output).into_owned(),
    }
}

#[cfg(test)]
mod tests;
