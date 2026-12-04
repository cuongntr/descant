//! The control-channel client: connect, check the protocol version, call methods with a
//! credential. Used by the CLI, the view and `descant mcp`.
//!
//! It is synchronous on purpose: one request, one response, in order. A caller that needs it
//! inside async code runs it on a blocking thread.

use std::fmt;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use descant_protocol::{
    Authenticated, Call, Credential, DaemonStatus, Hello, HelloResult, JsonRpc, NoArgs, Outcome,
    PROTOCOL_VERSION, Refusal, Request, Response, SendArgs, SendResult, StateDir, Stopping,
};
use serde::de::DeserializeOwned;

/// How long a call may wait for its answer.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

/// A connection to the daemon, past `hello`.
#[derive(Debug)]
pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: u64,
    daemon: String,
}

/// Why a call failed.
#[derive(Debug)]
pub enum ClientError {
    /// The daemon refused, or, for [`Refusal::DaemonUnreachable`], is not there.
    Refused {
        /// The stable reason.
        refusal: Refusal,
        /// What went wrong and how to fix it.
        message: String,
    },
    /// The daemon could not serve the call: a JSON-RPC fault with its code.
    Fault {
        /// One of `descant_protocol::rpc_error`.
        code: i64,
        /// The daemon's words.
        message: String,
    },
    /// The state directory or its socket is open to other users, so whatever answers on the
    /// socket could be another user's program; the client sends nothing to it.
    Unsafe(String),
    /// The connection failed after it was made.
    Io(io::Error),
    /// The daemon answered something this client cannot read.
    Protocol(String),
}

impl ClientError {
    /// The stable reason, when the call was refused.
    #[must_use]
    pub fn refusal(&self) -> Option<Refusal> {
        match self {
            Self::Refused { refusal, .. } => Some(*refusal),
            Self::Fault { .. } | Self::Unsafe(_) | Self::Io(_) | Self::Protocol(_) => None,
        }
    }

    fn refused(refusal: Refusal, message: impl Into<String>) -> Self {
        Self::Refused {
            refusal,
            message: message.into(),
        }
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused { refusal, message } => write!(f, "{}: {message}", refusal.code()),
            Self::Fault { code, message } => {
                write!(f, "the daemon could not serve this ({code}): {message}")
            }
            Self::Unsafe(what) => write!(f, "refusing to talk to the daemon: {what}"),
            Self::Io(e) => write!(f, "connection to the daemon failed: {e}"),
            Self::Protocol(what) => write!(f, "unreadable answer from the daemon: {what}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<io::Error> for ClientError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Reads a credential file.
///
/// # Errors
///
/// [`Refusal::NotRegistered`] when the file cannot be read.
pub fn read_credential(path: &Path) -> Result<Credential, ClientError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Credential::new(&text)),
        Err(e) => Err(ClientError::refused(
            Refusal::NotRegistered,
            format!("cannot read the credential file {}: {e}", path.display()),
        )),
    }
}

impl Client {
    /// Connects to the daemon of `state` and says `hello`. `client` names the caller, such as
    /// `cli`.
    ///
    /// # Errors
    ///
    /// [`Refusal::DaemonUnreachable`] when no daemon answers; [`Refusal::VersionMismatch`] when
    /// it speaks another protocol version; [`ClientError::Unsafe`] when the state directory or
    /// the socket is open to other users.
    pub fn connect(state: &StateDir, client: &str) -> Result<Self, ClientError> {
        check_private(state)?;
        let socket = state.socket();
        let stream = UnixStream::connect(&socket).map_err(|e| unreachable(&socket, &e))?;
        stream.set_read_timeout(Some(ANSWER_TIMEOUT))?;
        let mut this = Self {
            reader: BufReader::new(stream.try_clone()?),
            writer: stream,
            next_id: 1,
            daemon: String::new(),
        };
        let hello = Hello {
            protocol: PROTOCOL_VERSION,
            client: format!("descant {} ({client})", env!("CARGO_PKG_VERSION")),
        };
        let answer: HelloResult = this.call(Call::Hello(hello))?;
        if answer.protocol != PROTOCOL_VERSION {
            return Err(ClientError::refused(
                Refusal::VersionMismatch,
                format!(
                    "the daemon speaks protocol {} and this client {PROTOCOL_VERSION}; use the \
                     same Descant version for both (restart the daemon after an upgrade)",
                    answer.protocol
                ),
            ));
        }
        this.daemon = answer.daemon;
        Ok(this)
    }

    /// The daemon's version, as it said in `hello`.
    #[must_use]
    pub fn daemon_version(&self) -> &str {
        &self.daemon
    }

    /// `daemon.status`.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn status(&mut self, credential: &Credential) -> Result<DaemonStatus, ClientError> {
        self.call(Call::DaemonStatus(authenticated(credential, NoArgs {})))
    }

    /// `daemon.stop`.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn stop(&mut self, credential: &Credential) -> Result<Stopping, ClientError> {
        self.call(Call::DaemonStop(authenticated(credential, NoArgs {})))
    }

    /// `send`.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn send(
        &mut self,
        credential: &Credential,
        args: SendArgs,
    ) -> Result<SendResult, ClientError> {
        self.call(Call::Send(authenticated(credential, args)))
    }

    /// Sends one request and reads its response.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn call<T: DeserializeOwned>(&mut self, call: Call) -> Result<T, ClientError> {
        let id = self.next_id;
        self.next_id += 1;
        let mut line = serde_json::to_string(&Request {
            jsonrpc: JsonRpc::V2,
            id,
            call,
        })
        .map_err(|e| ClientError::Protocol(e.to_string()))?;
        line.push('\n');
        self.writer.write_all(line.as_bytes())?;

        let mut answer = String::new();
        if self.reader.read_line(&mut answer)? == 0 {
            return Err(ClientError::Protocol(
                "the daemon closed the connection".into(),
            ));
        }
        let response: Response =
            serde_json::from_str(&answer).map_err(|e| ClientError::Protocol(e.to_string()))?;
        if response.id.is_some_and(|got| got != id) {
            return Err(ClientError::Protocol(format!(
                "answer to request {:?}",
                response.id
            )));
        }
        match response.outcome {
            Outcome::Result(value) => {
                serde_json::from_value(value).map_err(|e| ClientError::Protocol(e.to_string()))
            }
            Outcome::Error(error) => Err(match error.data {
                Some(data) => ClientError::refused(data.refusal, error.message),
                None => ClientError::Fault {
                    code: error.code,
                    message: error.message,
                },
            }),
        }
    }
}

/// Checks that only the user can have put anything in the state directory: it is a real
/// directory and, like the socket, open to no other user. A missing one passes; `connect`
/// then reports the daemon unreachable.
///
/// # Errors
///
/// [`ClientError::Unsafe`] naming the path and the fix.
pub fn check_private(state: &StateDir) -> Result<(), ClientError> {
    for (path, want_dir) in [(state.root(), true), (state.socket().as_path(), false)] {
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return Ok(());
        };
        let mode = meta.permissions().mode() & 0o777;
        let kind_ok = if want_dir {
            meta.file_type().is_dir()
        } else {
            meta.file_type().is_socket()
        };
        if !kind_ok || mode & 0o077 != 0 {
            return Err(ClientError::Unsafe(format!(
                "{} is not a private {} (mode {mode:o}); run `chmod go-rwx {}` if it is yours",
                path.display(),
                if want_dir { "directory" } else { "socket" },
                path.display()
            )));
        }
    }
    Ok(())
}

fn authenticated<T>(credential: &Credential, args: T) -> Authenticated<T> {
    Authenticated {
        credential: credential.clone(),
        args,
    }
}

fn unreachable(socket: &Path, e: &io::Error) -> ClientError {
    ClientError::refused(
        Refusal::DaemonUnreachable,
        format!(
            "the Descant daemon is not running ({}: {e}); start it with `descant daemon start`",
            socket.display()
        ),
    )
}
