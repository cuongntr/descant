//! `descant mcp`, the agent tools as a worker's agent reaches them (FEAT-002/WP-011), here
//! spoken to as the agent would, with the credential of a worker the daemon started (a stand-in
//! `claude` that does nothing). The real Claude Code calls them in
//! `crates/daemon/tests/real_claude_code.rs`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

mod common;

use common::Home;

/// A `descant mcp` process, past `initialize`.
struct Mcp {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next: u64,
}

impl Mcp {
    fn start(home: &Home, credential_file: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_descant"))
            .args(["mcp", "--credential-file"])
            .arg(credential_file)
            .env("DESCANT_STATE_DIR", &home.state)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut mcp = Self {
            child,
            input,
            output,
            next: 1,
        };
        let init = mcp.request(
            "initialize",
            &json!({"protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": "test", "version": "0"}}),
        );
        assert_eq!(init["result"]["serverInfo"]["name"], "descant", "{init}");
        mcp.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        mcp
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.input, "{message}").unwrap();
        self.input.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: &Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let answer: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(answer["id"], id, "{answer}");
        answer
    }

    /// Calls `tool`: its result, or its error, each as the JSON of its text.
    fn call(&mut self, tool: &str, arguments: &Value) -> Result<Value, Value> {
        let answer = self.request("tools/call", &json!({"name": tool, "arguments": arguments}));
        let result = &answer["result"];
        let text: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        if result["isError"] == true {
            Err(text)
        } else {
            Ok(text)
        }
    }

    /// The refusal code of `tool`'s call, which must be refused.
    fn refused(&mut self, tool: &str, arguments: &Value) -> String {
        let error = self.call(tool, arguments).unwrap_err();
        error["refusal"]
            .as_str()
            .unwrap_or_else(|| panic!("no refusal code: {error}"))
            .to_owned()
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn fixture(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
        .display()
        .to_string()
}

/// Starts a worker for `role` as the Human, and gives its credential file.
fn start(home: &Home, role: &str) -> (u64, PathBuf) {
    let said = home.ok(&["start", role]);
    let id: u64 = said
        .trim()
        .strip_prefix("participant ")
        .unwrap()
        .parse()
        .unwrap();
    (id, home.state.join(format!("workers/{id}.credential")))
}

#[test]
fn a_worker_answers_the_human_through_its_tools() {
    let home = Home::new();
    home.ok(&["team", "found", "lead-peer"]);
    let (peer, credential) = start(&home, "peer");
    let mut mcp = Mcp::start(&home, &credential);

    let listed = mcp.request("tools/list", &json!({}));
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["team", "send", "start"]);

    assert_eq!(
        mcp.call("team", &json!({})).unwrap(),
        json!({"team": "lead-peer", "participant": peer, "role": "peer",
               "may_message": [{"participant": 1, "role": "lead"}],
               "may_message_roles": ["lead", "peer"], "may_start": []})
    );

    assert_eq!(home.ok(&["inbox"]).trim(), "no mail");
    let answer = json!({"to": "lead", "body": "pong\nsecond line", "client_id": "c1"});
    let sent = mcp.call("send", &answer).unwrap();
    assert_eq!(sent["repeated"], false);
    let mail = sent["mail"].as_u64().unwrap();
    let shown = format!(
        "mail {mail} in team lead-peer, from participant {peer} (peer):\n  pong\n  second line\n"
    );
    assert_eq!(home.ok(&["inbox"]), shown);
    // Sent again with its client id, it is recorded once; read again, it is still there.
    assert_eq!(
        mcp.call("send", &answer).unwrap(),
        json!({"mail": mail, "repeated": true})
    );
    assert_eq!(home.ok(&["inbox"]), shown, "the inbox changed nothing");
}

/// AC-006: a message and a start outside the routes of a score that ships in no release get the
/// same code from a worker's tools as from the CLI.
#[test]
fn a_workers_tools_are_refused_with_the_clis_codes() {
    let home = Home::new();
    home.ok(&["team", "found", &fixture("four-roles.toml")]);
    let (_, credential) = start(&home, "builder");
    let mut mcp = Mcp::start(&home, &credential);
    // `descant: <code>: <message>`
    let cli = |args: &[&str]| home.refused(args).split(": ").nth(1).unwrap().to_owned();

    let send = |to: &str, client_id: &str| json!({"to": to, "body": "x", "client_id": client_id});

    // The architect may not message the tester, nor the builder message it.
    assert_eq!(
        cli(&["send", "--to", "tester", "--client-id", "1", "x"]),
        "route_not_allowed"
    );
    assert_eq!(
        mcp.refused("send", &send("tester", "1")),
        "route_not_allowed"
    );
    // The architect may not start a tester, nor the builder a reviewer.
    assert_eq!(cli(&["start", "tester"]), "start_not_allowed");
    assert_eq!(
        mcp.refused("start", &json!({"role": "reviewer"})),
        "start_not_allowed"
    );
    assert_eq!(cli(&["start", "ghost"]), "unknown_role");
    assert_eq!(
        mcp.refused("start", &json!({"role": "ghost"})),
        "unknown_role"
    );
    assert_eq!(
        cli(&["send", "--to", "ghost", "--client-id", "2", "x"]),
        "unknown_recipient"
    );
    assert_eq!(
        mcp.refused("send", &send("ghost", "2")),
        "unknown_recipient"
    );

    // Within its routes: the builder starts a tester, and messages the architect, but not
    // the tester it started, which the score keeps from it by id as by role.
    let started = mcp.call("start", &json!({"role": "tester"})).unwrap();
    let tester = started["participant"].as_u64().unwrap();
    assert_eq!(
        mcp.refused("send", &send(&tester.to_string(), "3")),
        "route_not_allowed"
    );
    mcp.call("send", &send("architect", "3")).unwrap();
    assert!(credential.exists(), "the builder runs on");
    assert_eq!(
        mcp.refused("send", &send("reviewer", "4")),
        "unknown_recipient"
    );
}

/// AC-018's tool part: with the daemon gone, a tool call is `daemon_unreachable`; after a
/// restart the call made then left no mail, and the old credential is no one's.
#[test]
fn a_tool_call_with_the_daemon_gone_is_unreachable_and_leaves_nothing() {
    let home = Home::new();
    home.ok(&["team", "found", "lead-peer"]);
    let (_, credential) = start(&home, "peer");
    let mut mcp = Mcp::start(&home, &credential);
    mcp.call("team", &json!({})).unwrap();

    let pid = std::fs::read_to_string(home.state.join("daemon.lock")).unwrap();
    let killed = Command::new("kill")
        .args(["-KILL", pid.trim()])
        .status()
        .unwrap();
    assert!(killed.success());
    let send = json!({"to": "lead", "body": "x", "client_id": "c1"});
    // The lock goes with the process; until then the socket may still take a connection.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while mcp.call("send", &send).err().map(|e| e["refusal"].clone())
        != Some(json!("daemon_unreachable"))
    {
        assert!(std::time::Instant::now() < deadline, "still reachable");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let error = mcp.call("send", &send).unwrap_err();
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("descant daemon start"),
        "{error}"
    );

    home.ok(&["daemon", "start"]);
    assert_eq!(mcp.refused("send", &send), "not_registered");
    assert_eq!(home.ok(&["inbox"]).trim(), "no mail");

    // Stopped as the Human stops it, the daemon takes the credential files with it; a call is
    // still told the daemon is down, not that its credential is no one's.
    let (_, credential) = start(&home, "peer");
    let mut mcp = Mcp::start(&home, &credential);
    home.ok(&["daemon", "stop"]);
    assert!(!credential.exists());
    assert_eq!(mcp.refused("send", &send), "daemon_unreachable");
}

#[test]
fn a_worker_may_not_read_the_humans_inbox() {
    let home = Home::new();
    home.ok(&["team", "found", "lead-peer"]);
    let (_, credential) = start(&home, "peer");
    let mut raw = home.raw();
    raw.hello(1);
    let worker = std::fs::read_to_string(credential).unwrap();
    let answer = raw.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "inbox",
                                  "params": {"credential": worker.trim()}}));
    assert_eq!(
        answer["error"]["data"]["refusal"], "not_registered",
        "{answer}"
    );
}

/// A daemon that dies while a tool's call is with it, before or after its `hello`, leaves the
/// agent told it is unreachable. The daemon here is a stand-in that closes the connection: at
/// once, or after answering `hello` and reading the call.
#[test]
fn a_call_the_daemon_dies_in_is_unreachable() {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    for says_hello in [false, true] {
        let home = Home::new();
        std::fs::create_dir(&home.state).unwrap();
        std::fs::set_permissions(&home.state, std::fs::Permissions::from_mode(0o700)).unwrap();
        let socket = home.state.join("daemon.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
        let credential = home.state.join("a.credential");
        std::fs::write(&credential, "00\n").unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut writer = stream;
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if !says_hello {
                return line;
            }
            let hello =
                json!({"jsonrpc": "2.0", "id": 1, "result": {"protocol": 1, "daemon": "x"}});
            writeln!(writer, "{hello}").unwrap();
            line.clear();
            reader.read_line(&mut line).unwrap();
            line
        });
        let mut mcp = Mcp::start(&home, &credential);
        let send = json!({"to": "lead", "body": "x", "client_id": "c1"});
        let error = mcp.call("send", &send).unwrap_err();
        assert_eq!(
            error["refusal"], "daemon_unreachable",
            "{says_hello}: {error}"
        );
        let read = server.join().unwrap();
        if says_hello {
            // The call reached it: the agent is told how to send again without sending twice.
            assert!(read.contains("\"method\":\"send\""), "{read}");
            let message = error["message"].as_str().unwrap();
            assert!(message.contains("same client_id"), "{error}");
        } else {
            assert!(read.contains("\"method\":\"hello\""), "{read}");
        }
    }
}

/// What the stand-in `claude` of `home` records of its arguments, one per line, in `file`.
fn recording_claude(home: &Home, file: &Path) {
    home.claude(&format!(
        "#!/bin/sh\n[ \"$1\" = --version ] && exec echo '2.1.337 (Claude Code)'\n\
         printf '%s\\n' \"$@\" > '{}'\ncat >/dev/null\n",
        file.display()
    ));
}

/// Runs Descant's MCP server as the worker's configuration recorded in `file` names it, in
/// `dir`, and calls its `team` tool.
fn team_as_configured(file: &Path, dir: &Path) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !file.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the worker did not start"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let given = std::fs::read_to_string(file).unwrap();
    let lines: Vec<&str> = given.lines().collect();
    let at = lines.iter().position(|l| *l == "--mcp-config").unwrap();
    let config: Value = serde_json::from_str(lines[at + 1]).unwrap();
    let server = &config["mcpServers"]["descant"];
    let mut child = Command::new(server["command"].as_str().unwrap())
        .args(
            server["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a.as_str().unwrap()),
        )
        .env(
            "DESCANT_STATE_DIR",
            server["env"]["DESCANT_STATE_DIR"].as_str().unwrap(),
        )
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("running {server}: {e}"));
    let mut mcp = Mcp {
        input: child.stdin.take().unwrap(),
        output: BufReader::new(child.stdout.take().unwrap()),
        child,
        next: 1,
    };
    mcp.call("team", &json!({})).unwrap()
}

/// The daemon and the team may be in different directories, and the state directory named
/// relative to the daemon's: a worker's tools still reach its daemon, from its team's directory,
/// run as the worker's MCP configuration says.
#[test]
fn a_workers_tools_reach_its_daemon_from_its_teams_directory() {
    let home = Home::new();
    let top = home.state.parent().unwrap().to_owned();
    let project = top.join("project");
    std::fs::create_dir(&project).unwrap();
    let args = top.join("args");
    recording_claude(&home, &args);
    let run = |dir: &Path, state: &str, args: &[&str]| {
        let out = home.descant_at(dir, state.as_ref(), args);
        assert!(out.status.success(), "{args:?}: {}", common::stderr(&out));
    };
    run(&top, "state", &["daemon", "start"]);
    run(&project, "../state", &["team", "found", "lead-peer"]);
    run(&project, "../state", &["start", "peer"]);
    assert_eq!(team_as_configured(&args, &project)["role"], "peer");
    run(&top, "state", &["daemon", "stop"]);
}

/// The `descant` binary replaced while its daemon runs, as an upgrade replaces it: a worker
/// started afterwards is given a binary it can run, not the deleted file the daemon runs from.
#[test]
fn a_worker_started_after_the_binary_is_replaced_can_run_its_tools() {
    let home = Home::new();
    let top = home.state.parent().unwrap().to_owned();
    let install = top.join("install");
    std::fs::create_dir(&install).unwrap();
    let installed = install.join("descant");
    std::fs::copy(env!("CARGO_BIN_EXE_descant"), &installed).unwrap();
    let args = top.join("args");
    recording_claude(&home, &args);
    let started = Command::new(&installed)
        .args(["daemon", "start"])
        .env("DESCANT_STATE_DIR", &home.state)
        .env("PATH", home.path())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", common::stderr(&started));
    let fresh = install.join("descant.new");
    std::fs::copy(env!("CARGO_BIN_EXE_descant"), &fresh).unwrap();
    std::fs::rename(&fresh, &installed).unwrap();

    home.ok(&["team", "found", "lead-peer"]);
    home.ok(&["start", "peer"]);
    assert_eq!(team_as_configured(&args, &top)["role"], "peer");
}
