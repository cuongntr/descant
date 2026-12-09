//! The hook inputs recorded from Claude Code 2.1.339 in the 2026-12-09 spike, read as Descant
//! reads them, and the batch's mark found in a recorded transcript line.

use std::path::Path;

use descant_agents::hooks::{hook_input, marks_in};

fn recorded(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/hooks/claude-code-2.1.339")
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
