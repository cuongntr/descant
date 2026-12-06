//! Running workers (FEAT-002 design, "Workers" and "Mail lifecycle").
//!
//! Each running worker has one task that handles everything about it in order: the lines its
//! agent writes, the requests to deliver its mail, and the request to stop it. Delivering is
//! offer, write, bind, each committed before the next (`delivery`); since the same task reads
//! the worker's output, no event of the worker is handled before its turn is bound. The
//! worker's process (`supervisor`) is moved to a blocking thread for each write and back, so a
//! worker that does not read holds up only its own task, never a send.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader};
use std::process::{ChildStdout, Command};
use std::sync::{Arc, Mutex, PoisonError};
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
use tokio::sync::{mpsc, oneshot};

use crate::delivery::{self, Settled};
use crate::writer::Writer;
use crate::{config, crash_point, credential, state};

/// How long a batch may take to be read by the worker (design, "Where and how a worker runs").
const WRITE_WAIT: Duration = Duration::from_secs(5);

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
    /// Stop it; the answer comes once it has stopped.
    Stop(oneshot::Sender<()>),
}

/// A line of the worker's output, or its end.
#[derive(Debug)]
enum Output {
    Line(String),
    Closed,
}

/// The running workers, each by its task's request channel.
#[derive(Debug)]
pub(crate) struct Workers {
    writer: Writer,
    state: StateDir,
    scope: String,
    running: Mutex<HashMap<ParticipantId, mpsc::UnboundedSender<Request>>>,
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

impl Workers {
    pub(crate) fn new(writer: Writer, state: StateDir) -> Arc<Self> {
        Arc::new(Self {
            writer,
            scope: scope(&state),
            state,
            running: Mutex::new(HashMap::new()),
        })
    }

    /// Asks `worker`'s task, if it runs, to offer its pending mail.
    pub(crate) fn deliver(&self, worker: ParticipantId) {
        if let Some(requests) = self.requests(worker) {
            let _ = requests.send(Request::Deliver);
        }
    }

    /// Starts the worker of `plan` and records its process; a worker already running is left
    /// as it is.
    ///
    /// # Errors
    ///
    /// Why it could not be started, in words for the caller; it is then recorded stopped.
    pub(crate) async fn start(self: &Arc<Self>, plan: StartPlan) -> Result<ParticipantId, String> {
        let id = plan.worker.id;
        let (requests, received) = mpsc::unbounded_channel();
        {
            let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
            if running.contains_key(&id) {
                return Ok(id);
            }
            // Requests sent while it starts wait in the channel.
            running.insert(id, requests.clone());
        }
        match self.launch(&plan).await {
            Ok((process, output)) => {
                let task = Task {
                    workers: Arc::clone(self),
                    id,
                    team: plan.worker.team,
                    process: Some(process),
                    written: 0,
                };
                tokio::spawn(task.run(output, received));
                let _ = requests.send(Request::Deliver);
                Ok(id)
            }
            Err(e) => {
                self.forget(id);
                let _ = std::fs::remove_file(self.state.worker_credential(id.get()));
                let team = plan.worker.team;
                let why = format!("it could not be started: {e}");
                let _ = self
                    .writer
                    .run(move |store| record_stopped(store, team, id, &why))
                    .await;
                Err(e)
            }
        }
    }

    /// Stops `worker` if it runs, and waits until it has.
    pub(crate) async fn stop(&self, worker: ParticipantId) {
        let Some(requests) = self.requests(worker) else {
            return;
        };
        let (done, stopped) = oneshot::channel();
        if requests.send(Request::Stop(done)).is_ok() {
            let _ = stopped.await;
        }
    }

    /// Stops every running worker, when the daemon stops.
    pub(crate) async fn stop_all(&self) {
        let ids: Vec<ParticipantId> = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .copied()
            .collect();
        for id in ids {
            self.stop(id).await;
        }
    }

    fn requests(&self, worker: ParticipantId) -> Option<mpsc::UnboundedSender<Request>> {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        running.get(&worker).cloned()
    }

    fn forget(&self, worker: ParticipantId) {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        running.remove(&worker);
    }

    /// Gives the worker a new credential, starts its process and records it.
    async fn launch(
        &self,
        plan: &StartPlan,
    ) -> Result<(descant_supervisor::Worker, ChildStdout), String> {
        let worker = &plan.worker;
        let id = worker.id;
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

        let mut command = Command::new(&program);
        // Its error output is not kept: the agent may write what it was given there, and no
        // mail text reaches the daemon's log (design, "Security").
        command
            .args(&args)
            .current_dir(&worker.directory)
            .stderr(std::process::Stdio::null());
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
    async fn run(mut self, output: ChildStdout, mut requests: mpsc::UnboundedReceiver<Request>) {
        let (lines, mut read) = mpsc::unbounded_channel();
        std::thread::spawn(move || read_output(output, &lines));
        loop {
            tokio::select! {
                // What the worker wrote first: an end may settle the turn the next request
                // would otherwise find open.
                biased;
                line = read.recv() => match line {
                    Some(Output::Line(line)) => {
                        if !self.handle(&line).await {
                            return;
                        }
                    }
                    Some(Output::Closed) | None => {
                        self.end("its process ended").await;
                        return;
                    }
                },
                request = requests.recv() => match request {
                    Some(Request::Deliver) => {
                        if !self.deliver().await {
                            return;
                        }
                    }
                    Some(Request::Stop(done)) => {
                        self.end("it was stopped").await;
                        let _ = done.send(());
                        return;
                    }
                    None => {
                        self.end("the daemon stopped").await;
                        return;
                    }
                },
            }
        }
    }

    /// Handles one line of the worker's output; false when the worker had to be stopped.
    async fn handle(&mut self, line: &str) -> bool {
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
                    Some(Ok(Settled::Stray)) => true,
                    Some(Err(e)) => {
                        eprintln!("descant daemon: worker {}: {e}", id.get());
                        true
                    }
                    None => false,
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
                true
            }
            Event::Started(_) | Event::Unreadable | Event::Other => true,
        }
    }

    /// Offers the worker its pending mail and writes it; false when the worker had to be
    /// stopped.
    async fn deliver(&mut self) -> bool {
        let id = self.id;
        let offered = match self
            .workers
            .writer
            .run(move |store| delivery::offer(store, id))
            .await
        {
            Some(Ok(Some(offered))) => offered,
            Some(Ok(None)) => return true,
            Some(Err(e)) => {
                eprintln!("descant daemon: offering to worker {}: {e}", id.get());
                return true;
            }
            None => return false,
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
        let Some(mut process) = self.process.take() else {
            return false;
        };
        let written = tokio::task::spawn_blocking(move || {
            let written = process.write(line.as_bytes(), WRITE_WAIT);
            (process, written)
        })
        .await;
        let Ok((process, written)) = written else {
            return false;
        };
        self.process = Some(process);
        if let Err(e) = written {
            eprintln!("descant daemon: writing to worker {}: {e}", id.get());
            self.end_unfinished(AbandonCause::WriteFailed, "it did not read its input")
                .await;
            return false;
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
            Some(Ok(())) => true,
            Some(Err(e)) => {
                eprintln!("descant daemon: binding a turn of worker {}: {e}", id.get());
                self.end("its turn could not be bound").await;
                false
            }
            None => false,
        }
    }

    /// Stops the worker, ends its open turn as its process having ended, and records why.
    async fn end(&mut self, why: &str) {
        self.end_unfinished(AbandonCause::ProcessExited, why).await;
    }

    async fn end_unfinished(&mut self, cause: AbandonCause, why: &str) {
        let (id, team) = (self.id, self.team);
        if let Some(process) = self.process.take() {
            match tokio::task::spawn_blocking(move || process.stop()).await {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => eprintln!("descant daemon: stopping worker {}: {e}", id.get()),
                Err(e) => eprintln!("descant daemon: stopping worker {}: {e}", id.get()),
            }
        }
        let why = format!("worker {} stopped: {why}", id.get());
        let _ = self
            .workers
            .writer
            .run(move |store| {
                delivery::abandon(store, team, id, cause)?;
                record_stopped(store, team, id, &why)
            })
            .await;
        let _ = std::fs::remove_file(self.workers.state.worker_credential(id.get()));
        self.workers.forget(id);
    }
}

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
fn read_output(output: ChildStdout, lines: &mpsc::UnboundedSender<Output>) {
    for line in BufReader::new(output).lines() {
        let Ok(line) = line else {
            break;
        };
        if lines.send(Output::Line(line)).is_err() {
            return;
        }
    }
    let _ = lines.send(Output::Closed);
}

/// At daemon start: kills every recorded worker's processes that are still there (orphans of
/// a killed daemon), records each worker stopped, and ends every open turn unfinished, its
/// batch returned to pending and marked redelivered.
pub(crate) fn reconcile(store: &mut Store, state: &StateDir) -> Result<(), StoreError> {
    let running = store.running_workers()?;
    let scope = scope(state);
    let recorded: Vec<Recorded> = running
        .iter()
        .filter_map(|worker| {
            let process = worker.process?;
            Some(Recorded {
                tag: tag(&scope, worker.id),
                leader: Identity {
                    pid: process.pid,
                    start: process.start,
                    boot: process.boot,
                },
            })
        })
        .collect();
    if !recorded.is_empty() {
        match descant_supervisor::sweep(&recorded) {
            Ok(killed) if !killed.is_empty() => eprintln!(
                "descant daemon: killed {} process(es) of workers of a daemon that was killed",
                killed.len()
            ),
            Ok(_) => {}
            Err(e) => eprintln!("descant daemon: {e}"),
        }
    }
    for worker in &running {
        record_stopped(
            store,
            worker.team,
            worker.id,
            &format!(
                "worker {} stopped: the daemon started again after it was killed",
                worker.id.get()
            ),
        )?;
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
