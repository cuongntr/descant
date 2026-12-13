//! `descant mcp --attended`, an attended session's server (FEAT-003/WP-004), spoken to as Claude
//! Code and Codex speak to it: the same tools for both, the session named by Claude Code's
//! `claude` process (here a stand-in script of that name that runs the server as its child) or
//! by the session id in Codex's `_meta`, and `found` the only tool that starts the daemon.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

mod common;

use common::Home;
use common::mcp::Mcp;

const KEY: &str = "0123456789abcdef0123456789abcdef";
const CODEX_SESSION: &str = "019b0c1e-0000-7000-8000-000000000001";
const ATTENDED: [&str; 16] = [
    "team",
    "send",
    "start",
    "retry",
    "create_assignment",
    "dispatch",
    "ask",
    "answer",
    "hand_back",
    "verify",
    "decide",
    "abandon",
    "reclaim",
    "assignments",
    "found",
    "attend",
];

/// A Human's home with the registration key written, as `descant setup` leaves it, and no
/// daemon; and the session's working directory.
fn set_up() -> (Home, PathBuf) {
    let home = Home::new();
    std::fs::create_dir(&home.state).unwrap();
    common::chmod(&home.state, 0o700);
    write_key(&home.state, KEY);
    let work = home.state.parent().unwrap().join("work");
    std::fs::create_dir(&work).unwrap();
    (home, work)
}

fn write_key(state: &Path, key: &str) {
    use std::os::unix::fs::OpenOptionsExt;
    let path = state.join("attended.key");
    let _ = std::fs::remove_file(&path);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap();
    std::io::Write::write_all(&mut file, key.as_bytes()).unwrap();
}

/// The server as Claude Code runs it: the child of a process named `claude`, here a script of
/// that name, which stays its parent. The state directory is the one in its arguments.
fn claude_code(home: &Home, work: &Path) -> Mcp {
    under(home, work, "session", "claude")
}

/// The server as Codex runs it: its parent is not `claude` (it is this test), and each call
/// carries the session id in `_meta`.
fn codex(home: &Home, work: &Path) -> Mcp {
    let mut mcp = direct(home, work);
    mcp.meta = json!({"sessionId": CODEX_SESSION});
    mcp
}

/// `program` with `args` in `work`, with what the daemon it may start needs: the stand-in
/// agents first on `PATH`. `DESCANT_STATE_DIR` is unset: the server's state directory is its
/// argument.
fn serve(home: &Home, work: &Path, program: &Path, args: &[&std::ffi::OsStr]) -> Mcp {
    let command = || {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(work)
            .env_remove("DESCANT_STATE_DIR")
            // Were the state directory of its arguments lost, the default one is not the
            // user's own.
            .env("XDG_STATE_HOME", home.state.parent().unwrap().join("xdg"))
            .env("DESCANT_CONFIG_DIR", &home.bin)
            .env("CODEX_HOME", home.state.parent().unwrap().join("codex"))
            .env("PATH", home.path());
        command
    };
    // A script written a moment ago may still be open for writing in a process another test
    // forked meanwhile, and cannot be run until that one has run its own program.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match std::panic::catch_unwind(|| Mcp::spawn(command())) {
            Ok(mcp) => return mcp,
            Err(_) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => std::panic::resume_unwind(e),
        }
    }
}

/// The server run directly, as Codex runs it, or from this test, which is no `claude`.
fn direct(home: &Home, work: &Path) -> Mcp {
    let args = [
        "mcp".as_ref(),
        "--attended".as_ref(),
        "--state-dir".as_ref(),
        home.state.as_os_str(),
    ];
    serve(home, work, Path::new(env!("CARGO_BIN_EXE_descant")), &args)
}

/// The server run by a script named `name`, in a folder of its own, which stays its parent.
fn under(home: &Home, work: &Path, folder: &str, name: &str) -> Mcp {
    let folder = home.state.parent().unwrap().join(folder);
    std::fs::create_dir_all(&folder).unwrap();
    let script = folder.join(name);
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\n'{}' mcp --attended --state-dir '{}'\nexit $?\n",
            env!("CARGO_BIN_EXE_descant"),
            home.state.display()
        ),
    )
    .unwrap();
    common::chmod(&script, 0o755);
    serve(home, work, &script, &[])
}

/// `method` on the daemon, as a hook of the Claude Code session `session_id` in `process` calls
/// it.
fn as_hook(home: &Home, method: &str, session_id: &str, process: u32) -> Value {
    let mut raw = home.raw();
    raw.hello(descant_protocol::PROTOCOL_VERSION);
    raw.send(
        &json!({"jsonrpc": "2.0", "id": 2, "method": method, "params": {"session":
        {"key": KEY, "agent": "claude-code", "session_id": session_id, "process": process,
         "directory": "/work"}}}),
    )
}

/// The worker stand-in writes the directory it runs in to `file`.
fn recording_cwd(home: &Home, file: &Path) {
    home.claude(&format!(
        "#!/bin/sh\n[ \"$1\" = --version ] && exec echo '2.1.337 (Claude Code)'\n\
         pwd > '{}'\ncat >/dev/null\n",
        file.display()
    ));
}

fn read_when_written(file: &Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(text) = std::fs::read_to_string(file)
            && text.ends_with('\n')
        {
            return text.trim_end().to_owned();
        }
        assert!(
            Instant::now() < deadline,
            "{} was not written",
            file.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The daemon `found` started is the one of the server's state directory.
fn started_here(home: &Home) {
    assert!(home.state.join("daemon.sock").exists());
    assert!(!home.state.parent().unwrap().join("xdg").exists());
    let status = home.ok(&["daemon", "status"]);
    assert!(status.contains("team lead-peer"), "{status}");
}

fn recorded_hook(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agents/tests/hooks/claude-code-2.1.339")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

/// Every tool but `found` with no daemon running answers `daemon_unreachable`, and starts none.
fn unreachable_without_found(mcp: &mut Mcp, home: &Home) {
    for (tool, arguments) in [
        ("team", json!({})),
        ("send", json!({"to": "lead", "body": "x", "client_id": "c"})),
        ("start", json!({"role": "peer"})),
        ("attend", json!({"team": "lead-peer"})),
    ] {
        assert_eq!(
            mcp.refused(tool, &arguments),
            "daemon_unreachable",
            "{tool}"
        );
    }
    assert!(
        !home.state.join("daemon.sock").exists(),
        "a tool other than found started the daemon"
    );
}

/// A Claude Code session whose hooks all ran before any daemon existed founds a team: the
/// daemon starts, the team is founded in the session's directory, and the session, registered
/// by its process, attends it; its next hook gives it its session id.
#[test]
fn a_claude_code_session_founds_a_team_with_no_daemon_running() {
    let (home, work) = set_up();
    let started = home.state.parent().unwrap().join("started");
    recording_cwd(&home, &started);
    // The session's first hook finds no daemon, says nothing and starts none.
    let out = home.hook(
        "claude-code",
        "SessionStart",
        &recorded_hook("SessionStart.json"),
    );
    assert!(out.status.success());
    assert_eq!(out.stdout, b"");

    let mut mcp = claude_code(&home, &work);
    assert_eq!(mcp.tools(), ATTENDED);
    unreachable_without_found(&mut mcp, &home);

    let founded = mcp.call("found", &json!({"score": "lead-peer"})).unwrap();
    assert_eq!(founded["team"], "lead-peer", "{founded}");
    started_here(&home);
    assert_eq!(founded["role"], "lead", "{founded}");
    // The session attends it: `team` describes it, and a worker started from it runs in the
    // session's directory.
    let described = mcp.call("team", &json!({})).unwrap();
    assert_eq!(described["team"], "lead-peer", "{described}");
    assert_eq!(described["role"], "lead", "{described}");
    mcp.call("start", &json!({"role": "peer"})).unwrap();
    assert_eq!(
        read_when_written(&started),
        work.canonicalize().unwrap().display().to_string()
    );

    // Its next hook, from the same `claude` process, carries its session id too: it is the
    // same session, still attending.
    let claude = mcp.child.id();
    let registered = as_hook(&home, "session.register", "7ed8b4bf-d28b", claude);
    assert_eq!(registered["result"]["attends"], "lead-peer", "{registered}");
    let described = mcp.call("team", &json!({})).unwrap();
    assert_eq!(described["team"], "lead-peer", "{described}");
}

/// A Codex session, named by the session id in each call's `_meta`, founds a team with no
/// daemon running and attends it.
#[test]
fn a_codex_session_founds_a_team_with_no_daemon_running() {
    let (home, work) = set_up();
    let mut mcp = codex(&home, &work);
    assert_eq!(mcp.tools(), ATTENDED);
    unreachable_without_found(&mut mcp, &home);

    // A score with findings founds nothing and starts no daemon, as from the CLI.
    std::fs::write(work.join("bad.toml"), "[score]\nname = 1\n").unwrap();
    let refused = mcp
        .call("found", &json!({"score": "bad.toml"}))
        .unwrap_err();
    assert!(
        refused["message"].as_str().unwrap().contains("finding"),
        "{refused}"
    );
    assert!(!home.state.join("daemon.sock").exists());

    let founded = mcp.call("found", &json!({"score": "lead-peer"})).unwrap();
    assert_eq!(founded["team"], "lead-peer", "{founded}");
    started_here(&home);
    let described = mcp.call("team", &json!({})).unwrap();
    assert_eq!(described["team"], "lead-peer", "{described}");
    assert_eq!(described["role"], "lead", "{described}");

    // The same session by Codex's other carrier of its id.
    mcp.meta = json!({"x-codex-turn-metadata": {"session_id": CODEX_SESSION}});
    let described = mcp.call("team", &json!({})).unwrap();
    assert_eq!(described["team"], "lead-peer", "{described}");
}

/// REQ-006: Claude Code's and Codex's sessions have the same tools, with the same parameters,
/// and are refused with the same codes; a session attending nothing is told the Human's open
/// teams by `team`, and `send` and `start` are refused to it.
#[test]
fn both_agents_sessions_have_the_same_tools_and_refusals() {
    let (home, work) = set_up();
    home.ok(&["team", "found", "lead-peer"]);
    home.ok(&["team", "found", "lead-peer", "--name", "other"]);
    home.ok(&["team", "close", "other"]);
    let mut claude = claude_code(&home, &work);
    let mut codex = codex(&home, &work);

    let listed = |mcp: &mut Mcp| mcp.request("tools/list", &json!({}))["result"]["tools"].clone();
    assert_eq!(listed(&mut claude), listed(&mut codex));

    for mcp in [&mut claude, &mut codex] {
        let state = mcp.call("team", &json!({})).unwrap();
        assert_eq!(state["open_teams"], json!(["lead-peer"]), "{state}");
        assert!(state.get("attends").is_none(), "{state}");
    }
    let refusals = |mcp: &mut Mcp| {
        [
            mcp.refused(
                "send",
                &json!({"to": "lead", "body": "x", "client_id": "c"}),
            ),
            mcp.refused("start", &json!({"role": "peer"})),
            mcp.refused("attend", &json!({"team": "other"})),
            mcp.refused("attend", &json!({"team": "ghost"})),
            mcp.call("found", &json!({"score": "no-such-score"}))
                .unwrap_err()
                .to_string(),
        ]
    };
    let from_claude = refusals(&mut claude);
    assert_eq!(from_claude[0], "not_a_member");
    assert_eq!(from_claude[1], "not_a_member");
    assert_eq!(from_claude, refusals(&mut codex));

    // Attending, both are refused alike by the score.
    for mcp in [&mut claude, &mut codex] {
        mcp.call("attend", &json!({"team": "lead-peer"})).unwrap();
        assert_eq!(
            mcp.refused("start", &json!({"role": "ghost"})),
            "unknown_role"
        );
        assert_eq!(
            mcp.refused(
                "send",
                &json!({"to": "ghost", "body": "x", "client_id": "c"})
            ),
            "unknown_recipient"
        );
    }
}

/// A server call with no key, a call with a wrong key, or a server call from a parent that is
/// not a `claude` process and names no session is `not_registered`; with the key and a live
/// `claude` parent it registers the session (first-call registration), and none of the refused
/// calls registered one.
#[test]
fn a_session_is_registered_only_with_the_key_and_its_agents_process() {
    let (home, work) = set_up();
    home.ok(&["team", "found", "lead-peer"]);

    // Its parent is this test, not `claude`, and no `_meta` names a Codex session.
    let mut stranger = direct(&home, &work);
    assert_eq!(stranger.refused("team", &json!({})), "not_registered");
    assert_eq!(
        stranger.refused("attend", &json!({"team": "lead-peer"})),
        "not_registered"
    );

    // A script named otherwise, running the same server, is not Claude Code either.
    let mut other = under(&home, &work, "other", "claudette");
    assert_eq!(other.refused("team", &json!({})), "not_registered");

    // The server presents the key in the state directory, the daemon's own: a wrong key comes
    // only from another client, here one naming the same `claude` process.
    let mut claude = claude_code(&home, &work);
    let mut codex = codex(&home, &work);
    let mut raw = home.raw();
    raw.hello(descant_protocol::PROTOCOL_VERSION);
    let wrong = raw.send(
        &json!({"jsonrpc": "2.0", "id": 2, "method": "team.describe",
        "params": {"session": {"key": "fedcba9876543210fedcba9876543210",
        "agent": "claude-code", "process": claude.child.id(), "directory": "/work"}}}),
    );
    assert_eq!(
        wrong["error"]["data"]["refusal"], "not_registered",
        "{wrong}"
    );
    // No key: the server refuses before it reaches the daemon.
    std::fs::remove_file(home.state.join("attended.key")).unwrap();
    assert_eq!(claude.refused("team", &json!({})), "not_registered");
    assert_eq!(codex.refused("team", &json!({})), "not_registered");
    assert_eq!(
        codex.refused("found", &json!({"score": "lead-peer"})),
        "not_registered"
    );

    // The key read at each call: written again, both register at their next call.
    write_key(&home.state, KEY);
    // A `_meta` that names a session by something not an id names none.
    for meta in [
        json!({"sessionId": ""}),
        json!({"sessionId": 7}),
        json!({"x-codex-turn-metadata": {"session_id": null}}),
    ] {
        codex.meta = meta;
        assert_eq!(codex.refused("team", &json!({})), "not_registered");
    }
    codex.meta = json!({"sessionId": CODEX_SESSION});
    let state = claude.call("team", &json!({})).unwrap();
    assert_eq!(state["open_teams"], json!(["lead-peer"]), "{state}");
    let codex_state = codex.call("team", &json!({})).unwrap();
    assert_eq!(
        codex_state["open_teams"],
        json!(["lead-peer"]),
        "{codex_state}"
    );
    // The two sessions are the first and the second the daemon registered: no refused call
    // registered one.
    let mut sessions = [&state["session"], &codex_state["session"]].map(|s| s.as_u64().unwrap());
    sessions.sort_unstable();
    assert_eq!(sessions, [1, 2]);
}

/// A stand-in for a daemon on the state directory's socket: `serve` is given each connection
/// it takes, up to `connections`. `Home` stops no daemon when dropped: the socket is removed.
fn stand_in(
    home: &Home,
    connections: usize,
    serve: impl Fn(std::os::unix::net::UnixStream) + Send + 'static,
) -> std::thread::JoinHandle<()> {
    let socket = home.state.join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    common::chmod(&socket, 0o600);
    std::thread::spawn(move || {
        for _ in 0..connections {
            serve(listener.accept().unwrap().0);
        }
        let _ = std::fs::remove_file(socket);
    })
}

/// A daemon that takes the connection and never answers is taken as absent within a second:
/// each tool answers `daemon_unreachable` (design, "When the daemon is down").
#[test]
fn a_daemon_that_does_not_answer_is_taken_as_absent() {
    let (home, work) = set_up();
    let mut held = Vec::new();
    let (tx, rx) = std::sync::mpsc::channel();
    let stand_in = stand_in(&home, 2, move |stream| tx.send(stream).unwrap());
    let mut mcp = claude_code(&home, &work);
    for (tool, arguments) in [
        ("team", json!({})),
        ("send", json!({"to": "lead", "body": "x", "client_id": "c"})),
    ] {
        let start = Instant::now();
        assert_eq!(
            mcp.refused(tool, &arguments),
            "daemon_unreachable",
            "{tool}"
        );
        assert!(start.elapsed() < Duration::from_secs(3), "{tool}");
        held.push(rx.recv().unwrap());
    }
    stand_in.join().unwrap();
}

/// A daemon that answers `hello` and then stops answering, as one stopped while serving the
/// call: `team`, whose first call registers the session, answers `daemon_unreachable`, as the
/// other tools do.
#[test]
fn a_daemon_that_stops_after_hello_is_unreachable_to_team() {
    use std::io::{BufRead, Write};
    let (home, work) = set_up();
    let stand_in = stand_in(&home, 1, |stream| {
        let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
        let mut hello = String::new();
        reader.read_line(&mut hello).unwrap();
        let answer = json!({"jsonrpc": "2.0", "id": 1, "result":
            {"protocol": descant_protocol::PROTOCOL_VERSION, "daemon": "stand-in"}});
        writeln!(&stream, "{answer}").unwrap();
        let mut request = String::new();
        reader.read_line(&mut request).unwrap();
        assert!(request.contains("session.register"), "{request}");
    });
    let mut mcp = claude_code(&home, &work);
    assert_eq!(mcp.refused("team", &json!({})), "daemon_unreachable");
    stand_in.join().unwrap();
}

/// The server's state directory is its argument: with none in the environment, and no home to
/// find a default in, it still serves, and `found` starts the daemon there.
#[test]
fn the_state_directory_given_is_used_with_none_in_the_environment() {
    let (home, work) = set_up();
    let mut command = Command::new(env!("CARGO_BIN_EXE_descant"));
    command
        .args(["mcp", "--attended", "--state-dir"])
        .arg(&home.state)
        .current_dir(&work)
        .env_remove("DESCANT_STATE_DIR")
        .env_remove("XDG_STATE_HOME")
        .env_remove("HOME")
        .env("DESCANT_CONFIG_DIR", &home.bin)
        .env("PATH", home.path());
    let mut mcp = Mcp::spawn(command);
    mcp.meta = json!({"sessionId": CODEX_SESSION});
    assert_eq!(mcp.refused("team", &json!({})), "daemon_unreachable");
    let founded = mcp.call("found", &json!({"score": "lead-peer"})).unwrap();
    assert_eq!(founded["team"], "lead-peer", "{founded}");
    started_here(&home);
}

/// `found` with a daemon that holds the state and takes connections but never answers: the
/// daemon `found` starts cannot take its place and ends, and `found` says so within seconds,
/// not after a call's usual wait.
#[test]
fn found_does_not_wait_on_a_daemon_that_does_not_answer() {
    let (home, work) = set_up();
    let lock = std::fs::File::create(home.state.join("daemon.lock")).unwrap();
    lock.lock().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let _stand_in = stand_in(&home, 8, move |stream| {
        let _ = tx.send(stream);
    });
    let mut mcp = codex(&home, &work);
    let start = Instant::now();
    let refused = mcp
        .call("found", &json!({"score": "lead-peer"}))
        .unwrap_err();
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("did not start"),
        "{refused}"
    );
    drop(rx);
    drop(lock);
}
