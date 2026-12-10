//! The hook inputs recorded from Claude Code 2.1.339 and Codex 0.163.0 in the 2026-12-09 spike,
//! read as Descant reads them, and the batch's mark found in a recorded transcript line of each.

use std::path::Path;

use descant_agents::hooks::{hook_input, marks_in};

fn recorded(name: &str) -> String {
    recorded_from("claude-code-2.1.339", name)
}

fn recorded_from(agent: &str, name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/hooks")
        .join(agent)
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn each_recorded_claude_code_hook_input_is_read() {
    let session = "7ed8b4bf-d28b-45f6-bb68-8d4cf83f6f58";
    for (event, turn) in [
        ("SessionStart", None),
        (
            "UserPromptSubmit",
            Some("d484d26f-51ff-48d0-a02d-0fac585af8f7"),
        ),
        ("Stop", Some("d484d26f-51ff-48d0-a02d-0fac585af8f7")),
        ("SessionEnd", None),
    ] {
        let input = hook_input(&recorded(&format!("{event}.json"))).unwrap();
        assert_eq!(input.event, event);
        assert_eq!(input.session_id, session);
        assert!(input.transcript.is_some() && input.cwd.is_some(), "{event}");
        if turn.is_some() {
            assert_eq!(input.turn.as_deref(), turn, "{event}");
        }
    }
}

/// Claude Code writes a hook's context as an attachment of the transcript, escaped as JSON:
/// the mark is found in it, and only the mark given.
#[test]
fn the_mark_given_as_context_is_found_in_the_recorded_transcript_line() {
    let mark = "descant-batch:7:0123456789abcdef";
    let context = format!("Mail \\\"quoted\\\"\\n[]\\nThis batch's mark, for Descant: {mark}\\n");
    let line = recorded("transcript-attachment.jsonl").replace("{CONTEXT}", &context);
    assert_eq!(marks_in(&line), [mark]);
}

#[test]
fn each_recorded_codex_hook_input_is_read() {
    let session = serde_json::from_str::<serde_json::Value>(&recorded_from(
        "codex-0.163.0",
        "SessionStart.json",
    ))
    .unwrap()["session_id"]
        .as_str()
        .unwrap()
        .to_owned();
    for (event, turn) in [
        ("SessionStart", false),
        ("UserPromptSubmit", true),
        ("Stop", true),
        ("Interrupt", true),
        ("SessionEnd", false),
    ] {
        let input = hook_input(&recorded_from("codex-0.163.0", &format!("{event}.json"))).unwrap();
        assert_eq!(input.event, event);
        assert_eq!(input.session_id, session, "{event}");
        assert!(input.cwd.is_some(), "{event}");
        assert_eq!(input.turn.is_some(), turn, "{event}");
    }
}

/// Codex writes a hook's context as a developer message of the rollout, escaped as JSON.
#[test]
fn the_mark_given_as_context_is_found_in_the_recorded_codex_rollout_line() {
    let mark = "descant-batch:7:0123456789abcdef";
    let context = format!("Mail \\\"quoted\\\"\\n[]\\nThis batch's mark, for Descant: {mark}\\n");
    let line = recorded_from("codex-0.163.0", "transcript-additional-context.jsonl")
        .replace("{CONTEXT}", &context);
    assert_eq!(marks_in(&line), [mark]);
}
