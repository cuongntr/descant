//! The hooks of attended sessions (FEAT-003 design, "Turns of an attended session"): what a
//! Claude Code or Codex hook is given on its input and what it answers, and the marks of batches in a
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
    /// The turn's prompt, `UserPromptSubmit`'s: the person's, or a wake's text.
    pub prompt: Option<String>,
}

/// Reads a hook's input.
///
/// # Errors
///
/// What could not be read, in words naming no part of the input but its keys: not JSON, or
/// without a session id or an event name.
pub fn hook_input(text: &str) -> Result<HookInput, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let needed = |key: &str| {
        text(key)
            .filter(|found| !found.is_empty())
            .ok_or_else(|| format!("no `{key}` text in the input"))
    };
    Ok(HookInput {
        session_id: needed("session_id")?,
        event: needed("hook_event_name")?,
        turn: text("prompt_id").or_else(|| text("turn_id")),
        transcript: text("transcript_path"),
        cwd: text("cwd"),
        prompt: text("prompt"),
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

/// The prefix of a wake's mark, `descant-wake:<nonce>`.
pub const WAKE_PREFIX: &str = "descant-wake:";

/// Every wake's mark in `prompt`, once each: Claude Code gives a wake's text as the prompt of
/// the turn it starts, wrapped as a hook's feedback.
#[must_use]
pub fn wakes_in(prompt: &str) -> Vec<String> {
    let mut wakes = Vec::new();
    let mut rest = prompt;
    while let Some(at) = rest.find(WAKE_PREFIX) {
        let after = &rest[at + WAKE_PREFIX.len()..];
        let nonce_len = after.bytes().take_while(u8::is_ascii_hexdigit).count();
        if nonce_len > 0 {
            let mark = rest[at..at + WAKE_PREFIX.len() + nonce_len].to_owned();
            if !wakes.contains(&mark) {
                wakes.push(mark);
            }
        }
        rest = after;
    }
    wakes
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
    fn wakes_are_found_in_a_prompt_once_each() {
        let prompt = "Stop hook feedback:\n[x]: Descant: new mail (descant-wake:0a1b) \
                      descant-wake:0a1b descant-wake: descant-wake:ff";
        assert_eq!(wakes_in(prompt), ["descant-wake:0a1b", "descant-wake:ff"]);
        assert_eq!(wakes_in("hello"), Vec::<String>::new());
    }

    #[test]
    fn an_input_without_a_session_is_not_read() {
        assert_eq!(
            hook_input("{\"hook_event_name\": \"Stop\"}"),
            Err("no `session_id` text in the input".to_owned())
        );
        assert!(
            hook_input("not json")
                .unwrap_err()
                .starts_with("not JSON: ")
        );
    }
}
