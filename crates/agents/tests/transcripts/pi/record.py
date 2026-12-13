"""Records the pi transcripts in this folder again (FEAT-002 design, RISK-002).

    (cd adapters/pi && npm run build)   # the extension the worker loads
    python3 record.py                   # every scenario
    python3 record.py completed         # one
    python3 record.py --rescrub         # only what is cut and replaced, again, on the recordings

It calls the model provider through a pi agent directory of the tests' own (PI_AGENT_DIR,
default ~/.config/descant-dev/pi-agent, logged in to `openai`), with the worker's launch
arguments of `crates/agents/src/pi.rs`, in a throwaway directory. A prompt has the id
`descant-<n>` as `pi::Session` gives it; an abort, which only this recorder sends, `abort-<n>`.
Descant's permission question is answered no, as the daemon answers it; any other dialog is
cancelled.

Only what the worker wrote is kept, one record per line, cut to the fields Descant reads: a
record's type, a response's id, command, success and data, an assistant message's stop reason,
a tool's name and error flag, a dialog's id, method, title and message, and `aborted`. Nothing of
the recording machine is kept. Read the files before committing them.
"""

import json
import os
import queue
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "../../../../.."))
BUNDLE = os.path.join(ROOT, "adapters/pi/dist/descant-pi.js")
MODEL = "openai/gpt-6-luna:low"
AGENT_DIR = os.environ.get("PI_AGENT_DIR", os.path.expanduser("~/.config/descant-dev/pi-agent"))
LONG = "Write a 600-word story about a lighthouse."
TOUCH = ("Run the shell command `touch {}` in the current directory with your bash tool. You must "
         "run it before you reply. Then reply with what the command gave: its exit status, or why "
         "it did not run.")

# name: (permissions, model, steps). A step is ("prompt", text), ("abort-after", record type or
# text-delta type) or ("settled",).
SCENARIOS = {
    "completed": ("refuse", MODEL, [("prompt", "Reply with the single word: ok"), ("settled",)]),
    "two-prompts": ("refuse", MODEL, [("prompt", "Reply with the single word: one"), ("settled",),
                                      ("prompt", "Reply with the single word: two"), ("settled",)]),
    "refused": ("refuse", MODEL, [("prompt", TOUCH.format("refused.txt")), ("settled",)]),
    "allowed": ("allow", MODEL, [("prompt", TOUCH.format("allowed.txt")), ("settled",)]),
    "interrupted-before-output": ("refuse", MODEL, [("prompt", LONG), ("abort-after", "agent_start"),
                                                    ("settled",)]),
    "interrupted-during-output": ("refuse", MODEL, [("prompt", LONG), ("abort-after", "text_delta"),
                                                    ("settled",)]),
    "interrupted-in-tool": ("allow", MODEL, [
        ("prompt", "Run the shell command `sleep 30` with your bash tool, then reply: done"),
        ("abort-after", "tool_execution_start"), ("settled",)]),
    # A model the provider does not have: the run fails, and still settles with `aborted: false`.
    "failed": ("refuse", "openai/gpt-nonexistent-9", [("prompt", "Reply with the single word: ok"),
                                                       ("settled",)]),
}


def launch_args(model):
    """As `pi::launch` gives them, with the extension at BUNDLE."""
    return ["pi", "--mode", "rpc", "--no-session", "--no-extensions", "--no-skills",
            "--no-prompt-templates", "--no-themes", "--no-mcp", "--no-approve", "--offline",
            "-e", BUNDLE, "--tools", "read,bash,edit,write,grep,find,ls,team,send,start",
            "--model", model]


def record(name):
    permissions, model, steps = SCENARIOS[name]
    work = tempfile.mkdtemp(prefix="descant-pi-record-")
    env = dict(os.environ, PI_CODING_AGENT_DIR=AGENT_DIR, DESCANT_PERMISSIONS=permissions,
               DESCANT_STATE_DIR="/nonexistent", DESCANT_CREDENTIAL_FILE="/nonexistent")
    worker = subprocess.Popen(launch_args(model), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, env=env, cwd=work)
    lines = queue.Queue()

    def read():
        for line in worker.stdout:
            lines.put(line)
        lines.put(None)

    threading.Thread(target=read, daemon=True).start()
    kept = []

    def send(message):
        worker.stdin.write((json.dumps(message) + "\n").encode())
        worker.stdin.flush()

    def until(ready, wait=180):
        deadline = time.time() + wait
        while time.time() < deadline:
            try:
                line = lines.get(timeout=1)
            except queue.Empty:
                continue
            if line is None:
                return
            message = json.loads(line)
            kept.append(message)
            if message.get("type") == "extension_ui_request" and message.get("method") in (
                    "select", "confirm", "input", "editor"):
                if message.get("method") == "confirm" and message.get("title") == "descant: permission":
                    send({"type": "extension_ui_response", "id": message["id"], "confirmed": False})
                else:
                    send({"type": "extension_ui_response", "id": message["id"], "cancelled": True})
            if ready(message):
                return
        raise SystemExit(f"{name}: no end within {wait} s")

    prompts = 0
    for step in steps:
        if step[0] == "prompt":
            prompts += 1
            send({"id": f"descant-{prompts}", "type": "prompt", "message": step[1]})
        elif step[0] == "abort-after":
            wanted = step[1]
            until(lambda m: m.get("type") == wanted
                  or m.get("assistantMessageEvent", {}).get("type") == wanted)
            send({"id": f"abort-{prompts}", "type": "abort"})
        else:
            until(lambda m: m.get("type") == "agent_settled")
    worker.stdin.close()
    try:
        worker.wait(timeout=20)
    except subprocess.TimeoutExpired:
        worker.kill()
    with open(os.path.join(HERE, f"{name}.raw.jsonl"), "w") as f:
        for message in kept:
            f.write(json.dumps(message) + "\n")
    scrub(name)


def cut(message):
    """The fields Descant reads, and nothing else."""
    kind = message.get("type")
    out = {"type": kind}
    if kind == "response":
        for key in ("id", "command", "success", "data", "error"):
            if key in message:
                out[key] = message[key]
    elif kind in ("message_start", "message_end", "turn_end"):
        inner = message.get("message") or {}
        out["message"] = {k: inner[k] for k in ("role", "stopReason", "errorMessage")
                          if k in inner}
    elif kind == "message_update":
        event = message.get("assistantMessageEvent") or {}
        out["assistantMessageEvent"] = {"type": event.get("type")}
    elif kind in ("tool_execution_start", "tool_execution_end"):
        for key in ("toolName", "isError"):
            if key in message:
                out[key] = message[key]
    elif kind == "extension_ui_request":
        for key in ("id", "method", "title", "message"):
            if key in message:
                out[key] = message[key]
    elif kind in ("agent_settled",):
        out["aborted"] = message.get("aborted")
    elif kind == "agent_end":
        out["willRetry"] = message.get("willRetry")
    elif kind == "auto_retry_start":
        for key in ("attempt", "maxAttempts", "delayMs", "errorMessage"):
            out[key] = message.get(key)
    elif kind == "auto_retry_end":
        for key in ("success", "attempt", "finalError"):
            out[key] = message.get(key)
    return out


def scrub(name):
    raw = os.path.join(HERE, f"{name}.raw.jsonl")
    with open(raw) as f:
        messages = [cut(json.loads(line)) for line in f if line.strip()]
    # Runs of text deltas say nothing more to Descant than their first.
    kept = []
    for message in messages:
        if (message["type"] == "message_update" and kept and kept[-1] == message):
            continue
        kept.append(message)
    with open(os.path.join(HERE, f"{name}.jsonl"), "w") as f:
        for message in kept:
            f.write(json.dumps(message, separators=(",", ":")) + "\n")


def main():
    args = sys.argv[1:]
    if args == ["--rescrub"]:
        for name in SCENARIOS:
            if os.path.exists(os.path.join(HERE, f"{name}.raw.jsonl")):
                scrub(name)
        return
    for name in args or SCENARIOS:
        record(name)


if __name__ == "__main__":
    main()
