//! The hooks of attended sessions (FEAT-003 design, "Turns of an attended session"): what a
//! Claude Code hook is given on its input and what it answers, and the marks of batches in a
//! session's transcript. Inputs were recorded from the real agent in the 2026-12-09 spike
//! (`docs/research/spike-attended-delivery.md`); the tests keep them in `tests/hooks/`.

use serde_json::{Value, json};

/// What Descant reads of a hook's input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookInput {
    /// The agent's id of the session.
    pub session_id: String,
    /// The event, as the agent names it, such as `UserPromptSubmit`.
    pub event: String,
    /// The agent's id of the turn: Claude Code's `prompt_id`, Codex's `turn_id`.
    pub turn: Option<String>,
    /// The session's transcript file.
    pub transcript: Option<String>,
    /// The session's working directory.
    pub cwd: Option<String>,
}

/// Reads a hook's input; `None` when it is not JSON or names no session or event.
#[must_use]
pub fn hook_input(text: &str) -> Option<HookInput> {
    let value: Value = serde_json::from_str(text).ok()?;
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    Some(HookInput {
        session_id: text("session_id").filter(|id| !id.is_empty())?,
        event: text("hook_event_name")?,
        turn: text("prompt_id").or_else(|| text("turn_id")),
        transcript: text("transcript_path"),
        cwd: text("cwd"),
    })
}

/// A `UserPromptSubmit` hook's answer that gives `context` to the agent with the prompt.
#[must_use]
pub fn prompt_context(context: &str) -> String {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "UserPromptSubmit",
            "additionalContext": context,
        }
    })
    .to_string()
}

/// The prefix of a batch's mark, `descant-batch:<turn>:<nonce>`.
pub const MARK_PREFIX: &str = "descant-batch:";

/// Every batch mark in `transcript`, as text anywhere in it, not in one field, so a change of
/// where the agent writes a hook's context does not lose it (RISK-005).
#[must_use]
pub fn marks_in(transcript: &str) -> Vec<String> {
    let mut marks = Vec::new();
    let mut rest = transcript;
    while let Some(at) = rest.find(MARK_PREFIX) {
        let after = &rest[at + MARK_PREFIX.len()..];
        let turn_len = after.bytes().take_while(u8::is_ascii_digit).count();
        let tail = &after[turn_len..];
        if turn_len > 0 && tail.starts_with(':') {
            let nonce_len = tail[1..].bytes().take_while(u8::is_ascii_hexdigit).count();
            if nonce_len > 0 {
                let len = MARK_PREFIX.len() + turn_len + 1 + nonce_len;
                let mark = rest[at..at + len].to_owned();
                if !marks.contains(&mark) {
                    marks.push(mark);
                }
            }
        }
        rest = after;
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_are_found_anywhere_once_each() {
        let text = "x descant-batch:12:ab09ff\\n\" y descant-batch:12:ab09ff descant-batch:x:1 \
                    descant-batch:3: descant-batch:7:00";
        assert_eq!(
            marks_in(text),
            ["descant-batch:12:ab09ff", "descant-batch:7:00"]
        );
    }

    #[test]
    fn an_input_without_a_session_is_not_read() {
        assert_eq!(hook_input("{\"hook_event_name\": \"Stop\"}"), None);
        assert_eq!(hook_input("not json"), None);
    }
}
