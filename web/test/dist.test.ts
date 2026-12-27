import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

function contents(folder: string): Record<string, string> {
  const names = readdirSync(folder).sort();
  return Object.fromEntries(names.map((name) => [name, readFileSync(join(folder, name), "utf8")]));
}

test("web/dist is what tsc makes of web/src", () => {
  const web = fileURLToPath(new URL("..", import.meta.url));
  const fresh = mkdtempSync(join(tmpdir(), "volans-dist-"));
  try {
    execFileSync("tsc", ["-p", join(web, "tsconfig.json"), "--outDir", fresh]);
    assert.deepEqual(contents(join(web, "dist")), contents(fresh));
  } finally {
    rmSync(fresh, { recursive: true });
  }
});
