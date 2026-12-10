//! The side of attended sessions that runs inside the agent (FEAT-003 design, "Where the code
//! goes"): the hook command, `descant hook <agent> <event>`.
//!
//! A hook reports its session's turns to the daemon and gives the agent its batch, for Claude
//! Code and Codex alike, Codex's `Interrupt` ending a turn unfinished; Claude Code's
//! asynchronous `Stop` hook, the waiter ([`wait`]), waits to wake its session. Whatever
//! fails, Descant absent included, it gives nothing and the session goes on as an ordinary one
//! (FEAT-003 design, "When the daemon is down"): [`hook`] answers `None`, and the command prints
//! nothing and exits 0.

pub mod setup;

use descant_agents::hooks::{self, HookInput};
use descant_client::{Client, ClientError};
use descant_protocol::{
    Authenticated, Call, FaultArgs, Faulted, NoArgs, Refusal, SessionAgent, SessionCaller,
    SessionState, StateDir, TurnEndArgs, TurnEnded, TurnOutcome, TurnStartArgs, TurnStarted,
    WaitArgs, Waited,
};

/// How long a hook waits for each answer of the daemon before taking it as absent (FEAT-003
/// design, "When the daemon is down"). A turn opened by an answer that came too late is not
/// lost: its mark is then not in the transcript, and the turn ends unfinished.
const ANSWER_WITHIN: std::time::Duration = std::time::Duration::from_secs(1);

/// How long a hook may take in all, connecting and every answer included, before it gives
/// nothing: the daemon is then taken as absent, whatever it is doing.
const HOOK_WITHIN: std::time::Duration = std::time::Duration::from_secs(3);

/// What the hook of `agent` for `event` answers the agent, given its `input`, with the daemon
/// of `state`: the text to print, or `None` to print nothing. Claude Code and Codex are
/// attended so far; any other agent gets nothing. It answers within [`HOOK_WITHIN`]: the work goes on in a
/// thread of its own, left behind when the time is up, which the command's exit then ends.
#[must_use]
pub fn hook(state: &StateDir, agent: &str, event: &str, input: &str) -> Option<String> {
    let (answer, answered) = std::sync::mpsc::channel();
    let (state, agent, event, input) = (
        state.clone(),
        agent.to_owned(),
        event.to_owned(),
        input.to_owned(),
    );
    std::thread::spawn(move || {
        let _ = answer.send(hook_now(&state, &agent, &event, &input));
    });
    answered.recv_timeout(HOOK_WITHIN).ok().flatten()
}

fn hook_now(state: &StateDir, agent: &str, event: &str, input: &str) -> Option<String> {
    let agent = [SessionAgent::ClaudeCode, SessionAgent::Codex]
        .into_iter()
        .find(|known| known.name() == agent)?;
    let input = match hooks::hook_input(input) {
        Ok(input) => input,
        Err(why) => {
            fault(state, agent, event, &why);
            return None;
        }
    };
    if input.event != event {
        let why = format!("the input is of the event `{}`", input.event);
        fault(state, agent, event, &why);
        return None;
    }
    let caller = caller(state, agent, &input)?;
    let mut client = Client::connect_within(state, "hook", ANSWER_WITHIN).ok()?;
    report(&mut client, &caller, &input)
}

/// Reports to the daemon of `state` that the hook of `agent` for `event` could not read its
/// input, `why`; nothing when Descant is not set up or absent.
fn fault(state: &StateDir, agent: SessionAgent, event: &str, why: &str) {
    let Ok(key) = std::fs::read_to_string(state.attended_key()) else {
        return;
    };
    let caller = SessionCaller {
        key: descant_protocol::Credential::new(&key),
        agent,
        session_id: None,
        process: None,
        directory: std::env::current_dir()
            .map(|dir| dir.to_string_lossy().into_owned())
            .unwrap_or_default(),
        codex_home: None,
        codex_program: None,
    };
    let args = FaultArgs {
        event: event.to_owned(),
        message: why.to_owned(),
    };
    if let Ok(mut client) = Client::connect_within(state, "hook", ANSWER_WITHIN) {
        let _: Result<Faulted, _> = client.call(Call::SessionFault(session_with(&caller, args)));
    }
}

/// The session a hook of `agent` with `input` runs for, with the key in `state`; `None`
/// without a key.
fn caller(state: &StateDir, agent: SessionAgent, input: &HookInput) -> Option<SessionCaller> {
    let key = std::fs::read_to_string(state.attended_key()).ok()?;
    let (process, codex_home, codex_program) = match agent {
        // A Codex hook runs as a child of Codex's shared app-server, not of the session, which
        // its session id names alone; the daemon wakes it under the same `CODEX_HOME`.
        SessionAgent::Codex => (
            None,
            Some(descant_protocol::codex_home_of_env()?),
            descant_protocol::codex_program_of_env(),
        ),
        // A Claude Code hook runs as a child of the session's `claude` process.
        SessionAgent::ClaudeCode | SessionAgent::Pi => {
            (Some(std::os::unix::process::parent_id()), None, None)
        }
    };
    Some(SessionCaller {
        key: descant_protocol::Credential::new(&key),
        agent,
        session_id: Some(input.session_id.clone()),
        process,
        directory: input.cwd.clone().unwrap_or_default(),
        codex_home,
        codex_program,
    })
}

/// How long the waiter waits before calling again while the daemon is down.
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(2);

/// How long the waiter's call may wait for its answer: longer than the hook's own timeout of
/// two hours, which ends it first (FEAT-003 design, "Waking").
const WAIT_AT_MOST: std::time::Duration = std::time::Duration::from_hours(3);

/// Claude Code's asynchronous `Stop` hook, the waiter: waits until the daemon of `state` wakes
/// the session, and answers the wake's text, which the command writes to stderr before it
/// exits 2 so that Claude Code starts a turn with it; `None`, to exit 0, when the waiter is
/// released without a wake, or the session is not Descant's. While the daemon is down it calls
/// again, until the agent's timeout ends it.
#[must_use]
pub fn wait(state: &StateDir, agent: &str, input: &str) -> Option<String> {
    if agent != SessionAgent::ClaudeCode.name() {
        return None;
    }
    let input = hooks::hook_input(input).ok()?;
    if input.event != "Stop" {
        return None;
    }
    loop {
        // The key read at each call: removed, it ends the waiter.
        let caller = caller(state, SessionAgent::ClaudeCode, &input)?;
        match wait_once(state, &caller, input.turn.clone()) {
            Ok(waited) => return waited.wake,
            Err(e) if e.refusal() == Some(Refusal::DaemonUnreachable) || e.refusal().is_none() => {
                std::thread::sleep(RETRY_AFTER);
            }
            // Refused: the session is not one the daemon will wake.
            Err(_) => return None,
        }
    }
}

fn wait_once(
    state: &StateDir,
    caller: &SessionCaller,
    agent_turn: Option<String>,
) -> Result<Waited, ClientError> {
    let mut client = Client::connect_within(state, "hook", ANSWER_WITHIN)?;
    client.answers_within(WAIT_AT_MOST)?;
    let args = WaitArgs {
        agent_turn,
        idle: false,
    };
    client.call(Call::SessionWait(session_with(caller, args)))
}

/// Reports the event of `input` to the daemon for its session: the text to print for it.
fn report(client: &mut Client, caller: &SessionCaller, input: &HookInput) -> Option<String> {
    match input.event.as_str() {
        "SessionStart" => {
            let _: SessionState = client
                .call(Call::SessionRegister(session_with(caller, NoArgs {})))
                .ok()?;
            None
        }
        "UserPromptSubmit" => {
            let args = TurnStartArgs {
                agent_turn: input.turn.clone()?,
                wakes: input
                    .prompt
                    .as_deref()
                    .map(hooks::wakes_in)
                    .unwrap_or_default(),
            };
            let started: TurnStarted = client
                .call(Call::SessionTurnStart(session_with(caller, args)))
                .ok()?;
            started.batch.map(|batch| hooks::prompt_context(&batch))
        }
        "Stop" | "Interrupt" => {
            let args = if input.event == "Stop" {
                let marks = input
                    .transcript
                    .as_deref()
                    .and_then(|path| std::fs::read_to_string(path).ok())
                    .map(|text| hooks::marks_in(&text))
                    .unwrap_or_default();
                TurnEndArgs {
                    agent_turn: input.turn.clone()?,
                    outcome: TurnOutcome::Completed,
                    marks,
                }
            } else {
                // Codex's: the person interrupted the turn, which ends unfinished.
                TurnEndArgs {
                    agent_turn: input.turn.clone()?,
                    outcome: TurnOutcome::Interrupted,
                    marks: Vec::new(),
                }
            };
            let _: TurnEnded = client
                .call(Call::SessionTurnEnd(session_with(caller, args)))
                .ok()?;
            None
        }
        "SessionEnd" => {
            let _: SessionState = client
                .call(Call::SessionEnd(session_with(caller, NoArgs {})))
                .ok()?;
            None
        }
        _ => None,
    }
}

fn session_with<T>(caller: &SessionCaller, args: T) -> Authenticated<T> {
    Authenticated {
        credential: None,
        session: Some(caller.clone()),
        args,
    }
}
