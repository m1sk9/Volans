import assert from "node:assert/strict";
import { test } from "node:test";
import {
  Changes,
  Line,
  authorOn,
  backOf,
  beforeOf,
  bookOf,
  canOutlive,
  labelOf,
  reportOf,
} from "../src/hiding.ts";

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
  assert.equal(reportOf("Sea", false, 204), "Shown again: “Sea”");
  for (const [status, reason] of [
    [0, "server"],
    [500, "server"],
    [422, "server"],
    [302, "sign-in"],
    [403, "sign-in"],
    [404, "no longer"],
  ] as const) {
    const report = reportOf("Sea", true, status);
    assert.equal(report.startsWith("Failed to hide."), true);
    assert.equal(report.includes(reason), true);
  }
});

test("the author of a book leads to the side where the book is", () => {
  assert.equal(authorOn("/authors/1", true), "/hidden/authors/1");
  assert.equal(authorOn("/hidden/authors/1", true), "/hidden/authors/1");
  assert.equal(authorOn("/hidden/authors/1", false), "/authors/1");
  assert.equal(authorOn("/authors/1", false), "/authors/1");
});

test("a failure does not name the book", () => {
  for (const status of [0, 302, 403, 404, 422, 500]) {
    assert.equal(reportOf("Sea", true, status).includes("Sea"), false);
    assert.equal(reportOf("Sea", false, status).startsWith("Failed to show."), true);
  }
});

test("jobs run one at a time, in the order they were added", async () => {
  const line = new Line();
  const events: string[] = [];
  const job = (name: string, turns: number) => async () => {
    events.push(`${name} starts`);
    for (let turn = 0; turn < turns; turn += 1) {
      await Promise.resolve();
    }
    events.push(`${name} ends`);
    return name;
  };
  const results = [line.add(job("slow", 20)), line.add(job("fast", 0))];
  assert.equal(line.isBusy, true);
  assert.deepEqual(await Promise.all(results), ["slow", "fast"]);
  assert.deepEqual(events, ["slow starts", "slow ends", "fast starts", "fast ends"]);
  assert.equal(line.isBusy, false);
});

test("a job that fails does not hold up the next one", async () => {
  const line = new Line();
  const failed = line.add(() => Promise.reject(new Error("failed")));
  const next = line.add(() => Promise.resolve("next"));
  assert.equal(await failed.catch(() => "failed"), "failed");
  assert.equal(await next, "next");
  assert.equal(line.isBusy, false);
});

test("only an answer that tells how it was before is read", () => {
  const before = { changed: true, kept: ["a", "b"], rule: true };
  assert.deepEqual(beforeOf({ ...before, more: 1 }), before);
  for (const answer of [
    null,
    "",
    [],
    {},
    { changed: true, kept: ["a"] },
    { changed: true, kept: [1], rule: true },
    { changed: true, kept: "a", rule: true },
    { changed: 1, kept: [], rule: true },
    { works: [], folder: false },
  ]) {
    assert.equal(beforeOf(answer), null);
  }
});

test("a request that changed something is taken back with what it kept", () => {
  assert.deepEqual(backOf({ changed: true, kept: ["a"], rule: true }), { kept: ["a"], rule: true });
  assert.deepEqual(backOf({ changed: true, kept: [], rule: false }), { kept: [], rule: false });
});

test("a request that changed nothing, or was not answered, is followed by the opposite one", () => {
  assert.equal(backOf({ changed: false, kept: ["a", "b"], rule: true }), undefined);
  assert.equal(backOf({ changed: false, kept: [], rule: false }), undefined);
  assert.equal(backOf(null), undefined);
  assert.equal(backOf(undefined), undefined);
});

test("the button of a book names its ID and that of an author does not", () => {
  assert.equal(bookOf("/api/works/0a1b/hidden"), "0a1b");
  assert.equal(bookOf("/api/authors/0a1b/hidden"), null);
  assert.equal(bookOf("/api/works/0a1b/hidden/more"), null);
  assert.equal(bookOf(""), null);
});

test("a request too large to outlive the page is sent as an ordinary one", () => {
  const body = (books: number) =>
    JSON.stringify({ hidden: false, back: { kept: Array<string>(books).fill("0".repeat(32)), rule: true } });
  assert.equal(canOutlive(body(0)), true);
  assert.equal(canOutlive(body(1500)), true);
  assert.equal(canOutlive(body(1900)), false);
  assert.equal(canOutlive("本".repeat(25_000)), false);
});
