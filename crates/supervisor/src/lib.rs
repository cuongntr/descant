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
use rustix::process::Signal;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod os;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod os;
#[cfg(any(target_os = "macos", test))]
mod procargs;

/// The environment variable every process of a worker carries; its value is the worker's tag.
pub const WORKER_ENV: &str = "DESCANT_WORKER";

/// How long [`sweep`] lists processes again while each listing still finds one of the workers'
/// it has not stopped: a process may start another just before it is stopped.
const SWEEP_WAIT: Duration = Duration::from_secs(2);

/// One process across time. A pid alone is reused; a pid with its start time, in one boot, is
/// not, unless the system runs through all its pids within one tick of the start time's clock.
///
/// `start` is compared, never read as a time: on Linux the clock ticks since boot (100 a
/// second), on macOS microseconds since the epoch. `boot` is the Linux boot id, since ticks
/// count from each boot; on macOS it is 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Identity {
    pub pid: u32,
    pub start: u64,
    pub boot: u128,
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
    let boot = os::boot()?;
    Ok(pinned.facts()?.map(|facts| Identity {
        pid,
        start: facts.start,
        boot,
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
            if kill_leader(&mut child).is_ok() {
                let _ = child.wait();
            }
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

/// Kills the group of `child`, which this process started and has not reaped, so that its pid
/// still names its group; then `child` itself, since the group's signal succeeds when it
/// reaches any one process of the group. An error means `child` may still run and must not be
/// waited for.
fn kill_leader(child: &mut Child) -> io::Result<()> {
    let _ = kill_group(child.id());
    // Succeeds on a child that has ended and is not reaped yet.
    child.kill()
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
    match rustix::process::kill_process_group(pgid, Signal::KILL) {
        Ok(()) | Err(Errno::SRCH) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Why a [`Worker::write`] did not write everything. In each case `written` bytes of the
/// message reached the worker.
#[derive(Debug)]
pub enum WriteError {
    /// The worker did not read it all in time.
    TimedOut {
        written: usize,
    },
    /// The worker closed its input, or exited.
    Closed {
        written: usize,
    },
    /// An earlier write failed part way, so the worker's input holds part of a message and
    /// nothing more may follow it.
    Broken,
    Io {
        written: usize,
        error: io::Error,
    },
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
            Self::Io { written, error } => {
                write!(
                    f,
                    "writing to the worker ({written} bytes written): {error}"
                )
            }
        }
    }
}

impl std::error::Error for WriteError {}

/// Why a [`sweep`] may have left a process of a worker running.
#[derive(Debug)]
pub struct SweepError {
    /// What it killed all the same.
    pub killed: Vec<Identity>,
    /// Each process it could not read or signal, and a sweep cut off because processes of the
    /// workers kept appearing.
    pub failures: Vec<io::Error>,
}

impl std::fmt::Display for SweepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a process of a worker may still run:")?;
        for failure in &self.failures {
            write!(f, " {failure};")?;
        }
        Ok(())
    }
}

impl std::error::Error for SweepError {}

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

    /// Writes all of `bytes` to the worker's input, waiting at most `wait` in all for it to
    /// read.
    ///
    /// A write that fails part way leaves part of a message in the input; every later write
    /// then fails with [`WriteError::Broken`], and the worker should be stopped.
    ///
    /// A worker that exits shows as [`WriteError::Closed`] only while `SIGPIPE` is ignored, as
    /// the Rust runtime sets it in every Rust program; a host that restores it would be killed
    /// by the signal instead.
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
    /// ([`sweep`]), then reaps the process that was started. It is reaped whatever the sweep
    /// returned, once the signal to it was sent.
    ///
    /// # Errors
    ///
    /// When a process of the worker may still run ([`SweepError`]), or the system cannot be
    /// asked. If not even the process that was started could be signalled, it is not waited
    /// for, so the error comes back instead of a wait that would not end.
    pub fn stop(mut self) -> io::Result<ExitStatus> {
        self.stopped = true;
        let swept = self.kill_all()?;
        let status = self.child.wait();
        swept?;
        status
    }

    /// Kills the group and the leader, then sweeps. The outer error: the leader could not be
    /// signalled. The
    /// inner one: the sweep may have left a process running.
    fn kill_all(&mut self) -> io::Result<io::Result<()>> {
        self.input = Input::Broken;
        kill_leader(&mut self.child)?;
        let swept = sweep(std::slice::from_ref(&self.recorded));
        Ok(swept.map(drop).map_err(io::Error::other))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if !self.stopped && self.kill_all().is_ok() {
            let _ = self.child.wait();
        }
    }
}

fn write_within(stdin: &ChildStdin, mut bytes: &[u8], deadline: Instant) -> Result<(), WriteError> {
    let mut written = 0;
    while !bytes.is_empty() {
        let wait = match rustix::io::write(stdin, bytes) {
            Ok(n) if n > 0 => {
                written += n;
                bytes = &bytes[n..];
                false
            }
            Err(Errno::AGAIN) => true,
            Err(Errno::INTR) => false,
            // A pipe takes at least one byte of a non-empty write, or says why not; nothing
            // taken is read as closed, so this never spins.
            Ok(_) | Err(Errno::PIPE) => return Err(WriteError::Closed { written }),
            Err(e) => {
                return Err(WriteError::Io {
                    written,
                    error: e.into(),
                });
            }
        };
        if bytes.is_empty() {
            break;
        }
        // Checked on every round, so a worker that reads a little at a time cannot hold the
        // write past the deadline.
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(WriteError::TimedOut { written });
        }
        if wait {
            wait_writable(stdin, left).map_err(|error| WriteError::Io { written, error })?;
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
/// it is in the worker's session and the worker's leader is still there to prove that session
/// is the worker's ([`leader_present`]). A process that both started its own session and
/// cleared its environment escapes; that is a worker working around Descant on purpose (brief,
/// decision 3).
///
/// The sweep stops every process of the workers (`SIGSTOP`) before it kills any, listing the
/// processes again until a listing finds none it has not stopped, for at most [`SWEEP_WAIT`]. A
/// stopped process starts no other, and a stopped leader is still there to prove its session at
/// every listing. Then it kills them all.
///
/// This process is never killed. A daemon started from inside a worker would carry its tag and
/// its session; the processes above it that do are the worker's, and are killed.
///
/// Called after every stop, and at every daemon start with every recorded worker: a recorded
/// leader found in the result was an orphan of a killed daemon. A worker recorded in another
/// boot is not looked for: its processes ended with that boot.
///
/// # Errors
///
/// When a process could not be read or signalled, or processes of the workers kept appearing;
/// the sweep goes on past each such process, and the error lists them with what was killed.
pub fn sweep(workers: &[Recorded]) -> Result<Vec<Identity>, SweepError> {
    let mut failures = Vec::new();
    let boot = match os::boot() {
        Ok(boot) => boot,
        Err(e) => {
            failures.push(e);
            return Err(SweepError {
                killed: Vec::new(),
                failures,
            });
        }
    };
    let workers: Vec<&Recorded> = workers.iter().filter(|w| w.leader.boot == boot).collect();
    // A process this user started before every worker cannot be one of theirs.
    let first_start = workers.iter().map(|w| w.leader.start).min();
    let present_at_start: Vec<Identity> = workers
        .iter()
        .map(|w| w.leader)
        .filter(|leader| leader_present(leader).unwrap_or(false))
        .collect();
    let me = std::process::id();
    let deadline = Instant::now() + SWEEP_WAIT;
    let mut stopped: Vec<(Identity, os::Pinned)> = Vec::new();
    let mut seen = HashSet::new();
    while let Some(found) = list(me, &workers, first_start, boot, &mut failures) {
        let mut new = Vec::new();
        for (identity, pinned) in found {
            if !seen.insert(identity) {
                continue;
            }
            match pinned.signal(identity.start, Signal::STOP) {
                Ok(()) => new.push((identity, pinned)),
                Err(e) => failures.push(e),
            }
        }
        if new.is_empty() {
            break;
        }
        // A stop is a signal the process takes in its own time: until it has, it may still
        // start another, which the next listing must find.
        let quiet = wait_stopped(&new, deadline);
        stopped.extend(new);
        if !quiet {
            failures.push(io::Error::other(
                "processes of the worker did not stop by the end of the sweep",
            ));
            break;
        }
    }
    // A leader that ended on its own and was reaped before it was stopped no longer proves its
    // session; a process of that session that cleared its environment cannot be told from a
    // stranger's. (An unreaped leader, as in a stop, still proves it.)
    for leader in present_at_start {
        if !seen.contains(&leader) && !leader_present(&leader).unwrap_or(false) {
            failures.push(io::Error::other(format!(
                "the leader {} of a worker ended during the sweep; processes of its session \
                 that cleared their environment may remain",
                leader.pid
            )));
        }
    }
    let mut killed = Vec::new();
    for (identity, pinned) in stopped {
        match pinned.signal(identity.start, Signal::KILL) {
            Ok(()) => killed.push(identity),
            Err(e) => {
                // Not left stopped for good: it runs again, and the error says it was not killed.
                let _ = pinned.signal(identity.start, Signal::CONT);
                failures.push(e);
            }
        }
    }
    // A stopped process that something else continued could have started another meanwhile.
    if let Some(found) = list(me, &workers, first_start, boot, &mut failures)
        && found.iter().any(|(identity, _)| !seen.contains(identity))
    {
        failures.push(io::Error::other(
            "a process of the worker appeared after its processes were stopped",
        ));
    }
    if failures.is_empty() {
        Ok(killed)
    } else {
        Err(SweepError { killed, failures })
    }
}

/// Every process of the user, other than `me`, that belongs to one of `workers`; `None` when
/// the processes cannot be listed.
fn list(
    me: u32,
    workers: &[&Recorded],
    first_start: Option<u64>,
    boot: u128,
    failures: &mut Vec<io::Error>,
) -> Option<Vec<(Identity, os::Pinned)>> {
    let pids = match os::own_pids() {
        Ok(pids) => pids,
        Err(e) => {
            failures.push(e);
            return None;
        }
    };
    let mut found = Vec::new();
    for pid in pids.into_iter().filter(|pid| *pid != me) {
        match find(pid, workers, first_start, boot) {
            Ok(Some(process)) => found.push(process),
            Ok(None) => {}
            Err(e) => failures.push(e),
        }
    }
    Some(found)
}

/// Waits until each of `processes` has stopped or ended; false if `deadline` came first.
fn wait_stopped(processes: &[(Identity, os::Pinned)], deadline: Instant) -> bool {
    loop {
        let all = processes.iter().all(|(_, pinned)| {
            pinned
                .facts()
                .is_ok_and(|facts| facts.is_none_or(|f| f.stopped || !f.alive))
        });
        if all {
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The process `pid`, pinned, if it belongs to one of `workers`.
fn find(
    pid: u32,
    workers: &[&Recorded],
    first_start: Option<u64>,
    boot: u128,
) -> io::Result<Option<(Identity, os::Pinned)>> {
    let Some(pinned) = os::Pinned::open(pid)? else {
        return Ok(None);
    };
    // Read through the pin: whatever the pid named when it was listed, these are the facts of
    // the process a signal would reach.
    let Some(facts) = pinned.facts()? else {
        return Ok(None);
    };
    if !facts.alive || facts.uid != rustix::process::getuid().as_raw() {
        return Ok(None);
    }
    let identity = Identity {
        pid,
        start: facts.start,
        boot,
    };
    // Its session was read above; the leader looked for now was there then too.
    if let Some(worker) = workers.iter().find(|w| w.leader.pid == facts.session)
        && leader_present(&worker.leader)?
    {
        return Ok(Some((identity, pinned)));
    }
    for worker in workers {
        match pinned.carries(WORKER_ENV, &worker.tag)? {
            Some(true) => return Ok(Some((identity, pinned))),
            Some(false) => {}
            // Its environment cannot be read (a process may forbid it): one that started after
            // a worker might be the worker's, so it is reported, not passed over in silence.
            None if first_start.is_some_and(|first| facts.start >= first) => {
                return Err(io::Error::other(format!(
                    "the environment of process {pid} cannot be read"
                )));
            }
            None => return Ok(None),
        }
    }
    Ok(None)
}

/// Whether the recorded leader is still there, running or not yet reaped, with its start time.
///
/// A worker's leader started its session, so the session's id is its pid. While the leader is
/// there that pid names nothing else and no other session can have that id; a process read in
/// a session of that id while the leader is there is in the worker's session. Once the leader is
/// gone the id may be given to a new session, so a worker whose leader is gone is found by its
/// tag alone. A stop reaps the leader only after its sweep, and the sweep stops a leader before
/// it kills it, so within a sweep the leader stays there.
fn leader_present(leader: &Identity) -> io::Result<bool> {
    let Some(pinned) = os::Pinned::open(leader.pid)? else {
        return Ok(false);
    };
    Ok(pinned
        .facts()?
        .is_some_and(|facts| facts.start == leader.start))
}
