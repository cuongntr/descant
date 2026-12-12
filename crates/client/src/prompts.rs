//! Reading a score's prompt files (FEAT-004 design, "Role cards"): the one function the CLI,
//! `descant mcp` and `descant pi-found` read them with.
//!
//! A model can choose the score path that the `found` tool reads, so nothing here trusts the
//! path. Each file is opened once, component by component from the score's directory, never
//! following a symbolic link. Its type and size are checked on the opened handle, and the read
//! stops at the limit, so the file cannot be swapped between a check and the read.

use std::collections::BTreeMap;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{AtFlags, FileType, Mode, OFlags, fstat, open, openat, statat};
use rustix::io::Errno;

/// Reads each of `paths`, relative to `directory`, the score's directory: its text, or why it
/// cannot be read, in words. `limit` is the most bytes a text may have.
#[must_use]
pub fn read_prompt_files(
    directory: &Path,
    paths: &[String],
    limit: usize,
) -> BTreeMap<String, Result<String, String>> {
    paths
        .iter()
        .map(|path| (path.clone(), read_one(directory, path, limit)))
        .collect()
}

fn read_one(directory: &Path, path: &str, limit: usize) -> Result<String, String> {
    let parts: Vec<&str> = path.split('/').collect();
    if path.starts_with('/')
        || parts
            .iter()
            .any(|p| p.is_empty() || *p == "." || *p == "..")
    {
        return Err("it is not inside the score's directory".into());
    }
    let Some((last, within)) = parts.split_last() else {
        return Err("it is not inside the score's directory".into());
    };
    let base = if directory.as_os_str().is_empty() {
        Path::new(".")
    } else {
        directory
    };
    let directory_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let mut dir: OwnedFd = open(base, directory_flags, Mode::empty())
        .map_err(|e| format!("the score's directory cannot be opened: {e}"))?;
    for part in within {
        dir = match openat(
            &dir,
            *part,
            directory_flags | OFlags::NOFOLLOW,
            Mode::empty(),
        ) {
            Ok(next) => next,
            // A link opened as a directory without following it fails as not a directory.
            Err(Errno::NOTDIR) if is_link(&dir, part) => {
                return Err(opened(Errno::LOOP, "a directory on its way"));
            }
            Err(e) => return Err(opened(e, "a directory on its way")),
        };
    }
    // Non-blocking, so that a FIFO in its place does not wait for a writer.
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    let file =
        openat(&dir, *last, flags | OFlags::CLOEXEC, Mode::empty()).map_err(|e| opened(e, "it"))?;
    let stat = fstat(&file).map_err(|e| format!("it cannot be read: {e}"))?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err("it is not a regular file".into());
    }
    let mut bytes = Vec::new();
    let most = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    std::fs::File::from(file)
        .take(most)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("it cannot be read: {e}"))?;
    if bytes.len() > limit {
        return Err(format!(
            "it is over {limit} bytes, the most a card may hold"
        ));
    }
    String::from_utf8(bytes).map_err(|_| "it is not UTF-8 text".to_owned())
}

/// Whether `name` in `dir` is a symbolic link, for the words of a refusal only.
fn is_link(dir: &OwnedFd, name: &str) -> bool {
    statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)
        .is_ok_and(|stat| FileType::from_raw_mode(stat.st_mode) == FileType::Symlink)
}

/// Why opening `what` failed, in words.
fn opened(error: Errno, what: &str) -> String {
    match error {
        Errno::LOOP | Errno::MLINK => format!("{what} is a symbolic link, which is not followed"),
        Errno::NOENT => "it does not exist".to_owned(),
        Errno::NOTDIR => format!("{what} is not a directory"),
        other => format!("it cannot be opened: {other}"),
    }
}
