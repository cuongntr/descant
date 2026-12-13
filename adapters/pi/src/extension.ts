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
// when it is unset), and DESCANT_PERMISSIONS (`refuse` or `allow`; anything else refuses).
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
      // Only the tool's name goes to the daemon: its input is the agent's text.
      const allowed = await ctx.ui.confirm(PERMISSION_TITLE, event.toolName);
      if (allowed) {
        return undefined;
      }
      return {
        block: true,
        reason:
          "Descant refused this: the role of this worker refuses permissions, so it may only read files and use Descant's tools",
      };
    });
  }
}
