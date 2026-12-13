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
use std::process::{ChildStdout, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use descant_agents::claude_code::{self, Event};
use descant_agents::codex::{self, Session};
use descant_agents::config::WorkerChoice;
use descant_agents::pi;
use descant_agents::{Agent, Delivery, DescantTools};
use descant_domain::ids::{AgentTurnId, ParticipantId, TeamId, TurnId};
use descant_domain::score::{Isolation, Permissions};
use descant_domain::turn::{AbandonCause, Failure, FailureText};
use descant_protocol::StateDir;
use descant_repo::Repository;
use descant_store::{Process, RecordKind, Store, StoreError, Worker};
use descant_supervisor::{Identity, Recorded, SweepError};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot, watch};

use crate::copies::Copies;
use crate::delivery::{self, Settled, Words};
use crate::writer::Writer;
use crate::{agent, config, crash_point, credential, state};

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
    pub(crate) isolation: Isolation,
    /// Its role card (D-015), added to its agent's own instructions at launch.
    pub(crate) card: String,
    /// Descant's tools it lists, chosen from its role, their names joined by commas
    /// (FEAT-004 design, "Tools and commands").
    pub(crate) tools: String,
    /// The team's repository, for a worker whose role may write in a team with work rules: it
    /// starts in a copy of its own, made from it at its first start (D-011).
    pub(crate) writes: Option<Repository>,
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

/// One worker's lifecycle while it is held: how to ask its task, how to wait for its end, and
/// when it was last heard from.
#[derive(Debug, Clone)]
struct Entry {
    requests: mpsc::UnboundedSender<Request>,
    ended: watch::Receiver<bool>,
    heard: Heard,
}

/// When a worker was last heard from: a line of its output, or a write to it. The waiting view
/// shows an open turn long unheard as silent.
#[derive(Debug, Clone)]
struct Heard(Arc<Mutex<Instant>>);

impl Heard {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    fn now(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    fn since(&self) -> Duration {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed()
    }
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
    heard: Heard,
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

/// What workers of each agent showed of the sub-agents they must not have: why `health`
/// reports the agent, until a worker of it starts a session with none.
#[derive(Debug, Clone, Default)]
struct SubAgents {
    claude_code: Option<String>,
    codex: Option<String>,
    /// pi has no sub-agents of its own, and a worker loads no extension that would add one;
    /// nothing sets this.
    pi: Option<String>,
}

impl SubAgents {
    fn of(&mut self, agent: Agent) -> &mut Option<String> {
        match agent {
            Agent::ClaudeCode => &mut self.claude_code,
            Agent::Codex => &mut self.codex,
            Agent::Pi => &mut self.pi,
        }
    }
}

/// The running workers.
#[derive(Debug)]
pub(crate) struct Workers {
    writer: Writer,
    /// The attended sessions, woken when an alert for the Human is written (CHG-001).
    attended: Arc<crate::sessions::Attended>,
    state: StateDir,
    scope: String,
    lifecycles: Mutex<Lifecycles>,
    /// For each agent, what its workers showed of the sub-agents they must not have, for
    /// `health`.
    sub_agents: Mutex<SubAgents>,
    /// The `descant` binary workers run as their MCP server, found as the daemon started: an
    /// upgrade that replaces the file meanwhile leaves this path to the new binary, whose
    /// protocol the client checks, where the running binary's own path would name a deleted
    /// file.
    descant: Result<std::path::PathBuf, String>,
    /// Writers' copies, and the queue of Git calls on each.
    pub(crate) copies: Arc<Copies>,
}

/// A worker that started, and the warning its start gave, if any.
#[derive(Debug)]
pub(crate) struct Started {
    pub(crate) id: ParticipantId,
    pub(crate) warning: Option<String>,
}

/// What the task does after an event of the worker's.
enum Next {
    /// Reads on.
    Read,
    /// Offers the worker's pending mail, once the line's events are all handled.
    Deliver,
    /// Ends the worker.
    End(Ending),
}

/// A worker's process, just started and recorded.
struct Launched {
    process: descant_supervisor::Worker,
    output: ChildStdout,
    warning: Option<String>,
    driver: Driver,
    /// The first line to write to it, before anything else: Codex's `initialize`.
    first: Option<String>,
}

/// How the daemon speaks with a worker's agent, and what it keeps of that.
enum Driver {
    /// Claude Code: a batch is a line on its input, bound to the `result_index` it will carry.
    ClaudeCode {
        /// Batches written to this process: the next one is bound to this `result_index`.
        written: u64,
        /// Whether this process has started its session: Claude Code says so again with each
        /// turn.
        session: bool,
    },
    /// pi: a batch is a `prompt`, bound to the id its session counts; its extension's
    /// questions are answered.
    Pi { session: pi::Session },
    /// Codex: requests and answers both ways, kept by its session.
    Codex {
        session: Box<Session>,
        /// Descant's server as the worker was launched with it, for the checks at start.
        tools: ToolPaths,
        /// The turn of the batch whose `turn/start` is not answered yet.
        offered: Option<TurnId>,
    },
}

/// Where a worker finds Descant's tools: absolute, as the daemon sees them, and text, as the
/// agents' configurations hold them.
#[derive(Debug, Clone)]
struct ToolPaths {
    program: String,
    credential_file: String,
    state_dir: String,
    /// The worker's role card file.
    card_file: String,
    /// Descant's extension for pi.
    pi_extension: String,
    /// Descant's tools the worker lists, their names joined by commas.
    tools: String,
}

impl ToolPaths {
    fn new(
        state: &StateDir,
        descant: &std::path::Path,
        credential_file: &std::path::Path,
        card_file: &std::path::Path,
        tools: &str,
    ) -> Result<Self, String> {
        let utf8 = |what: &str, path: &std::path::Path| {
            let path = std::path::absolute(path).map_err(|e| format!("{what}: {e}"))?;
            path.to_str().map(str::to_owned).ok_or_else(|| {
                format!(
                    "{what} {} is not UTF-8, which the agent's configuration needs",
                    path.display()
                )
            })
        };
        Ok(Self {
            program: utf8("the descant binary", descant)?,
            credential_file: utf8("the credential file", credential_file)?,
            card_file: utf8("the role card file", card_file)?,
            state_dir: utf8("the state directory", state.root())?,
            pi_extension: utf8("Descant's extension for pi", &state.pi_extension())?,
            tools: tools.to_owned(),
        })
    }

    fn pi(&self) -> pi::Paths<'_> {
        pi::Paths {
            extension: &self.pi_extension,
            credential_file: &self.credential_file,
            state_dir: &self.state_dir,
            card_file: Some(&self.card_file),
            tools: &self.tools,
        }
    }

    fn tools(&self) -> DescantTools<'_> {
        DescantTools {
            program: &self.program,
            credential_file: &self.credential_file,
            state_dir: &self.state_dir,
            tools: &self.tools,
        }
    }
}

/// What names this state directory's workers among the user's processes: the start of the
/// SHA-256 of its path. Worker ids are unique only within one state directory, and a stop or
/// sweep kills every process of the user that carries the tag.
pub(crate) fn scope(state: &StateDir) -> String {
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

/// What a sweep of a worker left behind.
#[derive(Debug)]
enum Left {
    /// Nothing of the worker's.
    Nothing,
    /// Only processes it could not check, which may be anyone's (an environment it could not
    /// read, as a process that is not dumpable has); the worker counts as stopped, and they
    /// are named in the team's record. On an ordinary desktop there are such processes at most
    /// sweeps, so treating them as the worker's would keep it from ever starting again.
    Unchecked(String),
    /// Maybe processes of the worker: its leader still runs, or the sweep failed with a
    /// process it knew to be the worker's, or with itself. The worker stays recorded, without
    /// a credential, and is swept again before it or the daemon starts.
    Maybe(String),
}

impl Left {
    /// After a sweep that looked for `leader`'s worker.
    fn after_sweep(swept: Result<(), &SweepError>, leader: Identity) -> Self {
        match swept {
            Err(e) if !e.only_unchecked() => Self::Maybe(e.to_string()),
            Err(e) if leader_remains(leader) => Self::Maybe(format!("its leader still runs; {e}")),
            _ if leader_remains(leader) => Self::Maybe("its leader still runs".into()),
            Ok(()) => Self::Nothing,
            Err(e) => Self::Unchecked(e.to_string()),
        }
    }

    /// After `supervisor`'s stop of the worker whose leader is `leader`.
    fn after_stop(stopped: &std::io::Result<std::process::ExitStatus>, leader: Identity) -> Self {
        match stopped {
            Ok(_) => Self::Nothing,
            Err(e) => match e.get_ref().and_then(|e| e.downcast_ref::<SweepError>()) {
                Some(sweep) => Self::after_sweep(Err(sweep), leader),
                // The leader itself could not be killed.
                None => Self::Maybe(e.to_string()),
            },
        }
    }

    /// Writes the worker's stop, and why (`cause`), as what was left says.
    fn record(
        &self,
        store: &mut Store,
        team: TeamId,
        worker: ParticipantId,
        cause: &str,
    ) -> Result<(), StoreError> {
        match self {
            Self::Nothing => record_stopped(store, team, worker, cause),
            Self::Unchecked(e) => {
                let cause = format!(
                    "{cause}; processes the sweep could not check, which may be anyone's: {e}"
                );
                record_stopped(store, team, worker, &cause)
            }
            Self::Maybe(e) => {
                let cause = format!(
                    "{cause}; some of its processes may still run ({e}); they are looked for \
                     again when it or the daemon starts"
                );
                store.clear_credential(worker, &cause)?;
                let why = format!("worker {} stopped: {cause}", worker.get());
                store.append_record(team, Some(worker), RecordKind::Stop, &why)
            }
        }
    }
}

/// Whether the recorded leader still runs, given a moment to end if it was just killed.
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
    pub(crate) fn new(
        writer: Writer,
        state: StateDir,
        attended: Arc<crate::sessions::Attended>,
    ) -> Arc<Self> {
        Arc::new(Self {
            writer,
            attended,
            scope: scope(&state),
            copies: Arc::new(Copies::new(state.clone())),
            state,
            lifecycles: Mutex::new(Lifecycles::default()),
            sub_agents: Mutex::new(SubAgents::default()),
            descant: descant_program(),
        })
    }

    /// Each agent's row of `health`.
    pub(crate) async fn agent_health(&self) -> Vec<descant_protocol::AgentHealth> {
        let seen = self.sub_agents().clone();
        let (claude_code, codex, pi) = tokio::join!(
            agent::find(Agent::ClaudeCode),
            agent::find(Agent::Codex),
            agent::find(Agent::Pi)
        );
        vec![
            claude_code.health(Agent::ClaudeCode, seen.claude_code),
            codex.health(Agent::Codex, seen.codex),
            pi.health(Agent::Pi, seen.pi),
        ]
    }

    fn sub_agents(&self) -> MutexGuard<'_, SubAgents> {
        self.sub_agents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn lifecycles(&self) -> MutexGuard<'_, Lifecycles> {
        self.lifecycles
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn entry(&self, worker: ParticipantId) -> Option<Entry> {
        self.lifecycles().held.get(&worker).cloned()
    }

    /// The workers whose task runs, each with how long since it was last heard from, in the
    /// waiting view's seconds ([`crate::quiet_second`]).
    pub(crate) fn heard(&self) -> HashMap<ParticipantId, u64> {
        let second = crate::quiet_second().as_millis().max(1);
        self.lifecycles()
            .held
            .iter()
            .map(|(id, entry)| {
                let quiet = entry.heard.since().as_millis() / second;
                (*id, u64::try_from(quiet).unwrap_or(u64::MAX))
            })
            .collect()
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
    pub(crate) async fn start(self: &Arc<Self>, plan: StartPlan) -> Result<Started, String> {
        let id = plan.worker.id;
        loop {
            match self.claim(id)? {
                Claim::Taken(hold, requests, received) => {
                    return self.start_held(&plan, hold, &requests, received).await;
                }
                Claim::Held(entry) => {
                    if entry.alive().await {
                        return Ok(Started { id, warning: None });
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
        let heard = Heard::new();
        let entry = Entry {
            requests: requests.clone(),
            ended: ended_seen,
            heard: heard.clone(),
        };
        lifecycles.held.insert(worker, entry);
        let hold = Hold {
            id: worker,
            ended,
            heard,
        };
        Ok(Claim::Taken(hold, requests, received))
    }

    /// Starts the worker whose entry `hold` holds; requests sent meanwhile wait in `received`.
    async fn start_held(
        self: &Arc<Self>,
        plan: &StartPlan,
        hold: Hold,
        requests: &mpsc::UnboundedSender<Request>,
        received: mpsc::UnboundedReceiver<Request>,
    ) -> Result<Started, String> {
        let (id, team) = (plan.worker.id, plan.worker.team);
        match self.launch(plan).await {
            Ok(Launched {
                process,
                output,
                warning,
                driver,
                first,
            }) => {
                let task = Task {
                    workers: Arc::clone(self),
                    id,
                    team,
                    process: Some(process),
                    driver,
                    heard: hold.heard.clone(),
                    unfinished_in_a_row: 0,
                    offer_after: None,
                    refused: None,
                };
                tokio::spawn(task.run(output, first, received, hold));
                let _ = requests.send(Request::Deliver);
                Ok(Started { id, warning })
            }
            Err(e) => {
                let _ = std::fs::remove_file(self.state.worker_credential(id.get()));
                let _ = std::fs::remove_file(self.state.worker_card(id.get()));
                let cause = format!("it did not start: {e}");
                let why = format!("worker {} did not start: {e}", id.get());
                let _ = self
                    .writer
                    .run(move |store| {
                        store.clear_credential(id, &cause)?;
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
        let Hold { id, ended, .. } = hold;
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

    /// Writes a new credential for worker `id` to its file at `path`, and its hash to the store.
    async fn give_credential(
        &self,
        id: ParticipantId,
        path: &std::path::Path,
    ) -> Result<(), String> {
        let fresh = credential::generate().map_err(|e| e.to_string())?;
        state::write_private(path, &format!("{}\n", fresh.expose())).map_err(|e| e.to_string())?;
        let hash = credential::hash(&fresh);
        self.writer
            .run(move |store| store.set_credential_hash(id, &hash))
            .await
            .ok_or("the daemon is stopping")?
            .map_err(|e| e.to_string())
    }

    /// Kills what is left of an earlier run of `worker`, if one is recorded; fails when some of
    /// it may still run.
    async fn end_earlier_run(&self, worker: &Worker) -> Result<(), String> {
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
            let left = tokio::task::spawn_blocking(move || {
                let swept = descant_supervisor::sweep(std::slice::from_ref(&earlier));
                Left::after_sweep(swept.as_ref().map(|_| ()), earlier.leader)
            })
            .await
            .map_err(|e| e.to_string())?;
            let team = worker.team;
            if let Left::Maybe(e) = &left {
                let refusal = format!("its earlier run may still run: {e}");
                let why = format!("worker {} did not start: {refusal}", id.get());
                let _ = self
                    .writer
                    .run(move |store| store.append_record(team, Some(id), RecordKind::Stop, &why))
                    .await;
                return Err(refusal);
            }
            if matches!(left, Left::Unchecked(_)) {
                let cause = "its earlier run was looked for";
                let _ = self
                    .writer
                    .run(move |store| left.record(store, team, id, cause))
                    .await;
            }
        }
        Ok(())
    }

    /// The working tree and the Git directory (its links resolved) of `worker`'s copy, made from `repository` at its
    /// first start and recorded; kept across its restarts.
    async fn writers_copy(
        &self,
        worker: &Worker,
        repository: &Repository,
    ) -> Result<(String, String), String> {
        let (id, team) = (worker.id, worker.team);
        let copy = self.copies.of(team, id);
        let utf8 = |path: &std::path::Path| {
            path.to_str()
                .map(str::to_owned)
                .ok_or("the copy's path is not UTF-8, which Descant does not record")
        };
        let tree = utf8(copy.tree())?;
        let copies = Arc::clone(&self.copies);
        let repository = repository.clone();
        // The Git directory without a link in its path, as Codex reports its writable root, so
        // the check of a Codex writer's sandbox compares like with like.
        let git_dir = tokio::task::spawn_blocking(move || {
            copies.make(id, &repository, &copy)?;
            std::fs::canonicalize(copy.git_dir()).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("its working copy could not be made: {e}"))?;
        let git_dir = utf8(&git_dir)?;
        let recorded = tree.clone();
        self.writer
            .run(move |store| store.set_copy(id, &recorded))
            .await
            .ok_or("the daemon is stopping")?
            .map_err(|e| e.to_string())?;
        Ok((tree, git_dir))
    }

    /// Kills what is left of an earlier run of the worker, checks the agent's version, gives
    /// the worker a new credential, starts its process and records it.
    async fn launch(&self, plan: &StartPlan) -> Result<Launched, String> {
        let worker = &plan.worker;
        let id = worker.id;
        self.end_earlier_run(worker).await?;

        let choice = match &worker.chosen {
            // What the Human named at its first start.
            Some(chosen) => WorkerChoice {
                agent: Agent::from_name(&chosen.agent).ok_or_else(|| {
                    format!("the state database names no agent `{}`", chosen.agent)
                })?,
                model: chosen.model.clone(),
            },
            None => config::load()?.worker(&worker.role),
        };
        // Refused at a version known to break Descant; warned at one it was not tested with.
        let (program, warning) = agent::find(choice.agent).await.admits(choice.agent)?;
        let path = self.state.worker_credential(id.get());
        let card_file = self.state.worker_card(id.get());
        // The program is the file whose version was just asked for.
        let descant = self.descant.as_deref().map_err(Clone::clone)?;
        let paths = ToolPaths::new(&self.state, descant, &path, &card_file, &plan.tools)?;
        let (directory, git_dir) = match &plan.writes {
            Some(repository) => {
                let (tree, git_dir) = self.writers_copy(worker, repository).await?;
                (tree, Some(git_dir))
            }
            None => (worker.directory.clone(), None),
        };
        // The Human's MCP servers a Codex worker would start, each disabled at its launch.
        let human_servers = match choice.agent {
            Agent::Codex => codex_servers(std::path::Path::new(&directory))?,
            Agent::ClaudeCode | Agent::Pi => Vec::new(),
        };
        let Spoken {
            args,
            env,
            driver,
            first,
        } = speak(
            choice.agent,
            choice.model.as_deref(),
            plan.permissions,
            paths,
            &directory,
            &plan.card,
            git_dir.as_deref(),
            &human_servers,
        );
        // Written for every agent, read by Claude Code's and pi's launch; Codex gets it on its
        // input. Private, as the credential is: the score's prompts may be the team's own.
        state::write_private(&card_file, &plan.card).map_err(|e| e.to_string())?;
        self.give_credential(id, &path).await?;
        crash_point("credential");

        let mut command = agent::command(&program);
        // Its error output is not kept: the agent may write what it was given there, and no
        // mail text reaches the daemon's log (design, "Security").
        command
            .args(&args)
            .envs(env)
            .current_dir(&directory)
            .stderr(Stdio::null());
        let tag = tag(&self.scope, id);
        let mut process =
            tokio::task::spawn_blocking(move || descant_supervisor::start(command, &tag))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("starting `{}` in {}: {e}", program.display(), directory))?;

        let Identity { pid, start, boot } = process.recorded().leader;
        let team = worker.team;
        let role = worker.role.clone();
        let warning_kept = warning.clone();
        let agent = choice.agent.name();
        let recorded = self
            .writer
            .run(move |store| {
                store.set_process(id, Process { pid, start, boot })?;
                store.set_agent(id, agent)?;
                let mut detail = format!(
                    "worker {} of role `{role}` started, process {pid}",
                    id.get()
                );
                if let Some(warning) = &warning_kept {
                    let _ = write!(detail, "; {warning}");
                }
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
        Ok(Launched {
            process,
            output,
            warning,
            driver,
            first,
        })
    }
}

/// How a worker of an agent starts, and how the daemon speaks with it.
struct Spoken {
    args: Vec<String>,
    /// Variables set in its environment, besides the daemon's own.
    env: Vec<(String, String)>,
    driver: Driver,
    /// The first line to write to it, if any.
    first: Option<String>,
}

/// How a worker of `agent` starts, and how the daemon speaks with it. `git_dir` is the Git
/// directory of a writer's copy, whose working tree is `directory`; `None` for a reader.
/// `human_servers` are the Human's MCP servers a Codex worker disables ([`codex_servers`]).
#[allow(clippy::too_many_arguments)]
fn speak(
    agent: Agent,
    model: Option<&str>,
    permissions: Permissions,
    paths: ToolPaths,
    directory: &str,
    card: &str,
    git_dir: Option<&str>,
    human_servers: &[String],
) -> Spoken {
    let writes = git_dir.is_some();
    let card_file = Some(paths.card_file.as_str());
    match agent {
        // A writer commits in its copy without asking (FEAT-004 design, "A writer's launch").
        Agent::ClaudeCode if writes => Spoken {
            args: claude_code::launch_writer(model, permissions, &paths.tools(), card_file).args,
            env: Vec::new(),
            driver: Driver::ClaudeCode {
                written: 0,
                session: false,
            },
            first: None,
        },
        Agent::ClaudeCode => Spoken {
            args: claude_code::launch(model, permissions, &paths.tools(), card_file).args,
            env: Vec::new(),
            driver: Driver::ClaudeCode {
                written: 0,
                session: false,
            },
            first: None,
        },
        Agent::Codex => {
            let args = codex::launch(&paths.tools(), human_servers).args;
            // A writer commits in its copy without asking (FEAT-004 design, "A writer's launch").
            let (session, first) = match git_dir {
                Some(git_dir) => {
                    Session::new_writer(directory, git_dir, model, permissions, Some(card))
                }
                None => Session::new(directory, model, permissions, Some(card)),
            };
            Spoken {
                args,
                env: Vec::new(),
                driver: Driver::Codex {
                    session: Box::new(session),
                    tools: paths,
                    offered: None,
                },
                first: Some(first),
            }
        }
        Agent::Pi => Spoken {
            args: pi::launch(model, &paths.pi()).args,
            // A writer commits in its copy without asking (FEAT-004 design, "A writer's launch").
            env: if writes {
                pi::writer_environment(&paths.pi(), permissions)
            } else {
                pi::environment(&paths.pi(), permissions)
            },
            driver: Driver::Pi {
                session: pi::Session::new(),
            },
            first: None,
        },
    }
}

/// The MCP servers a Codex worker in `directory` would start of the Human's: those of the
/// Human's own `config.toml` (in `CODEX_HOME`, or `~/.codex`) and of the directory's
/// `.codex/config.toml`, each disabled at launch. A server these miss is still found by the
/// checks at start, which stop the worker.
fn codex_servers(directory: &std::path::Path) -> Result<Vec<String>, String> {
    let home = std::env::var_os("CODEX_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::Path::new(&home).join(".codex"))
        });
    let files = home
        .map(|home| home.join("config.toml"))
        .into_iter()
        .chain([directory.join(".codex/config.toml")]);
    let mut servers = Vec::new();
    for file in files {
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("reading {}: {e}", file.display())),
        };
        let found = codex::mcp_servers_in(&text)
            .map_err(|e| format!("{} is not TOML: {e}", file.display()))?;
        servers.extend(found);
    }
    servers.sort();
    servers.dedup();
    Ok(servers)
}

/// The `descant` binary a worker runs as its MCP server: this daemon's own, or the one a test
/// names with `DESCANT_TEST_DESCANT` (the daemon's tests run it inside the test binary).
fn descant_program() -> Result<std::path::PathBuf, String> {
    if let Some(program) = crate::test_descant() {
        return Ok(program);
    }
    std::env::current_exe().map_err(|e| format!("finding the descant binary: {e}"))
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
    driver: Driver,
    heard: Heard,
    /// How many turns in a row ended unfinished, as the agent reported them.
    unfinished_in_a_row: u32,
    /// When the next batch may be offered, after a turn that ended unfinished: until then
    /// the worker's pending mail waits (FEAT-002/WP-027).
    offer_after: Option<tokio::time::Instant>,
    /// Why the agent refused to start the open turn, when it said why: the worker's end then
    /// counts it towards a hold if it was its provider's (CHG-001).
    refused: Option<Failure>,
}

/// How long the next batch waits after `in_a_row` turns in a row ended unfinished, counted in
/// `second`s: none after the first, which may have met a passing fault; then 2 seconds,
/// doubling with each, up to 5 minutes. A fault that lasts, such as a provider's usage limit,
/// is then asked about a few times an hour rather than without pause.
/// Waits until `at`, or for ever when there is none.
async fn sleep_until_some(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

fn retry_pause(in_a_row: u32, second: Duration) -> Duration {
    const LONGEST: u32 = 300;
    let seconds = match in_a_row {
        0 | 1 => 0,
        n => 2u32.checked_pow(n - 1).map_or(LONGEST, |s| s.min(LONGEST)),
    };
    second * seconds
}

impl Task {
    async fn run(
        mut self,
        output: ChildStdout,
        first: Option<String>,
        mut requests: mpsc::UnboundedReceiver<Request>,
        hold: Hold,
    ) {
        let (lines, mut read) = mpsc::channel(OUTPUT_QUEUE);
        std::thread::spawn(move || read_output(output, &lines));
        let mut check = tokio::time::interval(LEADER_CHECK);
        let mut stopper = None;
        let opened = match first {
            Some(line) => self.write(line).await.err(),
            None => None,
        };
        // No branch is preferred: neither a worker that writes without pause nor a stream of
        // sends holds the other side up. A request that finds a turn open whose end was read
        // but not handled yet changes nothing; the end, handled next, offers again.
        let ending = if let Some(ending) = opened {
            ending
        } else {
            loop {
                tokio::select! {
                    line = read.recv() => match line {
                        Some(Output::Line(line)) => {
                            self.heard.now();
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
                    () = sleep_until_some(self.offer_after) => {
                        self.offer_after = None;
                        if let Some(ending) = self.deliver().await {
                            break ending;
                        }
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
        match &mut self.driver {
            Driver::ClaudeCode { .. } => self.handle_claude_code(line).await,
            Driver::Pi { session } => {
                let read = session.read(line);
                // The answer first: pi waits for it before it goes on.
                if let Some(reply) = read.reply
                    && let Err(ending) = self.write(reply).await
                {
                    return Some(ending);
                }
                match self.handle_pi(read.event).await {
                    Next::Read => None,
                    Next::Deliver => self.deliver().await,
                    Next::End(ending) => Some(ending),
                }
            }
            Driver::Codex { session, .. } => {
                let read = session.read(line);
                // Answers first, in the order the session gave them: what an event then
                // writes, such as a batch, comes after them.
                for reply in read.replies {
                    if let Err(ending) = self.write(reply).await {
                        return Some(ending);
                    }
                }
                // Every event of the line is handled before any batch is offered: an answer
                // to `turn/start` may carry the bind and ends that came before it, and a batch
                // offered between them would be open while they are settled.
                let mut deliver = false;
                for event in read.events {
                    match self.handle_codex(event).await {
                        Next::Read => {}
                        Next::Deliver => deliver = true,
                        Next::End(ending) => return Some(ending),
                    }
                }
                if deliver {
                    return self.deliver().await;
                }
                None
            }
        }
    }

    async fn handle_claude_code(&mut self, line: &str) -> Option<Ending> {
        match claude_code::read_line(line) {
            Event::TurnEnded(end) => match self.settle(end).await {
                // Mail that came during the turn waits for it to end.
                Next::Deliver => self.deliver().await,
                Next::Read => None,
                Next::End(ending) => Some(ending),
            },
            Event::PermissionDenied { tool } => {
                self.note(
                    RecordKind::PermissionDenied,
                    format!(
                        "the agent was refused tool `{tool}`, which would have asked for \
                         permission"
                    ),
                )
                .await;
                None
            }
            Event::Started(started) => self.check_session(&started),
            Event::ProviderWaiting(words) => {
                self.provider_waiting(words).await;
                None
            }
            Event::Unreadable | Event::Other => None,
        }
    }

    async fn handle_pi(&mut self, event: pi::Event) -> Next {
        match event {
            pi::Event::TurnEnded(end) => self.settle(end).await,
            pi::Event::NotStarted(why) => {
                let why = format!("worker {}: its turn did not start: {why}", self.id.get());
                self.note(RecordKind::Stop, why).await;
                Next::End((AbandonCause::StartFailed, "its turn did not start"))
            }
            pi::Event::Refused { tool } => {
                self.note(
                    RecordKind::PermissionDenied,
                    format!("the agent asked to run tool `{tool}`, which was refused"),
                )
                .await;
                Next::Read
            }
            pi::Event::ProviderWaiting(words) => {
                self.provider_waiting(words).await;
                Next::Read
            }
            pi::Event::Unreadable | pi::Event::Other => Next::Read,
        }
    }

    async fn handle_codex(&mut self, event: codex::Event) -> Next {
        let id = self.id;
        match event {
            codex::Event::Started(started) => {
                let Driver::Codex { tools, .. } = &self.driver else {
                    return Next::Read;
                };
                let wrong = codex::refusals(&started, &tools.tools());
                self.check_codex_sub_agents(&started);
                if wrong.is_empty() {
                    // Mail that waited for the session.
                    return Next::Deliver;
                }
                let why = format!(
                    "worker {}: its Codex session was not as Descant launched it: {}",
                    id.get(),
                    wrong.join("; ")
                );
                self.note(RecordKind::Stop, why).await;
                Next::End((
                    AbandonCause::ProcessExited,
                    "its session was not as launched, which a worker must not be; the team's \
                     record says how",
                ))
            }
            codex::Event::NotStarted(why) => {
                let why = format!(
                    "worker {}: its Codex session did not start: {why}",
                    id.get()
                );
                self.note(RecordKind::Stop, why).await;
                Next::End((AbandonCause::ProcessExited, "its session did not start"))
            }
            codex::Event::Bound(agent_turn) => match self.bind_offered(agent_turn).await {
                Some(ending) => Next::End(ending),
                None => Next::Read,
            },
            // The agent's words stay out of the team's record (INV-006): they are mail text,
            // given only in an alert.
            codex::Event::NotBound(_, failure) => {
                let why = format!(
                    "worker {}: its turn did not start: Codex refused `turn/start`",
                    id.get()
                );
                self.note(RecordKind::Stop, why).await;
                self.refused = failure;
                Next::End((AbandonCause::StartFailed, "its turn did not start"))
            }
            codex::Event::ProviderWaiting(words) => {
                self.provider_waiting(words).await;
                Next::Read
            }
            codex::Event::TurnEnded(end) => self.settle(end).await,
            codex::Event::Refused { request } => {
                self.note(
                    RecordKind::PermissionDenied,
                    format!("the agent asked for {request}, which was refused"),
                )
                .await;
                Next::Read
            }
            codex::Event::SubAgentUsed => {
                *self.workers.sub_agents().of(Agent::Codex) = Some(format!(
                    "worker {} used a sub-agent in a turn, and was stopped",
                    id.get()
                ));
                Next::End((
                    AbandonCause::ProcessExited,
                    "it used a sub-agent, which a worker must not have; `descant health` says \
                     more",
                ))
            }
            codex::Event::Unreadable | codex::Event::Other => Next::Read,
        }
    }

    /// What a Codex worker's session showed of sub-agents as it started, for `health`: a
    /// sub-agent setting not off names the agent (the checks at start stop the worker); a
    /// session with every one off clears it.
    fn check_codex_sub_agents(&self, started: &codex::Started) {
        let open = codex::sub_agents_open(started);
        let mut all = self.workers.sub_agents();
        *all.of(Agent::Codex) = (!open.is_empty()).then(|| {
            format!(
                "worker {}'s session started with `{}` not off, and was stopped",
                self.id.get(),
                open.join("`, `")
            )
        });
    }

    /// Settles the open turn on the end the agent reported; a stray end settles nothing. A
    /// turn that ended leaves the worker free for a batch, which the caller offers.
    async fn settle(&mut self, end: descant_domain::turn::ReportedEnd) -> Next {
        let (id, team) = (self.id, self.team);
        let settled = self
            .workers
            .writer
            .run(move |store| delivery::settle(store, team, id, &end))
            .await;
        match settled {
            Some(Ok(settled @ (Settled::Completed | Settled::Unfinished))) => {
                crash_point("settle");
                self.unfinished_in_a_row = if matches!(settled, Settled::Unfinished) {
                    self.unfinished_in_a_row.saturating_add(1)
                } else {
                    0
                };
                let pause = retry_pause(self.unfinished_in_a_row, crate::quiet_second());
                self.offer_after = (!pause.is_zero()).then(|| tokio::time::Instant::now() + pause);
                Next::Deliver
            }
            Some(Ok(Settled::Held(alerted))) => {
                crash_point("settle");
                self.unfinished_in_a_row = self.unfinished_in_a_row.saturating_add(1);
                self.alerted(&alerted).await;
                // Held: nothing is offered until a retry, which asks for a delivery.
                Next::Read
            }
            Some(Ok(Settled::Stray)) => Next::Read,
            Some(Err(e)) => {
                eprintln!("descant daemon: worker {}: {e}", id.get());
                Next::Read
            }
            None => Next::End(DAEMON_STOPPED),
        }
    }

    /// The agent said, inside its open turn, that it is waiting on its provider: one alert per
    /// turn to whoever must act (FEAT-004 design, "Inside a turn"). Nothing is held.
    async fn provider_waiting(&mut self, words: FailureText) {
        let (id, team) = (self.id, self.team);
        let written = self
            .workers
            .writer
            .run(move |store| {
                let Some(turn) = store.open_turn_of(id)? else {
                    return Ok(Vec::new());
                };
                let words = Words::Waiting(words.as_str());
                let alerts = delivery::alerts(store, team, id, turn.id(), &words)?;
                store.send_alerts(&alerts)?;
                Ok::<_, StoreError>(alerts.iter().map(|a| a.recipient).collect())
            })
            .await;
        match written {
            Some(Ok(alerted)) => self.alerted(&alerted).await,
            Some(Err(e)) => eprintln!("descant daemon: alerting about worker {}: {e}", id.get()),
            None => {}
        }
    }

    /// After alerts were written for `recipients`: a worker among them is offered its mail, and
    /// an attended session of the Human's that is due is woken.
    async fn alerted(&self, recipients: &[ParticipantId]) {
        for &recipient in recipients {
            self.workers.deliver(recipient);
        }
        let attended = Arc::clone(&self.workers.attended);
        let woken = self
            .workers
            .writer
            .run(move |store| crate::waking::wake_due(store, &attended))
            .await;
        if let Some(Err(e)) = woken {
            eprintln!("descant daemon: waking attended sessions: {e}");
        }
    }

    /// Binds the turn of the batch given with Codex's `turn/start` to the id its answer gave.
    async fn bind_offered(&mut self, agent_turn: AgentTurnId) -> Option<Ending> {
        let Driver::Codex { offered, .. } = &mut self.driver else {
            return None;
        };
        let turn = offered.take()?;
        self.bind(turn, agent_turn).await
    }

    /// Writes `detail` to the team's record as `kind`.
    async fn note(&self, kind: RecordKind, detail: String) {
        let (id, team) = (self.id, self.team);
        let _ = self
            .workers
            .writer
            .run(move |store| store.append_record(team, Some(id), kind, &detail))
            .await;
    }

    /// Checks what the worker says of itself, as its session starts and again with each turn: a
    /// worker that lists a sub-agent tool, which its launch arguments should have kept out, is
    /// stopped (REQ-005), and `health` says so until a worker starts a session without one. A
    /// later turn of a worker that runs already says nothing new, and clears nothing.
    fn check_session(&mut self, started: &claude_code::Started) -> Option<Ending> {
        let Driver::ClaudeCode { session, .. } = &mut self.driver else {
            return None;
        };
        let first = !std::mem::replace(session, true);
        let tools = claude_code::sub_agent_tools(started);
        let mut all = self.workers.sub_agents();
        let seen = all.of(Agent::ClaudeCode);
        if tools.is_empty() {
            if first {
                *seen = None;
            }
            return None;
        }
        *seen = Some(format!(
            "worker {} listed the sub-agent tool(s) `{}` as its session started{}, and was \
             stopped",
            self.id.get(),
            tools.join("`, `"),
            started
                .version
                .as_ref()
                .map(|v| format!(" (Claude Code {v})"))
                .unwrap_or_default(),
        ));
        Some((
            AbandonCause::ProcessExited,
            "it listed a sub-agent tool, which a worker must not have; `descant health` says more",
        ))
    }

    /// Offers the worker its pending mail and writes it; why the worker must end, if it must.
    async fn deliver(&mut self) -> Option<Ending> {
        let id = self.id;
        // Mail waits out the pause after an unfinished turn; the task's loop offers it then.
        if self
            .offer_after
            .is_some_and(|at| tokio::time::Instant::now() < at)
        {
            return None;
        }
        // A Codex worker takes no batch while its session starts or a turn is open; nothing is
        // offered until it can.
        let busy = match &self.driver {
            Driver::Codex { session, .. } => session.can_deliver().is_err(),
            Driver::Pi { session } => session.can_deliver().is_err(),
            Driver::ClaudeCode { .. } => false,
        };
        if busy {
            return None;
        }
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
                label: mail.label,
            })
            .collect();
        let turn = offered.turn;
        // The line, and for Claude Code the id the turn is bound to at once; Codex's comes
        // with the answer to `turn/start`.
        let (line, agent_turn) = match &mut self.driver {
            Driver::ClaudeCode { written, .. } => {
                let agent_turn = claude_code::turn_id(*written);
                *written += 1;
                (claude_code::batch_line(&mails), Some(agent_turn))
            }
            Driver::Pi { session } => match session.deliver(&mails) {
                Ok((line, agent_turn)) => (line, Some(agent_turn)),
                Err(e) => {
                    // Not reached: the session was asked above. Were it, the turn just offered
                    // ends, its batch to be given again.
                    eprintln!("descant daemon: worker {}: no batch given: {e:?}", id.get());
                    return Some((AbandonCause::StartFailed, "its turn did not start"));
                }
            },
            Driver::Codex {
                session, offered, ..
            } => match session.deliver(&mails) {
                Ok(line) => {
                    *offered = Some(turn);
                    (line, None)
                }
                Err(e) => {
                    eprintln!("descant daemon: worker {}: no batch given: {e:?}", id.get());
                    return Some((AbandonCause::StartFailed, "its turn did not start"));
                }
            },
        };
        if let Err(ending) = self.write(line).await {
            return Some(ending);
        }
        crash_point("write");
        match agent_turn {
            Some(agent_turn) => self.bind(turn, agent_turn).await,
            None => None,
        }
    }

    /// Writes `line` to the worker's input within [`WRITE_WAIT`]; why the worker must end, if
    /// it did not read it.
    async fn write(&mut self, line: String) -> Result<(), Ending> {
        // A batch written opens the time the worker has before its turn shows as silent.
        self.heard.now();
        let id = self.id;
        let Some(mut process) = self.process.take() else {
            return Err((AbandonCause::WriteFailed, "writing to it failed"));
        };
        let written = tokio::task::spawn_blocking(move || {
            let written = process.write(line.as_bytes(), WRITE_WAIT);
            (process, written)
        })
        .await;
        // A panic on the blocking thread dropped the process, which killed it.
        let Ok((process, written)) = written else {
            return Err((AbandonCause::WriteFailed, "writing to it failed"));
        };
        self.process = Some(process);
        if let Err(e) = written {
            eprintln!("descant daemon: writing to worker {}: {e}", id.get());
            return Err((AbandonCause::WriteFailed, "it is not reading its input"));
        }
        Ok(())
    }

    /// Binds `turn` to the agent's own id for it, committed before the worker's next line is
    /// read.
    async fn bind(&mut self, turn: TurnId, agent_turn: AgentTurnId) -> Option<Ending> {
        let id = self.id;
        match self
            .workers
            .writer
            .run(move |store| delivery::bind(store, id, turn, agent_turn))
            .await
        {
            Some(Ok(())) => {
                crash_point("bind");
                None
            }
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
        let mut left = Left::Nothing;
        if let Some(process) = self.process.take() {
            let leader = process.recorded().leader;
            let stopped = tokio::task::spawn_blocking(move || {
                let stopped = process.stop();
                Left::after_stop(&stopped, leader)
            })
            .await;
            // A panic on the blocking thread dropped the process, whose drop kills it, but
            // what it left is unknown.
            left = stopped.unwrap_or_else(|e| Left::Maybe(e.to_string()));
            if !matches!(left, Left::Nothing) {
                eprintln!("descant daemon: stopping worker {}: {left:?}", id.get());
            }
        }
        let refused = self.refused.take();
        let written = self
            .workers
            .writer
            .run(move |store| {
                let settled = if cause == AbandonCause::StartFailed {
                    delivery::refused(store, team, id, refused.as_ref())?
                } else {
                    delivery::abandon(store, team, id, cause)?;
                    Settled::Unfinished
                };
                left.record(store, team, id, why)?;
                Ok::<_, StoreError>(settled)
            })
            .await;
        match written {
            Some(Ok(Settled::Held(alerted))) => self.alerted(&alerted).await,
            Some(Err(e)) => {
                eprintln!("descant daemon: recording worker {} stopped: {e}", id.get());
            }
            Some(Ok(_)) | None => {}
        }
        let _ = std::fs::remove_file(self.workers.state.worker_credential(id.get()));
        let _ = std::fs::remove_file(self.workers.state.worker_card(id.get()));
    }
}

/// The ending of a worker whose daemon stopped under it.
const DAEMON_STOPPED: Ending = (AbandonCause::ProcessExited, "the daemon stopped");

/// Records a worker stopped: no process, no credential, and why (`cause`) on the worker, for
/// the waiting view, and in the team's record.
fn record_stopped(
    store: &mut Store,
    team: TeamId,
    worker: ParticipantId,
    cause: &str,
) -> Result<(), StoreError> {
    store.set_stopped(worker, cause)?;
    let why = format!("worker {} stopped: {cause}", worker.get());
    store.append_record(team, Some(worker), RecordKind::Stop, &why)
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
    // One sweep for all of them: a failure in it cannot be told to be one worker's.
    let swept = descant_supervisor::sweep(&records);
    match &swept {
        Ok(killed) if !killed.is_empty() => eprintln!(
            "descant daemon: killed {} process(es) of workers of a daemon that was killed",
            killed.len()
        ),
        Ok(_) => {}
        Err(e) => eprintln!("descant daemon: {e}"),
    }
    for (worker, record) in running.iter().filter(|w| w.process.is_some()).zip(&records) {
        let left = Left::after_sweep(swept.as_ref().map(|_| ()), record.leader);
        let cause = "the daemon started again after it was killed";
        left.record(store, worker.team, worker.id, cause)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A process that does not exist: above every pid Linux and macOS hand out.
    fn gone() -> Identity {
        Identity {
            pid: 0x3fff_fff0,
            start: 1,
            boot: 1,
        }
    }

    fn running() -> Identity {
        descant_supervisor::identity_of(std::process::id())
            .unwrap()
            .unwrap()
    }

    fn sweep_error(failures: usize, unchecked: &[u32]) -> SweepError {
        SweepError {
            killed: Vec::new(),
            failures: (0..failures)
                .map(|_| std::io::Error::other("a process could not be signalled"))
                .collect(),
            unchecked: unchecked.to_vec(),
        }
    }

    #[test]
    fn a_worker_stays_recorded_only_while_something_of_it_may_run() {
        let left = |swept: Option<SweepError>, leader| match swept {
            None => Left::after_sweep(Ok(()), leader),
            Some(e) => Left::after_sweep(Err(&e), leader),
        };
        assert!(matches!(left(None, gone()), Left::Nothing));
        // Processes it could not check, which may be anyone's: reported, not kept.
        assert!(matches!(
            left(Some(sweep_error(0, &[7, 8])), gone()),
            Left::Unchecked(e) if e.contains("7, 8")
        ));
        // A failure of the sweep itself, or with a process it knew to be the worker's.
        assert!(matches!(
            left(Some(sweep_error(1, &[7])), gone()),
            Left::Maybe(_)
        ));
        // The leader still runs, whatever the sweep said.
        assert!(matches!(left(None, running()), Left::Maybe(_)));
        // Both are said: the leader, and what the sweep could not check.
        assert!(matches!(
            left(Some(sweep_error(0, &[7])), running()),
            Left::Maybe(e) if e.contains("leader still runs") && e.contains("process(es) 7")
        ));
        // A stop whose leader could not be killed, and one whose sweep found only strangers.
        let stop = |e: std::io::Error| Left::after_stop(&Err(e), gone());
        assert!(matches!(
            stop(std::io::Error::other("no such process")),
            Left::Maybe(_)
        ));
        assert!(matches!(
            stop(std::io::Error::other(sweep_error(0, &[9]))),
            Left::Unchecked(_)
        ));
    }
}

#[cfg(test)]
mod launch_tests {
    use descant_agents::Agent;
    use descant_domain::score::Permissions;

    use super::{ToolPaths, speak};

    fn paths() -> ToolPaths {
        ToolPaths {
            program: "/state/bin/descant".into(),
            credential_file: "/state/workers/2.credential".into(),
            state_dir: "/state".into(),
            card_file: "/state/workers/2.card".into(),
            pi_extension: "/state/pi/descant-pi.js".into(),
            tools: "team,send,hand_back".into(),
        }
    }

    /// FEAT-004/WP-013: a pi writer runs in its copy with pi's usual tools and Descant's, as
    /// any pi worker of its role's permission behaviour does, and is told it writes, so that
    /// Descant's extension lets it commit without asking (FEAT-004 design, "A writer's
    /// launch").
    #[test]
    fn a_pi_writer_is_launched_as_any_pi_worker_and_told_it_writes() {
        for permissions in [Permissions::Refuse, Permissions::Allow] {
            let tree = "/state/copies/1/2/tree";
            let writer = speak(
                Agent::Pi,
                Some("p/m"),
                permissions,
                paths(),
                tree,
                "card",
                Some("/state/copies/1/2/git"),
                &[],
            );
            let reader = speak(
                Agent::Pi,
                Some("p/m"),
                permissions,
                paths(),
                tree,
                "card",
                None,
                &[],
            );
            assert_eq!(writer.args, reader.args);
            // Only `DESCANT_WRITER=1` more, by which Descant's extension lets it commit.
            let mut more = reader.env.clone();
            more.push(("DESCANT_WRITER".to_owned(), "1".to_owned()));
            assert_eq!(writer.env, more);
            assert!(!reader.env.iter().any(|(key, _)| key == "DESCANT_WRITER"));
            assert!(
                writer
                    .args
                    .windows(2)
                    .any(|w| w == ["--tools", "read,bash,edit,write,team,send,hand_back"])
            );
        }
    }

    /// The `thread/start` a Codex worker's session writes once `initialize` is answered.
    fn thread_start(spoken: super::Spoken) -> serde_json::Value {
        let super::Driver::Codex { mut session, .. } = spoken.driver else {
            panic!("not a Codex driver");
        };
        let replies = session.read(r#"{"id":1,"result":{}}"#).replies;
        serde_json::from_str(&replies[1]).unwrap()
    }

    /// FEAT-004/WP-013: a Codex writer's session is opened with its copy's Git directory, so it
    /// runs in `workspace-write` with that directory as its one writable root; a reader's in
    /// the read-only sandbox. Its process's arguments are a reader's.
    #[test]
    fn a_codex_writer_is_given_its_copys_git_directory() {
        let tree = "/state/copies/1/2/tree";
        let git_dir = "/state/copies/1/2/git";
        let speak = |git_dir| {
            speak(
                Agent::Codex,
                None,
                Permissions::Refuse,
                paths(),
                tree,
                "card",
                git_dir,
                &["humans".to_owned()],
            )
        };
        let (writer, reader) = (speak(Some(git_dir)), speak(None));
        assert_eq!(writer.args, reader.args);
        assert!(
            writer
                .args
                .iter()
                .any(|a| a == "mcp_servers.humans.enabled=false")
        );
        let (writer, reader) = (thread_start(writer), thread_start(reader));
        assert_eq!(writer["params"]["cwd"], tree);
        assert_eq!(writer["params"]["sandbox"], "workspace-write");
        assert_eq!(
            writer["params"]["config"]["sandbox_workspace_write"]["writable_roots"],
            serde_json::json!([git_dir])
        );
        assert_eq!(reader["params"]["sandbox"], "read-only");
        assert!(reader["params"].get("config").is_none());
    }
}

#[cfg(test)]
mod retry_tests {
    use std::time::Duration;

    use super::retry_pause;

    /// None after one unfinished turn, then 2 s doubling up to 5 minutes, however many more.
    #[test]
    fn the_pause_doubles_from_the_second_unfinished_turn_up_to_five_minutes() {
        let second = Duration::from_secs(1);
        let pauses: Vec<u64> = (0..=11).map(|n| retry_pause(n, second).as_secs()).collect();
        assert_eq!(pauses, [0, 0, 2, 4, 8, 16, 32, 64, 128, 256, 300, 300]);
        assert_eq!(retry_pause(u32::MAX, second).as_secs(), 300);
        assert_eq!(
            retry_pause(3, Duration::from_millis(10)),
            Duration::from_millis(40)
        );
    }
}
