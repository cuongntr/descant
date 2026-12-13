//! `cargo xtask offline`: the brief's offline scenarios (FEAT-002 AC-013), and FEAT-004's delegate
//! journey with stand-ins (REQ-027), run with no network available to the daemon's process tree
//! (FEAT-002 design, "Verification").
//!
//! The tests that prove those criteria use stand-in agents, so they need no network; this task
//! builds them first, with the network, and then runs the built executables inside an
//! unprivileged user, mount and network namespace (`unshare -rnm`), whose only interface is a
//! loopback that is down. Unix sockets, the only channel the daemon has, still work there.
//!
//! Inside a user namespace, every file whose owner is not mapped, `/` among them, shows as owned
//! by the overflow user (65534). Descant refuses a state directory under a directory owned by
//! anyone but the user or root, so the tests could not run under the host's `/`. They run in
//! a root of the namespace's own instead: a `tmpfs` owned by the namespace's root, which is the
//! user, holding the host's system directories and the workspace bound at the same paths, and an
//! empty `/tmp` for the tests' state directories.
//!
//! Making that root needs the namespace's root, whose capabilities would change what some tests
//! prove (root may run a file with no execute bit for its owner, and read any process). So each
//! test executable runs in one more user namespace, nested, in which the user is themselves
//! again, with no capabilities, and sees that root as their own.
//!
//! Where the system forbids such a namespace (or is not Linux) the run is skipped, and the skip
//! is printed as such, never as a pass.

use std::collections::BTreeMap;
use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use serde_json::{Value, json};

/// The test targets that prove each criterion AC-013 lists, and FEAT-004's delegate journey, run
/// whole. None of them calls a real
/// agent: those tests are in the `real_*` targets, which are left out.
const SCENARIOS: &[(&str, &str, &[&str])] = &[
    // The daemon killed with SIGKILL after each step of send, offer and acknowledge.
    ("AC-001", "descant-store", &["crash"]),
    ("AC-001", "descant-daemon", &["restart", "workers"]),
    // A score that ships in no release: refusals from the CLI and a worker's tools.
    ("AC-006", "descant-cli", &["teams", "mcp"]),
    // Each shipped score's table of routes and limits.
    ("AC-007", "descant-daemon", &["enforcement"]),
    ("AC-007", "descant-cli", &["teams"]),
    // `score check` findings.
    ("AC-008", "descant-cli", &["score"]),
    ("AC-008", "descant-score", &["findings"]),
    // A send repeated with one client identifier.
    ("AC-009", "descant-store", &["send"]),
    // Private files, no credential in arguments or logs.
    ("AC-016", "descant-cli", &["daemon", "teams"]),
    ("AC-016", "descant-daemon", &["restart"]),
    // The daemon stopped: the CLI and a worker's tool are refused as unreachable.
    ("AC-018", "descant-cli", &["daemon", "mcp"]),
    // FEAT-004's "Delegate, verify and accept one assignment" with stand-ins (REQ-027), under
    // `slp` and `lead-reviewer`.
    ("FEAT-004/AC-015", "descant-daemon", &["journeys"]),
];

/// The host's directories bound into the namespace's root, where they exist. `/home`, `/root`,
/// `/tmp` and `/var` are left out, so that no test reads the Human's own files.
const SYSTEM_DIRS: &[&str] = &["usr", "etc", "dev", "proc", "sys", "opt", "nix"];

/// An address on the public internet; a connection to it must fail before the tests run.
const PUBLIC: &str = "1.1.1.1:443";

/// One test target to run, and the criteria it serves.
#[derive(Debug, PartialEq)]
struct Target {
    package: &'static str,
    name: &'static str,
    criteria: Vec<&'static str>,
}

/// Each target of [`SCENARIOS`] once, in the order first named.
fn targets() -> Vec<Target> {
    let mut out: Vec<Target> = Vec::new();
    for &(criterion, package, names) in SCENARIOS {
        for &name in names {
            match out
                .iter_mut()
                .find(|t| t.package == package && t.name == name)
            {
                Some(t) if !t.criteria.contains(&criterion) => t.criteria.push(criterion),
                Some(_) => {}
                None => out.push(Target {
                    package,
                    name,
                    criteria: vec![criterion],
                }),
            }
        }
    }
    out
}

/// `cargo xtask offline`: builds the tests, then runs them in the namespace, or prints why it
/// cannot and succeeds, the run recorded as skipped.
pub fn offline(target_dir: &Path) -> Result<(), String> {
    if let Some(reason) = skip_reason(probe()) {
        println!("xtask offline: SKIPPED (not passed): {reason}");
        return Ok(());
    }
    let targets = targets();
    let runs = build(&targets)?;
    let dir = target_dir.join("offline");
    let root = dir.join("root");
    std::fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    let mut keep = vec![canonical(&crate::root())?];
    let target_dir = canonical(target_dir)?;
    if !target_dir.starts_with(&keep[0]) {
        keep.push(target_dir);
    }
    let status = std::fs::read_to_string("/proc/self/status").map_err(|e| e.to_string())?;
    let (uid, gid) = ids(&status).ok_or("no user and group in /proc/self/status")?;
    let plan = json!({
        "root": canonical(&root)?,
        "keep": keep,
        "uid": uid,
        "gid": gid,
        "runs": runs,
    });
    let plan_file = dir.join("plan.json");
    std::fs::write(&plan_file, plan.to_string())
        .map_err(|e| format!("{}: {e}", plan_file.display()))?;
    // A copy of this program runs inside: `verify`'s test step may have built a new `xtask`
    // over the file this one was started from, and `/proc/self/exe` still reads this one.
    let me = dir.join("xtask");
    std::fs::copy("/proc/self/exe", &me).map_err(|e| format!("{}: {e}", me.display()))?;
    let status = Command::new("unshare")
        .args(["--user", "--map-root-user", "--net", "--mount"])
        .arg(me)
        .arg("offline-inside")
        .arg(&plan_file)
        .status()
        .map_err(|e| format!("unshare: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("the run with no network exited with {status}"))
    }
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Tries to make the namespace the run needs, and nothing in it.
fn probe() -> std::io::Result<Output> {
    if !cfg!(target_os = "linux") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "network namespaces are Linux's",
        ));
    }
    Command::new("unshare")
        .args(["--user", "--map-root-user", "--net", "--mount", "true"])
        .output()
}

/// Why the run cannot happen here, from what [`probe`] gave, or `None` when it can.
fn skip_reason(probe: std::io::Result<Output>) -> Option<String> {
    match probe {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Some("`unshare` (util-linux) is not installed".into())
        }
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {
            Some(format!("this system is not Linux: {e}"))
        }
        Err(e) => Some(format!("`unshare` could not be run: {e}")),
        Ok(out) if !out.status.success() => Some(format!(
            "this system forbids an unprivileged user and network namespace (`unshare -rnm` \
             exited with {}: {})",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )),
        Ok(_) => None,
    }
}

/// Builds the targets' test executables, with the network cargo may need, and returns each
/// as `{label, exe, dir}`, `dir` being its package's directory.
fn build(targets: &[Target]) -> Result<Vec<Value>, String> {
    let metadata = crate::cargo_metadata(None)?;
    let mut args = vec!["test", "--no-run", "--message-format=json"];
    for t in targets {
        args.extend(["--package", t.package, "--test", t.name]);
    }
    eprintln!("xtask offline: building the tests");
    let out = crate::cargo()
        .args(&args)
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("building the tests failed: {}", out.status));
    }
    let built = executables(&String::from_utf8_lossy(&out.stdout));
    targets
        .iter()
        .map(|t| {
            let manifest = manifest_of(&metadata, t.package)?;
            let exe = built
                .get(&(manifest.clone(), t.name.to_string()))
                .ok_or_else(|| format!("cargo built no test `{}` of {}", t.name, t.package))?;
            let dir = Path::new(&manifest)
                .parent()
                .ok_or("a manifest with no directory")?;
            Ok(json!({
                "label": format!("{} tests/{}.rs ({})", t.package, t.name, t.criteria.join(", ")),
                "exe": exe,
                "dir": dir,
            }))
        })
        .collect()
}

fn manifest_of(metadata: &Value, package: &str) -> Result<String, String> {
    metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["name"] == package)
        .and_then(|p| p["manifest_path"].as_str())
        .map(String::from)
        .ok_or_else(|| format!("no package {package} in this workspace"))
}

/// The test executables in cargo's JSON messages, by `(manifest path, target name)`: target
/// names alone repeat across packages (`daemon` is a test of `cli` and a crate of its own).
fn executables(messages: &str) -> BTreeMap<(String, String), String> {
    messages
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|m| m["reason"] == "compiler-artifact" && m["profile"]["test"] == true)
        .filter(|m| {
            m["target"]["kind"]
                .as_array()
                .is_some_and(|k| k.iter().any(|k| k == "test"))
        })
        .filter_map(|m| {
            Some((
                (
                    m["manifest_path"].as_str()?.to_string(),
                    m["target"]["name"].as_str()?.to_string(),
                ),
                m["executable"].as_str()?.to_string(),
            ))
        })
        .collect()
}

/// `xtask offline-inside <plan>`, run by [`offline`] inside the namespace: makes the root,
/// enters it, shows the network is absent, and runs each test executable.
pub fn inside(plan_file: &Path) -> Result<(), String> {
    let plan: Value = serde_json::from_slice(
        &std::fs::read(plan_file).map_err(|e| format!("{}: {e}", plan_file.display()))?,
    )
    .map_err(|e| format!("{}: {e}", plan_file.display()))?;
    let root = PathBuf::from(plan["root"].as_str().ok_or("the plan names no root")?);
    let keep: Vec<PathBuf> = plan["keep"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(PathBuf::from)
        .collect();
    make_root(&root, &keep)?;
    enter(&root)?;
    let interfaces =
        interfaces(&std::fs::read_to_string("/proc/self/net/dev").map_err(|e| e.to_string())?);
    let refused = no_route(&TcpStream::connect_timeout(
        &PUBLIC.parse::<SocketAddr>().map_err(|e| e.to_string())?,
        Duration::from_secs(3),
    ))?;
    if interfaces != ["lo"] {
        return Err(format!(
            "the namespace has interfaces {interfaces:?}, not only `lo`; nothing was run"
        ));
    }
    println!(
        "xtask offline: no network: interfaces {interfaces:?}; a connection to {PUBLIC} failed: \
         {refused}"
    );
    let mut failed = Vec::new();
    let runs = plan["runs"].as_array().ok_or("the plan names no runs")?;
    let (uid, gid) = (plan["uid"].to_string(), plan["gid"].to_string());
    for run in runs {
        let label = run["label"].as_str().unwrap_or("?");
        println!("xtask offline: running {label}");
        let dir = run["dir"].as_str().ok_or("a run with no directory")?;
        let status = Command::new("unshare")
            .args(["--map-user", &uid, "--map-group", &gid, "--"])
            .arg(run["exe"].as_str().ok_or("a run with no executable")?)
            // `real_` tests call the real agents; none is in these targets, and none may run.
            .args(["--skip", "real_"])
            .current_dir(dir)
            .env("CARGO_MANIFEST_DIR", dir)
            .env("TMPDIR", "/tmp")
            .status()
            .map_err(|e| format!("{label}: {e}"))?;
        if !status.success() {
            failed.push(label);
        }
    }
    if failed.is_empty() {
        println!(
            "xtask offline: PASSED with no network: {} test targets ({})",
            runs.len(),
            criteria().join(", ")
        );
        Ok(())
    } else {
        Err(format!("failed with no network: {}", failed.join("; ")))
    }
}

/// Every criterion of [`SCENARIOS`], once.
fn criteria() -> Vec<&'static str> {
    let mut all: Vec<&str> = SCENARIOS.iter().map(|(c, _, _)| *c).collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// The effective user and group of a `/proc/<pid>/status`, the second of the four ids on its
/// `Uid:` and `Gid:` lines.
fn ids(status: &str) -> Option<(u32, u32)> {
    let id = |key: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))?
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()
    };
    Some((id("Uid:")?, id("Gid:")?))
}

/// The connection to [`PUBLIC`] must have failed; what it failed with is shown.
fn no_route(attempt: &std::io::Result<TcpStream>) -> Result<String, String> {
    match attempt {
        Ok(_) => Err(format!(
            "{PUBLIC} was reached from inside the namespace; nothing was run"
        )),
        Err(e) => Ok(e.to_string()),
    }
}

/// The interface names of a `/proc/<pid>/net/dev`, whose first two lines are headers.
fn interfaces(net_dev: &str) -> Vec<String> {
    net_dev
        .lines()
        .skip(2)
        .filter_map(|line| line.split_once(':'))
        .map(|(name, _)| name.trim().to_string())
        .collect()
}

/// A `tmpfs` at `root` with the host's system directories, its top-level links, the `keep`
/// paths at the same places and an empty sticky `/tmp`. The mounts are in the namespace's own
/// mount table, which `unshare` makes private, so the host never sees them.
fn make_root(root: &Path, keep: &[PathBuf]) -> Result<(), String> {
    let root_str = root.to_str().ok_or("the root's path is not UTF-8")?;
    run(
        "mount",
        &["-t", "tmpfs", "-o", "mode=755", "descant-offline", root_str],
    )?;
    for entry in std::fs::read_dir("/").map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let host = entry.path();
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        if file_type.is_symlink() {
            // `/bin -> usr/bin` and the like, made again, owned by the namespace's root.
            let link = std::fs::read_link(&host).map_err(|e| e.to_string())?;
            std::os::unix::fs::symlink(link, root.join(&name)).map_err(|e| e.to_string())?;
        } else if file_type.is_dir() && SYSTEM_DIRS.iter().any(|d| name == *d) {
            bind(&host, &root.join(&name))?;
        }
    }
    let tmp = root.join("tmp");
    std::fs::create_dir(&tmp).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o1777))
        .map_err(|e| e.to_string())?;
    for path in keep {
        let relative = path.strip_prefix("/").map_err(|e| e.to_string())?;
        bind(path, &root.join(relative))?;
    }
    Ok(())
}

fn bind(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let from = from.to_str().ok_or("a path that is not UTF-8")?;
    let to = to.to_str().ok_or("a path that is not UTF-8")?;
    run("mount", &["--rbind", from, to])
}

/// Makes `root` this mount namespace's `/` and lets go of the host's. `pivot_root`, not
/// `chroot`: the kernel refuses a new user namespace to a process in a `chroot`, and each test
/// executable runs in one.
fn enter(root: &Path) -> Result<(), String> {
    let old = root.join(".host");
    std::fs::create_dir(&old).map_err(|e| format!("{}: {e}", old.display()))?;
    let root_str = root.to_str().ok_or("the root's path is not UTF-8")?;
    let old_str = old.to_str().ok_or("the root's path is not UTF-8")?;
    run("pivot_root", &[root_str, old_str])?;
    std::env::set_current_dir("/").map_err(|e| e.to_string())?;
    run("umount", &["--lazy", "/.host"])?;
    std::fs::remove_dir("/.host").map_err(|e| format!("/.host: {e}"))
}

fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|e| format!("{program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} {} exited with {status}", args.join(" ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    #[test]
    fn each_target_runs_once_with_every_criterion_it_serves() {
        let targets = targets();
        let teams: Vec<&Target> = targets
            .iter()
            .filter(|t| t.package == "descant-cli" && t.name == "teams")
            .collect();
        assert_eq!(teams.len(), 1);
        assert_eq!(teams[0].criteria, ["AC-006", "AC-007", "AC-016"]);
        // The `daemon` test of `cli` and the `daemon` crate's tests are not confused.
        assert!(
            targets
                .iter()
                .any(|t| t.package == "descant-cli" && t.name == "daemon")
        );
    }

    #[test]
    fn every_criterion_of_ac_013_is_served_and_no_real_agent_test_is_run() {
        assert_eq!(
            criteria(),
            [
                "AC-001",
                "AC-006",
                "AC-007",
                "AC-008",
                "AC-009",
                "AC-016",
                "AC-018",
                "FEAT-004/AC-015"
            ]
        );
        assert!(targets().iter().all(|t| !t.name.starts_with("real_")));
    }

    #[test]
    fn every_target_exists_in_the_workspace() {
        let metadata = crate::cargo_metadata(None).unwrap();
        for t in targets() {
            let package = metadata["packages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["name"] == t.package)
                .unwrap_or_else(|| panic!("no package {}", t.package));
            let found = package["targets"].as_array().unwrap().iter().any(|target| {
                target["name"] == t.name && target["kind"].as_array().unwrap()[0] == "test"
            });
            assert!(found, "{} has no test target {}", t.package, t.name);
        }
    }

    fn output(code: i32, stderr: &str) -> Output {
        Output {
            // A wait status: the exit code is in the second byte.
            status: ExitStatus::from_raw(code << 8),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    #[test]
    fn a_namespace_the_system_forbids_is_a_skip_naming_why() {
        let reason = skip_reason(Ok(output(
            1,
            "unshare: write failed /proc/self/uid_map: Operation not permitted\n",
        )))
        .unwrap();
        assert!(
            reason.contains("forbids an unprivileged user and network namespace"),
            "{reason}"
        );
        assert!(
            reason.contains("uid_map: Operation not permitted"),
            "{reason}"
        );
        let missing = skip_reason(Err(std::io::ErrorKind::NotFound.into())).unwrap();
        assert!(missing.contains("not installed"), "{missing}");
        assert_eq!(skip_reason(Ok(output(0, ""))), None);
    }

    #[test]
    fn executables_are_found_by_package_and_target() {
        let messages = [
            r#"{"reason":"compiler-artifact","manifest_path":"/w/crates/cli/Cargo.toml","target":{"name":"daemon","kind":["test"]},"profile":{"test":true},"executable":"/t/daemon-1"}"#,
            r#"{"reason":"compiler-artifact","manifest_path":"/w/crates/daemon/Cargo.toml","target":{"name":"descant_daemon","kind":["lib"]},"profile":{"test":false},"executable":null}"#,
            r#"{"reason":"build-finished","success":true}"#,
        ]
        .join("\n");
        let found = executables(&messages);
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[&("/w/crates/cli/Cargo.toml".into(), "daemon".into())],
            "/t/daemon-1"
        );
    }

    #[test]
    fn the_effective_user_and_group_are_read() {
        let status = "Name:\txtask\nUid:\t1000\t1001\t1000\t1000\nGid:\t100\t101\t100\t100\n";
        assert_eq!(ids(status), Some((1001, 101)));
        assert_eq!(ids("Name:\txtask\n"), None);
    }

    #[test]
    fn interfaces_are_read_past_the_two_header_lines() {
        let net_dev = "Inter-|   Receive\n face |bytes\n    lo:       0       0\n  eth0: 1 2\n";
        assert_eq!(interfaces(net_dev), ["lo", "eth0"]);
    }

    #[test]
    fn a_connection_that_succeeded_stops_the_run() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let reached = TcpStream::connect(listener.local_addr().unwrap());
        assert!(no_route(&reached).unwrap_err().contains("was reached"));
        let refused = no_route(&Err(std::io::ErrorKind::NetworkUnreachable.into())).unwrap();
        assert_ne!(refused, "");
    }
}
