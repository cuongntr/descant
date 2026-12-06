//! Running workers (FEAT-002 design, "Workers" and "Mail lifecycle").
//!
//! Each running worker has one task that handles everything about it in order: the lines its
//! agent writes, the requests to deliver its mail, and the request to stop it. Delivering is
//! offer, write, bind, each committed before the next (`delivery`); since the same task reads
//! the worker's output, no event of the worker is handled before its turn is bound. The
//! worker's process (`supervisor`) is moved to a blocking thread for each write and back, so a
//! worker that does not read holds up only its own task, never a send.
//!
//! A worker's lifecycle is one [`Entry`] in [`Workers`], held from the moment a start takes it
//! until the worker's end is written: by the start while it launches the worker, then by the
//! worker's task. While it is held, no other start or stop of that worker acts on its own: a
//! start asks the task whether it still runs, and otherwise waits for its end, then starts it
//! afresh; a stop asks the task to stop, and waits for its end.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader};
use std::process::{ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use descant_agents::claude_code::{self, Event};
use descant_agents::{Delivery, Launch};
use descant_domain::ids::{ParticipantId, TeamId};
use descant_domain::score::Permissions;
use descant_domain::turn::AbandonCause;
use descant_protocol::StateDir;
use descant_store::{Process, RecordKind, Store, StoreError, Worker};
use descant_supervisor::{Identity, Recorded};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot, watch};

use crate::delivery::{self, Settled};
use crate::writer::Writer;
use crate::{config, crash_point, credential, state};

/// How long a batch may take to be read by the worker (design, "Where and how a worker runs").
const WRITE_WAIT: Duration = Duration::from_secs(5);

/// How often a worker's task looks whether its leader has ended: its output may stay open after
/// it ends, held by a process it left behind.
const LEADER_CHECK: Duration = Duration::from_secs(1);

/// How long a killed leader is given to end before it is taken to still run.
const LEADER_DEATH: Duration = Duration::from_secs(2);

/// How many lines of a worker's output wait for its task; past that, reading the worker's
/// output waits, and so, once its pipe is full, does the worker.
const OUTPUT_QUEUE: usize = 64;

/// What starting a worker needs, decided on the writer's thread.
#[derive(Debug, Clone)]
pub(crate) struct StartPlan {
    pub(crate) worker: Worker,
    pub(crate) permissions: Permissions,
}

/// What a worker's task is asked to do.
#[derive(Debug)]
enum Request {
    /// Offer its pending mail if it has no open turn.
    Deliver,
    /// Answer if it runs on; a task that is ending answers nothing.
    Alive(oneshot::Sender<()>),
    /// Stop it; the answer comes once it has stopped.
    Stop(oneshot::Sender<()>),
}

/// A line of the worker's output, or its end.
#[derive(Debug)]
enum Output {
    Line(String),
    Closed,
}

/// One worker's lifecycle while it is held: how to ask its task, and how to wait for its end.
#[derive(Debug, Clone)]
struct Entry {
    requests: mpsc::UnboundedSender<Request>,
    ended: watch::Receiver<bool>,
}

impl Entry {
    /// Whether the worker runs on: its task answered.
    async fn alive(&self) -> bool {
        let (answer, answered) = oneshot::channel();
        self.requests.send(Request::Alive(answer)).is_ok() && answered.await.is_ok()
    }

    /// Waits until the worker's end is written and its entry let go.
    async fn wait_ended(&self) {
        let mut ended = self.ended.clone();
        let _ = ended.wait_for(|ended| *ended).await;
    }
}

/// The right to let go of a worker's entry, held by whoever holds the entry.
#[derive(Debug)]
struct Hold {
    id: ParticipantId,
    ended: watch::Sender<bool>,
}

/// What a start finds of a worker's entry.
enum Claim {
    /// It was free and is now this start's, with the channel its task will read.
    Taken(
        Hold,
        mpsc::UnboundedSender<Request>,
        mpsc::UnboundedReceiver<Request>,
    ),
    /// Someone holds it.
    Held(Entry),
}

/// The workers whose lifecycle is held, and whether the daemon is stopping.
#[derive(Debug, Default)]
struct Lifecycles {
    stopping: bool,
    held: HashMap<ParticipantId, Entry>,
}

/// The running workers.
#[derive(Debug)]
pub(crate) struct Workers {
    writer: Writer,
    state: StateDir,
    scope: String,
    lifecycles: Mutex<Lifecycles>,
}

/// What names this state directory's workers among the user's processes: the start of the
/// SHA-256 of its path. Worker ids are unique only within one state directory, and a stop or
/// sweep kills every process of the user that carries the tag.
fn scope(state: &StateDir) -> String {
    let root = std::fs::canonicalize(state.root()).unwrap_or_else(|_| state.root().to_owned());
    let digest = Sha256::digest(root.as_os_str().as_encoded_bytes());
    digest[..8]
        .iter()
        .fold(String::with_capacity(16), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

/// The tag every process of `worker` carries (`supervisor`'s `WORKER_ENV`).
fn tag(scope: &str, worker: ParticipantId) -> String {
    format!("{scope}-{}", worker.get())
}

/// What `supervisor` needs to find a recorded worker's processes.
fn recorded(scope: &str, worker: ParticipantId, process: Process) -> Recorded {
    Recorded {
        tag: tag(scope, worker),
        leader: Identity {
            pid: process.pid,
            start: process.start,
            boot: process.boot,
        },
    }
}

/// Whether the recorded leader still exists: the worker may still run. Once the leader is gone
/// its session holds nothing the sweep can prove to be the worker's, so a sweep that could not
/// check some process (an environment it could not read, as a process that is not dumpable
/// has) is reported and the worker counts as stopped.
fn leader_remains(leader: Identity) -> bool {
    // A kill takes effect in the process's own time: a leader just killed is given a moment.
    let deadline = std::time::Instant::now() + LEADER_DEATH;
    loop {
        // When the system cannot be asked, it may still run.
        let runs = descant_supervisor::runs(leader).unwrap_or(true);
        if !runs || std::time::Instant::now() > deadline {
            return runs;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

impl Workers {
    pub(crate) fn new(writer: Writer, state: StateDir) -> Arc<Self> {
        Arc::new(Self {
            writer,
            scope: scope(&state),
            state,
            lifecycles: Mutex::new(Lifecycles::default()),
        })
    }

    fn lifecycles(&self) -> MutexGuard<'_, Lifecycles> {
        self.lifecycles
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn entry(&self, worker: ParticipantId) -> Option<Entry> {
        self.lifecycles().held.get(&worker).cloned()
    }

    /// Asks `worker`'s task, if it runs, to offer its pending mail.
    pub(crate) fn deliver(&self, worker: ParticipantId) {
        if let Some(entry) = self.entry(worker) {
            let _ = entry.requests.send(Request::Deliver);
        }
    }

    /// Starts the worker of `plan` and records its process; a worker that runs already is left
    /// as it is. A worker that is ending is started again once it has ended.
    ///
    /// # Errors
    ///
    /// Why it could not be started, in words for the caller; it is then recorded stopped.
    pub(crate) async fn start(self: &Arc<Self>, plan: StartPlan) -> Result<ParticipantId, String> {
        let id = plan.worker.id;
        loop {
            match self.claim(id)? {
                Claim::Taken(hold, requests, received) => {
                    return self.start_held(&plan, hold, &requests, received).await;
                }
                Claim::Held(entry) => {
                    if entry.alive().await {
                        return Ok(id);
                    }
                    entry.wait_ended().await;
                }
            }
        }
    }

    /// Takes the entry of `worker`, or finds who holds it.
    fn claim(&self, worker: ParticipantId) -> Result<Claim, String> {
        let mut lifecycles = self.lifecycles();
        if lifecycles.stopping {
            return Err("the daemon is stopping".into());
        }
        if let Some(entry) = lifecycles.held.get(&worker) {
            return Ok(Claim::Held(entry.clone()));
        }
        let (requests, received) = mpsc::unbounded_channel();
        let (ended, ended_seen) = watch::channel(false);
        let entry = Entry {
            requests: requests.clone(),
            ended: ended_seen,
        };
        lifecycles.held.insert(worker, entry);
        Ok(Claim::Taken(Hold { id: worker, ended }, requests, received))
    }

    /// Starts the worker whose entry `hold` holds; requests sent meanwhile wait in `received`.
    async fn start_held(
        self: &Arc<Self>,
        plan: &StartPlan,
        hold: Hold,
        requests: &mpsc::UnboundedSender<Request>,
        received: mpsc::UnboundedReceiver<Request>,
    ) -> Result<ParticipantId, String> {
        let (id, team) = (plan.worker.id, plan.worker.team);
        match self.launch(plan).await {
            Ok((process, output)) => {
                let task = Task {
                    workers: Arc::clone(self),
                    id,
                    team,
                    process: Some(process),
                    written: 0,
                };
                tokio::spawn(task.run(output, received, hold));
                let _ = requests.send(Request::Deliver);
                Ok(id)
            }
            Err(e) => {
                let _ = std::fs::remove_file(self.state.worker_credential(id.get()));
                let why = format!("worker {} did not start: {e}", id.get());
                let _ = self
                    .writer
                    .run(move |store| {
                        store.clear_credential(id)?;
                        store.append_record(team, Some(id), RecordKind::Stop, &why)
                    })
                    .await;
                self.let_go(hold);
                drop(received);
                Err(e)
            }
        }
    }

    /// Lets go of a worker's entry once its end is written, and wakes whoever waits for it.
    fn let_go(&self, hold: Hold) {
        let Hold { id, ended } = hold;
        let mut lifecycles = self.lifecycles();
        lifecycles.held.remove(&id);
        // Under the lock: whoever wakes finds the entry gone.
        let _ = ended.send(true);
    }

    /// Stops `worker` if it runs, and waits until it has.
    pub(crate) async fn stop(&self, worker: ParticipantId) {
        let Some(entry) = self.entry(worker) else {
            return;
        };
        let (done, stopped) = oneshot::channel();
        if entry.requests.send(Request::Stop(done)).is_ok() && stopped.await.is_ok() {
            return;
        }
        // It ended by itself first.
        entry.wait_ended().await;
    }

    /// Stops every running worker, when the daemon stops; no worker starts after.
    pub(crate) async fn stop_all(&self) {
        let ids: Vec<ParticipantId> = {
            let mut lifecycles = self.lifecycles();
            lifecycles.stopping = true;
            lifecycles.held.keys().copied().collect()
        };
        for id in ids {
            self.stop(id).await;
        }
    }

    /// Kills what is left of an earlier run of the worker, gives it a new credential, starts
    /// its process and records it.
    async fn launch(
        &self,
        plan: &StartPlan,
    ) -> Result<(descant_supervisor::Worker, ChildStdout), String> {
        let worker = &plan.worker;
        let id = worker.id;
        // Read again now that the entry is held: an earlier run whose stop failed is recorded.
        let earlier = self
            .writer
            .run(move |store| store.worker(id))
            .await
            .ok_or("the daemon is stopping")?
            .map_err(|e| e.to_string())?
            .and_then(|w| w.process);
        if let Some(process) = earlier {
            let earlier = recorded(&self.scope, id, process);
            let swept = tokio::task::spawn_blocking(move || {
                let swept = descant_supervisor::sweep(std::slice::from_ref(&earlier));
                (swept, leader_remains(earlier.leader))
            })
            .await
            .map_err(|e| e.to_string())?;
            match swept {
                (Ok(_), _) => {}
                (Err(e), true) => return Err(format!("its earlier run still runs: {e}")),
                (Err(e), false) => eprintln!("descant daemon: worker {}: {e}", id.get()),
            }
        }

        let choice = config::load()?.worker(&worker.role);
        let Launch { program, args } =
            claude_code::launch(choice.model.as_deref(), plan.permissions);
        let path = self.state.worker_credential(id.get());
        let fresh = credential::generate().map_err(|e| e.to_string())?;
        state::write_private(&path, &format!("{}\n", fresh.expose())).map_err(|e| e.to_string())?;
        let hash = credential::hash(&fresh);
        self.writer
            .run(move |store| store.set_credential_hash(id, &hash))
            .await
            .ok_or("the daemon is stopping")?
            .map_err(|e| e.to_string())?;
        crash_point("credential");

        let mut command = Command::new(&program);
        // Its error output is not kept: the agent may write what it was given there, and no
        // mail text reaches the daemon's log (design, "Security").
        command
            .args(&args)
            .current_dir(&worker.directory)
            .stderr(Stdio::null());
        let tag = tag(&self.scope, id);
        let mut process =
            tokio::task::spawn_blocking(move || descant_supervisor::start(command, &tag))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("starting `{program}` in {}: {e}", worker.directory))?;

        let Identity { pid, start, boot } = process.recorded().leader;
        let team = worker.team;
        let role = worker.role.clone();
        let recorded = self
            .writer
            .run(move |store| {
                store.set_process(id, Process { pid, start, boot })?;
                let detail = format!(
                    "worker {} of role `{role}` started, process {pid}",
                    id.get()
                );
                store.append_record(team, Some(id), RecordKind::Start, &detail)
            })
            .await;
        if !matches!(recorded, Some(Ok(()))) {
            // Not recorded, so never left running.
            let _ = tokio::task::spawn_blocking(move || process.stop()).await;
            return Err("the state database did not record the worker's process".into());
        }
        let output = process
            .take_output()
            .ok_or("the worker's output is not piped")?;
        Ok((process, output))
    }
}

/// Why a worker's task ends: how its open turn ends, and in words for the team's record.
type Ending = (AbandonCause, &'static str);

/// One running worker's task.
struct Task {
    workers: Arc<Workers>,
    id: ParticipantId,
    team: TeamId,
    /// `None` only while a write holds it on a blocking thread.
    process: Option<descant_supervisor::Worker>,
    /// Batches written to this process: the next one is bound to this `result_index`.
    written: u64,
}

impl Task {
    async fn run(
        mut self,
        output: ChildStdout,
        mut requests: mpsc::UnboundedReceiver<Request>,
        hold: Hold,
    ) {
        let (lines, mut read) = mpsc::channel(OUTPUT_QUEUE);
        std::thread::spawn(move || read_output(output, &lines));
        let mut check = tokio::time::interval(LEADER_CHECK);
        let mut stopper = None;
        // No branch is preferred: neither a worker that writes without pause nor a stream of
        // sends holds the other side up. A request that finds a turn open whose end was read
        // but not handled yet changes nothing; the end, handled next, offers again.
        let ending = loop {
            tokio::select! {
                line = read.recv() => match line {
                    Some(Output::Line(line)) => {
                        if let Some(ending) = self.handle(&line).await {
                            break ending;
                        }
                    }
                    Some(Output::Closed) | None => {
                        break (AbandonCause::ProcessExited, "its process ended");
                    }
                },
                request = requests.recv() => match request {
                    Some(Request::Deliver) => {
                        if let Some(ending) = self.deliver().await {
                            break ending;
                        }
                    }
                    Some(Request::Alive(answer)) => {
                        let _ = answer.send(());
                    }
                    Some(Request::Stop(done)) => {
                        stopper = Some(done);
                        break (AbandonCause::ProcessExited, "it was stopped");
                    }
                    None => break (AbandonCause::ProcessExited, "the daemon stopped"),
                },
                _ = check.tick() => {
                    if self.leader_ended() {
                        break (AbandonCause::ProcessExited, "its process ended");
                    }
                }
            }
        };
        self.end(ending).await;
        self.workers.let_go(hold);
        // Requests that came meanwhile go unanswered: their senders wait for the end, now
        // written.
        drop(requests);
        if let Some(done) = stopper {
            let _ = done.send(());
        }
    }

    fn leader_ended(&self) -> bool {
        let Some(process) = &self.process else {
            return false;
        };
        process.leader_ended().unwrap_or_else(|e| {
            eprintln!("descant daemon: worker {}: {e}", self.id.get());
            false
        })
    }

    /// Handles one line of the worker's output; why the worker must end, if it must.
    async fn handle(&mut self, line: &str) -> Option<Ending> {
        let (id, team) = (self.id, self.team);
        match claude_code::read_line(line) {
            Event::TurnEnded(end) => {
                let settled = self
                    .workers
                    .writer
                    .run(move |store| delivery::settle(store, team, id, &end))
                    .await;
                match settled {
                    Some(Ok(Settled::Ended)) => {
                        crash_point("settle");
                        // Mail that came during the turn waits for it to end.
                        self.deliver().await
                    }
                    Some(Ok(Settled::Stray)) => None,
                    Some(Err(e)) => {
                        eprintln!("descant daemon: worker {}: {e}", id.get());
                        None
                    }
                    None => Some(DAEMON_STOPPED),
                }
            }
            Event::PermissionDenied { tool } => {
                let detail = format!(
                    "the agent was refused tool `{tool}`, which would have asked for permission"
                );
                let _ = self
                    .workers
                    .writer
                    .run(move |store| {
                        store.append_record(team, Some(id), RecordKind::PermissionDenied, &detail)
                    })
                    .await;
                None
            }
            Event::Started(_) | Event::Unreadable | Event::Other => None,
        }
    }

    /// Offers the worker its pending mail and writes it; why the worker must end, if it must.
    async fn deliver(&mut self) -> Option<Ending> {
        let id = self.id;
        let offered = match self
            .workers
            .writer
            .run(move |store| delivery::offer(store, id))
            .await
        {
            Some(Ok(Some(offered))) => offered,
            Some(Ok(None)) => return None,
            Some(Err(e)) => {
                eprintln!("descant daemon: offering to worker {}: {e}", id.get());
                return None;
            }
            None => return Some(DAEMON_STOPPED),
        };
        crash_point("offer");
        let mails: Vec<Delivery<'_>> = offered
            .mails
            .iter()
            .map(|mail| Delivery {
                mail: mail.mail,
                from: mail.from,
                from_role: &mail.from_role,
                redelivered: mail.redelivered,
                body: &mail.body,
            })
            .collect();
        let line = claude_code::batch_line(&mails);
        let mut process = self.process.take()?;
        let written = tokio::task::spawn_blocking(move || {
            let written = process.write(line.as_bytes(), WRITE_WAIT);
            (process, written)
        })
        .await;
        // A panic on the blocking thread dropped the process, which killed it.
        let Ok((process, written)) = written else {
            return Some((AbandonCause::WriteFailed, "writing to it failed"));
        };
        self.process = Some(process);
        if let Err(e) = written {
            eprintln!("descant daemon: writing to worker {}: {e}", id.get());
            return Some((AbandonCause::WriteFailed, "it did not read its input"));
        }
        crash_point("write");
        let (turn, agent_turn) = (offered.turn, claude_code::turn_id(self.written));
        self.written += 1;
        match self
            .workers
            .writer
            .run(move |store| delivery::bind(store, id, turn, agent_turn))
            .await
        {
            Some(Ok(())) => None,
            Some(Err(e)) => {
                eprintln!("descant daemon: binding a turn of worker {}: {e}", id.get());
                Some((AbandonCause::ProcessExited, "its turn could not be bound"))
            }
            None => Some(DAEMON_STOPPED),
        }
    }

    /// Stops the worker's process, ends its open turn unfinished and writes why. A process
    /// whose stop failed stays recorded, without a credential, for a later sweep.
    async fn end(&mut self, (cause, why): Ending) {
        let (id, team) = (self.id, self.team);
        let mut swept = true;
        let mut unchecked = None;
        if let Some(process) = self.process.take() {
            let leader = process.recorded().leader;
            let stopped = tokio::task::spawn_blocking(move || {
                let stopped = process.stop().map_err(|e| e.to_string());
                let remains = stopped.is_err() && leader_remains(leader);
                (stopped, remains)
            })
            .await;
            let (failed, remains) = match stopped {
                Ok((Ok(_), _)) => (None, false),
                Ok((Err(e), remains)) => (Some(e), remains),
                // A panic on the blocking thread dropped the process, which killed it.
                Err(e) => (Some(e.to_string()), false),
            };
            if let Some(e) = failed {
                eprintln!("descant daemon: stopping worker {}: {e}", id.get());
                swept = !remains;
                unchecked = Some(e);
            }
        }
        let why = format!("worker {} stopped: {why}", id.get());
        let written = self
            .workers
            .writer
            .run(move |store| {
                delivery::abandon(store, team, id, cause)?;
                if swept {
                    let why = match unchecked {
                        Some(e) => format!("{why}; its stop reported: {e}"),
                        None => why,
                    };
                    record_stopped(store, team, id, &why)
                } else {
                    store.clear_credential(id)?;
                    let why = format!(
                        "{why}; some of its processes may still run, and are looked for again \
                         when it or the daemon starts"
                    );
                    store.append_record(team, Some(id), RecordKind::Stop, &why)
                }
            })
            .await;
        if let Some(Err(e)) = written {
            eprintln!("descant daemon: recording worker {} stopped: {e}", id.get());
        }
        let _ = std::fs::remove_file(self.workers.state.worker_credential(id.get()));
    }
}

/// The ending of a worker whose daemon stopped under it.
const DAEMON_STOPPED: Ending = (AbandonCause::ProcessExited, "the daemon stopped");

/// Records a worker stopped: no process, no credential, and why in the team's record.
fn record_stopped(
    store: &mut Store,
    team: TeamId,
    worker: ParticipantId,
    why: &str,
) -> Result<(), StoreError> {
    store.set_stopped(worker)?;
    store.append_record(team, Some(worker), RecordKind::Stop, why)
}

/// Sends each line the worker writes, then [`Output::Closed`] when its output ends.
fn read_output(output: ChildStdout, lines: &mpsc::Sender<Output>) {
    for line in BufReader::new(output).lines() {
        let Ok(line) = line else {
            break;
        };
        if lines.blocking_send(Output::Line(line)).is_err() {
            return;
        }
    }
    let _ = lines.blocking_send(Output::Closed);
}

/// At daemon start, before any worker runs: takes every worker's credential away, kills the
/// recorded workers' processes that are still there (orphans of a killed daemon), and ends
/// every open turn unfinished, its batch returned to pending and marked redelivered.
///
/// A sweep that fails leaves the workers' processes recorded, so a later start of each, or of
/// the daemon, looks for them again; the daemon serves meanwhile.
pub(crate) fn reconcile(store: &mut Store, state: &StateDir) -> Result<(), StoreError> {
    store.clear_worker_credentials()?;
    let running = store.running_workers()?;
    let scope = scope(state);
    let records: Vec<Recorded> = running
        .iter()
        .filter_map(|worker| Some(recorded(&scope, worker.id, worker.process?)))
        .collect();
    if !records.is_empty() {
        match descant_supervisor::sweep(&records) {
            Ok(killed) if !killed.is_empty() => eprintln!(
                "descant daemon: killed {} process(es) of workers of a daemon that was killed",
                killed.len()
            ),
            Ok(_) => {}
            Err(e) => eprintln!("descant daemon: {e}"),
        }
    }
    for worker in &running {
        let id = worker.id.get();
        let remains = worker
            .process
            .is_some_and(|p| leader_remains(recorded(&scope, worker.id, p).leader));
        if remains {
            let why = format!(
                "worker {id} stopped: the daemon started again after it was killed, and its \
                 process still runs; it is looked for again when it or the daemon starts"
            );
            store.append_record(worker.team, Some(worker.id), RecordKind::Stop, &why)?;
        } else {
            let why = format!("worker {id} stopped: the daemon started again after it was killed");
            record_stopped(store, worker.team, worker.id, &why)?;
        }
    }
    for turn in store.open_turns()? {
        let worker = turn.participant();
        let Some((team, _)) = store.participant(worker)? else {
            continue;
        };
        delivery::abandon(store, team, worker, AbandonCause::DaemonRestarted)?;
    }
    // Credentials of workers that no longer run.
    if let Ok(files) = std::fs::read_dir(state.workers()) {
        for file in files.flatten() {
            let _ = std::fs::remove_file(file.path());
        }
    }
    Ok(())
}
