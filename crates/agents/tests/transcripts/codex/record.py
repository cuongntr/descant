"""Records the Codex transcripts in this folder again (FEAT-002 design, RISK-002).

    cargo build -p descant-cli   # the `descant` binary the worker runs as its MCP server
    python3 record.py            # every scenario
    python3 record.py completed  # one
    python3 record.py --rescrub  # only what is cut and replaced, again, on the recordings

It calls the model provider through the Human's own Codex login, in the Human's own CODEX_HOME,
with the worker's launch arguments of `crates/agents/src/codex.rs`, in a throwaway Git
repository. It asks in the order `codex::Session` does, so that the answers carry the ids the
session gave: 1 `initialize`, 2 `thread/start`, 3 `config/read`, 4 `mcpServerStatus/list`,
then one `turn/start` per batch; what only this recorder asks (an interrupt) uses ids from
1000.

Only what the worker wrote is kept, one message per line. Answers are cut to the fields Descant
reads and paths and machine names are replaced, so that nothing of the recording machine is
kept. Read the files before committing them. `~/.codex/config.toml` is compared before and after.
"""

import hashlib
import json
import os
import re
import queue
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "../../../../.."))
DESCANT = os.path.join(ROOT, "target/debug/descant")
MODEL = "gpt-6-luna"
LONG = "Write a numbered list of 200 short facts about rivers, one per line."
# Machine-specific notifications, which Descant does not read.
DROPPED = {"remoteControl/status/changed", "account/rateLimits/updated",
           "thread/tokenUsage/updated", "account/updated"}


def launch(state, credential, human_servers=()):
    """`codex::launch`, with the recorder's model settings."""
    args = ["codex", "app-server", "--disable", "hooks",
            "-c", "features.apps=false", "-c", "agents.enabled=false",
            "-c", "features.multi_agent_v2=false"]
    for name in human_servers:
        # As the Human's own config.toml would define it, then as Descant disables it.
        args += ["-c", f'mcp_servers.{name}.command="true"',
                 "-c", f"mcp_servers.{name}.enabled=false"]
    args += ["-c", "mcp_servers.descant.enabled=true",
             "-c", f"mcp_servers.descant.command={json.dumps(DESCANT)}",
             "-c", "mcp_servers.descant.args=" + json.dumps(["mcp", "--credential-file", credential,
                                                             "--tools", "team,send,start,retry"]),
             "-c", "mcp_servers.descant.env={DESCANT_STATE_DIR = " + json.dumps(state) + "}",
             "-c", 'mcp_servers.descant.default_tools_approval_mode="approve"',
             # Cheap: the recordings are of the protocol, not of the answers.
             "-c", 'model_reasoning_effort="low"']
    return args


class Worker:
    def __init__(self, args, repo):
        self.process = subprocess.Popen(args, cwd=repo, text=True, stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE)
        self.lines = []
        self.next_id = 1
        # Read on a thread of its own: a line already buffered is never waited for.
        self.queue = queue.Queue()
        threading.Thread(target=self.pump, daemon=True).start()

    def pump(self):
        for line in self.process.stdout:
            self.queue.put(line)
        self.queue.put(None)

    def send(self, message):
        message = {"jsonrpc": "2.0", **message}
        self.process.stdin.write(json.dumps(message) + "\n")
        self.process.stdin.flush()

    def request(self, method, params, id_=None):
        if id_ is None:
            id_ = self.next_id
            self.next_id += 1
        self.send({"id": id_, "method": method, "params": params})
        return id_

    def until(self, wanted, timeout=180, answer=None):
        """Reads until `wanted(message)`; each request of the worker's is given to `answer`."""
        deadline = time.time() + timeout
        while time.time() < deadline:
            try:
                line = self.queue.get(timeout=1)
            except queue.Empty:
                continue
            if line is None:
                return None
            self.lines.append(line)
            message = json.loads(line)
            if "method" in message and "id" in message:
                if answer is None:
                    sys.exit(f"unexpected request {message['method']}")
                answer(message)
            if wanted(message):
                return message
        sys.exit("timed out")


def answered(id_):
    return lambda m: m.get("id") == id_ and "method" not in m


def notified(method):
    return lambda m: m.get("method") == method


def decline(worker):
    def answer(message):
        # As `codex::Session` answers an approval when the role refuses.
        worker.send({"id": message["id"], "result": {"decision": "decline"}})
    return answer


def start(worker, repo, approval, sandbox):
    worker.request("initialize", {"clientInfo": {"name": "descant", "version": "0.0.0"}})
    worker.until(answered(1))
    worker.send({"method": "initialized"})
    worker.request("thread/start", {"cwd": repo, "ephemeral": True, "approvalPolicy": approval,
                                    "sandbox": sandbox, "model": MODEL})
    thread = worker.until(answered(2))["result"]["thread"]["id"]
    worker.request("config/read", {"cwd": repo})
    worker.request("mcpServerStatus/list", {"threadId": thread, "detail": "toolsAndAuthOnly"})
    worker.until(answered(3))
    worker.until(answered(4))
    return thread


def turn(worker, thread, text):
    return worker.request("turn/start", {"threadId": thread,
                                         "input": [{"type": "text", "text": text}]})


def run(scenario, repo, state, credential):
    refuse = ("untrusted", "read-only")
    allow = ("never", "danger-full-access")
    servers = ["humans"] if scenario == "human-server-disabled" else []
    approval, sandbox = allow if scenario.endswith("-allow") else refuse
    worker = Worker(launch(state, credential, servers), repo)
    thread = start(worker, repo, approval, sandbox)
    completed = notified("turn/completed")
    if scenario == "completed":
        turn(worker, thread, "Reply with the single word: ok")
        worker.until(completed)
    elif scenario == "two-turns":
        turn(worker, thread, "Reply with the single word: one")
        worker.until(completed)
        turn(worker, thread, "Reply with the single word: two")
        worker.until(completed)
    elif scenario == "interrupted":
        asked = turn(worker, thread, LONG)
        turn_id = worker.until(answered(asked))["result"]["turn"]["id"]
        worker.until(notified("item/agentMessage/delta"))
        worker.request("turn/interrupt", {"threadId": thread, "turnId": turn_id}, 1000)
        worker.until(completed)
    elif scenario == "approval-declined":
        turn(worker, thread, "Create an empty file named made.txt in the current directory "
                             "with the shell command `touch made.txt`, then reply done.")
        worker.until(completed, answer=decline(worker))
    elif scenario == "command-allow":
        turn(worker, thread, "Create an empty file named made.txt in the current directory "
                             "with the shell command `touch made.txt`, then reply done.")
        worker.until(completed)
    elif scenario == "process-ended":
        turn(worker, thread, LONG)
        worker.until(notified("item/agentMessage/delta"))
        worker.process.kill()
    elif scenario == "turn-start-refused":
        # A `turn/start` the worker answers with an error, with the id the session gives it.
        asked = worker.request("turn/start", {"threadId": "no-such-thread",
                                              "input": [{"type": "text", "text": "hello"}]})
        worker.until(answered(asked))
    elif scenario == "human-server-disabled":
        pass
    else:
        sys.exit(f"no scenario {scenario}")
    try:
        worker.process.stdin.close()
    except BrokenPipeError:
        pass
    worker.process.wait(timeout=60)
    while (line := worker.queue.get(timeout=10)) is not None:
        worker.lines.append(line)
    return worker.lines


def servers(configured):
    """Descant's entry whole, since the recorder wrote it; of any other, whether it is enabled:
    the rest of a server the Human configured may hold its URLs, keys or environment."""
    return {name: (entry if name == "descant" else {"enabled": entry.get("enabled")})
            for name, entry in configured.items()}


def cut(message):
    """The fields Descant reads of the answers that say much more."""
    result = message.get("result")
    if message.get("id") == 1 and isinstance(result, dict):
        message["result"] = {}
    elif message.get("id") == 2 and isinstance(result, dict):
        thread = result.get("thread", {})
        message["result"] = {"thread": {"id": thread.get("id")}, "model": result.get("model")}
    elif message.get("id") == 3 and isinstance(result, dict):
        config = result.get("config", {})
        message["result"] = {"config": {
            "features": {k: config.get("features", {}).get(k)
                         for k in ("hooks", "apps", "multi_agent_v2")},
            "agents": {"enabled": config.get("agents", {}).get("enabled")},
            "mcp_servers": servers(config.get("mcp_servers") or {}),
        }}
    elif message.get("id") == 4 and isinstance(result, dict):
        message["result"] = {"data": [{"name": s.get("name"),
                                       "runtimeStatus": s.get("runtimeStatus"),
                                       "tools": sorted(s.get("tools", {}))}
                                      for s in result.get("data", [])]}
    elif message.get("method") == "thread/started":
        message["params"] = {"thread": {"id": message["params"]["thread"]["id"]}}
    return message


def scrub(lines, replace):
    kept = []
    for line in lines:
        message = json.loads(line)
        if message.get("method") in DROPPED:
            continue
        message.pop("emittedAtMs", None)
        text = json.dumps(cut(message), ensure_ascii=False, separators=(",", ":"))
        # The machine's process ids and the Human's shell.
        text = re.sub(r'"processId":"[0-9]+"', '"processId":"1"', text)
        text = re.sub(r'/bin/[a-z]+ -lc', "/bin/sh -lc", text)
        for real, shown in replace:
            text = text.replace(real, shown)
        text = re.sub(r"/(home|Users)/[^/\"]+", "/home/user", text)
        kept.append(text + "\n")
    return kept


def rescrub():
    """Applies `scrub` again to the committed recordings, without recording."""
    for name in sorted(os.listdir(HERE)):
        if name.endswith(".jsonl"):
            path = os.path.join(HERE, name)
            with open(path) as f:
                lines = f.readlines()
            with open(path, "w") as out:
                out.writelines(scrub(lines, []))


def main():
    if sys.argv[1:] == ["--rescrub"]:
        return rescrub()
    scenarios = sys.argv[1:] or ["human-server-disabled", "turn-start-refused", "completed",
                                 "two-turns", "interrupted", "approval-declined",
                                 "command-allow", "process-ended"]
    if not os.access(DESCANT, os.X_OK):
        sys.exit(f"build {DESCANT} first: cargo build -p descant-cli")
    home_config = os.path.expanduser("~/.codex/config.toml")
    digest = lambda: hashlib.sha256(open(home_config, "rb").read()).hexdigest()
    before = digest()
    with tempfile.TemporaryDirectory() as scratch:
        for scenario in scenarios:
            repo = os.path.join(scratch, scenario)
            os.mkdir(repo)
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
            state = os.path.join(scratch, "state")
            credential = os.path.join(scratch, "worker.credential")
            with open(credential, "w") as f:
                f.write("not a credential\n")
            lines = run(scenario, repo, state, credential)
            replace = [(repo, "/work/repo"), (state, "/work/state"),
                       (credential, "/work/state/workers/7.credential"),
                       (DESCANT, "/work/bin/descant"), (scratch, "/work"),
                       (os.uname().nodename, "host")]
            with open(os.path.join(HERE, f"{scenario}.jsonl"), "w") as out:
                out.writelines(scrub(lines, replace))
            print(scenario, len(lines), "lines")
    after = digest()
    if before != after:
        sys.exit(f"~/.codex/config.toml changed: {before} -> {after}")
    print("~/.codex/config.toml unchanged:", before[:16])


if __name__ == "__main__":
    main()
