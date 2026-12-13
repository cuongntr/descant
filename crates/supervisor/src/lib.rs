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

/// The environment variable every process of a verification run carries; its value is the
/// run's tag (FEAT-004 design, "Verification").
pub const VERIFICATION_ENV: &str = "DESCANT_VERIFICATION";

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

/// What [`os::Pinned::facts`] reads of a process.
#[derive(Debug)]
struct Facts {
    start: u64,
    session: u32,
    uid: u32,
    /// Not a zombie: a zombie has ended and only waits to be reaped.
    alive: bool,
    /// Stopped by a signal: it runs no code until continued.
    stopped: bool,
}

/// Every `WORKER_ENV=` and `VERIFICATION_ENV=` entry among `entries`, whole, its name with its
/// value.
fn tags_in<'a>(entries: impl Iterator<Item = &'a [u8]>) -> Vec<Vec<u8>> {
    entries
        .filter(|entry| {
            [WORKER_ENV, VERIFICATION_ENV].iter().any(|name| {
                entry
                    .strip_prefix(name.as_bytes())
                    .is_some_and(|rest| rest.starts_with(b"="))
            })
        })
        .map(<[u8]>::to_vec)
        .collect()
}

/// The entry a process of `name`'s kind carries for `tag`: `<name>=<tag>`.
fn entry(name: &str, tag: &str) -> Vec<u8> {
    format!("{name}={tag}").into_bytes()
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

/// The name of the program `identity`'s process runs, as the system keeps it (Linux's `comm`,
/// macOS's `pbi_name`), such as `claude`; `None` when that process no longer runs.
///
/// # Errors
///
/// When the system cannot be asked.
pub fn program_of(identity: Identity) -> io::Result<Option<String>> {
    let Some(pinned) = os::Pinned::open(identity.pid)? else {
        return Ok(None);
    };
    let program = pinned.program()?;
    // Read after the pin, then checked to be the same process: a pid used again meanwhile
    // gives nothing.
    Ok(if runs(identity)? { program } else { None })
}

/// The pids of this user's processes that run `program`, as [`program_of`] names it, such as
/// `claude`.
///
/// # Errors
///
/// When the system cannot be asked.
pub fn running(program: &str) -> io::Result<Vec<u32>> {
    let mut found = Vec::new();
    for pid in os::own_pids()? {
        let Some(pinned) = os::Pinned::open(pid)? else {
            continue;
        };
        if pinned.program()?.as_deref() == Some(program) {
            found.push(pid);
        }
    }
    Ok(found)
}

/// Whether the process `identity` names still runs: it exists, is the same process, and has not
/// ended (one that has ended but is not reaped yet runs nothing).
///
/// # Errors
///
/// When the system cannot be asked.
pub fn runs(identity: Identity) -> io::Result<bool> {
    let Some(pinned) = os::Pinned::open(identity.pid)? else {
        return Ok(false);
    };
    let boot = os::boot()?;
    Ok(pinned
        .facts()?
        .is_some_and(|facts| facts.alive && facts.start == identity.start && boot == identity.boot))
}

/// A started worker. Dropping it stops it, as [`Worker::stop`] does, without the exit status.
#[derive(Debug)]
pub struct Worker {
    /// Its `stdin` is `None` once a write failed part way, or the worker is being stopped.
    child: Child,
    recorded: Recorded,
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
    let worker = Worker {
        recorded: Recorded {
            tag: tag.to_owned(),
            leader,
        },
        child,
        stopped: false,
    };
    // A failure here drops `worker`, which stops it.
    if let Some(stdin) = &worker.child.stdin {
        rustix::io::ioctl_fionbio(stdin, true)?;
    }
    Ok(worker)
}

/// A started verification run (FEAT-004 design, "Verification"): its command in a session of
/// its own, every process of it carrying [`VERIFICATION_ENV`]. Its leader is not reaped until
/// [`Verification::stop`], so its pid keeps naming its group until then. Dropping it stops it.
#[derive(Debug)]
pub struct Verification {
    child: Child,
    tag: String,
    leader: Identity,
    stopped: bool,
}

/// How a [`Verification::stop`] went: the leader's exit status, and what the sweep after the
/// kill found or could not check.
#[derive(Debug)]
pub struct Stopped {
    /// The leader's exit status: its own when it had ended, else the kill's.
    pub status: io::Result<ExitStatus>,
    /// The sweep for the run's processes that left its group.
    pub swept: Result<Vec<Identity>, SweepError>,
}

/// Starts `command` as a verification run tagged `tag`: in a new session, with
/// [`VERIFICATION_ENV`] set, no worker's tag, and no input. The caller sets its arguments,
/// working directory, environment and output.
///
/// # Errors
///
/// When the program cannot be started or the system cannot be asked about it.
pub fn start_verification(mut command: Command, tag: &str) -> io::Result<Verification> {
    command
        .env(VERIFICATION_ENV, tag)
        .env_remove(WORKER_ENV)
        .stdin(Stdio::null());
    // SAFETY: as in `start`: `setsid` is async-signal-safe.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut command, || {
            rustix::process::setsid()?;
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    // The command, and with it the caller's ends of the output, is dropped here.
    drop(command);
    let leader = identity_of(child.id()).and_then(|leader| {
        leader.ok_or_else(|| io::Error::other("the verification was gone as soon as it started"))
    });
    match leader {
        Ok(leader) => Ok(Verification {
            child,
            tag: tag.to_owned(),
            leader,
            stopped: false,
        }),
        Err(e) => {
            if kill_leader(&mut child).is_ok() {
                let _ = child.wait();
            }
            Err(e)
        }
    }
}

impl Verification {
    /// The process that was started.
    #[must_use]
    pub fn leader(&self) -> Identity {
        self.leader
    }

    /// Whether the run's leader has ended. It is not reaped here.
    ///
    /// # Errors
    ///
    /// When the system cannot be asked.
    pub fn ended(&self) -> io::Result<bool> {
        leader_ended(&self.child)
    }

    /// Kills the run's process group, then each of its processes that left the group, found by
    /// its session or its tag, then reaps the leader. A leader that had ended keeps its own
    /// exit status.
    #[must_use]
    pub fn stop(mut self) -> Stopped {
        self.stopped = true;
        if let Err(e) = kill_leader(&mut self.child) {
            return Stopped {
                status: Err(e),
                swept: Ok(Vec::new()),
            };
        }
        let swept = self.sweep();
        Stopped {
            status: self.child.wait(),
            swept,
        }
    }

    fn sweep(&self) -> Result<Vec<Identity>, SweepError> {
        sweep_for(&Search {
            me: std::process::id(),
            boot: self.leader.boot,
            first_start: self.leader.start,
            entries: HashSet::from([entry(VERIFICATION_ENV, &self.tag)]),
            prefixes: Vec::new(),
            leaders: vec![self.leader],
        })
    }
}

impl Drop for Verification {
    fn drop(&mut self) {
        if !self.stopped && kill_leader(&mut self.child).is_ok() {
            let _ = self.sweep();
            let _ = self.child.wait();
        }
    }
}

/// Whether `child`'s process has ended, without reaping it.
fn leader_ended(child: &Child) -> io::Result<bool> {
    let Some(pid) = i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    else {
        return Ok(false);
    };
    let options = rustix::process::WaitIdOptions::EXITED
        | rustix::process::WaitIdOptions::NOHANG
        | rustix::process::WaitIdOptions::NOWAIT;
    let status = rustix::process::waitid(rustix::process::WaitId::Pid(pid), options)?;
    Ok(status.is_some())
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
    /// What went wrong with the sweep itself or with a process of the workers: the processes
    /// could not be listed, one could not be read or signalled, the sweep was cut off because
    /// processes of the workers kept appearing, a leader ended during it.
    pub failures: Vec<io::Error>,
    /// Processes of this user that started after a worker and whose environment could not be
    /// read (a process that is not dumpable forbids it), so their tag is unknown: they may be a
    /// worker's or anyone's. Left as they are, and named here.
    pub unchecked: Vec<u32>,
}

impl SweepError {
    /// The sweep could not begin, for `e`.
    fn of(e: io::Error) -> Self {
        Self {
            killed: Vec::new(),
            failures: vec![e],
            unchecked: Vec::new(),
        }
    }

    /// Whether everything wrong is processes it could not check: nothing it knew to be a
    /// worker's escaped it.
    #[must_use]
    pub fn only_unchecked(&self) -> bool {
        self.failures.is_empty()
    }
}

impl std::fmt::Display for SweepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a process of a worker may still run:")?;
        for failure in &self.failures {
            write!(f, " {failure};")?;
        }
        if !self.unchecked.is_empty() {
            let pids: Vec<String> = self.unchecked.iter().map(ToString::to_string).collect();
            write!(
                f,
                " the environment of process(es) {} cannot be read;",
                pids.join(", ")
            )?;
        }
        Ok(())
    }
}

/// A process whose environment could not be read: its tag is unknown.
#[derive(Debug)]
struct Unreadable(u32);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the environment of process {} cannot be read", self.0)
    }
}

impl std::error::Error for Unreadable {}

impl std::error::Error for SweepError {}

impl Worker {
    /// What to keep of this worker to find its processes again.
    #[must_use]
    pub fn recorded(&self) -> &Recorded {
        &self.recorded
    }

    /// The worker's output, once: whoever reads it owns it.
    pub fn take_output(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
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
        let Some(stdin) = &self.child.stdin else {
            return Err(WriteError::Broken);
        };
        let result = write_within(stdin, bytes, Instant::now() + wait);
        if result.is_err() {
            self.child.stdin = None;
        }
        result
    }

    /// Whether the worker's leader has ended. It is not reaped here, so its pid keeps naming it,
    /// and proving its session, until [`Worker::stop`]. Its output may stay open after it ends,
    /// held by a process it left behind, so this is how its end is seen.
    ///
    /// # Errors
    ///
    /// When the system cannot be asked.
    pub fn leader_ended(&self) -> io::Result<bool> {
        leader_ended(&self.child)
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
        self.kill_leader()?;
        let swept = sweep(std::slice::from_ref(&self.recorded));
        let status = self.child.wait();
        swept.map_err(io::Error::other)?;
        status
    }

    /// Closes the worker's input and kills its group and leader; an error means the leader
    /// may still run.
    fn kill_leader(&mut self) -> io::Result<()> {
        self.child.stdin = None;
        kill_leader(&mut self.child)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if !self.stopped && self.kill_leader().is_ok() {
            let _ = sweep(std::slice::from_ref(&self.recorded));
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
/// every listing. Then it kills them all. A process that something else continues between the
/// last listing and the kill can start one more that is not found.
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
    let boot = os::boot().map_err(SweepError::of)?;
    let workers: Vec<&Recorded> = workers.iter().filter(|w| w.leader.boot == boot).collect();
    if workers.is_empty() {
        return Ok(Vec::new());
    }
    sweep_for(&Search {
        me: std::process::id(),
        boot,
        // A process this user started before every worker cannot be one of theirs.
        first_start: workers.iter().map(|w| w.leader.start).min().unwrap_or(0),
        entries: workers.iter().map(|w| entry(WORKER_ENV, &w.tag)).collect(),
        prefixes: Vec::new(),
        leaders: workers.iter().map(|w| w.leader).collect(),
    })
}

/// Kills every process of this user that carries a [`VERIFICATION_ENV`] tag starting with
/// `prefix`, as [`sweep`] does for workers, and returns them: at daemon start, before any
/// queued run starts, every process of a run the killed daemon left (FEAT-004 design,
/// "Verification"). No leader is known, so a process is found by its tag alone, and every
/// process of this user whose environment cannot be read is named as unchecked.
///
/// # Errors
///
/// As [`sweep`].
pub fn sweep_verifications(prefix: &str) -> Result<Vec<Identity>, SweepError> {
    let boot = os::boot().map_err(SweepError::of)?;
    sweep_for(&Search {
        me: std::process::id(),
        boot,
        first_start: 0,
        entries: HashSet::new(),
        prefixes: vec![entry(VERIFICATION_ENV, prefix)],
        leaders: Vec::new(),
    })
}

/// The sweep of [`sweep`], for what `search` looks for.
fn sweep_for(search: &Search) -> Result<Vec<Identity>, SweepError> {
    let present_at_start: Vec<Identity> = search
        .leaders
        .iter()
        .copied()
        .filter(|leader| leader_present(leader).unwrap_or(false))
        .collect();
    let mut failures = Vec::new();
    let mut unchecked = Vec::new();
    let deadline = Instant::now() + SWEEP_WAIT;
    let mut stopped: Vec<(Identity, os::Pinned)> = Vec::new();
    let mut seen = HashSet::new();
    while let Some(found) = search.list(&seen, &mut failures, &mut unchecked) {
        let mut new = Vec::new();
        for (identity, pinned) in found {
            seen.insert(identity);
            match pinned.signal(Signal::STOP) {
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
        if !quiet || Instant::now() > deadline {
            failures.push(io::Error::other(
                "processes of the worker were still being found at the end of the sweep",
            ));
            break;
        }
    }
    // Every listing above found the session's processes only while its leader was there; a
    // leader that is gone now, before it is killed, ended on its own at some point in them (a
    // stopped leader, or an unreaped one as in a stop, is still there). A process of that
    // session that cleared its environment, listed after that, could not be told from a
    // stranger's.
    for leader in present_at_start {
        if !leader_present(&leader).unwrap_or(false) {
            failures.push(io::Error::other(format!(
                "the leader {} of a worker ended during the sweep; processes of its session \
                 that cleared their environment may remain",
                leader.pid
            )));
        }
    }
    let mut killed = Vec::new();
    for (identity, pinned) in stopped {
        match pinned.signal(Signal::KILL) {
            Ok(()) => killed.push(identity),
            Err(e) => {
                // Not left stopped for good: it runs again, and the error says it was not killed.
                let _ = pinned.signal(Signal::CONT);
                failures.push(e);
            }
        }
    }
    unchecked.sort_unstable();
    unchecked.dedup();
    if failures.is_empty() && unchecked.is_empty() {
        Ok(killed)
    } else {
        Err(SweepError {
            killed,
            failures,
            unchecked,
        })
    }
}

/// What a [`sweep`] looks for, among the processes of this user other than `me`.
struct Search {
    me: u32,
    boot: u128,
    /// The earliest start of the workers' leaders.
    first_start: u64,
    /// The tag entries, whole (`<name>=<tag>`), that make a process one of those looked for.
    entries: HashSet<Vec<u8>>,
    /// The starts of tag entries that do.
    prefixes: Vec<Vec<u8>>,
    /// The leaders whose sessions are looked for.
    leaders: Vec<Identity>,
}

impl Search {
    /// Every process that belongs to one of the workers and is not in `seen`; `None` when the
    /// processes cannot be listed.
    fn list(
        &self,
        seen: &HashSet<Identity>,
        failures: &mut Vec<io::Error>,
        unchecked: &mut Vec<u32>,
    ) -> Option<Vec<(Identity, os::Pinned)>> {
        let pids = match os::own_pids() {
            Ok(pids) => pids,
            Err(e) => {
                failures.push(e);
                return None;
            }
        };
        let mut found = Vec::new();
        for pid in pids.into_iter().filter(|pid| *pid != self.me) {
            match self.find(pid, seen) {
                Ok(Some(process)) => found.push(process),
                Ok(None) => {}
                Err(e) => match e.get_ref().and_then(|e| e.downcast_ref::<Unreadable>()) {
                    Some(Unreadable(pid)) => unchecked.push(*pid),
                    None => failures.push(e),
                },
            }
        }
        Some(found)
    }

    /// The process `pid`, pinned, if it belongs to one of the workers and is not in `seen`.
    fn find(
        &self,
        pid: u32,
        seen: &HashSet<Identity>,
    ) -> io::Result<Option<(Identity, os::Pinned)>> {
        let Some(pinned) = os::Pinned::open(pid)? else {
            return Ok(None);
        };
        // Another user's process is never a worker, and what it shows need not read as a
        // worker's would: inside a namespace, a helper the system started may show no session
        // (seen 2026-12-13 with systemd's coredump helper). It is passed over before its facts
        // are read.
        if pinned.owner()? != Some(rustix::process::getuid().as_raw()) {
            return Ok(None);
        }
        // Read through the pin: whatever the pid named when it was listed, these are the facts
        // of the process a signal would reach.
        let Some(facts) = pinned.facts()? else {
            return Ok(None);
        };
        let identity = Identity {
            pid,
            start: facts.start,
            boot: self.boot,
        };
        if !facts.alive
            || facts.uid != rustix::process::getuid().as_raw()
            || seen.contains(&identity)
        {
            return Ok(None);
        }
        // Its session was read above; the leader looked for now was there then too.
        if let Some(leader) = self.leaders.iter().find(|l| l.pid == facts.session)
            && leader_present(leader)?
        {
            return Ok(Some((identity, pinned)));
        }
        let Some(tags) = pinned.tags()? else {
            // Its environment cannot be read (a process may forbid it): one that started after
            // a worker might be the worker's, so it is reported, not passed over in silence.
            if facts.start >= self.first_start {
                return Err(io::Error::other(Unreadable(pid)));
            }
            return Ok(None);
        };
        let carries = tags.iter().any(|tag| {
            self.entries.contains(tag) || self.prefixes.iter().any(|p| tag.starts_with(p))
        });
        Ok(carries.then_some((identity, pinned)))
    }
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

/// Whether the recorded leader is still there, running or not yet reaped, with its start time.
///
/// A worker's leader started its session, so the session's id is its pid. While the leader is
/// there that pid names nothing else and no other session can have that id; a process read in
/// a session of that id while the leader is there is in the worker's session. Once the leader is
/// gone the id may be given to a new session, so a worker whose leader is gone is found by its
/// tag alone. A stop reaps the leader only after its sweep, and the sweep stops a leader before
/// it kills it, so within a sweep the leader stays there.
fn leader_present(leader: &Identity) -> io::Result<bool> {
    Ok(identity_of(leader.pid)? == Some(*leader))
}

#[cfg(test)]
mod tests {
    use super::tags_in;

    #[test]
    fn only_the_whole_name_followed_by_equals_gives_a_tag() {
        let entries: [&[u8]; 5] = [
            b"HOME=/h",
            b"DESCANT_WORKER=w-1",
            b"DESCANT_WORKERS=no",
            b"DESCANT_WORKER",
            b"DESCANT_WORKER=",
        ];
        assert_eq!(
            tags_in(entries.into_iter()),
            [b"DESCANT_WORKER=w-1".to_vec(), b"DESCANT_WORKER=".to_vec()]
        );
        let entries: [&[u8]; 3] = [
            b"DESCANT_VERIFICATION=s-1",
            b"DESCANT_VERIFICATIONS=no",
            b"DESCANT_VERIFICATION",
        ];
        assert_eq!(
            tags_in(entries.into_iter()),
            [b"DESCANT_VERIFICATION=s-1".to_vec()]
        );
    }
}
