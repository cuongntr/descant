// The build refuses types generated from another schema (D-001, early check 4).

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { bundleFile, staleTypes } from "../scripts/build.ts";
import { schemaFile, schemaHash } from "../scripts/generate.ts";
import { SCHEMA_SHA256 } from "../src/generated/control.ts";

const here = dirname(fileURLToPath(import.meta.url));

test("the committed types were generated from the committed schema", () => {
  assert.equal(staleTypes(readFileSync(schemaFile, "utf8"), SCHEMA_SHA256), null);
});

test("types generated from another schema are named stale, with the fix", () => {
  const text = readFileSync(schemaFile, "utf8");
  const other = text.replace(/"x-protocol": \d+/, '"x-protocol": 999');
  assert.notEqual(other, text);
  const stale = staleTypes(other, schemaHash(text));
  assert.match(stale ?? "", /run `npm run generate`/);
});

test("the build fails when the schema changed and the types were not generated again", () => {
  const dir = mkdtempSync(join(tmpdir(), "descant-pi-build-"));
  const changed = join(dir, "control.schema.json");
  const schema = JSON.parse(readFileSync(schemaFile, "utf8"));
  // A new parameter of `send`, as a contract change would add one.
  schema.$defs.SendParams.properties.urgent = { type: "boolean" };
  writeFileSync(changed, JSON.stringify(schema, null, 2));
  const before = statSync(bundleFile).mtimeMs;
  const built = spawnSync(process.execPath, [join(here, "../scripts/build.ts")], {
    env: { ...process.env, DESCANT_SCHEMA_FILE: changed },
    encoding: "utf8",
  });
  assert.equal(built.status, 1, built.stderr);
  assert.match(built.stderr, /build refused: .*run `npm run generate`/);
  assert.equal(statSync(bundleFile).mtimeMs, before, "the bundle was written");
});
