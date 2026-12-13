//! Verification runs (FEAT-004 design, "Verification"; D-013): `verify` queues a run of a
//! candidate; one run per team at a time, in order, and queued runs survive a restart.
//!
//! A run reads `.descant/verification.toml` at its assignment's base, never at the candidate;
//! puts the team's verification copy at the candidate; runs the command there through
//! `supervisor`, in a session of its own whose every process carries the run's tag, with the
//! daemon's environment less the agents' session variables, its output to its log alone; and
//! records its result, bound to the candidate's commit, with a notice to the participant that
//! asked for it. At daemon start, before any queued run starts, every process carrying a
//! verification tag of this state directory is killed and each run found running is recorded
//! untrustworthy.

use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{Read, Write as _};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use descant_domain::assignment::{self, Outcome};
use descant_domain::ids::TeamId;
use descant_protocol::StateDir;
use descant_repo::{CommitId, Git, Repository};
use descant_store::{Run, RunEnd, Store, StoreError, Write};
use toml_edit::Document;

use crate::copies::Copies;
use crate::sessions::Attended;
use crate::workers::Workers;
use crate::writer::Writer;
use crate::{agent, crash_point, waking, work};

/// Where a repository names its verification, at the assignment's base (D-013).
pub(crate) const DEFINITION: &str = ".descant/verification.toml";

/// The most output a run's log keeps; a run that prints more is untrustworthy.
pub(crate) const LOG_CAP: u64 = 64 * 1024 * 1024;

/// How long a run may take when its definition names no timeout.
const DEFAULT_MINUTES: u64 = 60;

/// How long a team's queue waits before it is taken up again after the store failed.
const RETRY: Duration = Duration::from_secs(30);

/// How often a run's watch looks at its process, its log and its clock.
const WATCH: Duration = Duration::from_millis(20);

/// How long a run's log is waited for once its processes are killed: a process that escaped
/// the sweep may hold its output open.
const LOG_WAIT: Duration = Duration::from_secs(5);

/// A repository's verification, as its definition names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Definition {
    /// The program and its arguments, run without a shell.
    pub(crate) command: Vec<String>,
    /// How long it may run.
    pub(crate) timeout_minutes: u64,
    /// Whether ignored files are kept in the verification copy.
    pub(crate) keep_ignored: bool,
}

/// Reads a definition's text; `Err` says why it does not parse, for the `undefined` result.
pub(crate) fn parse(text: &str) -> Result<Definition, String> {
    let document = Document::parse(text).map_err(|e| {
        let message = e.message().trim().to_owned();
        format!("{DEFINITION} is not TOML: {message}")
    })?;
    let mut command = None;
    let mut timeout_minutes = DEFAULT_MINUTES;
    let mut keep_ignored = false;
    for (key, item) in document.as_table() {
        match key {
            "command" => {
                let words: Option<Vec<String>> = item.as_array().and_then(|array| {
                    array
                        .iter()
                        .map(|v| v.as_str().map(str::to_owned))
                        .collect()
                });
                match words {
                    Some(words)
                        if words.first().is_some_and(|w| !w.is_empty())
                            && words.iter().all(|w| !w.contains('\0')) =>
                    {
                        command = Some(words);
                    }
                    _ => {
                        return Err(format!(
                            "`command` in {DEFINITION} must be a list of strings, the program \
                             first, such as [\"cargo\", \"test\"]"
                        ));
                    }
                }
            }
            "timeout_minutes" => match item.as_integer().and_then(|n| u64::try_from(n).ok()) {
                Some(n) if n > 0 => timeout_minutes = n,
                _ => {
                    return Err(format!(
                        "`timeout_minutes` in {DEFINITION} must be a whole number of minutes, \
                         1 or more"
                    ));
                }
            },
            "keep_ignored" => match item.as_bool() {
                Some(keep) => keep_ignored = keep,
                None => {
                    return Err(format!(
                        "`keep_ignored` in {DEFINITION} must be true or false"
                    ));
                }
            },
            other => {
                return Err(format!(
                    "{DEFINITION} has the key `{other}`, which is not `command`, \
                     `timeout_minutes` or `keep_ignored`"
                ));
            }
        }
    }
    let command = command.ok_or_else(|| format!("{DEFINITION} names no `command`"))?;
    Ok(Definition {
        command,
        timeout_minutes,
        keep_ignored,
    })
}

/// How a run ended, as its record keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ended {
    pub(crate) outcome: Outcome,
    pub(crate) exit_code: Option<i32>,
    pub(crate) keep_ignored: Option<bool>,
    pub(crate) log: Option<String>,
    pub(crate) detail: Option<String>,
}

impl Ended {
    fn undefined(detail: String) -> Self {
        Self {
            outcome: Outcome::Undefined,
            exit_code: None,
            keep_ignored: None,
            log: None,
            detail: Some(detail),
        }
    }

    fn untrustworthy(detail: String) -> Self {
        Self {
            outcome: Outcome::Untrustworthy,
            exit_code: None,
            keep_ignored: None,
            log: None,
            detail: Some(detail),
        }
    }
}

/// Records `run`'s end: its event, bound to its commit, its result, and the notice to its
/// requester, sent by the requester to itself (D-014), in one transaction.
///
/// # Errors
///
/// [`StoreError`] as the store fails; [`StoreError::Stale`] when the run has ended already.
pub(crate) fn record(store: &mut Store, run: &Run, ended: &Ended) -> Result<(), StoreError> {
    let Some(a) = store.assignment(run.team, run.assignment)? else {
        return Err(StoreError::Corrupt(format!(
            "run {} names no assignment of its team",
            run.id.get()
        )));
    };
    let transition =
        assignment::verified(&a, run.requester, run.id, run.commit.clone(), ended.outcome);
    store.write_transition(&Write {
        team: run.team,
        assignment: a.id,
        actor: None,
        sender: Some(run.requester),
        read: a.state,
        transition: &transition,
        lease: None,
        reference: None,
        run_end: Some(RunEnd {
            exit_code: ended.exit_code,
            keep_ignored: ended.keep_ignored,
            log: ended.log.as_deref(),
            detail: ended.detail.as_deref(),
        }),
    })?;
    Ok(())
}

/// The prefix of every verification tag of this state directory's runs.
fn tag_prefix(scope: &str) -> String {
    format!("{scope}-")
}

/// The tag every process of run `run` carries (`supervisor`'s `VERIFICATION_ENV`).
fn tag(scope: &str, run: u64) -> String {
    format!("{}{run}", tag_prefix(scope))
}

/// At daemon start, before any queued run starts: kills every process carrying a verification
/// tag of this state directory, orphans of a killed daemon, then records each run found
/// running as untrustworthy (AC-017). Queued runs stay queued.
///
/// # Errors
///
/// [`StoreError`] as the store fails.
pub(crate) fn reconcile(store: &mut Store, state: &StateDir) -> Result<(), StoreError> {
    let scope = crate::workers::scope(state);
    match descant_supervisor::sweep_verifications(&tag_prefix(&scope)) {
        Ok(killed) if !killed.is_empty() => eprintln!(
            "descant daemon: killed {} process(es) of verification runs of a daemon that was \
             killed",
            killed.len()
        ),
        Ok(_) => {}
        Err(e) if e.only_unchecked() => {
            if !e.killed.is_empty() {
                eprintln!(
                    "descant daemon: killed {} process(es) of verification runs of a daemon \
                     that was killed",
                    e.killed.len()
                );
            }
        }
        Err(e) => eprintln!("descant daemon: sweeping verification runs: {e}"),
    }
    for run in store.running_runs()? {
        let ended = Ended {
            log: Some(log_name(state, run.id.get())),
            ..Ended::untrustworthy(
                "it was running when the daemon stopped, so its end was not seen".to_owned(),
            )
        };
        record(store, &run, &ended)?;
    }
    Ok(())
}

/// The log of run `run`, as its record names it.
fn log_name(state: &StateDir, run: u64) -> String {
    let path = state.verification_log(run);
    let path = std::path::absolute(&path).unwrap_or(path);
    path.to_string_lossy().into_owned()
}

/// The queue of runs: one task per team with runs, each running that team's runs one at a time,
/// oldest first.
#[derive(Debug)]
pub(crate) struct Verifier {
    writer: Writer,
    workers: Arc<Workers>,
    attended: Arc<Attended>,
    state: StateDir,
    scope: String,
    /// The teams whose runs a task is taking.
    active: Arc<Mutex<HashSet<TeamId>>>,
    /// Set as the daemon stops: a running run is killed, and no other starts.
    stopping: Arc<AtomicBool>,
    /// The teams closed since the daemon started: a run of one is killed.
    closed: Arc<Mutex<HashSet<TeamId>>>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

/// A run taken from the queue, with what running it needs.
struct Taken {
    run: Run,
    repository: Option<Repository>,
    base: Option<CommitId>,
}

impl Verifier {
    pub(crate) fn new(
        writer: Writer,
        workers: Arc<Workers>,
        attended: Arc<Attended>,
        state: StateDir,
    ) -> Arc<Self> {
        Arc::new(Self {
            writer,
            workers,
            attended,
            scope: crate::workers::scope(&state),
            state,
            active: Arc::new(Mutex::new(HashSet::new())),
            stopping: Arc::new(AtomicBool::new(false)),
            closed: Arc::new(Mutex::new(HashSet::new())),
            tasks: Mutex::new(Vec::new()),
        })
    }

    /// Takes up `team`'s queued runs, unless a task does already.
    pub(crate) fn kick(self: &Arc<Self>, team: TeamId) {
        if self.stopping.load(Ordering::SeqCst) {
            return;
        }
        if !self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(team)
        {
            return;
        }
        let this = Arc::clone(self);
        let task = tokio::spawn(async move { this.drain(team).await });
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        tasks.retain(|t| !t.is_finished());
        tasks.push(task);
    }

    /// Kills the run of `team`, a team just closed, if one runs, and waits until its task has
    /// left the team: the closing recorded the run untrustworthy and cancelled the queued ones
    /// (FEAT-004 design, "Closing a team with work").
    pub(crate) async fn close(&self, team: TeamId) {
        self.closed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(team);
        // The watch looks every `WATCH`; the run's log is waited for at most `LOG_WAIT`.
        let deadline = Instant::now() + LOG_WAIT + Duration::from_secs(5);
        while self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&team)
        {
            if Instant::now() >= deadline {
                eprintln!(
                    "descant daemon: the verification run of closed team {} has not ended",
                    team.get()
                );
                return;
            }
            tokio::time::sleep(WATCH).await;
        }
    }

    /// Kills the running runs, recording each untrustworthy, and leaves the queued ones queued:
    /// as the daemon stops.
    pub(crate) async fn stop_all(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let tasks: Vec<_> =
            std::mem::take(&mut *self.tasks.lock().unwrap_or_else(PoisonError::into_inner));
        for task in tasks {
            let _ = task.await;
        }
    }

    /// Runs `team`'s queued runs one at a time, oldest first, until none is left.
    async fn drain(self: Arc<Self>, team: TeamId) {
        loop {
            if self.stopping.load(Ordering::SeqCst) {
                self.leave(team);
                return;
            }
            let active = Arc::clone(&self.active);
            let state = self.state.clone();
            let taken = self
                .writer
                .run(move |store| {
                    let taken = take(store, team, &state);
                    // Read and left in one step of the writer, so that a run queued after it
                    // finds no task and starts one.
                    if matches!(taken, Ok(Took::Nothing) | Err(_)) {
                        active
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .remove(&team);
                    }
                    taken
                })
                .await;
            let taken = match taken {
                Some(Ok(Took::Run(taken))) => taken,
                Some(Ok(Took::Ended(run))) => {
                    self.workers.deliver(run.requester);
                    continue;
                }
                Some(Ok(Took::Nothing)) => return,
                Some(Err(e)) => {
                    // The store failed: the team's queue is taken up again a little later, so
                    // that its runs do not wait for the next `verify` or a restart.
                    eprintln!(
                        "descant daemon: taking a verification run: {e}; trying again in {} \
                         seconds",
                        RETRY.as_secs()
                    );
                    let this = Arc::clone(&self);
                    tokio::spawn(async move {
                        tokio::time::sleep(RETRY).await;
                        this.kick(team);
                    });
                    return;
                }
                None => {
                    self.leave(team);
                    return;
                }
            };
            // A kill here leaves the run running with no process: the next start records it
            // untrustworthy.
            crash_point("run_started");
            let run = taken.run.clone();
            let context = Context {
                state: self.state.clone(),
                copies: Arc::clone(&self.workers.copies),
                tag: tag(&self.scope, run.id.get()),
                stopping: Arc::clone(&self.stopping),
                closed: Arc::clone(&self.closed),
            };
            let ended = tokio::task::spawn_blocking(move || execute(&context, &taken))
                .await
                .unwrap_or_else(|e| Ended::untrustworthy(format!("the run's thread failed: {e}")));
            let attended = Arc::clone(&self.attended);
            let requester = run.requester;
            let recorded = self
                .writer
                .run(move |store| {
                    let recorded = record(store, &run, &ended);
                    if recorded.is_ok() {
                        // A kill here leaves the result recorded with its notice.
                        crash_point("verified");
                        if let Err(e) = waking::wake_due(store, &attended) {
                            eprintln!("descant daemon: waking attended sessions: {e}");
                        }
                    }
                    recorded
                })
                .await;
            match recorded {
                Some(Ok(())) => self.workers.deliver(requester),
                // Its team was closed during the run, which the closing recorded.
                Some(Err(StoreError::TeamClosed)) => {}
                Some(Err(e)) => eprintln!("descant daemon: recording a verification run: {e}"),
                None => {
                    self.leave(team);
                    return;
                }
            }
        }
    }

    fn leave(&self, team: TeamId) {
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&team);
    }
}

/// The oldest queued run of `team`, marked running with the log its output goes to, with its
/// team's repository and its assignment's base.
fn take(store: &mut Store, team: TeamId, state: &StateDir) -> Result<Took, StoreError> {
    let Some(run) = store
        .pending_runs(team)?
        .into_iter()
        .find(|r| r.state == "queued")
    else {
        return Ok(Took::Nothing);
    };
    // Read before the run is marked running, so that no failure leaves it running with no
    // process.
    let read = work::repository(store, team).and_then(|repository| {
        let base = store
            .assignment(team, run.assignment)?
            .and_then(|a| CommitId::parse(a.base.as_str()));
        Ok((repository, base))
    });
    match read {
        Ok((repository, base)) => {
            store.start_run(run.id, &log_name(state, run.id.get()))?;
            Ok(Took::Run(Taken {
                run,
                repository,
                base,
            }))
        }
        Err(e) => {
            let why = format!("its team's repository or its assignment could not be read: {e}");
            record(store, &run, &Ended::untrustworthy(why))?;
            Ok(Took::Ended(run))
        }
    }
}

/// What [`take`] did with a team's oldest queued run.
enum Took {
    /// Marked it running, to be run.
    Run(Taken),
    /// Recorded it untrustworthy, as what it needs could not be read.
    Ended(Run),
    /// There is none.
    Nothing,
}

/// What a run needs beside the run itself.
struct Context {
    state: StateDir,
    copies: Arc<Copies>,
    tag: String,
    stopping: Arc<AtomicBool>,
    closed: Arc<Mutex<HashSet<TeamId>>>,
}

/// Runs `taken`, blocking, and says how it ended.
fn execute(context: &Context, taken: &Taken) -> Ended {
    let run = &taken.run;
    let (Some(repository), Some(base)) = (&taken.repository, &taken.base) else {
        return Ended::untrustworthy("the team's repository or the base is not recorded".into());
    };
    // Step 1: the definition at the base, never at the candidate.
    let text = match Git::default().show_file(repository, base, Path::new(DEFINITION)) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return Ended::undefined(format!(
                "the base commit {base} has no {DEFINITION} as a regular file"
            ));
        }
        Err(e) => return Ended::untrustworthy(format!("reading {DEFINITION} at the base: {e}")),
    };
    let definition = match std::str::from_utf8(&text)
        .map_err(|_| format!("{DEFINITION} is not UTF-8"))
        .and_then(parse)
    {
        Ok(definition) => definition,
        Err(why) => return Ended::undefined(why),
    };
    let keep_ignored = Some(definition.keep_ignored);
    let ended = |e: Ended| Ended { keep_ignored, ..e };
    // Step 2: the verification copy at the candidate.
    let Some(commit) = CommitId::parse(run.commit.as_str()) else {
        return ended(Ended::untrustworthy(
            "the candidate is not a commit id".into(),
        ));
    };
    let copy = match context.copies.prepare_verification(
        run.team,
        repository,
        &commit,
        definition.keep_ignored,
    ) {
        Ok(copy) => copy,
        Err(why) => {
            return ended(Ended::untrustworthy(format!(
                "the verification copy could not be put at the candidate: {why}"
            )));
        }
    };
    // Step 3: the command, its output to its log alone.
    let file = match open_log(&context.state, run.id.get()) {
        Ok(file) => file,
        Err(e) => return ended(Ended::untrustworthy(format!("opening its log: {e}"))),
    };
    let watched = watch(context, run.team, &definition, copy.tree(), file);
    Ended {
        log: Some(log_name(&context.state, run.id.get())),
        ..ended(watched)
    }
}

/// Opens run `run`'s log, new, 0600, not through a link.
fn open_log(state: &StateDir, run: u64) -> std::io::Result<std::fs::File> {
    let path = state.verification_log(run);
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
        .open(path)
}

/// What a run's log reader saw.
struct Logged {
    over_cap: bool,
    error: Option<std::io::Error>,
}

/// Starts the command in `tree`, watches it until it ends, its timeout passes, its log goes
/// over the cap or the daemon stops, then kills what is left of it; step 4, the result.
fn watch(
    context: &Context,
    team: TeamId,
    definition: &Definition,
    tree: &Path,
    file: std::fs::File,
) -> Ended {
    let (reader, writer) = match std::io::pipe() {
        Ok(pipe) => pipe,
        Err(e) => return Ended::untrustworthy(format!("making its output's pipe: {e}")),
    };
    let mut command = agent::command(Path::new(&definition.command[0]));
    command.args(&definition.command[1..]).current_dir(tree);
    let error_output = match writer.try_clone() {
        Ok(clone) => clone,
        Err(e) => return Ended::untrustworthy(format!("making its output's pipe: {e}")),
    };
    command.stdout(writer).stderr(error_output);
    let started = descant_supervisor::start_verification(command, &context.tag);
    let process = match started {
        Ok(process) => process,
        Err(e) => {
            return Ended::untrustworthy(format!(
                "`{}` could not be started: {e}",
                definition.command[0]
            ));
        }
    };
    // A kill here leaves the run's processes, which the next start's sweep kills.
    crash_point("run_spawned");
    let over = Arc::new(AtomicBool::new(false));
    let (done, logged) = std::sync::mpsc::channel();
    {
        let over = Arc::clone(&over);
        // Not joined: once the run is killed, the reader ends when every holder of the pipe's
        // writing end is gone. A process that escaped the sweep keeps it, and this thread with
        // it, until that process ends; the run is then recorded without waiting for it
        // (`LOG_WAIT`). The leak is bounded by such processes, which a kill of their own ends.
        std::thread::spawn(move || {
            let _ = done.send(copy_log(reader, file, &over));
        });
    }
    let timeout = crate::verification_minute()
        .saturating_mul(u32::try_from(definition.timeout_minutes).unwrap_or(u32::MAX));
    let deadline = Instant::now().checked_add(timeout);
    let cause = loop {
        if process.ended().unwrap_or(true) {
            break None;
        }
        if over.load(Ordering::SeqCst) {
            break Some(format!(
                "its log went over the cap of {} MiB",
                LOG_CAP >> 20
            ));
        }
        if context.stopping.load(Ordering::SeqCst) {
            break Some("the daemon stopped during the run".to_owned());
        }
        if context
            .closed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&team)
        {
            break Some("the team was closed during the run".to_owned());
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            break Some(format!(
                "it was killed at its timeout of {} minute(s)",
                definition.timeout_minutes
            ));
        }
        std::thread::sleep(WATCH);
    };
    let stopped = process.stop();
    if let Err(e) = &stopped.swept
        && !e.only_unchecked()
    {
        eprintln!("descant daemon: stopping a verification run: {e}");
    }
    let logged = logged.recv_timeout(LOG_WAIT).ok();
    result(cause, logged, stopped.status)
}

/// Step 4: how a run ended, from why the watch killed it, if it did, what its log reader saw,
/// and its leader's exit status.
fn result(
    cause: Option<String>,
    logged: Option<Logged>,
    status: std::io::Result<std::process::ExitStatus>,
) -> Ended {
    if let Some(cause) = cause {
        return Ended::untrustworthy(cause);
    }
    match logged {
        Some(Logged { over_cap: true, .. }) => {
            return Ended::untrustworthy(format!(
                "its log went over the cap of {} MiB",
                LOG_CAP >> 20
            ));
        }
        Some(Logged { error: Some(e), .. }) => {
            return Ended::untrustworthy(format!("writing its log: {e}"));
        }
        Some(_) => {}
        None => {
            return Ended::untrustworthy(
                "its output stayed open after it ended, held by a process that escaped".into(),
            );
        }
    }
    match status {
        Ok(status) => match status.code() {
            Some(0) => Ended {
                outcome: Outcome::Passed,
                exit_code: Some(0),
                keep_ignored: None,
                log: None,
                detail: None,
            },
            Some(code) => Ended {
                outcome: Outcome::Failed,
                exit_code: Some(code),
                keep_ignored: None,
                log: None,
                detail: None,
            },
            None => {
                use std::os::unix::process::ExitStatusExt as _;
                let signal = status
                    .signal()
                    .map_or_else(|| "a signal".to_owned(), |s| format!("signal {s}"));
                Ended::untrustworthy(format!("it was ended by {signal}"))
            }
        },
        Err(e) => Ended::untrustworthy(format!("its end could not be read: {e}")),
    }
}

/// Copies the run's output into its log, up to [`LOG_CAP`]; past it, sets `over` and stops.
fn copy_log(mut reader: std::io::PipeReader, mut file: std::fs::File, over: &AtomicBool) -> Logged {
    let mut buffer = vec![0u8; 64 * 1024];
    let mut written: u64 = 0;
    loop {
        let n = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Logged {
                    over_cap: false,
                    error: Some(e),
                };
            }
        };
        let room = LOG_CAP - written;
        let take = u64::try_from(n).unwrap_or(u64::MAX).min(room);
        let part = &buffer[..usize::try_from(take).unwrap_or(n)];
        if let Err(e) = file.write_all(part) {
            return Logged {
                over_cap: false,
                error: Some(e),
            };
        }
        written += take;
        if take < u64::try_from(n).unwrap_or(u64::MAX) {
            over.store(true, Ordering::SeqCst);
            return Logged {
                over_cap: true,
                error: None,
            };
        }
    }
    Logged {
        over_cap: false,
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_definition_names_its_command_and_takes_the_defaults() {
        let d = parse("command = [\"cargo\", \"test\"]\n").unwrap();
        assert_eq!(d.command, ["cargo", "test"]);
        assert_eq!(d.timeout_minutes, 60);
        assert!(!d.keep_ignored);
        let d = parse("command = [\"make\"]\ntimeout_minutes = 5\nkeep_ignored = true\n").unwrap();
        assert_eq!((d.timeout_minutes, d.keep_ignored), (5, true));
    }

    #[test]
    fn this_repositorys_own_definition_parses() {
        let d = parse(include_str!("../../../.descant/verification.toml")).unwrap();
        assert_eq!(d.command, ["cargo", "xtask", "verify"]);
        assert!(d.keep_ignored);
    }

    #[test]
    fn a_definition_that_does_not_parse_says_why() {
        for (text, why) in [
            ("command = ", "not TOML"),
            ("timeout_minutes = 5\n", "names no `command`"),
            ("command = \"make test\"\n", "list of strings"),
            ("command = []\n", "list of strings"),
            ("command = [\"\"]\n", "list of strings"),
            ("command = [\"make\", 1]\n", "list of strings"),
            ("command = [\"make\"]\ntimeout_minutes = 0\n", "1 or more"),
            (
                "command = [\"make\"]\ntimeout_minutes = \"5\"\n",
                "1 or more",
            ),
            ("command = [\"make\"]\nkeep_ignored = 1\n", "true or false"),
            ("command = [\"make\"]\nshell = true\n", "the key `shell`"),
            ("command = [\"make\"]\n[more]\n", "the key `more`"),
        ] {
            let said = parse(text).unwrap_err();
            assert!(said.contains(why), "{text:?}: {said}");
        }
    }
}
