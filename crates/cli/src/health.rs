//! `descant health` (REQ-043): the daemon's state, the protocol it speaks, each team and each
//! agent, each problem with its fix; it fails when it finds one. For attended sessions
//! (FEAT-003), each input a hook or the pi extension could not read, and, from the Human's own
//! agent homes as setup finds them, how far each agent is set up and whether its sessions can
//! start sub-agents, which is a report and no problem. When a team has work rules (FEAT-004),
//! the Git the daemon runs, missing or too old, and each team whose repository is gone. What the
//! daemon cannot say because it is down, speaks another protocol or cannot be reached safely,
//! this command says itself.

use std::fmt::Write as _;

use descant_attended::setup::{AttendedAgent, SetupState, SubAgents};
use descant_client::{Client, ClientError, read_credential};
use descant_protocol::{
    AgentStanding, Health, InputFault, PROTOCOL_VERSION, Problem, Refusal, StateDir,
};

/// What `health` found: the daemon's own report, or why there is none.
type Found = Result<Health, Problem>;

pub(crate) fn health(state: &StateDir) -> Result<(), String> {
    let found = ask(state);
    let mut sink = std::io::sink();
    let attended = descant_attended::setup::report(&crate::setup::homes(state, &mut sink)?);
    print!("{}", render(&found));
    print!("{}", render_attended(&attended));
    match problems(&found) + attended_problems(&attended) {
        0 => Ok(()),
        1 => Err("1 problem found".to_owned()),
        n => Err(format!("{n} problems found")),
    }
}

fn ask(state: &StateDir) -> Found {
    let mut client = Client::connect(state, "cli").map_err(|e| unreachable(state, &e))?;
    let path = state.human_credential();
    let credential = read_credential(&path).map_err(|e| {
        let fix = if path.exists() {
            format!(
                "make {} readable by you alone: `chmod 600` it",
                path.display()
            )
        } else {
            "the daemon writes the Human's credential when it starts without one: stop the \
             daemon's process (`descant daemon run`), since `descant daemon stop` needs the \
             credential, then run `descant daemon start`"
                .to_owned()
        };
        Problem {
            what: e.to_string(),
            fix,
        }
    })?;
    client.health(&credential).map_err(|e| {
        let fix = if e.refusal() == Some(Refusal::NotRegistered) {
            format!(
                "{} is not the credential the daemon holds for the Human; the daemon takes the \
                 file's at start: stop the daemon's process (`descant daemon run`), then run \
                 `descant daemon start`",
                path.display()
            )
        } else {
            format!("see the daemon's log, {}", state.log().display())
        };
        Problem {
            what: e.to_string(),
            fix,
        }
    })
}

/// Why the daemon could not be asked, and what to do.
fn unreachable(state: &StateDir, e: &ClientError) -> Problem {
    let fix = match e {
        ClientError::Refused {
            refusal: Refusal::DaemonUnreachable,
            ..
        } => "start it: `descant daemon start`".to_owned(),
        ClientError::Refused {
            refusal: Refusal::VersionMismatch,
            ..
        } => format!(
            "stop the daemon with the descant that started it (`descant daemon stop`), then \
             start it with this one, which speaks protocol {PROTOCOL_VERSION} (`descant daemon \
             start`)"
        ),
        ClientError::Unsafe(_) => format!(
            "make {} yours alone (`chmod 700` it, and `chmod 600` the files in it), and every \
             directory above it changeable by you or root alone",
            state.root().display()
        ),
        _ => format!("see the daemon's log, {}", state.log().display()),
    };
    Problem {
        what: e.to_string(),
        fix,
    }
}

fn problems(found: &Found) -> usize {
    match found {
        Err(_) => 1,
        Ok(health) => {
            health.teams.iter().filter(|t| t.problem.is_some()).count()
                + usize::from(health.git.as_ref().is_some_and(|git| git.problem.is_some()))
                + health.agents.iter().filter(|a| a.problem.is_some()).count()
                + health.faults.len()
        }
    }
}

fn render(found: &Found) -> String {
    let mut out = String::new();
    let health = match found {
        Err(problem) => {
            line(&mut out, "daemon", "not answering", Some(problem));
            out.push_str("teams: not known until the daemon answers\n");
            return out;
        }
        Ok(health) => health,
    };
    let daemon = crate::daemon::running(health.pid, &health.daemon, health.protocol);
    line(&mut out, "daemon", &daemon, None);
    if health.teams.is_empty() {
        out.push_str("teams: none\n");
    }
    for team in &health.teams {
        let name = format!("team {}", team.name);
        let state = format!("score {}", team.score);
        line(&mut out, &name, &state, team.problem.as_ref());
    }
    // Only a team with work rules needs Git, so a conversation-only one hears nothing of it
    // (G-008).
    if let Some(git) = &health.git {
        let state = git.version.as_ref().map_or_else(
            || "not found".to_owned(),
            |version| format!("Git {version}"),
        );
        line(&mut out, "git", &state, git.problem.as_ref());
    }
    if health.agents.is_empty() {
        out.push_str("agents: none\n");
    }
    for agent in &health.agents {
        let state = match (&agent.version, agent.standing, &agent.problem) {
            (Some(version), Some(standing), _) => format!("{version}, {}", word(standing)),
            (None, _, Some(_)) => "version unknown".to_owned(),
            _ => "not installed".to_owned(),
        };
        line(&mut out, &agent.agent, &state, agent.problem.as_ref());
    }
    for fault in &health.faults {
        let (name, state, problem) = fault_line(fault);
        line(&mut out, &name, &state, Some(&problem));
    }
    out
}

/// An input that could not be read: by whom, the agent's version, and the problem.
fn fault_line(fault: &InputFault) -> (String, String, Problem) {
    let by = if fault.agent == "pi" {
        "Descant's extension"
    } else {
        "Descant's hook"
    };
    let version = fault.version.as_deref().unwrap_or("unknown");
    let problem = Problem {
        what: format!(
            "{by} could not read the input of {}'s {} event: {}",
            fault.agent, fault.event, fault.message
        ),
        fix: format!(
            "{} {version} may give its events otherwise than the versions Descant was tested with: use a tested version, or a Descant that supports this one; until then its sessions go on unattended at that event. This report clears when the daemon starts again",
            fault.agent
        ),
    };
    (
        format!("{} {} input", fault.agent, fault.event),
        format!("version {version}"),
        problem,
    )
}

/// The Human's own agents: setup and sub-agents.
fn render_attended(agents: &[AttendedAgent]) -> String {
    let mut out = String::new();
    for agent in agents {
        let name = format!("{} attended", agent.agent);
        let sub_agents = match &agent.sub_agents {
            SubAgents::Can(why) => format!("its sessions can start sub-agents ({why})"),
            SubAgents::Cannot(why) => format!("its sessions cannot start sub-agents ({why})"),
            SubAgents::NoneOfItsOwn => "it has no sub-agents of its own".to_owned(),
            SubAgents::Unknown(why) => {
                format!("whether its sessions can start sub-agents is not known ({why})")
            }
        };
        let (state, problem) = match &agent.setup {
            SetupState::Absent => ("not set up".to_owned(), None),
            SetupState::Whole => ("set up".to_owned(), None),
            SetupState::Partial(missing) => (
                "set up in part".to_owned(),
                Some(Problem {
                    what: format!("missing {}", missing.join(", ")),
                    fix: "run `descant setup --yes` to finish it, or `descant setup --remove --yes` to take it out"
                        .to_owned(),
                }),
            ),
            SetupState::Refused(why) => (
                "set up otherwise than setup writes".to_owned(),
                Some(Problem {
                    what: why.clone(),
                    fix: "take out or correct what it names in the agent's file, then run \
                          `descant setup --yes`"
                        .to_owned(),
                }),
            ),
            SetupState::Unreadable(why) => (
                "setup not known".to_owned(),
                Some(Problem {
                    what: why.clone(),
                    fix: "make the file readable by you, then run `descant health` again"
                        .to_owned(),
                }),
            ),
        };
        line(
            &mut out,
            &name,
            &format!("{state}; {sub_agents}"),
            problem.as_ref(),
        );
    }
    out
}

/// The setups that are partial or could not be read; the sub-agents' report is not a problem.
fn attended_problems(agents: &[AttendedAgent]) -> usize {
    agents
        .iter()
        .filter(|agent| {
            matches!(
                agent.setup,
                SetupState::Partial(_) | SetupState::Unreadable(_) | SetupState::Refused(_)
            )
        })
        .count()
}

fn word(standing: AgentStanding) -> &'static str {
    match standing {
        AgentStanding::Tested => "tested",
        AgentStanding::Untested => "untested",
        AgentStanding::Breaking => "breaking",
    }
}

/// `name: state, ok`, or `name: state, broken: what` with its fix on the next line.
fn line(out: &mut String, name: &str, state: &str, problem: Option<&Problem>) {
    let _ = match problem {
        None => writeln!(out, "{name}: {state}, ok"),
        Some(problem) => writeln!(
            out,
            "{name}: {state}, broken: {}\n  fix: {}",
            problem.what, problem.fix
        ),
    };
}

#[cfg(test)]
mod tests {
    use descant_protocol::{AgentHealth, GitHealth, TeamHealth};

    use super::*;

    fn health() -> Health {
        Health {
            pid: 7,
            daemon: "0.0.0".to_owned(),
            protocol: 1,
            teams: vec![
                TeamHealth {
                    name: "lead-peer".to_owned(),
                    score: "lead-peer".to_owned(),
                    problem: None,
                },
                TeamHealth {
                    name: "old".to_owned(),
                    score: "mine".to_owned(),
                    problem: Some(Problem {
                        what: "its score no longer checks".to_owned(),
                        fix: "found a new team".to_owned(),
                    }),
                },
            ],
            agents: Vec::new(),
            faults: Vec::new(),
            git: None,
        }
    }

    #[test]
    fn a_broken_team_is_named_with_its_fix_and_counted() {
        let found = Ok(health());
        assert_eq!(
            render(&found),
            "daemon: running, pid 7, descant 0.0.0, protocol 1, ok\n\
             team lead-peer: score lead-peer, ok\n\
             team old: score mine, broken: its score no longer checks\n  \
             fix: found a new team\n\
             agents: none\n"
        );
        assert_eq!(problems(&found), 1);
    }

    #[test]
    fn an_agent_shows_its_version_and_standing() {
        let mut report = health();
        report.teams.clear();
        report.agents = vec![
            AgentHealth {
                agent: "claude-code".to_owned(),
                version: Some("2.1.0-RC1".to_owned()),
                standing: Some(AgentStanding::Untested),
                problem: None,
            },
            AgentHealth {
                agent: "codex".to_owned(),
                version: None,
                standing: None,
                problem: None,
            },
        ];
        let shown = render(&Ok(report));
        assert!(
            shown.contains("claude-code: 2.1.0-RC1, untested, ok"),
            "{shown}"
        );
        assert!(shown.contains("codex: not installed, ok"), "{shown}");
    }

    /// Git is named, and counted when it is missing or too old; with no team with work rules
    /// the daemon gives none, and nothing is said of it.
    #[test]
    fn git_is_named_with_its_problem() {
        let mut report = health();
        report.teams.clear();
        assert!(!render(&Ok(report.clone())).contains("git"));
        report.git = Some(GitHealth {
            version: Some("2.45.1".to_owned()),
            problem: None,
        });
        assert!(render(&Ok(report.clone())).contains("git: Git 2.45.1, ok\n"));
        report.git = Some(GitHealth {
            version: None,
            problem: Some(Problem {
                what: "Git cannot be run".to_owned(),
                fix: "install Git".to_owned(),
            }),
        });
        let found = Ok(report);
        assert!(
            render(&found)
                .contains("git: not found, broken: Git cannot be run\n  fix: install Git\n")
        );
        assert_eq!(problems(&found), 1);
    }
}
