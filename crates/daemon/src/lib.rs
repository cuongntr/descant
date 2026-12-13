//! The async shell: socket server, writer task and delivery scheduler.
//!
//! [`run`] is `descant daemon run`: it takes the user's state directory, keeps one daemon per
//! user with a lock, opens the store, makes sure the Human has a credential, and serves the
//! control channel on the socket until `daemon.stop` or a signal.

mod agent;
mod calls;
mod config;
mod copies;
mod credential;
mod delivery;
mod server;
mod sessions;
mod state;
mod status;
mod verification;
mod waking;
mod work;
mod workers;
mod writer;

use std::fmt;
use std::io;
use std::path::PathBuf;

use descant_protocol::StateDir;
use descant_store::StoreError;

/// Why the daemon would not start, or stopped.
#[derive(Debug)]
pub enum DaemonError {
    /// A file or directory of the state directory is open to other users.
    WiderPermissions {
        /// The file or directory.
        path: PathBuf,
        /// Its permission bits.
        mode: u32,
    },
    /// The state directory or a directory above it could be changed by another user.
    Unsafe(String),
    /// Another daemon of this user holds the lock.
    AlreadyRunning,
    /// The store refused to open or failed.
    Store(StoreError),
    /// A file operation failed.
    Io {
        /// What the daemon was doing.
        doing: String,
        /// Why it failed.
        source: io::Error,
    },
}

impl DaemonError {
    pub(crate) fn io(doing: impl Into<String>) -> impl FnOnce(io::Error) -> Self {
        let doing = doing.into();
        move |source| Self::Io { doing, source }
    }
}

impl fmt::Display for DaemonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WiderPermissions { path, mode } => write!(
                f,
                "{} is open to other users (mode {mode:o}); Descant keeps its state private: \
                 run `chmod go-rwx {}` and start again",
                path.display(),
                path.display()
            ),
            Self::Unsafe(what) => write!(f, "refusing to start: {what}"),
            Self::AlreadyRunning => f.write_str(
                "a Descant daemon is already running for this user; stop it with \
                 `descant daemon stop`",
            ),
            Self::Store(e) => write!(f, "the state database: {e}"),
            Self::Io { doing, source } => write!(f, "{doing}: {source}"),
        }
    }
}

impl std::error::Error for DaemonError {}

impl From<StoreError> for DaemonError {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}

/// Ends the daemon at once, as a kill would, right after `step` of delivery when a test asks
/// for it with `DESCANT_CRASH_AFTER=<step>`; only in a build with the `test-hooks` feature.
pub(crate) fn crash_point(step: &str) {
    #[cfg(feature = "test-hooks")]
    if std::env::var("DESCANT_CRASH_AFTER").is_ok_and(|at| at == step) {
        eprintln!("descant daemon: crashing after {step}, as the test asked");
        std::process::abort();
    }
    #[cfg(not(feature = "test-hooks"))]
    let _ = step;
}

/// How long a test lets `claude --version` take, with `DESCANT_TEST_VERSION_WAIT_MS`; only in a
/// build with the `test-hooks` feature.
pub(crate) fn test_version_wait() -> Option<std::time::Duration> {
    #[cfg(feature = "test-hooks")]
    return std::env::var("DESCANT_TEST_VERSION_WAIT_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map(std::time::Duration::from_millis);
    #[cfg(not(feature = "test-hooks"))]
    None
}

/// How long counts as one second when the waiting view measures a worker's silence: shorter in
/// a test that sets `DESCANT_TEST_SECOND_MS`, only in a build with the `test-hooks` feature, so
/// a silent turn shows without waiting 45 seconds.
pub(crate) fn quiet_second() -> std::time::Duration {
    #[cfg(feature = "test-hooks")]
    if let Some(ms) = std::env::var("DESCANT_TEST_SECOND_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
    {
        return std::time::Duration::from_millis(ms);
    }
    std::time::Duration::from_secs(1)
}

/// How long counts as one minute of a verification run's timeout: shorter in a test that sets
/// `DESCANT_TEST_MINUTE_MS`, only in a build with the `test-hooks` feature, so a run is killed
/// at its timeout without waiting minutes.
pub(crate) fn verification_minute() -> std::time::Duration {
    #[cfg(feature = "test-hooks")]
    if let Some(ms) = std::env::var("DESCANT_TEST_MINUTE_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
    {
        return std::time::Duration::from_millis(ms);
    }
    std::time::Duration::from_secs(60)
}

/// A version of Claude Code a test lists as breaking with `DESCANT_TEST_BREAKING=<version>`,
/// since the shipped list may hold none; only in a build with the `test-hooks` feature.
pub(crate) fn test_breaking() -> Option<String> {
    #[cfg(feature = "test-hooks")]
    return std::env::var("DESCANT_TEST_BREAKING").ok();
    #[cfg(not(feature = "test-hooks"))]
    None
}

/// The `descant` binary a test names with `DESCANT_TEST_DESCANT`, for workers' MCP servers;
/// only in a build with the `test-hooks` feature.
pub(crate) fn test_descant() -> Option<std::path::PathBuf> {
    #[cfg(feature = "test-hooks")]
    return std::env::var_os("DESCANT_TEST_DESCANT").map(std::path::PathBuf::from);
    #[cfg(not(feature = "test-hooks"))]
    None
}

/// The shipped migrations and one more, read from the file a test names with
/// `DESCANT_TEST_MIGRATION`, standing for a later release's (AC-017); only in a build with the
/// `test-hooks` feature.
pub(crate) fn test_schema() -> Option<descant_store::Schema> {
    #[cfg(feature = "test-hooks")]
    return std::env::var_os("DESCANT_TEST_MIGRATION").map(|file| {
        let sql = std::fs::read_to_string(&file).expect("the test's migration file");
        descant_store::Schema::with_test_migration(sql)
    });
    #[cfg(not(feature = "test-hooks"))]
    None
}

/// Waits, after the notice and before the migrations, until the file a test names with
/// `DESCANT_TEST_HOLD_MIGRATION` exists, so that the test can look at the database while the
/// notice is shown; only in a build with the `test-hooks` feature.
pub(crate) fn test_hold_migration() {
    #[cfg(feature = "test-hooks")]
    if let Some(file) = std::env::var_os("DESCANT_TEST_HOLD_MIGRATION") {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !std::path::Path::new(&file).exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

/// Waits, at the start of a dispatch's preparation of a copy, until the file a test names with
/// `DESCANT_TEST_HOLD_PREPARE` exists, so that the test can act meanwhile; only in a build with
/// the `test-hooks` feature.
pub(crate) fn test_hold_prepare() {
    #[cfg(feature = "test-hooks")]
    if let Some(file) = std::env::var_os("DESCANT_TEST_HOLD_PREPARE") {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !std::path::Path::new(&file).exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

/// The pids of the Human's processes running `program`, found as the daemon finds its workers'
/// processes: `descant setup` warns while the agent it changes runs.
///
/// # Errors
///
/// When the system cannot be asked.
pub fn processes_running(program: &str) -> std::io::Result<Vec<u32>> {
    descant_supervisor::running(program)
}

/// The downgrade notice the daemon of `state` would give as it starts, read without changing
/// anything: none when its database is new or current. `descant daemon start` shows it before
/// it starts the daemon, which backs the database up, gives the notice again with where the
/// copy is, and only then migrates.
///
/// # Errors
///
/// [`DaemonError::Store`] when the database cannot be read, or is newer than this binary.
pub fn upgrade_notice(state: &StateDir) -> Result<Option<String>, DaemonError> {
    state::pending_notice(state)
}

/// Runs the daemon in the calling thread until it is stopped.
///
/// # Errors
///
/// [`DaemonError`] when it cannot start, before it serves anything.
pub fn run(state: &StateDir) -> Result<(), DaemonError> {
    let prepared = state::prepare(state)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(DaemonError::io("starting the async runtime"))?;
    let draining = runtime.block_on(server::serve(state, prepared))?;
    // Dropping the runtime drops every connection and with them the writer's last handles;
    // joining it closes the store. Only then is the lock let go.
    drop(runtime);
    let _ = draining.writer.join();
    // Then the socket file, which tells `daemon stop` the daemon is done, and last the lock;
    // removing the socket after the lock could remove a new daemon's socket.
    let _ = std::fs::remove_file(&draining.socket);
    drop(draining.lock);
    Ok(())
}
