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

/// What [`Pinned::facts`] reads of a process.
#[derive(Debug)]
pub(crate) struct Facts {
    pub start: u64,
    pub session: u32,
    pub uid: u32,
    /// Not a zombie: a zombie has ended and only waits to be reaped.
    pub alive: bool,
}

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

    /// The process's start time, session, owner and state; `None` when it is gone.
    pub fn facts(&self) -> io::Result<Option<Facts>> {
        let uid = match fs::metadata(format!("/proc/{}", self.pid)) {
            Ok(meta) => meta.uid(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let Some(raw) = self.read("stat")? else {
            return Ok(None);
        };
        let text = String::from_utf8_lossy(&raw);
        let (ticks, session, alive) = parse_stat(&text).ok_or_else(|| {
            io::Error::other(format!("unexpected /proc/{}/stat: {text}", self.pid))
        })?;
        Ok(Some(Facts {
            start: (boot()? << TICK_BITS) | (ticks & ((1 << TICK_BITS) - 1)),
            session,
            uid,
            alive,
        }))
    }

    /// Whether the process's environment, as it was when the process started its program,
    /// holds `name=value`; `None` when it cannot be read (a process may forbid it).
    pub fn carries(&self, name: &str, value: &str) -> io::Result<Option<bool>> {
        let environ = match self.read("environ") {
            Ok(Some(environ)) => environ,
            Ok(None) => return Ok(Some(false)),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Ok(None),
            Err(e) => return Err(e),
        };
        let wanted = format!("{name}={value}");
        Ok(Some(
            environ
                .split(|byte| *byte == 0)
                .any(|entry| entry == wanted.as_bytes()),
        ))
    }

    /// Sends `SIGKILL` through the pin. `start` is not needed here: the pin is the check.
    pub fn kill(&self, _start: u64) -> io::Result<()> {
        match rustix::process::pidfd_send_signal(&self.fd, Signal::KILL) {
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

/// Bits of a start time that hold the ticks since boot: 2^40 ticks at 100 a second is 349 years.
const TICK_BITS: u32 = 40;

/// 23 bits of this boot's id, put above the ticks of every start time: ticks count from each
/// boot, so without them a pid and start recorded before a reboot could name a process after
/// it. Two boots share the bits once in eight million. The result stays below 2^63, so the
/// store keeps it as a positive integer.
fn boot() -> io::Result<u64> {
    static BOOT: OnceLock<u64> = OnceLock::new();
    if let Some(boot) = BOOT.get() {
        return Ok(*boot);
    }
    let id = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let hex: String = id.chars().filter(char::is_ascii_hexdigit).take(6).collect();
    let bits = u64::from_str_radix(&hex, 16)
        .map_err(|e| io::Error::other(format!("unexpected boot id {id}: {e}")))?;
    Ok(*BOOT.get_or_init(|| bits >> 1))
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
/// for the start time, the session and whether the process is alive (not a zombie). `comm` may
/// hold spaces and parentheses, so fields are counted from the last `)`.
fn parse_stat(stat: &str) -> Option<(u64, u32, bool)> {
    let rest = &stat[stat.rfind(')')? + 1..];
    // proc(5) numbers the fields from 1; `rest` starts at field 3.
    let field = |n: usize| rest.split_whitespace().nth(n - 3);
    Some((
        field(22)?.parse().ok()?,
        field(6)?.parse().ok()?,
        !matches!(field(3)?, "Z" | "X"),
    ))
}

#[cfg(test)]
mod tests {
    use super::{Pinned, TICK_BITS, boot, parse_stat};

    #[test]
    fn a_start_carries_the_boot_and_fits_the_store() {
        let pinned = Pinned::open(std::process::id()).unwrap().unwrap();
        let start = pinned.facts().unwrap().unwrap().start;
        assert_eq!(start >> TICK_BITS, boot().unwrap());
        assert!(i64::try_from(start).is_ok());
    }

    #[test]
    fn a_name_with_spaces_and_parentheses_does_not_shift_the_fields() {
        let stat = "4242 (a) b (c)) S 1 4242 4241 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 \
                    987654 1000 10 18446744073709551615";
        assert_eq!(parse_stat(stat), Some((987_654, 4241, true)));
        let zombie = stat.replace(") S ", ") Z ");
        assert_eq!(parse_stat(&zombie), Some((987_654, 4241, false)));
        assert!(parse_stat("4242 (cut").is_none());
    }
}
