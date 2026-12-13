//! macOS: processes are listed with `proc_listallpids`, read with `proc_pidinfo` and the
//! `KERN_PROCARGS2` sysctl, and signalled with `kill`.
//!
//! macOS has no `pidfd`. A process is pinned by its start time instead, read again just before
//! the signal: a pid reused between that read and the signal would be hit. That window is one
//! system call long and is accepted (FEAT-002 design, "Workers").
//!
//! Not yet run on macOS: it is checked to compile for `aarch64-apple-darwin` only, until a macOS
//! runner exists (FEAT-002 plan, RISK-102).

use std::ffi::{c_int, c_void};
use std::io;
use std::mem::MaybeUninit;
use std::sync::OnceLock;

use rustix::io::Errno;
use rustix::process::{Pid, Signal};

use crate::Facts;

/// One process, named by its pid and the start time read when it was pinned; see the module's
/// note on what that does not hold.
#[derive(Debug)]
pub(crate) struct Pinned {
    pid: Pid,
    start: u64,
}

impl Pinned {
    /// `None` when there is no such process.
    #[allow(clippy::unnecessary_wraps)] // the same signature as on Linux
    pub fn open(pid: u32) -> io::Result<Option<Self>> {
        let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
            return Ok(None);
        };
        Ok(bsd_info(pid).map(|info| Self {
            pid,
            start: start_of(&info),
        }))
    }

    /// The process's owner; `None` when it is gone.
    #[allow(clippy::unnecessary_wraps)] // the same signature as on Linux
    pub fn owner(&self) -> io::Result<Option<u32>> {
        Ok(bsd_info(self.pid).map(|info| info.pbi_uid))
    }

    /// The process's start time, session, owner and state; `None` when it is gone.
    pub fn facts(&self) -> io::Result<Option<Facts>> {
        let Some(info) = bsd_info(self.pid) else {
            return Ok(None);
        };
        let session = match rustix::process::getsid(Some(self.pid)) {
            Ok(session) => session.as_raw_pid().unsigned_abs(),
            Err(Errno::SRCH) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        Ok(Some(Facts {
            start: start_of(&info),
            session,
            uid: info.pbi_uid,
            alive: info.pbi_status != libc::SZOMB,
            stopped: info.pbi_status == libc::SSTOP,
        }))
    }

    /// The worker tags in the process's arguments or environment, as they were when the
    /// process started its program ([`crate::procargs::entries`], [`crate::tags_in`]); `None`
    /// when they cannot be read.
    #[allow(clippy::unnecessary_wraps)] // the same signature as on Linux
    pub fn tags(&self) -> io::Result<Option<Vec<Vec<u8>>>> {
        Ok(proc_args(self.pid).map(|args| crate::tags_in(crate::procargs::entries(&args))))
    }

    /// The program's name, as `pbi_name` keeps it, or `pbi_comm` when that is empty; `None`
    /// when the process is gone.
    #[allow(clippy::unnecessary_wraps)] // the same signature as on Linux
    pub fn program(&self) -> io::Result<Option<String>> {
        Ok(bsd_info(self.pid).map(|info| {
            let name = c_chars(&info.pbi_name);
            if name.is_empty() {
                c_chars(&info.pbi_comm)
            } else {
                name
            }
        }))
    }

    /// Sends `signal` if the process still started when it did at the pin.
    pub fn signal(&self, signal: Signal) -> io::Result<()> {
        match bsd_info(self.pid) {
            Some(info) if start_of(&info) == self.start => {}
            _ => return Ok(()),
        }
        match rustix::process::kill_process(self.pid, signal) {
            Ok(()) | Err(Errno::SRCH) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

/// This boot, as Linux names it. Start times here are microseconds since the epoch, which
/// already differ from boot to boot, so one value serves every boot.
#[allow(clippy::unnecessary_wraps)] // the same signature as on Linux
pub(crate) fn boot() -> io::Result<u128> {
    Ok(0)
}

/// The pids of this user's processes.
pub(crate) fn own_pids() -> io::Result<Vec<u32>> {
    let uid = rustix::process::getuid().as_raw();
    let mut room: usize = 1024;
    loop {
        let mut pids: Vec<c_int> = vec![0; room];
        let bytes = c_int::try_from(room * size_of::<c_int>()).map_err(io::Error::other)?;
        // SAFETY: `proc_listallpids` writes at most `bytes` bytes into `pids`, which holds
        // exactly that many.
        let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast::<c_void>(), bytes) };
        let Ok(n) = usize::try_from(n) else {
            return Err(io::Error::last_os_error());
        };
        if n < room {
            pids.truncate(n);
            return Ok(pids
                .into_iter()
                .filter_map(Pid::from_raw)
                .filter(|pid| bsd_info(*pid).is_some_and(|info| info.pbi_uid == uid))
                .map(|pid| pid.as_raw_pid().unsigned_abs())
                .collect());
        }
        room *= 2;
    }
}

fn bsd_info(pid: Pid) -> Option<libc::proc_bsdinfo> {
    let mut info = MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = c_int::try_from(size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: `proc_pidinfo` writes at most `size` bytes into `info`, which has room for them.
    let written = unsafe {
        libc::proc_pidinfo(
            pid.as_raw_pid(),
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast::<c_void>(),
            size,
        )
    };
    // SAFETY: `info` started zeroed, a valid value of this all-integer struct, and
    // `proc_pidinfo` filled it whole.
    (written == size).then(|| unsafe { info.assume_init() })
}

/// A C string of `chars`, up to its first NUL.
fn c_chars(chars: &[libc::c_char]) -> String {
    let bytes: Vec<u8> = chars
        .iter()
        .take_while(|c| **c != 0)
        .map(|c| c.to_ne_bytes()[0])
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn start_of(info: &libc::proc_bsdinfo) -> u64 {
    info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec
}

/// The `KERN_PROCARGS2` block of a process: its argument count, program path, arguments and
/// environment. `None` when it cannot be read.
fn proc_args(pid: Pid) -> Option<Vec<u8>> {
    let mut size = arg_max()?;
    let mut buffer = vec![0_u8; size];
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid.as_raw_pid()];
    // SAFETY: `sysctl` writes at most `size` bytes into `buffer`, which holds that many, and
    // sets `size` to the bytes written.
    let result = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast::<c_void>(),
            &raw mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (result == 0).then(|| {
        buffer.truncate(size);
        buffer
    })
}

fn arg_max() -> Option<usize> {
    static ARG_MAX: OnceLock<Option<usize>> = OnceLock::new();
    *ARG_MAX.get_or_init(read_arg_max)
}

fn read_arg_max() -> Option<usize> {
    let mut value: c_int = 0;
    let mut size = size_of::<c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: `sysctl` writes one `c_int` into `value` and its size into `size`.
    let result = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&raw mut value).cast::<c_void>(),
            &raw mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if result == 0 {
        usize::try_from(value).ok()
    } else {
        None
    }
}
