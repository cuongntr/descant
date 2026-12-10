//! `descant health` as the Human runs it (FEAT-002/WP-008, AC-004 for the daemon and teams): a
//! daemon that is down or speaks another protocol is a problem with its fix, and the command
//! fails; a running daemon with sound teams passes. A team whose score no longer checks is in
//! `crates/daemon/tests/health.rs`, which can write one into the store.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;

use serde_json::{Value, json};

mod common;

use common::{Home, stderr};

/// `descant health`'s output and whether it passed.
fn health(home: &Home) -> (String, bool) {
    let out = home.descant(&["health"]);
    let shown = String::from_utf8(out.stdout.clone()).unwrap();
    (format!("{shown}{}", stderr(&out)), out.status.success())
}

#[test]
fn a_stopped_daemon_fails_with_its_fix_and_is_not_started() {
    let home = Home::new();
    let (shown, passed) = health(&home);
    assert!(!passed, "{shown}");
    assert!(
        shown.contains("daemon: not answering, broken: daemon_unreachable")
            && shown.contains("fix: start it: `descant daemon start`")
            && shown.contains("1 problem found"),
        "{shown}"
    );
    assert!(!home.state.join("daemon.sock").exists());
}

#[test]
fn a_running_daemon_with_sound_teams_passes() {
    let home = Home::new();
    home.ok(&["team", "found", "lead-peer"]);
    home.ok(&["team", "found", "advisor", "--name", "mine"]);
    let (shown, passed) = health(&home);
    assert!(passed, "{shown}");
    let protocol = format!(", protocol {}, ok", descant_protocol::PROTOCOL_VERSION);
    for expected in [
        "daemon: running, pid ",
        &protocol,
        "team lead-peer: score lead-peer, ok",
        "team mine: score advisor, ok",
        "claude-code: 2.1.337, tested, ok",
    ] {
        assert!(shown.contains(expected), "{expected}: {shown}");
    }
}

/// AC-003, the part a test must force: a worker whose session lists a sub-agent tool is named in
/// `health`, which fails with the fix. The real agent's tool list is checked in
/// `crates/daemon/tests/real_claude_code.rs`.
#[test]
fn a_worker_that_lists_a_sub_agent_tool_fails_health_with_its_fix() {
    let home = Home::new();
    // Lists `Agent` as its session starts, with its first input, as Claude Code does.
    home.claude(
        "#!/bin/sh\n[ \"$1\" = --version ] && exec echo '2.1.337 (Claude Code)'\nread -r line\n\
         echo '{\"type\":\"system\",\"subtype\":\"init\",\"claude_code_version\":\"2.1.337\",\
         \"tools\":[\"Bash\",\"Agent\"]}'\nexec cat >/dev/null\n",
    );
    home.ok(&["team", "found", "lead-peer"]);
    let id = home.start(&["peer"]);
    home.ok(&["send", "--to", "peer", "--client-id", "1", "hello"]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let (shown, passed) = loop {
        let (shown, passed) = health(&home);
        if !passed || std::time::Instant::now() > deadline {
            break (shown, passed);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert!(!passed, "{shown}");
    for expected in [
        "claude-code: 2.1.337, tested, broken: ",
        &format!("worker {id} listed the sub-agent tool(s) `Agent`"),
        "fix: the launch arguments no longer keep Claude Code's sub-agents out",
        "1 problem found",
    ] {
        assert!(shown.contains(expected), "{expected}: {shown}");
    }
}

#[test]
fn a_daemon_speaking_another_protocol_fails_with_its_fix() {
    let home = Home::new();
    // A daemon of another Descant: it refuses this client's `hello` as a real one does.
    std::fs::create_dir_all(&home.state).unwrap();
    common::chmod(&home.state, 0o700);
    let socket = home.state.join("daemon.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    common::chmod(&socket, 0o600);
    let other = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let hello: Value = serde_json::from_str(&line).unwrap();
        let refusal = json!({"jsonrpc": "2.0", "id": hello["id"], "error": {
            "code": -32000,
            "message": "this client speaks protocol 1 and the daemon 99",
            "data": {"refusal": "version_mismatch"}}});
        writeln!(&stream, "{refusal}").unwrap();
    });
    let (shown, passed) = health(&home);
    other.join().unwrap();
    assert!(!passed, "{shown}");
    assert!(
        shown.contains("broken: version_mismatch: this client speaks protocol 1 and the daemon 99")
            && shown.contains(&format!(
                "then start it with this one, which speaks protocol {}",
                descant_protocol::PROTOCOL_VERSION
            )),
        "{shown}"
    );
}

#[test]
fn a_credential_problem_gets_the_fix_that_suits_it() {
    let home = Home::new();
    home.ok(&["team", "found", "lead-peer"]);
    let file = home.state.join("human.credential");
    let kept = std::fs::read_to_string(&file).unwrap();
    let fails_with = |fix: &str| {
        let (shown, passed) = health(&home);
        assert!(!passed, "{shown}");
        assert!(shown.contains(fix), "{fix}: {shown}");
    };

    // Replaced while the daemon runs: the daemon holds the old one.
    std::fs::write(&file, "0".repeat(64)).unwrap();
    fails_with("is not the credential the daemon holds for the Human");
    // Unreadable.
    common::chmod(&file, 0o000);
    fails_with("readable by you alone: `chmod 600` it");
    // Missing.
    std::fs::remove_file(&file).unwrap();
    fails_with("the daemon writes the Human's credential when it starts without one");

    // Back as it was: sound again, and the daemon can be stopped.
    std::fs::write(&file, kept).unwrap();
    common::chmod(&file, 0o600);
    let (shown, passed) = health(&home);
    assert!(passed, "{shown}");
}

/// A stand-in `codex`: its version, and as `app-server` the answers to `initialize` and
/// `config/read`, sub-agents off when `$CODEX_HOME/off` exists. It writes beside itself the
/// `CODEX_HOME` it ran under, its arguments, and the pid of a child it leaves running.
const CODEX: &str = r#"#!/bin/sh
[ "$1" = --version ] && exec echo 'codex-cli 0.163.0'
if [ "$1" = app-server ]; then
  echo "$CODEX_HOME" > "$(dirname "$0")/codex-home-seen"
  echo "$*" > "$(dirname "$0")/codex-args-seen"
  # Something it starts, as its plugin sync starts `git`: it must not outlive the app-server.
  sleep 300 >/dev/null 2>&1 &
  echo $! > "$(dirname "$0")/codex-child"
  read -r line; echo '{"id":1,"result":{}}'
  read -r line; read -r line
  if [ -f "$CODEX_HOME/off" ]; then
    echo '{"id":2,"result":{"config":{"agents":{"enabled":false},"features":{"multi_agent_v2":false}}}}'
  else
    echo '{"id":2,"result":{"config":{"agents":{"enabled":true}}}}'
  fi
  exit 0
fi
cat >/dev/null
"#;

/// A team, the registration key, and a stand-in `codex` on the daemon's `PATH`.
fn attended_home() -> Home {
    let home = Home::new();
    let codex = home.bin.join("codex");
    std::fs::write(&codex, CODEX).unwrap();
    common::chmod(&codex, 0o755);
    home.ok(&["team", "found", "lead-peer"]);
    common::session::write_key(&home.state);
    home
}

/// RISK-003: a hook of each agent given an input it cannot read exits 0 with no output, and
/// `health` then fails naming the agent, the event and the version.
#[test]
fn a_hook_that_cannot_read_its_input_says_nothing_and_fails_health() {
    for (agent, version) in [("claude-code", "2.1.337"), ("codex", "0.163.0")] {
        let home = attended_home();
        let out = home.hook(agent, "UserPromptSubmit", "not json");
        assert!(out.status.success(), "{agent}");
        assert_eq!(out.stdout, b"", "{agent}");
        let input = r#"{"hook_event_name": "UserPromptSubmit"}"#;
        assert_eq!(home.hook(agent, "Stop", input).stdout, b"", "{agent}");
        let (shown, passed) = health(&home);
        assert!(!passed, "{shown}");
        for said in [
            format!(
                "{agent} UserPromptSubmit input: version {version}, broken: Descant's hook could \
                 not read the input of {agent}'s UserPromptSubmit event: not JSON"
            ),
            format!(
                "{agent} Stop input: version {version}, broken: Descant's hook could not read \
                 the input of {agent}'s Stop event: no `session_id` text in the input"
            ),
            format!("{agent} {version} may give its events otherwise"),
            "2 problems found".to_owned(),
        ] {
            assert!(shown.contains(&said), "{said:?} not in:\n{shown}");
        }
    }
}

/// A fault reported with a wrong key is refused, and `health` has nothing of it.
#[test]
fn a_fault_with_a_wrong_key_is_refused() {
    let home = attended_home();
    let session = json!({"key": "0".repeat(64), "agent": "pi", "process": std::process::id(),
        "directory": "/work"});
    let mut raw = home.raw();
    raw.hello(descant_protocol::PROTOCOL_VERSION);
    let answer = raw.send(
        &json!({"jsonrpc": "2.0", "id": 2, "method": "session.fault",
        "params": {"session": session, "event": "agent_settled", "message": "x"}}),
    );
    assert_eq!(
        answer["error"]["data"]["refusal"], "not_registered",
        "{answer}"
    );
    let (shown, passed) = health(&home);
    assert!(passed, "{shown}");
}

/// AC-011 on temporary agent homes, and a partial setup: Claude Code with and without `Agent`
/// and `Task` denied, Codex with and without sub-agents off, pi with none; the report does not
/// fail `health`, a partial setup does, with its fix.
#[test]
fn health_reports_each_agents_sub_agents_and_a_partial_setup() {
    let home = attended_home();
    let user = home.user_home();
    let claude = user.join("claude-config");
    let codex = user.join("codex-home");
    let pi = user.join("pi-agent");
    for dir in [&claude, &codex, &pi] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let bin = home.bin.display().to_string();
    home.set_env("PATH", Some(&format!("{bin}:/usr/bin:/bin")));
    home.set_env("CLAUDE_CONFIG_DIR", Some(claude.to_str().unwrap()));
    home.set_env("CODEX_HOME", Some(codex.to_str().unwrap()));
    home.set_env("PI_CODING_AGENT_DIR", Some(pi.to_str().unwrap()));

    let (shown, passed) = health(&home);
    assert!(passed, "{shown}");
    for said in [
        format!(
            "claude-code attended: not set up; its sessions can start sub-agents ({} does not \
             deny both the `Agent` and `Task` tools",
            claude.join("settings.json").display()
        ),
        format!(
            "codex attended: not set up; its sessions can start sub-agents ({} does not set \
             both `agents.enabled` and `features.multi_agent_v2` false",
            codex.join("config.toml").display()
        ),
        "pi attended: not set up; it has no sub-agents of its own, ok".to_owned(),
    ] {
        assert!(shown.contains(&said), "{said:?} not in:\n{shown}");
    }
    assert_eq!(
        std::fs::read_to_string(home.bin.join("codex-home-seen"))
            .unwrap()
            .trim(),
        codex.to_str().unwrap()
    );
    // No plugin sync, which fetches into Codex's home, and nothing left running.
    assert_eq!(
        std::fs::read_to_string(home.bin.join("codex-args-seen"))
            .unwrap()
            .trim(),
        "app-server --disable hooks --disable plugins --disable remote_plugin"
    );
    let child = std::fs::read_to_string(home.bin.join("codex-child")).unwrap();
    let child = std::path::Path::new("/proc").join(child.trim());
    // Ended, or ended and not reaped yet.
    let gone = || {
        std::fs::read_to_string(child.join("stat")).map_or(true, |stat| {
            stat.rsplit(')')
                .next()
                .is_some_and(|rest| rest.trim_start().starts_with('Z'))
        })
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !gone() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(gone(), "the app-server's child outlived it");

    std::fs::write(
        claude.join("settings.json"),
        r#"{"permissions": {"deny": ["Task", "Bash(rm:*)", "Agent"]}}"#,
    )
    .unwrap();
    std::fs::write(codex.join("off"), "").unwrap();
    // One hook of Codex's set up, and nothing else: a setup stopped part way.
    let hook = format!(
        "{} hook codex SessionStart --state-dir {}",
        env!("CARGO_BIN_EXE_descant"),
        home.state.display()
    );
    std::fs::write(
        codex.join("hooks.json"),
        json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": hook}]}]}})
            .to_string(),
    )
    .unwrap();
    let (shown, passed) = health(&home);
    assert!(!passed, "{shown}");
    for said in [
        format!(
            "claude-code attended: not set up; its sessions cannot start sub-agents ({} denies \
             the `Agent` and `Task` tools), ok",
            claude.join("settings.json").display()
        ),
        format!(
            "codex attended: set up in part; its sessions cannot start sub-agents ({} has \
             `agents.enabled` and `features.multi_agent_v2` false), broken: missing the \
             UserPromptSubmit hook, the Stop hook, the Interrupt hook, the SessionEnd hook, the \
             MCP server `descant`",
            codex.join("config.toml").display()
        ),
        "fix: run `descant setup --yes` to finish it, or `descant setup --remove --yes` to take \
         it out"
            .to_owned(),
        "1 problem found".to_owned(),
    ] {
        assert!(shown.contains(&said), "{said:?} not in:\n{shown}");
    }
}

/// An entry of this Descant's that setup refuses is no setup, partial or whole: `health` names
/// it as setup's own refusal does, with the fix.
#[test]
fn an_entry_setup_refuses_is_named_with_its_fix() {
    let home = attended_home();
    let user = home.user_home();
    let claude = user.join("claude-config");
    let codex = user.join("codex-home");
    let pi = user.join("pi-agent");
    std::fs::create_dir_all(pi.join("extensions")).unwrap();
    for dir in [&claude, &codex] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let bin = home.bin.display().to_string();
    home.set_env("PATH", Some(&format!("{bin}:/usr/bin:/bin")));
    home.set_env("CLAUDE_CONFIG_DIR", Some(claude.to_str().unwrap()));
    home.set_env("CODEX_HOME", Some(codex.to_str().unwrap()));
    home.set_env("PI_CODING_AGENT_DIR", Some(pi.to_str().unwrap()));
    let descant = env!("CARGO_BIN_EXE_descant");
    let state = home.state.display().to_string();
    let fix = "fix: take out or correct what it names in the agent's file, then run `descant \
               setup --yes`";

    // A Codex hook of this state directory, synchronous where setup writes it otherwise.
    let hook = format!("{descant} hook codex Stop --state-dir {state}");
    let entry = json!({"type": "command", "command": hook, "timeout": 5});
    std::fs::write(
        codex.join("hooks.json"),
        json!({"hooks": {"Stop": [{"hooks": [entry]}]}}).to_string(),
    )
    .unwrap();
    // A Claude Code server `descant` that is not this Descant's.
    std::fs::write(
        claude.join(".claude.json"),
        json!({"mcpServers": {"descant": {"type": "stdio", "command": "/elsewhere/descant",
            "args": ["mcp"]}}})
        .to_string(),
    )
    .unwrap();
    // pi's loader of Descant's for another state directory.
    std::fs::write(
        pi.join("extensions/descant.js"),
        "// descant loader\nconst stateDir = \"/elsewhere/state\";\n",
    )
    .unwrap();
    let (shown, passed) = health(&home);
    assert!(!passed, "{shown}");
    for said in [
        "codex attended: set up otherwise than setup writes;".to_owned(),
        format!("broken: Codex: the Stop hook `{hook}` is not as setup writes it"),
        "claude-code attended: set up otherwise than setup writes;".to_owned(),
        "broken: Claude Code: an MCP server `descant` is there and is not this Descant's"
            .to_owned(),
        "pi attended: set up otherwise than setup writes;".to_owned(),
        format!(
            "broken: pi: {} is Descant's loader for another state directory",
            pi.join("extensions/descant.js").display()
        ),
        fix.to_owned(),
        "3 problems found".to_owned(),
    ] {
        assert!(shown.contains(&said), "{said:?} not in:\n{shown}");
    }

    // A Codex server naming this state directory, with a key setup does not write.
    std::fs::remove_file(codex.join("hooks.json")).unwrap();
    std::fs::write(
        codex.join("config.toml"),
        format!(
            "[mcp_servers.descant]\ncommand = \"{descant}\"\nargs = [\"mcp\", \"--attended\", \"--state-dir\", \
             \"{state}\"]\ndefault_tools_approval_mode = \"approve\"\nenabled = false\n"
        ),
    )
    .unwrap();
    let (shown, passed) = health(&home);
    assert!(!passed, "{shown}");
    for said in [
        "codex attended: set up otherwise than setup writes;",
        "is this Descant's but not as setup writes it",
        fix,
    ] {
        assert!(shown.contains(said), "{said:?} not in:\n{shown}");
    }
}
