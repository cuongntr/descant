"""Records the Claude Code transcripts in this folder again (FEAT-002 design, RISK-002).

    python3 record.py            # every scenario
    python3 record.py completed  # one

It calls the model provider through the Human's own Claude Code login, with the worker's launch
arguments of `crates/agents/src/claude_code.rs` and model `haiku`, in a throwaway Git repository.
Each `system`/`init` event is cut to the fields Descant reads and paths are replaced, so that
nothing of the recording machine is kept. Read the files before committing them.
"""

import json
import os
import re
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
INIT_FIELDS = ["type", "subtype", "cwd", "session_id", "tools", "mcp_servers", "model",
               "permissionMode", "claude_code_version", "agents", "uuid"]
LONG = "Write a numbered list of 200 short facts about rivers, one per line."
SLOW_TOOL = ('Run `python3 -c "import time; time.sleep(30)"` with the Bash tool in the '
             "foreground, then reply done.")


def run(scenario, repo):
    allow = scenario.endswith("-allow")
    permissions = (["--permission-mode", "bypassPermissions"] if allow
                   else ["--permission-prompts", "none"])
    args = ["claude", "-p", "--input-format", "stream-json", "--output-format", "stream-json",
            "--verbose", "--no-session-persistence", "--model", "haiku",
            "--setting-sources", "project", "--settings", '{"disableAllHooks": true}',
            "--strict-mcp-config", "--disallowedTools", "Agent Task"] + permissions
    # Nothing of a Claude Code session this is run from.
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE", "ANTHROPIC"))}
    worker = subprocess.Popen(args, cwd=repo, env=env, text=True,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    lines = []

    def send(message):
        worker.stdin.write(json.dumps(message) + "\n")
        worker.stdin.flush()

    def user(text):
        send({"type": "user", "message": {"role": "user", "content": text}})

    def interrupt():
        send({"type": "control_request", "request_id": "interrupt-1",
              "request": {"subtype": "interrupt"}})

    def until(wanted):
        deadline = time.time() + 120
        while time.time() < deadline:
            line = worker.stdout.readline()
            if not line:
                return
            lines.append(line)
            if wanted(json.loads(line)):
                return

    def result(event):
        return event.get("type") == "result"

    def assistant(event):
        return event.get("type") == "assistant"

    def tool_call(event):
        return assistant(event) and any(
            part.get("type") == "tool_use" for part in event["message"]["content"])

    if scenario == "completed":
        user("Reply with the single word: ok")
        until(result)
    elif scenario == "two-turns":
        user("Reply with the single word: one")
        until(result)
        user("Reply with the single word: two")
        until(result)
    elif scenario == "interrupted":
        # Often the answer is complete before the interrupt arrives.
        user(LONG)
        until(assistant)
        interrupt()
        until(result)
    elif scenario == "interrupted-before-output":
        user(LONG)
        interrupt()
        until(result)
    elif scenario == "interrupted-then-next":
        # The same process takes the next prompt after an interrupted turn.
        user(LONG)
        interrupt()
        until(result)
        user("Reply with the single word: next")
        until(result)
    elif scenario == "interrupted-in-tool-allow":
        user(SLOW_TOOL)
        until(tool_call)
        time.sleep(2)
        interrupt()
        until(result)
    elif scenario == "permission-refused":
        user("Create an empty file named made.txt in the current directory with the Bash tool "
             "(`touch made.txt`), then reply done.")
        until(result)
    elif scenario == "process-ended":
        user(LONG)
        until(assistant)
        worker.kill()
    else:
        sys.exit(f"no scenario {scenario}")
    try:
        worker.stdin.close()
    except BrokenPipeError:
        pass
    lines.extend(worker.stdout)
    worker.wait(timeout=60)
    return lines


def scrub(line, repo):
    event = json.loads(line)
    if event.get("type") == "system" and event.get("subtype") == "init":
        event = {k: event[k] for k in INIT_FIELDS if k in event}
    text = json.dumps(event, ensure_ascii=False, separators=(",", ":"))
    text = text.replace(repo, "/work/repo")
    return re.sub(r"/(home|Users)/[^/\"]+", "/home/user", text) + "\n"


def main():
    scenarios = sys.argv[1:] or ["completed", "two-turns", "interrupted",
                                 "interrupted-before-output", "interrupted-then-next",
                                 "interrupted-in-tool-allow",
                                 "permission-refused", "process-ended"]
    with tempfile.TemporaryDirectory() as scratch:
        repo = os.path.join(scratch, "repo")
        os.mkdir(repo)
        subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
        for scenario in scenarios:
            lines = run(scenario, repo)
            with open(os.path.join(HERE, f"{scenario}.jsonl"), "w") as out:
                out.writelines(scrub(line, repo) for line in lines)
            print(scenario, len(lines), "events")


if __name__ == "__main__":
    main()
