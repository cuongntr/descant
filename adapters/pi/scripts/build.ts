// Builds the extension the release embeds: dist/descant-pi.js, one JavaScript file with nothing
// to install (D-008). It refuses to build from types generated from another schema than the
// committed one (D-001, early check 4): change the schema, run `npm run generate`, then build.
//
//     npm run build

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { SCHEMA_SHA256 } from "../src/generated/control.ts";
import { schemaFile, schemaHash } from "./generate.ts";

const here = dirname(fileURLToPath(import.meta.url));
export const bundleFile = join(here, "../dist/descant-pi.js");

/** Why the generated types cannot be built from, if they cannot: `null` when they match. */
export function staleTypes(schemaText: string, generatedHash: string): string | null {
  const actual = schemaHash(schemaText);
  if (actual === generatedHash) {
    return null;
  }
  return (
    `src/generated/control.ts was generated from another schema (sha256 ${generatedHash}) ` +
    `than schema/control.schema.json (sha256 ${actual}); run \`npm run generate\``
  );
}

async function main(): Promise<void> {
  const stale = staleTypes(readFileSync(schemaFile, "utf8"), SCHEMA_SHA256);
  if (stale !== null) {
    console.error(`build refused: ${stale}`);
    process.exit(1);
  }
  const built = await build({
    entryPoints: [join(here, "../src/extension.ts")],
    outfile: bundleFile,
    // Kept in memory and written only when it changed: the binary embeds the file, and a new
    // timestamp alone would make cargo build it again.
    write: false,
    bundle: true,
    platform: "node",
    format: "esm",
    target: "node22",
    // pi's own packages are host-provided; only types are imported from them.
    external: ["@earendil-works/*"],
    legalComments: "none",
    banner: {
      js: "// Descant's extension for pi, built by adapters/pi/scripts/build.ts: do not edit.",
    },
    logLevel: "warning",
  });
  const bundle = built.outputFiles[0]!.text;
  let current: string | null = null;
  try {
    current = readFileSync(bundleFile, "utf8");
  } catch {
    // No bundle yet.
  }
  if (current !== bundle) {
    writeFileSync(bundleFile, bundle);
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await main();
}
