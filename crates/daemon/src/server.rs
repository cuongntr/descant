//! The control channel: one task per connection, one JSON-RPC request per line.
//!
//! A connection must open with `hello` and the same [`PROTOCOL_VERSION`]; every later call is
//! answered only once its credential is resolved and the call is decided (`calls`).

use std::fs::File;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use descant_domain::assignment::WorkRefusal;
use descant_domain::ids::SessionId;
use descant_protocol::{
    Call, CloseResult, HelloResult, Outcome, PROTOCOL_VERSION, Refusal, Request, Response,
    StartResult, StateDir, StopResult, View, Waited, rpc_error,
};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

use crate::calls::Served;
use crate::sessions::{self, Attended};
use crate::state::Prepared;
use crate::verification::Verifier;
use crate::workers::Workers;
use crate::writer::Writer;
use crate::{DaemonError, calls, crash_point, status, waking, work};

/// The longest request line the daemon reads; a longer one closes the connection.
const MAX_LINE: u64 = 1024 * 1024;

/// The most connections served at once. Only the user can connect (the socket is 0600 in a
/// 0700 directory); the bound keeps a runaway client of theirs from exhausting descriptors.
const MAX_CONNECTIONS: usize = 128;

/// The most waiters held at once. A held waiter gives its connection's slot back, so waiters,
/// one per session, never keep a call of a hook, a tool or the CLI out; past this many, a new
/// waiter is answered at once with no wake.
const MAX_WAITERS: usize = 256;

/// How long a new connection may take to say `hello`; a connection that says nothing gives
/// its slot back.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a response may wait for a client that does not read.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// What every connection shares.
#[derive(Debug)]
struct Shared {
    writer: Writer,
    workers: Arc<Workers>,
    /// The queue of verification runs.
    verifier: Arc<Verifier>,
    human: [u8; 32],
    /// What the daemon keeps of attended sessions beside the store.
    attended: Arc<Attended>,
    /// The slots of held waiters, apart from the connections'.
    waiters: Arc<Semaphore>,
    stop: watch::Sender<bool>,
}

/// The answer to a line: now, or once a waiter of a session is answered.
enum Reply {
    Now(Response, After),
    /// `session.wait`: answered when `answer` is, unless the client closes first.
    Held {
        id: u64,
        session: SessionId,
        waiter: u64,
        answer: waking::Answer,
    },
}

/// What happens to a connection after a response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    Continue,
    Close,
    StopDaemon,
}

/// What the daemon still holds when it stops serving: the writer's thread, which ends once the
/// runtime has dropped every connection, and the lock, released only after the writer has
/// closed the store, so that no second daemon opens it while this one is still writing.
#[derive(Debug)]
pub(crate) struct Draining {
    pub(crate) writer: JoinHandle<()>,
    pub(crate) lock: File,
    pub(crate) socket: std::path::PathBuf,
}

/// Serves until `daemon.stop` or a signal.
pub(crate) async fn serve(state: &StateDir, prepared: Prepared) -> Result<Draining, DaemonError> {
    let Prepared { lock, store, human } = prepared;
    let socket = state.socket();
    // Holding the lock, this daemon is the only one: a socket file left here is stale.
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)
        .map_err(DaemonError::io(format!("binding {}", socket.display())))?;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))
        .map_err(DaemonError::io(format!("protecting {}", socket.display())))?;

    let (writer, writer_thread) = Writer::start(store);
    let attended = Arc::new(Attended::new(state.attended_key()));
    let workers = Workers::new(writer.clone(), state.clone(), Arc::clone(&attended));
    let verifier = Verifier::new(
        writer.clone(),
        Arc::clone(&workers),
        Arc::clone(&attended),
        state.clone(),
    );
    // The runs a stopped daemon left queued; those it left running were recorded before.
    let queued = writer.run(|store| store.teams_with_queued_runs()).await;
    match queued {
        Some(Ok(teams)) => {
            for team in teams {
                verifier.kick(team);
            }
        }
        Some(Err(e)) => eprintln!("descant daemon: reading the queued verification runs: {e}"),
        None => {}
    }
    let (stop, mut stopped) = watch::channel(false);
    let shared = Arc::new(Shared {
        writer,
        workers: Arc::clone(&workers),
        verifier: Arc::clone(&verifier),
        human,
        attended,
        waiters: Arc::new(Semaphore::new(MAX_WAITERS)),
        stop,
    });
    let mut terminate =
        signal(SignalKind::terminate()).map_err(DaemonError::io("listening for SIGTERM"))?;
    let mut interrupt =
        signal(SignalKind::interrupt()).map_err(DaemonError::io("listening for SIGINT"))?;
    eprintln!(
        "descant daemon {} (protocol {PROTOCOL_VERSION}, pid {}) serving on {}",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        socket.display()
    );

    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut sessions_check = tokio::time::interval(SESSIONS_CHECK);
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => admit(stream, &slots, &shared),
                Err(e) => eprintln!("descant daemon: accepting a connection failed: {e}"),
            },
            _ = sessions_check.tick() => sweep_sessions(&shared),
            _ = stopped.changed() => break,
            _ = terminate.recv() => break,
            _ = interrupt.recv() => break,
        }
    }

    eprintln!("descant daemon: stopping");
    // No new call is served, then every worker is stopped while the store still takes writes.
    drop(listener);
    workers.stop_all().await;
    // A running run is killed and recorded while the store still takes writes.
    verifier.stop_all().await;
    // The socket file stays until the store is closed: `daemon stop` waits for it to go.
    drop(shared);
    drop(workers);
    Ok(Draining {
        socket,
        writer: writer_thread,
        lock,
    })
}

/// How often the processes of attended sessions are checked: a session whose process is gone
/// has ended.
const SESSIONS_CHECK: std::time::Duration = std::time::Duration::from_secs(1);

/// Ends, on the writer's thread, every attended session whose process is gone; the writer
/// keeps them in order with the calls.
fn sweep_sessions(shared: &Arc<Shared>) {
    let shared = Arc::clone(shared);
    tokio::spawn(async move {
        let attended = Arc::clone(&shared.attended);
        let swept = shared
            .writer
            .run(move |store| sessions::sweep_gone(store, &attended))
            .await;
        if let Some(Err(e)) = swept {
            eprintln!("descant daemon: checking attended sessions: {e}");
        }
    });
}

/// Serves a new connection in its own task, if a slot is free; otherwise closes it.
fn admit(stream: UnixStream, slots: &Arc<Semaphore>, shared: &Arc<Shared>) {
    let Ok(slot) = Arc::clone(slots).try_acquire_owned() else {
        eprintln!("descant daemon: {MAX_CONNECTIONS} connections open; refused one");
        return;
    };
    let shared = Arc::clone(shared);
    tokio::spawn(connection(stream, shared, slot));
}

/// Serves one connection until the client closes it or breaks the protocol.
async fn connection(stream: UnixStream, shared: Arc<Shared>, slot: OwnedSemaphorePermit) {
    let mut slot = Some(slot);
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);
    let mut greeted = false;
    // One deadline for the whole time before hello, however many lines come first.
    let hello_by = tokio::time::Instant::now() + HELLO_TIMEOUT;
    loop {
        let mut line = String::new();
        let mut limited = (&mut reader).take(MAX_LINE + 1);
        let reading = limited.read_line(&mut line);
        let read = if greeted {
            reading.await
        } else {
            match tokio::time::timeout_at(hello_by, reading).await {
                Ok(read) => read,
                Err(_) => return,
            }
        };
        let reply = match read {
            Ok(0) | Err(_) => return,
            Ok(_) if !line.ends_with('\n') => Reply::Now(
                Response::fault(None, rpc_error::INVALID_REQUEST, "request line too long"),
                After::Close,
            ),
            Ok(_) => answer(&line, &mut greeted, &shared).await,
        };
        // The waiter a wake was given to, should its answer not be written.
        let mut wake_given = None;
        let (response, after) = match reply {
            Reply::Now(response, after) => (response, after),
            Reply::Held {
                id,
                session,
                waiter,
                answer,
            } => {
                // Held in a waiter's slot, not a connection's.
                let Ok(_held) = Arc::clone(&shared.waiters).try_acquire_owned() else {
                    shared.attended.wakes.closed(session, waiter);
                    let none = Waited { wake: None };
                    let text = as_line(&Response::result(id, &none));
                    let _ =
                        tokio::time::timeout(WRITE_TIMEOUT, write.write_all(text.as_bytes())).await;
                    return;
                };
                drop(slot.take());
                // The waiter's call is held until it is answered; a client that closes it, or
                // says anything more, has no waiter any longer (FEAT-003 design, "Waking").
                let mut more = [0u8; 1];
                tokio::select! {
                    answered = answer => match answered {
                        Ok(wake) => {
                            if wake.is_some() {
                                wake_given = Some((session, waiter));
                            }
                            // A waiter makes one call: its connection ends with the answer.
                            (Response::result(id, &Waited { wake }), After::Close)
                        }
                        // The daemon is stopping: the waiter calls again.
                        Err(_) => return,
                    },
                    // A wake given in the meantime reached no one.
                    _ = reader.read(&mut more) => {
                        shared.attended.wakes.closed(session, waiter);
                        return;
                    }
                }
            }
        };
        let text = as_line(&response);
        let written = tokio::time::timeout(WRITE_TIMEOUT, write.write_all(text.as_bytes())).await;
        if after == After::StopDaemon {
            // The stop was decided; it does not wait on whether the caller read the answer.
            let _ = shared.stop.send(true);
        }
        let written = matches!(written, Ok(Ok(())));
        if !written && let Some((session, waiter)) = wake_given {
            // The waiter's call closed before its wake was written: it is not counted.
            shared.attended.wakes.lost(session, waiter);
        }
        if !written || after != After::Continue {
            return;
        }
    }
}

/// `response` as one line of the control channel.
fn as_line(response: &Response) -> String {
    let mut text = serde_json::to_string(response).expect("responses serialize");
    text.push('\n');
    text
}

/// The response to one line, and what happens to the connection after it.
async fn answer(line: &str, greeted: &mut bool, shared: &Shared) -> Reply {
    let value: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(e) => {
            return Reply::Now(
                Response::fault(None, rpc_error::PARSE, e.to_string()),
                After::Close,
            );
        }
    };
    let id = value.get("id").and_then(Value::as_u64);
    let request: Request = match serde_json::from_value(value) {
        Ok(request) => request,
        Err(e) => {
            let message = format!("not a request of protocol {PROTOCOL_VERSION}: {e}");
            return Reply::Now(
                Response::fault(id, rpc_error::INVALID_REQUEST, message),
                After::Continue,
            );
        }
    };
    let id = request.id;
    match (request.call, *greeted) {
        (Call::Hello(hello), false) => {
            if hello.protocol == PROTOCOL_VERSION {
                *greeted = true;
                let result = HelloResult {
                    protocol: PROTOCOL_VERSION,
                    daemon: env!("CARGO_PKG_VERSION").to_owned(),
                };
                Reply::Now(Response::result(id, &result), After::Continue)
            } else {
                let message = format!(
                    "this client speaks protocol {} and the daemon {PROTOCOL_VERSION}; use the \
                     same Descant version for both (restart the daemon after an upgrade)",
                    hello.protocol
                );
                Reply::Now(
                    Response::refused(Some(id), Refusal::VersionMismatch, message),
                    After::Close,
                )
            }
        }
        (Call::Hello(_), true) => {
            let message = "hello was already said on this connection";
            Reply::Now(
                Response::fault(Some(id), rpc_error::INVALID_REQUEST, message),
                After::Continue,
            )
        }
        (_, false) => {
            let message = "say hello first, with the protocol version";
            Reply::Now(
                Response::fault(Some(id), rpc_error::INVALID_REQUEST, message),
                After::Close,
            )
        }
        (call, true) => serve_call(id, call, shared).await,
    }
}

/// Each fault of `health` with the version of its agent installed, which may be the one whose
/// input changed.
/// The answer to `health`: the store's report, with the agents and, when an open team has work
/// rules, Git.
async fn health_answer(
    id: u64,
    mut health: descant_protocol::Health,
    work: bool,
    shared: &Shared,
) -> Response {
    health.agents = shared.workers.agent_health().await;
    name_versions(&mut health);
    if work {
        health.git = Some(git_health().await);
    }
    Response::result(id, &health)
}

/// The Git the daemon runs, for `health` when an open team has work rules: missing or too old,
/// each with its fix.
async fn git_health() -> descant_protocol::GitHealth {
    let checked = tokio::task::spawn_blocking(|| descant_repo::Git::default().check_version())
        .await
        .unwrap_or_else(|e| Err(descant_repo::Error::Io(std::io::Error::other(e))));
    git_health_of(checked)
}

fn git_health_of(
    checked: Result<descant_repo::Version, descant_repo::Error>,
) -> descant_protocol::GitHealth {
    use descant_protocol::{GitHealth, Problem};
    let min = descant_repo::MIN_VERSION;
    match checked {
        Ok(version) => GitHealth {
            version: Some(version.to_string()),
            problem: None,
        },
        Err(descant_repo::Error::TooOld { found }) => GitHealth {
            version: Some(found.to_string()),
            problem: Some(Problem {
                what: format!(
                    "Git {found} is too old for a team's work: Descant needs {min} or later"
                ),
                fix: format!(
                    "install Git {min} or later where the daemon's `PATH` finds it: every call \
                     of a team's work that reaches Git fails until then"
                ),
            }),
        },
        Err(e) => GitHealth {
            version: None,
            problem: Some(Problem {
                what: format!("Git cannot be run, and teams with work rules need it: {e}"),
                fix: format!(
                    "install Git {min} or later where the daemon's `PATH` finds it, or start the \
                     daemon from a shell whose `PATH` does (`descant daemon stop`, then \
                     `descant daemon start`)"
                ),
            }),
        },
    }
}

fn name_versions(health: &mut descant_protocol::Health) {
    for fault in &mut health.faults {
        fault.version = health
            .agents
            .iter()
            .find(|agent| agent.agent == fault.agent)
            .and_then(|agent| agent.version.clone());
    }
}

/// Serves a call after `hello`: decided on the writer's thread, so deciding and writing happen
/// in one place, one call at a time, and no other call changes the facts in between; a start or
/// stop of a worker is carried out after, by `workers`.
async fn serve_call(id: u64, call: Call, shared: &Shared) -> Reply {
    let human = shared.human;
    let attended = Arc::clone(&shared.attended);
    let stop = matches!(call, Call::DaemonStop(_));
    let workers = Arc::clone(&shared.workers);
    let Some((served, heard)) = shared
        .writer
        .run(move |store| {
            let served = calls::serve(store, &human, &attended, id, &call);
            // Which workers run, read in the same writer step as the store: a stop is written
            // before its worker is let go, so the two cannot disagree.
            let heard =
                matches!(served, Served::Status(..) | Served::View { .. }).then(|| workers.heard());
            (served, heard)
        })
        .await
    else {
        return Reply::Now(
            calls::internal(id, "the daemon is stopping"),
            After::Continue,
        );
    };
    let response = match served {
        Served::Answer(response) => response,
        Served::Wait {
            id,
            session,
            waiter,
            answer,
        } => {
            return Reply::Held {
                id,
                session,
                waiter,
                answer,
            };
        }
        Served::Health(id, health, work) => health_answer(id, health, work, shared).await,
        Served::Deliver(response, recipients) => {
            for recipient in recipients {
                shared.workers.deliver(recipient);
            }
            response
        }
        Served::Status(id, teams) => {
            let heard = heard.unwrap_or_default();
            Response::result(id, &status::status(teams, &heard))
        }
        Served::View { id, teams, mail } => {
            let heard = heard.unwrap_or_default();
            let teams = status::status(teams, &heard).teams;
            Response::result(id, &View { teams, mail })
        }
        Served::Close {
            id,
            team,
            workers,
            unacknowledged,
        } => {
            let count = workers.len();
            for worker in workers {
                shared.workers.stop(worker).await;
            }
            shared.verifier.close(team).await;
            remove_copies(team, shared).await;
            Response::result(
                id,
                &CloseResult {
                    workers: u64::try_from(count).unwrap_or(u64::MAX),
                    unacknowledged,
                },
            )
        }
        Served::Start { id, plan } => start_worker(id, plan, shared).await,
        Served::Stop { id, worker } => {
            shared.workers.stop(worker).await;
            Response::result(id, &StopResult {})
        }
        Served::Prepare(preparing) => prepare_copy(preparing, shared).await,
        Served::DispatchClosed { response, team } => {
            remove_copies(team, shared).await;
            response
        }
        Served::HandBack(handing) => hand_back_copy(handing, shared).await,
        Served::Verify { response, team } => {
            shared.verifier.kick(team);
            response
        }
    };
    let after = if stop && matches!(response.outcome, Outcome::Result(_)) {
        After::StopDaemon
    } else {
        After::Continue
    };
    Reply::Now(response, after)
}

/// Removes the copies of `team`, just closed, off the async threads, but for the copy of a
/// worker the store still records as running, as after a failed stop; a failure is the
/// daemon's to report, and the next start tries again.
async fn remove_copies(team: descant_domain::ids::TeamId, shared: &Shared) {
    let running = shared
        .writer
        .run(move |store| store.running_workers())
        .await;
    let kept: std::collections::HashSet<_> = match running {
        Some(Ok(workers)) => workers
            .into_iter()
            .filter(|w| w.team == team)
            .map(|w| w.id)
            .collect(),
        Some(Err(e)) => {
            eprintln!(
                "descant daemon: the copies of closed team {} are kept for the next start: \
                 the state database: {e}",
                team.get()
            );
            return;
        }
        None => return,
    };
    let copies = Arc::clone(&shared.workers.copies);
    let removed = tokio::task::spawn_blocking(move || copies.remove_team(team, &kept))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    if let Err(e) = removed {
        eprintln!(
            "descant daemon: removing the copies of closed team {}: {e}",
            team.get()
        );
    }
}

/// Starts a worker of `plan`, and answers with its id, or why it did not start.
async fn start_worker(id: u64, plan: crate::workers::StartPlan, shared: &Shared) -> Response {
    let isolation = plan.isolation.name().to_owned();
    match shared.workers.start(plan).await {
        Ok(started) => Response::result(
            id,
            &StartResult {
                participant: started.id.get(),
                isolation,
                warning: started.warning,
            },
        ),
        Err(e) => calls::internal(id, &format!("the worker did not start: {e}")),
    }
}

/// A writable handback (FEAT-004 design, "Handback and candidates"): its assignee's copy is
/// checked and its commit fetched in that copy's queue, off the async threads, then the
/// candidate is recorded, or the handback refused, on the writer's thread.
async fn hand_back_copy(handing: work::Handing, shared: &Shared) -> Response {
    let id = handing.id;
    let copies = Arc::clone(&shared.workers.copies);
    let copy = copies.of(handing.team(), handing.caller);
    let (caller, repository, branch, base, previous, named, refs) = (
        handing.caller,
        handing.repository.clone(),
        handing.branch.clone(),
        handing.base.clone(),
        handing.previous.clone(),
        handing.named.clone(),
        handing.refs.clone(),
    );
    let fetched = tokio::task::spawn_blocking(move || {
        copies.hand_back(
            caller,
            &repository,
            &copy,
            &branch,
            &base,
            previous.as_ref(),
            named.as_deref(),
            &refs,
        )
    })
    .await
    .unwrap_or_else(|e| Err(work::NotFetched::Fault(e.to_string())));
    let finished = shared
        .writer
        .run(move |store| work::finish_hand_back(store, &handing, fetched))
        .await;
    match finished {
        None => calls::internal(id, "the daemon is stopping"),
        Some(Err(e)) => calls::internal(id, &format!("the state database: {e}")),
        Some(Ok(Served::Deliver(response, recipients))) => {
            for recipient in recipients {
                shared.workers.deliver(recipient);
            }
            response
        }
        Some(Ok(Served::Answer(response))) => response,
        Some(Ok(_)) => unreachable!("a handback is answered, or answered and delivered"),
    }
}

/// Steps 2 and 3 of a writable dispatch whose lease is taken (FEAT-004 design, "Writers' copies
/// and leases"): its assignee's copy is prepared in that copy's queue, off the async threads,
/// then the dispatch is finished, or refused with the lease released, on the writer's thread.
async fn prepare_copy(preparing: work::Preparing, shared: &Shared) -> Response {
    let id = preparing.id;
    let copies = Arc::clone(&shared.workers.copies);
    let (to, repository, branch, base) = (
        preparing.to,
        preparing.repository.clone(),
        preparing.branch.clone(),
        preparing.base.clone(),
    );
    let copy = copies.of(preparing.team(), to);
    let prepared =
        tokio::task::spawn_blocking(move || copies.prepare(to, &repository, &copy, &branch, &base))
            .await
            .unwrap_or_else(|e| Err(WorkRefusal::CopyUnusable(e.to_string())));
    // A kill here leaves the lease preparing and the copy prepared: the next start releases
    // the lease, and the next dispatch resets the copy.
    crash_point("copy");
    let finished = shared
        .writer
        .run(move |store| work::finish_dispatch(store, &preparing, prepared))
        .await;
    match finished {
        None => calls::internal(id, "the daemon is stopping"),
        Some(Err(e)) => calls::internal(id, &format!("the state database: {e}")),
        Some(Ok(Served::Deliver(response, recipients))) => {
            for recipient in recipients {
                shared.workers.deliver(recipient);
            }
            response
        }
        Some(Ok(Served::Answer(response))) => response,
        Some(Ok(Served::DispatchClosed { response, team })) => {
            remove_copies(team, shared).await;
            response
        }
        Some(Ok(_)) => unreachable!("a dispatch is answered, or answered and delivered"),
    }
}
