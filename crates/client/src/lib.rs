//! The control-channel client: connect, check the protocol version, call methods with a
//! credential. Used by the CLI, the view and `descant mcp`.
//!
//! It is synchronous on purpose: one request, one response, in order. A caller that needs it
//! inside async code runs it on a blocking thread.

use std::fmt;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use descant_protocol::{
    AbandonArgs, AssignmentCreated, AssignmentText, Assignments, AssignmentsArgs, Authenticated,
    Call, CloseArgs, CloseResult, CreateAssignmentArgs, Credential, DaemonStatus, DecideArgs,
    DispatchArgs, Dispatched, FoundArgs, FoundResult, Health, Hello, HelloResult, Inbox, JsonRpc,
    MustExist, NoArgs, Outcome, PROTOCOL_VERSION, ReclaimArgs, Refusal, Request, Response,
    RetryResult, SendArgs, SendResult, StartArgs, StartResult, StateDir, Status, StopArgs,
    StopResult, Stopping, Transitioned, UnsafeState, VerificationLogArgs, VerificationQueued,
    VerificationRun, VerifyArgs, View, ViewArgs,
};
use serde::de::DeserializeOwned;

mod prompts;

pub use prompts::read_prompt_files;

/// How long a call may wait for its answer.
/// How long a call waits for the daemon's answer, unless the client says otherwise.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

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
        Self::connect_within(state, client, ANSWER_TIMEOUT)
    }

    /// [`Client::connect`], with every answer, `hello`'s included, due within `wait`: the
    /// hooks of attended sessions take a daemon that does not answer within a second as absent.
    ///
    /// # Errors
    ///
    /// As [`Client::connect`].
    pub fn connect_within(
        state: &StateDir,
        client: &str,
        wait: Duration,
    ) -> Result<Self, ClientError> {
        let socket = state.socket();
        // The socket must exist and pass, in the same lookup as the rest of the path: nothing
        // missing at the check can appear in its place afterwards.
        match state.check_private(MustExist::Socket) {
            Ok(()) => {}
            Err(UnsafeState::Missing(path)) => {
                let e = io::Error::new(io::ErrorKind::NotFound, "no such file or directory");
                return Err(unreachable(&path, &e));
            }
            Err(e @ UnsafeState::Unsafe(_)) => return Err(ClientError::Unsafe(e.to_string())),
        }
        let stream = UnixStream::connect(&socket).map_err(|e| unreachable(&socket, &e))?;
        stream.set_read_timeout(Some(wait))?;
        stream.set_write_timeout(Some(wait))?;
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
        // A daemon that took the connection but does not answer `hello` is not reached: nothing
        // was asked of it yet.
        let answer: HelloResult = this.call(Call::Hello(hello)).map_err(|e| match e {
            ClientError::Io(e) => ClientError::refused(
                Refusal::DaemonUnreachable,
                format!(
                    "the Descant daemon did not answer ({e}); if it stopped, start it with \
                     `descant daemon start`"
                ),
            ),
            other => other,
        })?;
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

    /// Every answer from now on due within `wait`: a client that connected within a short
    /// time gives the daemon longer for the calls it makes.
    ///
    /// # Errors
    ///
    /// When the connection's timeouts cannot be set.
    pub fn answers_within(&mut self, wait: Duration) -> Result<(), ClientError> {
        self.writer.set_read_timeout(Some(wait))?;
        self.writer.set_write_timeout(Some(wait))?;
        Ok(())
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
    pub fn daemon_status(&mut self, credential: &Credential) -> Result<DaemonStatus, ClientError> {
        self.call(Call::DaemonStatus(authenticated(credential, NoArgs {})))
    }

    /// `status`: each team's participants, open mail, latest refusals and waiting view.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn status(&mut self, credential: &Credential) -> Result<Status, ClientError> {
        self.call(Call::Status(authenticated(credential, NoArgs {})))
    }

    /// `view`: what `status` gives, with each open team's latest mail in every state; or, with
    /// a team and a mail id in `args`, that team's page of mail before it.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn view(&mut self, credential: &Credential, args: ViewArgs) -> Result<View, ClientError> {
        self.call(Call::View(authenticated(credential, args)))
    }

    /// `team.close`.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn close(
        &mut self,
        credential: &Credential,
        team: &str,
    ) -> Result<CloseResult, ClientError> {
        let args = CloseArgs {
            team: team.to_owned(),
        };
        self.call(Call::TeamClose(authenticated(credential, args)))
    }

    /// `health`.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn health(&mut self, credential: &Credential) -> Result<Health, ClientError> {
        self.call(Call::Health(authenticated(credential, NoArgs {})))
    }

    /// `inbox`: the Human's mail, which stays pending.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn inbox(&mut self, credential: &Credential) -> Result<Inbox, ClientError> {
        self.call(Call::Inbox(authenticated(credential, NoArgs {})))
    }

    /// `daemon.stop`.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn stop(&mut self, credential: &Credential) -> Result<Stopping, ClientError> {
        self.call(Call::DaemonStop(authenticated(credential, NoArgs {})))
    }

    /// `team.found`.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn found(
        &mut self,
        credential: &Credential,
        args: FoundArgs,
    ) -> Result<FoundResult, ClientError> {
        self.call(Call::TeamFound(authenticated(credential, args)))
    }

    /// `start`.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn start(
        &mut self,
        credential: &Credential,
        args: StartArgs,
    ) -> Result<StartResult, ClientError> {
        self.call(Call::Start(authenticated(credential, args)))
    }

    /// `stop`: stops a worker.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn stop_worker(
        &mut self,
        credential: &Credential,
        args: StopArgs,
    ) -> Result<StopResult, ClientError> {
        self.call(Call::Stop(authenticated(credential, args)))
    }

    /// `retry`: ends a held worker's hold, and offers its mail again (CHG-001).
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn retry_worker(
        &mut self,
        credential: &Credential,
        args: StopArgs,
    ) -> Result<RetryResult, ClientError> {
        self.call(Call::Retry(authenticated(credential, args)))
    }

    /// `create_assignment` (FEAT-004).
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn create_assignment(
        &mut self,
        credential: &Credential,
        args: CreateAssignmentArgs,
    ) -> Result<AssignmentCreated, ClientError> {
        self.call(Call::CreateAssignment(authenticated(credential, args)))
    }

    /// `dispatch` (FEAT-004).
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn dispatch(
        &mut self,
        credential: &Credential,
        args: DispatchArgs,
    ) -> Result<Dispatched, ClientError> {
        self.call(Call::Dispatch(authenticated(credential, args)))
    }

    /// `assignments` (FEAT-004).
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn assignments(
        &mut self,
        credential: &Credential,
        args: AssignmentsArgs,
    ) -> Result<Assignments, ClientError> {
        self.call(Call::Assignments(authenticated(credential, args)))
    }

    /// `answer` (FEAT-004).
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn answer(
        &mut self,
        credential: &Credential,
        args: AssignmentText,
    ) -> Result<Transitioned, ClientError> {
        self.call(Call::Answer(authenticated(credential, args)))
    }

    /// `decide` (FEAT-004).
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn decide(
        &mut self,
        credential: &Credential,
        args: DecideArgs,
    ) -> Result<Transitioned, ClientError> {
        self.call(Call::Decide(authenticated(credential, args)))
    }

    /// `verify` (FEAT-004).
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn verify(
        &mut self,
        credential: &Credential,
        args: VerifyArgs,
    ) -> Result<VerificationQueued, ClientError> {
        self.call(Call::Verify(authenticated(credential, args)))
    }

    /// `verification.log` (FEAT-004): the Human only.
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn verification_log(
        &mut self,
        credential: &Credential,
        run: u64,
    ) -> Result<VerificationRun, ClientError> {
        self.call(Call::VerificationLog(authenticated(
            credential,
            VerificationLogArgs { run },
        )))
    }

    /// `abandon` (FEAT-004).
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn abandon(
        &mut self,
        credential: &Credential,
        args: AbandonArgs,
    ) -> Result<Transitioned, ClientError> {
        self.call(Call::Abandon(authenticated(credential, args)))
    }

    /// `reclaim` (FEAT-004).
    ///
    /// # Errors
    ///
    /// [`ClientError`] as the daemon refuses or the connection fails.
    pub fn reclaim(
        &mut self,
        credential: &Credential,
        args: ReclaimArgs,
    ) -> Result<Transitioned, ClientError> {
        self.call(Call::Reclaim(authenticated(credential, args)))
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
            // A daemon killed while serving the call: the connection failed, as a reset would.
            return Err(ClientError::Io(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the daemon closed the connection before answering",
            )));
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

fn authenticated<T>(credential: &Credential, args: T) -> Authenticated<T> {
    Authenticated {
        credential: Some(credential.clone()),
        session: None,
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
