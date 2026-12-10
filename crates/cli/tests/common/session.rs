//! An attended Claude Code or Codex session as the tests drive it: a team with a worker, the
//! session attending it, and its hooks run with the inputs recorded from Claude Code 2.1.339 or
//! Codex 0.163.0. For Claude Code the test process stands for the session's `claude` process: a
//! hook is its child. A Codex session is named by its session id alone.

use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{Value, json};

use super::Home;

pub const KEY: &str = "0123456789abcdef0123456789abcdef";

pub fn recorded(name: &str) -> String {
    recorded_for(CLAUDE_CODE, name)
}

pub const CLAUDE_CODE: &str = "claude-code";
pub const CODEX: &str = "codex";

/// The input or transcript line `name` recorded from `agent`.
pub fn recorded_for(agent: &str, name: &str) -> String {
    let version = if agent == CODEX {
        "codex-0.163.0"
    } else {
        "claude-code-2.1.339"
    };
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agents/tests/hooks")
        .join(version)
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

/// A team with mail pending for the Human from a worker, and a session of `agent` attending
/// it, with its transcript.
pub struct Session {
    pub home: Home,
    pub agent: &'static str,
    pub id: String,
    pub transcript: PathBuf,
    pub peer: u64,
}

impl Session {
    /// Mail sent to the Human before any session attends (AC-009), then a Claude Code session
    /// attends.
    pub fn attending() -> Self {
        Self::attending_as(CLAUDE_CODE)
    }

    /// [`Session::attending`], for a session of `agent`.
    pub fn attending_as(agent: &'static str) -> Self {
        let home = Home::new();
        home.ok(&["team", "found", "lead-peer"]);
        write_key(&home.state);
        let peer = home.start(&["peer"]);
        let session = Self {
            transcript: home.state.parent().unwrap().join("transcript.jsonl"),
            home,
            agent,
            id: "7ed8b4bf-d28b-45f6-bb68-8d4cf83f6f58".into(),
            peer,
        };
        session.mail("1", "hello");
        let answer = session.call("team.attend", json!({"team": "lead-peer"}));
        assert_eq!(answer["result"]["attends"], "lead-peer", "{answer}");
        session
    }

    /// `body` from the worker to the Human.
    pub fn mail(&self, client_id: &str, body: &str) {
        let file = self
            .home
            .state
            .join(format!("workers/{}.credential", self.peer));
        let credential = std::fs::read_to_string(file).unwrap();
        let answer = self.raw(
            "send",
            &json!({"credential": credential.trim(), "to": "lead",
            "client_id": client_id, "body": body}),
        );
        assert!(answer.get("result").is_some(), "{answer}");
    }

    /// `method` as this session calls it, from the test process.
    pub fn call(&self, method: &str, mut params: Value) -> Value {
        params["session"] = if self.agent == CODEX {
            json!({"key": KEY, "agent": CODEX, "session_id": self.id, "directory": "/work",
                "codex_home": self.home.codex_home()})
        } else {
            json!({"key": KEY, "agent": CLAUDE_CODE, "session_id": self.id,
                "process": std::process::id(), "directory": "/work"})
        };
        self.raw(method, &params)
    }

    pub fn raw(&self, method: &str, params: &Value) -> Value {
        let mut raw = self.home.raw();
        raw.hello(descant_protocol::PROTOCOL_VERSION);
        raw.send(&json!({"jsonrpc": "2.0", "id": 2, "method": method, "params": params}))
    }

    /// The recorded input of `event`, for this session, its transcript and `prompt`.
    pub fn input(&self, event: &str, prompt: &str) -> String {
        let recorded = recorded_for(self.agent, &format!("{event}.json"));
        let mut input: Value = serde_json::from_str(&recorded).unwrap();
        input["session_id"] = json!(self.id);
        input["transcript_path"] = json!(self.transcript);
        for turn in ["prompt_id", "turn_id"] {
            if input.get(turn).is_some() {
                input[turn] = json!(prompt);
            }
        }
        input.to_string()
    }

    pub fn hook(&self, event: &str, prompt: &str) -> Output {
        let out = self
            .home
            .hook(self.agent, event, &self.input(event, prompt));
        assert!(out.status.success(), "{event}: {}", super::stderr(&out));
        out
    }

    /// The person's prompt `prompt`: the context the hook gives the agent, if any.
    pub fn prompt(&self, prompt: &str) -> Option<String> {
        let out = self.hook("UserPromptSubmit", prompt);
        let text = String::from_utf8(out.stdout).unwrap();
        if text.trim().is_empty() {
            return None;
        }
        let answer: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            answer["hookSpecificOutput"]["hookEventName"],
            "UserPromptSubmit"
        );
        Some(
            answer["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .unwrap()
                .to_owned(),
        )
    }

    /// The agent writes `context` to the transcript, as it does a hook's context.
    pub fn seen(&self, context: &str) {
        let escaped = serde_json::to_string(context).unwrap();
        let template = if self.agent == CODEX {
            "transcript-additional-context.jsonl"
        } else {
            "transcript-attachment.jsonl"
        };
        let line =
            recorded_for(self.agent, template).replace("{CONTEXT}", &escaped[1..escaped.len() - 1]);
        let mut text = std::fs::read_to_string(&self.transcript).unwrap_or_default();
        text.push_str(&line);
        std::fs::write(&self.transcript, text).unwrap();
    }

    pub fn stop(&self, prompt: &str) {
        let out = self.hook("Stop", prompt);
        assert!(out.stdout.is_empty(), "{out:?}");
    }

    /// The mail pending for the Human, as `descant inbox` lists it: none while it is offered in
    /// an open turn, none once acknowledged.
    pub fn pending(&self) -> bool {
        !self.home.ok(&["inbox"]).contains("no mail")
    }
}

pub fn write_key(state: &Path) {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(state.join("attended.key"))
        .unwrap();
    std::io::Write::write_all(&mut file, KEY.as_bytes()).unwrap();
}

/// The mails of a batch the hook gave, with whether each is given again.
pub fn mails(context: &str) -> Vec<(String, bool)> {
    let start = context.find('[').unwrap();
    let end = context.rfind(']').unwrap();
    let list: Vec<Value> = serde_json::from_str(&context[start..=end]).unwrap();
    list.iter()
        .map(|m| {
            (
                m["text"].as_str().unwrap().to_owned(),
                m["given_again"].as_bool().unwrap(),
            )
        })
        .collect()
}
