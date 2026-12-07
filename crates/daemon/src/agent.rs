//! The coding agent a worker runs, as the daemon finds it on its `PATH`: its version and how
//! that stands with this Descant (REQ-041). It is looked at before each worker starts, so a
//! version installed meanwhile counts, and for `health`.

use std::io;
use std::process::Stdio;
use std::time::Duration;

use descant_agents::{Agent, Standing, claude_code};
use descant_protocol::{AgentHealth, AgentStanding, Problem};
use tokio::process::Command;

/// How long `claude --version` may take.
const VERSION_WAIT: Duration = Duration::from_secs(10);

/// What the daemon found of Claude Code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    /// Nothing called `claude` on the daemon's `PATH`.
    Missing,
    /// It is there, but its version could not be read: why.
    Unreadable(String),
    /// Its version, and how that stands.
    Version(String, Standing),
}

/// Asks the `claude` on the daemon's `PATH` for its version.
pub(crate) async fn find() -> Found {
    let mut command = Command::new(claude_code::PROGRAM);
    command
        .arg(claude_code::VERSION_ARG)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = match tokio::time::timeout(VERSION_WAIT, command.output()).await {
        Err(_) => {
            return Found::Unreadable(format!(
                "`claude {}` did not end within {} s",
                claude_code::VERSION_ARG,
                VERSION_WAIT.as_secs()
            ));
        }
        Ok(Err(e)) if e.kind() == io::ErrorKind::NotFound => return Found::Missing,
        Ok(Err(e)) => {
            return Found::Unreadable(format!(
                "`claude {}` could not run: {e}",
                claude_code::VERSION_ARG
            ));
        }
        Ok(Ok(output)) => output,
    };
    let Some(version) = claude_code::read_version(&String::from_utf8_lossy(&output.stdout)) else {
        return Found::Unreadable(format!(
            "`claude {}` printed no version",
            claude_code::VERSION_ARG
        ));
    };
    let test = crate::test_breaking();
    let mut breaking: Vec<(&str, &'static str)> = claude_code::BREAKING.to_vec();
    if let Some(listed) = &test {
        breaking.push((listed, "a test lists it as breaking"));
    }
    let standing = claude_code::standing(&version, &breaking);
    Found::Version(version, standing)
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
    /// Whether a worker may start, and with what warning: why not, when it may not.
    pub(crate) fn admits(&self) -> Result<Option<String>, String> {
        match self {
            Self::Version(_, Standing::Tested) => Ok(None),
            Self::Version(version, Standing::Untested) => Ok(Some(format!(
                "Claude Code {version} is untested with this Descant, which was tested with {}",
                claude_code::TESTED.join(", ")
            ))),
            Self::Version(version, Standing::Breaking(reason)) => Err(format!(
                "Claude Code {version} is known to break Descant: {reason}; {}",
                install_tested()
            )),
            Self::Missing => Err("`claude` is not on the daemon's PATH".to_owned()),
            Self::Unreadable(why) => Err(why.clone()),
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
            Self::Version(version, standing) => {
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
