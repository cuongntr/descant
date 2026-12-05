//! Process groups, bounded writes, identity-checked kill and reaping of worker processes
//! (FEAT-002 design, "Workers").
//!
//! A worker is started in a new session, so its leader's pid is also its process group and
//! session id, and every process of it carries [`WORKER_ENV`] in its environment. The daemon
//! writes to its input only with a bounded wait ([`Worker::write`]). Stopping it kills its group,
//! then [`sweep`]s for its processes that left the group, then reaps the leader.
//!
//! A pid is reused once its process is gone, so a process is named here by its [`Identity`]: the
//! pid with the time the process started. Nothing is killed on a pid alone: each process is
//! pinned first (a `pidfd` on Linux), then checked, then signalled through the pin.
//!
//! The one crate allowed `unsafe`, for system calls; each block says why it is sound.
#![allow(unsafe_code)]

use std::collections::HashSet;
use std::io;
use std::os::fd::AsFd;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use rustix::io::Errno;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod os;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod os;

/// The environment variable every process of a worker carries; its value is the worker's tag.
pub const WORKER_ENV: &str = "DESCANT_WORKER";

/// How many times [`sweep`] lists the processes at most: a process of a worker may start another
/// while it is being killed, and the next pass finds that one.
const SWEEP_PASSES: usize = 8;

/// One process across time. A pid alone is reused; a pid with its start time is not.
///
/// `start` is what the system reports: clock ticks since boot on Linux, microseconds since the
/// epoch on macOS. It is compared, never read as a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Identity {
    pub pid: u32,
    pub start: u64,
}

/// What the daemon keeps of a worker so it can find its processes again, after a stop or after
/// the daemon itself was killed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recorded {
    /// The value of [`WORKER_ENV`] in the worker's processes.
    pub tag: String,
    /// The process that was started; its pid is also the worker's session id.
    pub leader: Identity,
}

/// The identity of the process `pid` now, or `None` when there is none.
///
/// # Errors
///
/// When the system cannot be asked.
pub fn identity_of(pid: u32) -> io::Result<Option<Identity>> {
    let Some(pinned) = os::Pinned::open(pid)? else {
        return Ok(None);
    };
    Ok(pinned.facts()?.map(|facts| Identity {
        pid,
        start: facts.start,
    }))
}

/// A started worker. Dropping it stops it, as [`Worker::stop`] does, without the exit status.
#[derive(Debug)]
pub struct Worker {
    child: Child,
    recorded: Recorded,
    input: Input,
    output: Option<ChildStdout>,
    stopped: bool,
}

/// Starts `command` as a worker tagged `tag`: in a new session, with [`WORKER_ENV`] set, its
/// input and output piped. The caller sets its arguments, working directory and error output.
///
/// # Errors
///
/// When the program cannot be started or the system cannot be asked about it.
pub fn start(mut command: Command, tag: &str) -> io::Result<Worker> {
    command
        .env(WORKER_ENV, tag)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    // SAFETY: the closure runs in the child between `fork` and `exec`, where only
    // async-signal-safe calls are allowed. `setsid` is one: a single system call that allocates
    // nothing and takes no lock.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut command, || {
            rustix::process::setsid()?;
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    // The child is not reaped until `stop`, so neither its pid nor its group's id can name
    // another process before then: what is read now is the process that was started.
    let leader = identity_of(child.id()).and_then(|leader| {
        leader.ok_or_else(|| io::Error::other("the worker was gone as soon as it started"))
    });
    let leader = match leader {
        Ok(leader) => leader,
        Err(e) => {
            let _ = kill_group(child.id());
            let _ = child.wait();
            return Err(e);
        }
    };
    let (Some(stdin), output) = (child.stdin.take(), child.stdout.take()) else {
        unreachable!("`start` pipes the worker's input")
    };
    let worker = Worker {
        recorded: Recorded {
            tag: tag.to_owned(),
            leader,
        },
        child,
        input: Input::Open(stdin),
        output,
        stopped: false,
    };
    // A failure here drops `worker`, which stops it.
    if let Input::Open(stdin) = &worker.input {
        rustix::io::ioctl_fionbio(stdin, true)?;
    }
    Ok(worker)
}

/// Sends `SIGKILL` to the process group `pgid`. Only for a group whose leader this process
/// started and has not reaped, so the id cannot name another group.
fn kill_group(pgid: u32) -> io::Result<()> {
    let Some(pgid) = i32::try_from(pgid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    else {
        return Ok(());
    };
    match rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL) {
        Ok(()) | Err(Errno::SRCH) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Why a [`Worker::write`] did not write everything.
#[derive(Debug)]
pub enum WriteError {
    /// The worker did not read in time; `written` bytes of the message reached it.
    TimedOut {
        written: usize,
    },
    /// The worker closed its input, or exited; `written` bytes reached it.
    Closed {
        written: usize,
    },
    /// An earlier write failed part way, so the worker's input holds part of a message and
    /// nothing more may follow it.
    Broken,
    Io(io::Error),
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TimedOut { written } => {
                write!(
                    f,
                    "the worker did not read in time ({written} bytes written)"
                )
            }
            Self::Closed { written } => {
                write!(f, "the worker closed its input ({written} bytes written)")
            }
            Self::Broken => write!(f, "an earlier write to the worker failed part way"),
            Self::Io(e) => write!(f, "writing to the worker: {e}"),
        }
    }
}

impl std::error::Error for WriteError {}

#[derive(Debug)]
enum Input {
    Open(ChildStdin),
    Broken,
}

impl Worker {
    /// What to keep of this worker to find its processes again.
    #[must_use]
    pub fn recorded(&self) -> &Recorded {
        &self.recorded
    }

    /// The worker's output, once: whoever reads it owns it.
    pub fn take_output(&mut self) -> Option<ChildStdout> {
        self.output.take()
    }

    /// Writes all of `bytes` to the worker's input, waiting at most `wait` for it to read.
    ///
    /// A write that fails part way leaves part of a message in the input; every later write
    /// then fails with [`WriteError::Broken`], and the worker should be stopped.
    ///
    /// # Errors
    ///
    /// See [`WriteError`].
    pub fn write(&mut self, bytes: &[u8], wait: Duration) -> Result<(), WriteError> {
        let Input::Open(stdin) = &self.input else {
            return Err(WriteError::Broken);
        };
        let result = write_within(stdin, bytes, Instant::now() + wait);
        if result.is_err() {
            self.input = Input::Broken;
        }
        result
    }

    /// Kills the worker's process group, then each of its processes that left the group
    /// ([`sweep`]), then reaps the process that was started.
    ///
    /// # Errors
    ///
    /// When the system cannot be asked or a signal cannot be sent.
    pub fn stop(mut self) -> io::Result<ExitStatus> {
        self.stopped = true;
        self.kill_all()?;
        self.child.wait()
    }

    fn kill_all(&mut self) -> io::Result<()> {
        self.input = Input::Broken;
        // The leader is not reaped yet, so its pid still names this worker's group.
        kill_group(self.recorded.leader.pid)?;
        sweep(std::slice::from_ref(&self.recorded))?;
        Ok(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if !self.stopped {
            let _ = self.kill_all();
            let _ = self.child.wait();
        }
    }
}

fn write_within(stdin: &ChildStdin, mut bytes: &[u8], deadline: Instant) -> Result<(), WriteError> {
    let mut written = 0;
    while !bytes.is_empty() {
        match rustix::io::write(stdin, bytes) {
            Ok(n) => {
                written += n;
                bytes = &bytes[n..];
            }
            Err(Errno::AGAIN) => {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(WriteError::TimedOut { written });
                }
                wait_writable(stdin, left).map_err(WriteError::Io)?;
            }
            Err(Errno::INTR) => {}
            Err(Errno::PIPE) => return Err(WriteError::Closed { written }),
            Err(e) => return Err(WriteError::Io(e.into())),
        }
    }
    Ok(())
}

/// Waits until the input can take more, it is closed, or `left` passes.
fn wait_writable(stdin: &ChildStdin, left: Duration) -> io::Result<()> {
    let timeout = rustix::event::Timespec {
        tv_sec: left.as_secs().try_into().unwrap_or(i64::MAX),
        tv_nsec: left.subsec_nanos().into(),
    };
    let fd = stdin.as_fd();
    let mut fds = [rustix::event::PollFd::new(
        &fd,
        rustix::event::PollFlags::OUT,
    )];
    match rustix::event::poll(&mut fds, Some(&timeout)) {
        Ok(_) | Err(Errno::INTR) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Kills every process of this user that belongs to one of `workers`, and returns them.
///
/// A process belongs to a worker when it carries the worker's tag in its environment, or when
/// it is in the worker's session and that session is still the worker's: its leader is the
/// recorded one, or gone. A leader whose pid now names another process is a reused pid, and
/// that session is left alone. A process that both started its own session and cleared its
/// environment escapes; that is a worker working around Descant on purpose (brief, decision 3).
///
/// Called after every stop, and at every daemon start with every recorded worker: a recorded
/// leader found in the result was an orphan of a killed daemon.
///
/// # Errors
///
/// When the system cannot be asked or a signal cannot be sent.
pub fn sweep(workers: &[Recorded]) -> io::Result<Vec<Identity>> {
    let mut sessions = Vec::new();
    for worker in workers {
        if session_is_theirs(&worker.leader)? {
            sessions.push(worker.leader.pid);
        }
    }
    let me = std::process::id();
    let mut killed = Vec::new();
    let mut seen = HashSet::new();
    for _ in 0..SWEEP_PASSES {
        let mut found = false;
        for pid in os::own_pids()? {
            if pid == me {
                continue;
            }
            let Some(pinned) = os::Pinned::open(pid)? else {
                continue;
            };
            let Some(facts) = pinned.facts()? else {
                continue;
            };
            if !facts.alive {
                continue;
            }
            let theirs = sessions.contains(&facts.session)
                || workers
                    .iter()
                    .any(|w| pinned.carries(WORKER_ENV, &w.tag).unwrap_or(false));
            if !theirs {
                continue;
            }
            let identity = Identity {
                pid,
                start: facts.start,
            };
            pinned.kill(facts.start)?;
            if seen.insert(identity) {
                killed.push(identity);
                found = true;
            }
        }
        if !found {
            break;
        }
    }
    Ok(killed)
}

/// Whether the session named by `leader`'s pid is still the worker's: its leader is the recorded
/// process, or gone. When it is gone, a stranger's session that took the same id and whose own
/// leader exited too would be taken for the worker's; that needs the pid reused as a session
/// leader and that leader gone within one stop, and is accepted.
fn session_is_theirs(leader: &Identity) -> io::Result<bool> {
    let Some(pinned) = os::Pinned::open(leader.pid)? else {
        return Ok(true);
    };
    Ok(match pinned.facts()? {
        Some(facts) => facts.start == leader.start,
        None => true,
    })
}
