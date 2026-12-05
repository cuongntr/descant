//! `descant health` (REQ-043): the daemon's state, the protocol it speaks, each team and each
//! agent, each problem with its fix; it fails when it finds one. What the daemon cannot say
//! because it is down, speaks another protocol or cannot be reached safely, this command says
//! itself.

use std::fmt::Write as _;

use descant_client::{Client, ClientError, read_credential};
use descant_protocol::{Health, PROTOCOL_VERSION, Problem, Refusal, StateDir};

/// What `health` found: the daemon's own report, or why there is none.
#[derive(Debug)]
enum Found {
    Report(Health),
    NoReport(Problem),
}

pub(crate) fn health(state: &StateDir) -> Result<(), String> {
    let found = ask(state);
    print!("{}", render(&found));
    match problems(&found) {
        0 => Ok(()),
        1 => Err("1 problem found".to_owned()),
        n => Err(format!("{n} problems found")),
    }
}

fn ask(state: &StateDir) -> Found {
    let mut client = match Client::connect(state, "cli") {
        Ok(client) => client,
        Err(e) => return Found::NoReport(unreachable(state, &e)),
    };
    let path = state.human_credential();
    let credential = match read_credential(&path) {
        Ok(credential) => credential,
        Err(e) => {
            let fix = if path.exists() {
                format!(
                    "make {} readable by you alone: `chmod 600` it",
                    path.display()
                )
            } else {
                "the daemon writes the Human's credential when it starts without one: stop \
                 the daemon's process (`descant daemon run`), since `descant daemon stop` needs \
                 the credential, then run `descant daemon start`"
                    .to_owned()
            };
            return Found::NoReport(Problem {
                what: e.to_string(),
                fix,
            });
        }
    };
    match client.health(&credential) {
        Ok(health) => Found::Report(health),
        Err(e) => {
            let fix = if e.refusal() == Some(Refusal::NotRegistered) {
                format!(
                    "{} is not the credential the daemon holds for the Human; the daemon takes \
                     the file's at start: stop the daemon's process (`descant daemon run`), then \
                     run `descant daemon start`",
                    path.display()
                )
            } else {
                format!("see the daemon's log, {}", state.log().display())
            };
            Found::NoReport(Problem {
                what: e.to_string(),
                fix,
            })
        }
    }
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
        Found::NoReport(_) => 1,
        Found::Report(health) => {
            health.teams.iter().filter(|t| t.problem.is_some()).count()
                + health.agents.iter().filter(|a| a.problem.is_some()).count()
        }
    }
}

fn render(found: &Found) -> String {
    let mut out = String::new();
    let health = match found {
        Found::NoReport(problem) => {
            line(&mut out, "daemon", "not answering", Some(problem));
            out.push_str("teams: not known until the daemon answers\n");
            return out;
        }
        Found::Report(health) => health,
    };
    let daemon = format!(
        "running, pid {}, descant {}, protocol {}",
        health.pid, health.daemon, health.protocol
    );
    line(&mut out, "daemon", &daemon, None);
    if health.teams.is_empty() {
        out.push_str("teams: none\n");
    }
    for team in &health.teams {
        let name = format!("team {}", team.name);
        let state = format!("score {}", team.score);
        line(&mut out, &name, &state, team.problem.as_ref());
    }
    if health.agents.is_empty() {
        out.push_str("agents: none supported yet\n");
    }
    for agent in &health.agents {
        let state = match (&agent.version, agent.standing) {
            (Some(version), Some(standing)) => format!("{version}, {standing:?}").to_lowercase(),
            _ => "not installed".to_owned(),
        };
        line(&mut out, &agent.agent, &state, agent.problem.as_ref());
    }
    out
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
    use descant_protocol::{AgentHealth, AgentStanding, TeamHealth};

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
        }
    }

    #[test]
    fn a_broken_team_is_named_with_its_fix_and_counted() {
        let found = Found::Report(health());
        assert_eq!(
            render(&found),
            "daemon: running, pid 7, descant 0.0.0, protocol 1, ok\n\
             team lead-peer: score lead-peer, ok\n\
             team old: score mine, broken: its score no longer checks\n  \
             fix: found a new team\n\
             agents: none supported yet\n"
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
                version: Some("2.1.0".to_owned()),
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
        let shown = render(&Found::Report(report));
        assert!(
            shown.contains("claude-code: 2.1.0, untested, ok"),
            "{shown}"
        );
        assert!(shown.contains("codex: not installed, ok"), "{shown}");
    }
}
