//! The coding agent a worker runs, as the daemon finds it on its `PATH`: its version and how
//! that stands with this Descant (REQ-041). It is looked at before each worker starts, so a
//! version installed meanwhile counts, and for `health`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use descant_agents::{Agent, Standing, claude_code};
use descant_protocol::{AgentHealth, AgentStanding, Problem};
use tokio::process::Command;

/// How long `claude --version` may take.
const VERSION_WAIT: Duration = Duration::from_secs(10);

/// Whether this daemon runs workers of `agent`: Codex is mapped (FEAT-002/WP-012) but its
/// workers come with WP-022, so a role set to it is refused rather than run as another agent.
pub(crate) fn runs(agent: Agent) -> Result<(), String> {
    match agent {
        Agent::ClaudeCode => Ok(()),
        Agent::Codex => Err(format!(
            "the Human's config.toml sets this role to `{agent}`, whose workers this Descant \
             does not run yet; set the role's `agent` to `claude-code`"
        )),
    }
}

/// What the daemon found of Claude Code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    /// Nothing called `claude` on the daemon's `PATH`.
    Missing,
    /// It is there, but its version could not be read: why.
    Unreadable(String),
    /// The file a worker runs, its version, and how that stands.
    Version {
        program: PathBuf,
        version: String,
        standing: Standing,
    },
}

/// The `claude` the daemon's `PATH` names, as an absolute path, so the version asked for is the
/// version of the file the worker runs, whatever directory the worker runs in. A relative entry
/// of `PATH` counts from the daemon's own directory.
fn locate() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let here = std::env::current_dir().ok()?;
    std::env::split_paths(&path)
        .map(|dir| here.join(dir).join(claude_code::PROGRAM))
        .find(|file| runnable(file))
}

/// Whether the daemon may run `file`, as the system decides it, not by its mode bits alone: a
/// file whose execute bits are another user's is passed over, as a shell's search does.
fn runnable(file: &Path) -> bool {
    std::fs::metadata(file).is_ok_and(|m| m.is_file())
        && rustix::fs::access(file, rustix::fs::Access::EXEC_OK).is_ok()
}

/// A command for `program` with none of the variables of a Claude Code session the daemon may
/// have been started from.
pub(crate) fn command(program: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    for variable in claude_code::SESSION_VARIABLES {
        command.env_remove(variable);
    }
    command
}

/// Finds `claude` on the daemon's `PATH` and asks it for its version, within [`VERSION_WAIT`].
/// It runs in a process group of its own, killed whole if it does not end in time.
pub(crate) async fn find() -> Found {
    let Some(program) = locate() else {
        return Found::Missing;
    };
    let asked = format!("`{} {}`", program.display(), claude_code::VERSION_ARG);
    let mut command = Command::from(command(&program));
    command
        .arg(claude_code::VERSION_ARG)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return Found::Unreadable(format!("{asked} could not run: {e}")),
    };
    let printed = match probe(&mut child).await {
        Ok(printed) => printed,
        Err(why) => return Found::Unreadable(format!("{asked} {why}")),
    };
    let Some(version) = claude_code::read_version(&printed) else {
        return Found::Unreadable(format!("{asked} printed no version"));
    };
    let test = crate::test_breaking();
    let mut breaking: Vec<(&str, &'static str)> = claude_code::BREAKING.to_vec();
    if let Some(listed) = &test {
        breaking.push((listed, "a test lists it as breaking"));
    }
    let standing = claude_code::standing(&version, &breaking);
    Found::Version {
        program,
        version,
        standing,
    }
}

/// What the version's process printed, once its output closed and it exited successfully, all
/// within [`version_wait`]; or why not. It is reaped only once it is done with: until then its
/// id stays its own, and so does its process group's, which is killed whole if it is not done
/// in time, whatever of it still runs.
async fn probe(child: &mut tokio::process::Child) -> Result<String, String> {
    let deadline = tokio::time::Instant::now() + version_wait();
    let mut stdout = child.stdout.take().ok_or("has no output")?;
    let mut printed = Vec::new();
    let read = tokio::io::AsyncReadExt::read_to_end(&mut stdout, &mut printed);
    let read = tokio::time::timeout_at(deadline, read).await;
    let status = match read {
        Ok(Ok(_)) => tokio::time::timeout_at(deadline, child.wait()).await.ok(),
        Ok(Err(e)) => return Err(format!("could not be read: {e}")),
        Err(_) => None,
    };
    match status {
        Some(Ok(status)) if status.success() => Ok(String::from_utf8_lossy(&printed).into_owned()),
        Some(Ok(status)) => Err(format!("failed: {status}")),
        Some(Err(e)) => Err(format!("failed: {e}")),
        None => {
            // Not reaped: the group's id cannot name another group yet.
            if let Some(pgid) = child
                .id()
                .and_then(|id| i32::try_from(id).ok())
                .and_then(rustix::process::Pid::from_raw)
            {
                let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
            }
            // The leader too, should the group be gone, before it is reaped.
            let _ = child.start_kill();
            let _ = child.wait().await;
            Err(format!("did not end within {:?}", version_wait()))
        }
    }
}

/// [`VERSION_WAIT`], or a shorter wait a test sets.
fn version_wait() -> Duration {
    crate::test_version_wait().unwrap_or(VERSION_WAIT)
}

/// What to do about a version that breaks Descant.
fn install_tested() -> String {
    format!(
        "install a version of Claude Code this Descant was tested with ({}), on the PATH the \
         daemon was started with, then start the workers again",
        claude_code::TESTED.join(", ")
    )
}

impl Found {
    /// Whether a worker may start: the file it runs, and the warning its start gives; why
    /// not, when it may not.
    pub(crate) fn admits(self) -> Result<(PathBuf, Option<String>), String> {
        match self {
            Self::Version {
                program,
                standing: Standing::Tested,
                ..
            } => Ok((program, None)),
            Self::Version {
                program,
                version,
                standing: Standing::Untested,
            } => Ok((
                program,
                Some(format!(
                    "Claude Code {version} is untested with this Descant, which was tested \
                     with {}",
                    claude_code::TESTED.join(", ")
                )),
            )),
            Self::Version {
                version,
                standing: Standing::Breaking(reason),
                ..
            } => Err(format!(
                "Claude Code {version} is known to break Descant: {reason}; {}",
                install_tested()
            )),
            Self::Missing => Err("`claude` is not on the daemon's PATH".to_owned()),
            Self::Unreadable(why) => Err(why),
        }
    }

    /// Claude Code's row of `health`. `sub_agents` says what a worker listed of the sub-agent
    /// tools it must not have, if the last one to start a session did.
    pub(crate) fn health(self, sub_agents: Option<String>) -> AgentHealth {
        let (version, standing, problem) = match self {
            // Not installed is not wrong: the Human may use another agent.
            Self::Missing => (None, None, None),
            Self::Unreadable(why) => (
                None,
                None,
                Some(Problem {
                    what: why,
                    fix: "make `claude` on the daemon's PATH Claude Code; the daemon keeps the \
                          PATH of the shell it was started from, so restart it from one where \
                          `claude --version` works"
                        .to_owned(),
                }),
            ),
            Self::Version {
                version, standing, ..
            } => {
                let problem = match standing {
                    Standing::Breaking(reason) => Some(Problem {
                        what: format!("version {version} is known to break Descant: {reason}"),
                        fix: install_tested(),
                    }),
                    Standing::Tested | Standing::Untested => None,
                };
                let standing = match standing {
                    Standing::Tested => AgentStanding::Tested,
                    Standing::Untested => AgentStanding::Untested,
                    Standing::Breaking(_) => AgentStanding::Breaking,
                };
                (Some(version), Some(standing), problem)
            }
        };
        let problem = match sub_agents {
            Some(what) => Some(Problem {
                what,
                fix: format!(
                    "the launch arguments no longer keep Claude Code's sub-agents out, and \
                     Descant stops every worker that lists one; {}",
                    install_tested()
                ),
            }),
            None => problem,
        };
        AgentHealth {
            agent: Agent::ClaudeCode.name().to_owned(),
            version,
            standing,
            problem,
        }
    }
}
