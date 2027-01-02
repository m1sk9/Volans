import assert from "node:assert/strict";
import { test } from "node:test";
import { Changes, authorOn, changedOf, labelOf, reportOf } from "../src/hiding.ts";

function browser() {
  const values = new Map<string, string>();
  const storage = {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => void values.set(key, value),
  };
  return { values, page: () => new Changes(() => storage) };
}

test("a list is stale once anything was hidden or shown in any tab", () => {
  const { page } = browser();
  const [list, other] = [page(), page()];
  assert.equal(list.isStale(), false);
  other.mark();
  assert.equal(list.isStale(), true);
  const next = page();
  assert.equal(next.isStale(), false);
  next.mark();
  assert.equal(next.isStale(), true);
});

test("only a random value is stored", () => {
  const { values, page } = browser();
  page().mark();
  assert.equal(/^[0-9a-f]{16}$/.test([...values.values()].join()), true);
});

test("every kept list is stale when the browser blocks the storage", () => {
  const changes = new Changes(() => {
    throw new Error("blocked");
  });
  changes.mark();
  assert.equal(changes.isStale(), true);
});

test("a button says what it does next and whether that takes something back", () => {
  assert.equal(labelOf(false, false, "Sea"), "Hide Sea");
  assert.equal(labelOf(true, true, "Sea"), "Show Sea again");
  assert.equal(labelOf(true, false, "Sea"), "Show Sea");
  assert.equal(labelOf(false, true), "Hide again");
});

test("only the answer of a change that was made counts as done", () => {
  assert.equal(reportOf("Sea", true, 200), "Hidden: “Sea”");
  assert.equal(reportOf("Sea", false, 200), "Shown again: “Sea”");
  for (const [status, reason] of [
    [0, "server"],
    [500, "server"],
    [204, "server"],
    [302, "sign-in"],
    [403, "sign-in"],
    [404, "no longer"],
  ] as const) {
    const report = reportOf("Sea", true, status);
    assert.equal(report.startsWith("Failed to hide.") && report.endsWith("“Sea”"), true);
    assert.equal(report.includes(reason), true);
  }
});

test("the author of a book leads to the side where the book is", () => {
  assert.equal(authorOn("/authors/1", true), "/hidden/authors/1");
  assert.equal(authorOn("/hidden/authors/1", true), "/hidden/authors/1");
  assert.equal(authorOn("/hidden/authors/1", false), "/authors/1");
  assert.equal(authorOn("/authors/1", false), "/authors/1");
});

test("only an answer that names what was changed can be sent back", () => {
  const changed = { works: ["a", "b"], folder: true };
  assert.deepEqual(changedOf({ ...changed, more: 1 }), changed);
  assert.deepEqual(changedOf({ works: [], folder: false }), { works: [], folder: false });
  for (const answer of [null, "", [], {}, { works: ["a"] }, { works: [1], folder: true }, { works: "a", folder: true }]) {
    assert.equal(changedOf(answer), null);
  }
});
