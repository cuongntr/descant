// Descant's extension for pi (FEAT-002 design, "Workers" and "Agent tools"), loaded into every
// pi worker with `-e` and nothing else of the Human's. It registers the agent tools as the
// committed schema defines them, each one call of the control channel with the worker's
// credential; and, for a role that refuses permissions, asks before each call of a tool that
// does more than read, which the daemon answers no, so the call is blocked and the refusal is
// in the team's record.
//
// The daemon gives it, in the worker's environment: DESCANT_STATE_DIR, DESCANT_CREDENTIAL_FILE,
// DESCANT_TOOLS (the tools it registers, their names joined by commas, chosen from the worker's
// role at its launch: FEAT-004 design, "Tools and commands"; every tool of the schema's `x-tools`
// when it is unset), DESCANT_PERMISSIONS (`refuse` or `allow`; anything else refuses), and
// DESCANT_WRITER (`1` for a worker of a writing role, in its own copy; unset for any other).
//
// A writer refusing permissions commits in its copy without asking (FEAT-004 design, "A
// writer's launch"): its `edit` and `write` calls, and a `bash` call that is one plain `git add`,
// `commit`, `status`, `diff` or `log` ([`plainGit`]), go on without the question; every other
// call is asked, and refused, as for any refusing role.
//
// In the Human's own pi session, the loader `descant setup` writes calls it with the state
// directory and the `descant` binary, and with no worker credential it runs attended
// (attended.ts).

import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { attended, type AttendedOptions } from "./attended.ts";
import { call, CallError, endpointFromEnv } from "./control.ts";
import { TOOLS } from "./generated/control.ts";

/** pi's own tools that only read: a refusing role runs them without asking. */
export const READ_ONLY_TOOLS: readonly string[] = ["read", "grep", "find", "ls"];

/** pi's own tools a writer refusing permissions runs without asking, besides `bash` for Git. */
export const WRITER_TOOLS: readonly string[] = ["edit", "write"];

/** The Git commands a writer refusing permissions runs without asking. */
export const WRITER_GIT: readonly string[] = ["add", "commit", "status", "diff", "log"];

/** Characters a command may hold outside quotes, besides spaces and tabs between its words. */
const PLAIN = /^[A-Za-z0-9._\/:@%+,=-]$/;

/** Characters refused anywhere in a command, quoted or not: what expands or escapes in a shell
 * (`$`, a backtick, a backslash, `!`), and every control character, a newline included. */
const NEVER = /[$`\\!\u0000-\u001f\u007f]/;

/** Options of a Git subcommand that are refused: they name another repository or working tree,
 * set configuration, or write a file of their choosing (`--output`). */
const REFUSED_OPTIONS = [
  "-c", "-C", "--git-dir", "--work-tree", "--output", "--exec-path", "--namespace",
  "--config-env", "--super-prefix",
];

/**
 * The words of `command` as a shell would split it, when it is one simple command of plain
 * words: separated by spaces or tabs, each made of plain characters and of quoted parts, in
 * single or double quotes, whose text is taken as it is. `null` for anything else: an
 * unterminated quote, or any character a shell gives a meaning outside quotes (a pipe, `;`,
 * `&`, a redirect, a parenthesis, a brace, a glob, `~`, `#`), or one refused anywhere.
 *
 * A quoted `;`, `|`, `&`, `<` or `>` is taken: inside quotes a shell gives them no meaning, so
 * `git commit -m "a;b"` is one command with the message `a;b`. What would still mean something
 * inside double quotes (`$`, a backtick, a backslash) is refused everywhere, so no quoted text
 * expands.
 */
export function words(command: string): string[] | null {
  if (NEVER.test(command.replace(/\t/g, " "))) {
    return null;
  }
  const out: string[] = [];
  let word: string | null = null;
  let i = 0;
  while (i < command.length) {
    const c = command[i]!;
    if (c === " " || c === "\t") {
      if (word !== null) out.push(word);
      word = null;
      i += 1;
    } else if (c === "'" || c === '"') {
      const end = command.indexOf(c, i + 1);
      if (end < 0) return null;
      word = (word ?? "") + command.slice(i + 1, end);
      i = end + 1;
    } else if (PLAIN.test(c)) {
      word = (word ?? "") + c;
      i += 1;
    } else {
      return null;
    }
  }
  if (word !== null) out.push(word);
  return out;
}

/**
 * Whether `command` is one plain Git command a writer runs without asking: `git`, unquoted and
 * first, so with nothing in front of it (no variable assignment, no option of Git's own such as
 * `-C`, `-c`, `--git-dir` or `--work-tree`), then one of [`WRITER_GIT`], unquoted, then
 * arguments none of which is a refused option. Anything this cannot read for sure is not.
 */
export function plainGit(command: unknown): boolean {
  if (typeof command !== "string") return false;
  const split = words(command);
  if (split === null || split.length < 2) return false;
  // The first two as written: neither may be quoted or joined to anything.
  const [git, sub] = command.trim().split(/[ \t]+/);
  if (git !== "git" || split[0] !== "git" || sub !== split[1] || !WRITER_GIT.includes(sub!)) {
    return false;
  }
  return split.slice(2).every(
    (arg) =>
      !REFUSED_OPTIONS.some(
        (option) =>
          arg === option ||
          arg.startsWith(`${option}=`) ||
          // A short option joined to its value, as `-C/x` or `-cname=value`.
          (option.length === 2 && arg.startsWith(option)),
      ),
  );
}

/** Why a call of a refusing role's worker was blocked. */
export const REFUSAL =
  "Descant refused this: the role of this worker refuses permissions, so it may only read files and use Descant's tools";

/**
 * Why a call of a refusing writer was blocked: what it may do without asking, so that it runs
 * its Git commands as they go through.
 */
export const WRITER_REFUSAL =
  "Descant refused this: the role of this worker refuses permissions. As a writer it may read files, " +
  "edit and write files, use Descant's tools, and run one plain Git command at a time: `git add`, " +
  "`git commit`, `git status`, `git diff` or `git log`, each as a command of its own, not joined " +
  "to another with `&&` or `;`, and without `cd` or `git -C`";

/** The title of the question a refusing role asks; the daemon answers it no. */
export const PERMISSION_TITLE = "descant: permission";

type ToolName = keyof typeof TOOLS;

/** What a tool call answers: the method's result, or the tool error, as JSON text. */
function answer(value: unknown, isError: boolean) {
  return {
    content: [{ type: "text" as const, text: JSON.stringify(value) }],
    details: {},
    ...(isError ? { isError: true } : {}),
  };
}

export default function descant(pi: ExtensionAPI, options?: AttendedOptions): void {
  if (options !== undefined) {
    // A worker has its own copy, loaded with `-e`: the loader adds nothing to it.
    if (!process.env["DESCANT_CREDENTIAL_FILE"]) {
      attended(pi, options);
    }
    return;
  }
  const endpoint = endpointFromEnv(process.env);
  const refuse = process.env["DESCANT_PERMISSIONS"] !== "allow";
  const writer = process.env["DESCANT_WRITER"] === "1";
  const chosen = process.env["DESCANT_TOOLS"]?.split(",");

  for (const name of Object.keys(TOOLS) as ToolName[]) {
    if (chosen !== undefined && !chosen.includes(name)) {
      continue;
    }
    const tool = TOOLS[name];
    const takes = Object.keys("properties" in tool.parameters ? tool.parameters.properties : {});
    pi.registerTool({
      name,
      label: `Descant ${name}`,
      description: tool.description,
      // The schema's own JSON Schema, which pi validates arguments against.
      parameters: tool.parameters as never,
      async execute(_toolCallId, params) {
        const given = (params ?? {}) as Record<string, unknown>;
        // A parameter beyond those listed is refused before any call, as `descant mcp` does.
        const extra = Object.keys(given).find((key) => !takes.includes(key));
        if (extra !== undefined) {
          return answer({ message: `the arguments of \`${name}\`: unknown field \`${extra}\`` }, true);
        }
        try {
          return answer(await call(endpoint, tool.method, given), false);
        } catch (e) {
          const error = e instanceof CallError ? e.toolError : { message: String(e) };
          return answer(error, true);
        }
      },
    });
  }

  if (refuse) {
    pi.on("tool_call", async (event, ctx) => {
      if (READ_ONLY_TOOLS.includes(event.toolName) || Object.hasOwn(TOOLS, event.toolName)) {
        return undefined;
      }
      if (writer && WRITER_TOOLS.includes(event.toolName)) {
        return undefined;
      }
      const input = (event as { input?: { command?: unknown } }).input;
      if (writer && event.toolName === "bash" && plainGit(input?.command)) {
        return undefined;
      }
      // Only the tool's name goes to the daemon: its input is the agent's text.
      const allowed = await ctx.ui.confirm(PERMISSION_TITLE, event.toolName);
      if (allowed) {
        return undefined;
      }
      return { block: true, reason: writer ? WRITER_REFUSAL : REFUSAL };
    });
  }
}
