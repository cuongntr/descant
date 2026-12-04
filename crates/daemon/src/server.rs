//! The control channel: one task per connection, one JSON-RPC request per line.
//!
//! A connection must open with `hello` and the same [`PROTOCOL_VERSION`]; every later call is
//! answered only once its credential is resolved. Each method is served in one exhaustive
//! `match`, so a method cannot be added to the protocol without deciding how it is served.

use std::fs::File;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use descant_protocol::{
    Authenticated, Call, DaemonStatus, HelloResult, PROTOCOL_VERSION, Refusal, Request, Response,
    StateDir, Stopping, TeamSummary, rpc_error,
};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{Semaphore, watch};

use crate::state::Prepared;
use crate::writer::Writer;
use crate::{DaemonError, credential};

/// The longest request line the daemon reads; a longer one closes the connection.
const MAX_LINE: u64 = 1024 * 1024;

/// The most connections served at once. Only the user can connect (the socket is 0600 in a
/// 0700 directory); the bound keeps a runaway client of theirs from exhausting descriptors.
const MAX_CONNECTIONS: usize = 128;

/// How long a new connection may take to say `hello`; a connection that says nothing gives
/// its slot back.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a response may wait for a client that does not read.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// What every connection shares.
#[derive(Debug)]
struct Shared {
    writer: Writer,
    human: [u8; 32],
    stop: watch::Sender<bool>,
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
    let (stop, mut stopped) = watch::channel(false);
    let shared = Arc::new(Shared {
        writer,
        human,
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
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => admit(stream, &slots, &shared),
                Err(e) => eprintln!("descant daemon: accepting a connection failed: {e}"),
            },
            _ = stopped.changed() => break,
            _ = terminate.recv() => break,
            _ = interrupt.recv() => break,
        }
    }

    eprintln!("descant daemon: stopping");
    // The socket file stays until the store is closed: `daemon stop` waits for it to go.
    drop(listener);
    drop(shared);
    Ok(Draining {
        socket,
        writer: writer_thread,
        lock,
    })
}

/// Serves a new connection in its own task, if a slot is free; otherwise closes it.
fn admit(stream: UnixStream, slots: &Arc<Semaphore>, shared: &Arc<Shared>) {
    let Ok(slot) = Arc::clone(slots).try_acquire_owned() else {
        eprintln!("descant daemon: {MAX_CONNECTIONS} connections open; refused one");
        return;
    };
    let shared = Arc::clone(shared);
    tokio::spawn(async move {
        connection(stream, shared).await;
        drop(slot);
    });
}

/// Serves one connection until the client closes it or breaks the protocol.
async fn connection(stream: UnixStream, shared: Arc<Shared>) {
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
        let (response, after) = match read {
            Ok(0) | Err(_) => return,
            Ok(_) if !line.ends_with('\n') => (
                Response::fault(None, rpc_error::INVALID_REQUEST, "request line too long"),
                After::Close,
            ),
            Ok(_) => answer(&line, &mut greeted, &shared).await,
        };
        let mut text = serde_json::to_string(&response).expect("responses serialize");
        text.push('\n');
        let written = tokio::time::timeout(WRITE_TIMEOUT, write.write_all(text.as_bytes())).await;
        if after == After::StopDaemon {
            // The stop was decided; it does not wait on whether the caller read the answer.
            let _ = shared.stop.send(true);
        }
        if !matches!(written, Ok(Ok(()))) || after != After::Continue {
            return;
        }
    }
}

/// The response to one line, and what happens to the connection after it.
async fn answer(line: &str, greeted: &mut bool, shared: &Shared) -> (Response, After) {
    let value: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(e) => {
            return (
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
            return (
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
                (Response::result(id, &result), After::Continue)
            } else {
                let message = format!(
                    "this client speaks protocol {} and the daemon {PROTOCOL_VERSION}; use the \
                     same Descant version for both (restart the daemon after an upgrade)",
                    hello.protocol
                );
                (
                    Response::refused(Some(id), Refusal::VersionMismatch, message),
                    After::Close,
                )
            }
        }
        (Call::Hello(_), true) => {
            let message = "hello was already said on this connection";
            (
                Response::fault(Some(id), rpc_error::INVALID_REQUEST, message),
                After::Continue,
            )
        }
        (_, false) => {
            let message = "say hello first, with the protocol version";
            (
                Response::fault(Some(id), rpc_error::INVALID_REQUEST, message),
                After::Close,
            )
        }
        (call, true) => serve_call(id, call, shared).await,
    }
}

/// Serves a call after `hello`. The exhaustive match is where each method's authorization is
/// decided (proposed invariant 3).
async fn serve_call(id: u64, call: Call, shared: &Shared) -> (Response, After) {
    let response = match call {
        Call::Hello(_) => unreachable!("hello is answered before calls are served"),
        Call::DaemonStatus(Authenticated { credential, .. }) => {
            if !credential::matches(&credential, &shared.human) {
                return (not_registered(id), After::Continue);
            }
            let teams = shared.writer.run(|store| store.teams()).await;
            match teams {
                Some(Ok(teams)) => Response::result(
                    id,
                    &DaemonStatus {
                        pid: std::process::id(),
                        daemon: env!("CARGO_PKG_VERSION").to_owned(),
                        protocol: PROTOCOL_VERSION,
                        teams: teams
                            .into_iter()
                            .map(|t| TeamSummary {
                                name: t.name,
                                score: t.score,
                            })
                            .collect(),
                    },
                ),
                Some(Err(e)) => internal(id, &format!("the state database: {e}")),
                None => internal(id, "the daemon is stopping"),
            }
        }
        Call::DaemonStop(Authenticated { credential, .. }) => {
            if credential::matches(&credential, &shared.human) {
                return (Response::result(id, &Stopping {}), After::StopDaemon);
            }
            not_registered(id)
        }
        Call::Send(_) => Response::fault(
            Some(id),
            rpc_error::METHOD_NOT_FOUND,
            "this daemon does not serve send yet",
        ),
    };
    (response, After::Continue)
}

fn not_registered(id: u64) -> Response {
    Response::refused(
        Some(id),
        Refusal::NotRegistered,
        "the credential belongs to no participant",
    )
}

fn internal(id: u64, message: &str) -> Response {
    eprintln!("descant daemon: {message}");
    Response::fault(Some(id), rpc_error::INTERNAL, message)
}
