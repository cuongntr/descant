//! Linux: processes are listed and read from `/proc`, and pinned with a `pidfd`.
//!
//! A `pidfd` names one process, never a later one with the same pid. A process is pinned first,
//! then read, then signalled through the pin. If the pid was reused before the pin, what is read
//! is the new process, the one the pin holds, so the decision is about the right process. If the
//! pinned process ends after the pin, the signal through the pin reaches nobody.

use std::fs;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::sync::OnceLock;

use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal};

use crate::Facts;

/// One process, held so that its pid cannot name another process while it is held.
#[derive(Debug)]
pub(crate) struct Pinned {
    pid: Pid,
    fd: OwnedFd,
}

impl Pinned {
    /// Pins `pid`; `None` when there is no such process.
    pub fn open(pid: u32) -> io::Result<Option<Self>> {
        let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
            return Ok(None);
        };
        match rustix::process::pidfd_open(pid, PidfdFlags::empty()) {
            Ok(fd) => Ok(Some(Self { pid, fd })),
            Err(Errno::SRCH) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// The process's owner; `None` when it is gone.
    pub fn owner(&self) -> io::Result<Option<u32>> {
        match fs::metadata(format!("/proc/{}", self.pid)) {
            Ok(meta) => Ok(Some(meta.uid())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The process's start time, session, owner and state; `None` when it is gone.
    pub fn facts(&self) -> io::Result<Option<Facts>> {
        let Some(uid) = self.owner()? else {
            return Ok(None);
        };
        let Some(raw) = self.read("stat")? else {
            return Ok(None);
        };
        let text = String::from_utf8_lossy(&raw);
        match read_stat(&text) {
            Ok(Stat::Gone) => Ok(None),
            Ok(Stat::There {
                start,
                session,
                state,
            }) => Ok(Some(Facts {
                start,
                session,
                uid,
                alive: state != 'Z',
                stopped: matches!(state, 'T' | 't'),
            })),
            Err(what) => Err(io::Error::other(format!(
                "{what} in /proc/{}/stat: {text}",
                self.pid
            ))),
        }
    }

    /// The worker tags in the process's environment, as it was when the process started its
    /// program ([`crate::tags_in`]); `None` when it cannot be read (a process may forbid it).
    pub fn tags(&self) -> io::Result<Option<Vec<Vec<u8>>>> {
        match self.read("environ") {
            Ok(Some(environ)) => Ok(Some(crate::tags_in(environ.split(|byte| *byte == 0)))),
            Ok(None) => Ok(Some(Vec::new())),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The program's name, as `comm` keeps it; `None` when the process is gone.
    pub fn program(&self) -> io::Result<Option<String>> {
        Ok(self
            .read("comm")?
            .map(|comm| String::from_utf8_lossy(&comm).trim_end().to_owned()))
    }

    /// Sends `signal` through the pin.
    pub fn signal(&self, signal: Signal) -> io::Result<()> {
        match rustix::process::pidfd_send_signal(&self.fd, signal) {
            Ok(()) | Err(Errno::SRCH) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    fn read(&self, file: &str) -> io::Result<Option<Vec<u8>>> {
        match fs::read(format!("/proc/{}/{file}", self.pid)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e)
                if e.kind() == io::ErrorKind::NotFound
                    || e.raw_os_error() == Some(Errno::SRCH.raw_os_error()) =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
}

/// This boot's id. Start times count clock ticks from each boot, so they name a process only
/// within one boot.
pub(crate) fn boot() -> io::Result<u128> {
    static BOOT: OnceLock<u128> = OnceLock::new();
    if let Some(boot) = BOOT.get() {
        return Ok(*boot);
    }
    let id = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let hex: String = id.chars().filter(char::is_ascii_hexdigit).collect();
    let boot = u128::from_str_radix(&hex, 16)
        .ok()
        .filter(|_| hex.len() == 32)
        .ok_or_else(|| io::Error::other(format!("unexpected boot id {id}")))?;
    Ok(*BOOT.get_or_init(|| boot))
}

/// The pids of this user's processes.
pub(crate) fn own_pids() -> io::Result<Vec<u32>> {
    let uid = rustix::process::getuid().as_raw();
    let mut pids = Vec::new();
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse().ok()) else {
            continue;
        };
        match entry.metadata() {
            Ok(meta) if meta.uid() == uid => pids.push(pid),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(pids)
}

/// Reads `/proc/<pid>/stat`: `pid (comm) state ppid pgrp session ... starttime ...` (proc(5)),
/// for the start time, the session and the state. `comm` may hold spaces and parentheses, so
/// fields are counted from the last `)`. The session is -1 once the process is dead (`X`) or
/// being reaped (`Z`).
fn parse_stat(stat: &str) -> Option<(u64, i64, char)> {
    let rest = &stat[stat.rfind(')')? + 1..];
    // proc(5) numbers the fields from 1; `rest` starts at field 3.
    let field = |n: usize| rest.split_whitespace().nth(n - 3);
    let mut state = field(3)?.chars();
    let (Some(state), None) = (state.next(), state.next()) else {
        return None;
    };
    Some((field(22)?.parse().ok()?, field(6)?.parse().ok()?, state))
}

/// What `/proc/<pid>/stat` says of a process.
#[derive(Debug, PartialEq, Eq)]
enum Stat {
    /// Dead and being removed: there is nothing left to stop.
    Gone,
    /// There, alive or a zombie not yet being reaped.
    There {
        start: u64,
        session: u32,
        state: char,
    },
}

/// Reads `text`, as read from `/proc/<pid>/stat`, into a [`Stat`]; the error says what was
/// unexpected.
fn read_stat(text: &str) -> Result<Stat, &'static str> {
    let (start, session, state) = parse_stat(text).ok_or("unexpected fields")?;
    // Dead and being removed (`X`), or a zombie being reaped: the kernel has already cleared
    // its session, which reads -1.
    if state == 'X' || (state == 'Z' && session == -1) {
        return Ok(Stat::Gone);
    }
    let session = u32::try_from(session).map_err(|_| "unexpected session")?;
    Ok(Stat::There {
        start,
        session,
        state,
    })
}

#[cfg(test)]
mod tests {
    use super::{Stat, boot, parse_stat, read_stat};

    #[test]
    fn the_boot_is_read_whole_and_stays_the_same() {
        let first = boot().unwrap();
        assert_ne!(first, 0);
        assert_eq!(boot().unwrap(), first);
    }

    #[test]
    fn a_name_with_spaces_and_parentheses_does_not_shift_the_fields() {
        let stat = "4242 (a) b (c)) S 1 4242 4241 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 \
                    987654 1000 10 18446744073709551615";
        assert_eq!(parse_stat(stat), Some((987_654, 4241, 'S')));
        let zombie = stat.replace(") S ", ") Z ");
        assert_eq!(parse_stat(&zombie), Some((987_654, 4241, 'Z')));
        // As read from a process being removed, mid-sweep.
        let dead = "2258634 (supervise-f5bc9) X 0 -1 -1 0 -1 4228108 110 0 0 0 0 0 0 0 20 0 0 \
                    0 412587854 0 0";
        assert_eq!(parse_stat(dead), Some((412_587_854, -1, 'X')));
        assert!(parse_stat("4242 (cut").is_none());
    }

    /// A zombie being reaped: the kernel has already cleared its session (found while a worker
    /// was being stopped, 2026-12-07). Any other state with no session is unexpected.
    #[test]
    fn a_process_being_reaped_is_gone() {
        let reaped = "2258634 (supervise-f5bc9) Z 0 -1 -1 0 -1 4228108 110 0 0 0 0 0 0 0 20 0 0 \
                      0 412587854 0 0";
        assert_eq!(read_stat(reaped), Ok(Stat::Gone));
        let dead = reaped.replace(") Z ", ") X ");
        assert_eq!(read_stat(&dead), Ok(Stat::Gone));
        for state in ['R', 'S', 'D', 'T', 't'] {
            let odd = reaped.replace(") Z ", &format!(") {state} "));
            assert_eq!(read_stat(&odd), Err("unexpected session"), "{state}");
        }
        let zombie = reaped.replace(" -1 -1 0 ", " 4242 4241 0 ");
        assert_eq!(
            read_stat(&zombie),
            Ok(Stat::There {
                start: 412_587_854,
                session: 4241,
                state: 'Z'
            })
        );
        assert_eq!(read_stat("4242 (cut"), Err("unexpected fields"));
    }
}
