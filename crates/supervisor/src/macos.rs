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

use rustix::io::Errno;
use rustix::process::{Pid, Signal};

/// What [`Pinned::facts`] reads of a process.
#[derive(Debug)]
pub(crate) struct Facts {
    pub start: u64,
    pub session: u32,
    /// Not a zombie: a zombie has ended and only waits to be reaped.
    pub alive: bool,
}

/// One process, named by its pid; see the module's note on what that does not hold.
#[derive(Debug)]
pub(crate) struct Pinned {
    pid: Pid,
}

impl Pinned {
    /// `None` when there is no such process.
    #[allow(clippy::unnecessary_wraps)] // the same signature as on Linux
    pub fn open(pid: u32) -> io::Result<Option<Self>> {
        let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
            return Ok(None);
        };
        Ok(bsd_info(pid).map(|_| Self { pid }))
    }

    /// The process's start time, session and state; `None` when it is gone.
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
            alive: info.pbi_status != libc::SZOMB,
        }))
    }

    /// Whether the process's environment, as it was when the process started its program,
    /// holds `name=value`. A process whose environment cannot be read holds nothing.
    #[allow(clippy::unnecessary_wraps)] // the same signature as on Linux
    pub fn carries(&self, name: &str, value: &str) -> io::Result<bool> {
        let Some(args) = proc_args(self.pid) else {
            return Ok(false);
        };
        let wanted = format!("{name}={value}");
        Ok(environment(&args).any(|entry| entry == wanted.as_bytes()))
    }

    /// Sends `SIGKILL` if the process still started at `start`.
    pub fn kill(&self, start: u64) -> io::Result<()> {
        match bsd_info(self.pid) {
            Some(info) if start_of(&info) == start => {}
            _ => return Ok(()),
        }
        match rustix::process::kill_process(self.pid, Signal::KILL) {
            Ok(()) | Err(Errno::SRCH) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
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

/// The environment entries of a `KERN_PROCARGS2` block: after the argument count, the program
/// path and its padding of NUL bytes, and that many arguments, each NUL-terminated.
fn environment(block: &[u8]) -> impl Iterator<Item = &[u8]> {
    let argc = block
        .get(..4)
        .and_then(|b| b.try_into().ok())
        .map_or(0, |b| usize::try_from(i32::from_ne_bytes(b)).unwrap_or(0));
    let rest = block.get(4..).unwrap_or_default();
    let mut entries = rest.split(|byte| *byte == 0);
    // The program path, then the padding, which shows as empty entries.
    let _ = entries.next();
    let mut entries = entries.skip_while(|entry| entry.is_empty());
    for _ in 0..argc {
        let _ = entries.next();
    }
    entries.take_while(|entry| !entry.is_empty())
}
