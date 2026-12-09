//! The side of attended sessions that runs inside the agent (FEAT-003 design, "Where the code
//! goes"): the hook command, `descant hook <agent> <event>`.
//!
//! A hook reports its session's turns to the daemon and gives the agent its batch. Whatever
//! fails, Descant absent included, it gives nothing and the session goes on as an ordinary one
//! (FEAT-003 design, "When the daemon is down"): [`hook`] answers `None`, and the command prints
//! nothing and exits 0.

use descant_agents::hooks::{self, HookInput};
use descant_client::Client;
use descant_protocol::{
    Authenticated, Call, NoArgs, SessionAgent, SessionCaller, SessionState, StateDir, TurnEndArgs,
    TurnEnded, TurnOutcome, TurnStartArgs, TurnStarted,
};

/// How long a hook waits for each answer of the daemon before taking it as absent (FEAT-003
/// design, "When the daemon is down"). A turn opened by an answer that came too late is not
/// lost: its mark is then not in the transcript, and the turn ends unfinished.
const ANSWER_WITHIN: std::time::Duration = std::time::Duration::from_secs(1);

/// How long a hook may take in all, connecting and every answer included, before it gives
/// nothing: the daemon is then taken as absent, whatever it is doing.
const HOOK_WITHIN: std::time::Duration = std::time::Duration::from_secs(3);

/// What the hook of `agent` for `event` answers the agent, given its `input`, with the daemon
/// of `state`: the text to print, or `None` to print nothing. Only Claude Code is attended so
/// far; any other agent gets nothing. It answers within [`HOOK_WITHIN`]: the work goes on in a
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
    if agent != SessionAgent::ClaudeCode.name() {
        return None;
    }
    let input = hooks::hook_input(input)?;
    if input.event != event {
        return None;
    }
    let key = std::fs::read_to_string(state.attended_key()).ok()?;
    let caller = SessionCaller {
        key: descant_protocol::Credential::new(&key),
        agent: SessionAgent::ClaudeCode,
        session_id: Some(input.session_id.clone()),
        // A Claude Code hook runs as a child of the session's `claude` process.
        process: Some(std::os::unix::process::parent_id()),
        directory: input.cwd.clone().unwrap_or_default(),
        codex_home: None,
    };
    let mut client = Client::connect_within(state, "hook", ANSWER_WITHIN).ok()?;
    claude_code(&mut client, &caller, &input)
}

fn claude_code(client: &mut Client, caller: &SessionCaller, input: &HookInput) -> Option<String> {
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
            };
            let started: TurnStarted = client
                .call(Call::SessionTurnStart(session_with(caller, args)))
                .ok()?;
            started.batch.map(|batch| hooks::prompt_context(&batch))
        }
        "Stop" => {
            let marks = input
                .transcript
                .as_deref()
                .and_then(|path| std::fs::read_to_string(path).ok())
                .map(|text| hooks::marks_in(&text))
                .unwrap_or_default();
            let args = TurnEndArgs {
                agent_turn: input.turn.clone()?,
                outcome: TurnOutcome::Completed,
                marks,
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
