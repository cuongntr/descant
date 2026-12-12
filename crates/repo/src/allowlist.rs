//! The keys a writer's copy may have in its own configuration (FEAT-004 design, "Security").
//!
//! A copy's configuration is the writer's to change, so any key Git could read to run a program,
//! or to look elsewhere for its files, must not get through. Only what `git clone` writes, and a
//! writer's name and address for its commits, is allowed; every other key is refused, whatever
//! its value, so a key Git adds later is refused too.

/// The `core.*` variables `git clone` writes in a new repository's configuration.
const CORE_AT_CLONE: &[&str] = &[
    "repositoryformatversion",
    "filemode",
    "bare",
    "logallrefupdates",
    "symlinks",
    "ignorecase",
    "precomposeunicode",
];

/// Whether `key`, as `git config --list` prints it, is allowed in a copy's configuration.
///
/// Git prints a key as `section.variable` or `section.subsection.variable`, with the section and
/// the variable in lower case and the subsection as written; a subsection may itself hold dots,
/// a variable may not.
pub(crate) fn allowed(key: &str) -> bool {
    let Some((section, rest)) = key.split_once('.') else {
        return false;
    };
    let (subsection, variable) = match rest.rsplit_once('.') {
        Some((subsection, variable)) => (Some(subsection), variable),
        None => (None, rest),
    };
    match (section, subsection) {
        ("core", None) => CORE_AT_CLONE.contains(&variable),
        // What clone writes; `promisor`, `uploadpack`, `vcs`, `proxy` and the rest of
        // `remote.origin.*` could make a lazy fetch run a program.
        ("remote", Some("origin")) => matches!(variable, "url" | "fetch"),
        ("branch", Some(name)) => !name.is_empty() && matches!(variable, "remote" | "merge"),
        ("user", None) => matches!(variable, "name" | "email"),
        _ => false,
    }
}

/// The keys of `git config --list -z` output: each entry is the key, a newline and the value,
/// or the key alone for a key with no value, and ends with a NUL.
pub(crate) fn keys(listing: &[u8]) -> impl Iterator<Item = String> + '_ {
    listing
        .split(|&b| b == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let key = entry.split(|&b| b == b'\n').next().unwrap_or_default();
            String::from_utf8_lossy(key).into_owned()
        })
}

#[cfg(test)]
mod tests {
    use super::{allowed, keys};

    #[test]
    fn what_clone_writes_is_allowed() {
        for key in [
            "core.repositoryformatversion",
            "core.filemode",
            "core.bare",
            "core.logallrefupdates",
            "core.symlinks",
            "core.ignorecase",
            "core.precomposeunicode",
            "remote.origin.url",
            "remote.origin.fetch",
            "branch.main.remote",
            "branch.main.merge",
            "branch.feature/with.dots.merge",
            "user.name",
            "user.email",
        ] {
            assert!(allowed(key), "{key}");
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for key in [
            "core.fsmonitor",
            "core.pager",
            "core.worktree",
            "core.hookspath",
            "core.alternaterefscommand",
            "core.sshcommand",
            "core.attributesfile",
            "diff.external",
            "alias.status",
            "filter.evil.clean",
            "filter.evil.smudge",
            "extensions.worktreeconfig",
            "extensions.objectformat",
            "include.path",
            "includeif.gitdir:/x.path",
            "remote.other.url",
            "remote.origin.promisor",
            "remote.origin.partialclonefilter",
            "remote.origin.uploadpack",
            "remote.origin.receivepack",
            "remote.origin.vcs",
            "remote.origin.proxy",
            "remote.origin.pushurl",
            "remote.origin.x.url",
            "branch.main.rebase",
            "user.signingkey",
            "core",
            "",
        ] {
            assert!(!allowed(key), "{key}");
        }
    }

    #[test]
    fn keys_are_read_from_a_nul_separated_listing() {
        let listing = b"core.bare\nfalse\0alias.st\n!touch x\0core.novalue\0";
        let found: Vec<String> = keys(listing).collect();
        assert_eq!(found, ["core.bare", "alias.st", "core.novalue"]);
    }
}
