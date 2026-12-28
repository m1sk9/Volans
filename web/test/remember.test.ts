import assert from "node:assert/strict";
import { test } from "node:test";
import { type Search, SearchMemory } from "../src/remember.ts";

const AUTHOR = `/authors/${"0f".repeat(16)}`;
const SEARCH: Search = {
  path: "/",
  query: "made up",
  scroll: 120,
  chosen: "/works/a?from=search",
  followed: null,
  returning: false,
};

function tab() {
  const values = new Map<string, string>();
  const storage = {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => void values.set(key, value),
    removeItem: (key: string) => void values.delete(key),
  };
  return { values, memory: new SearchMemory(() => storage) };
}

test("a book returns to the search on the page where it was made", () => {
  for (const path of ["/", "/authors", AUTHOR]) {
    const { memory } = tab();
    memory.save({ ...SEARCH, path, returning: true });
    const resumed = memory.resume({ path, navigation: "navigate", searched: false });
    assert.deepEqual(resumed, { ...SEARCH, path });
  }
});

test("going back and reloading bring the search back", () => {
  for (const navigation of ["back_forward", "reload"]) {
    const { memory } = tab();
    memory.save(SEARCH);
    assert.deepEqual(memory.resume({ path: "/", navigation, searched: true }), SEARCH);
  }
});

test("leaving the search forgets the words", () => {
  for (const page of [
    { path: "/", navigation: "navigate", searched: false },
    { path: "/authors", navigation: "navigate", searched: false },
    // Back to before the search.
    { path: "/", navigation: "back_forward", searched: false },
    { path: "/authors", navigation: "back_forward", searched: true },
  ]) {
    const { memory, values } = tab();
    memory.save(SEARCH);
    assert.equal(memory.resume(page), null);
    assert.equal(values.size, 0);
  }
});

test("the page of an author opened from the results does not end the search", () => {
  // The same page can also be where the search was made.
  for (const path of ["/", AUTHOR]) {
    const { memory } = tab();
    const search = { ...SEARCH, path, followed: AUTHOR };
    memory.save(search);
    for (const navigation of ["navigate", "reload", "back_forward"]) {
      assert.equal(memory.resume({ path: AUTHOR, navigation, searched: false }), null);
    }
    assert.deepEqual(memory.resume({ path, navigation: "back_forward", searched: true }), search);

    assert.equal(memory.resume({ path: "/authors", navigation: "navigate", searched: false }), null);
    assert.equal(memory.load(), null);
  }
});

test("each tab has a search of its own", () => {
  const [one, other] = [tab().memory, tab().memory];
  one.save(SEARCH);
  assert.equal(other.load(), null);
  other.forget();
  assert.deepEqual(one.load(), SEARCH);
});

test("without storage nothing is kept and nothing fails", () => {
  const memory = new SearchMemory(() => {
    throw new Error("blocked");
  });
  memory.save(SEARCH);
  assert.equal(memory.load(), null);
  assert.equal(memory.resume({ path: "/", navigation: "reload", searched: true }), null);
});

test("anything but a search made on a list is ignored", () => {
  for (const stored of [
    "{",
    "null",
    "1",
    "{}",
    JSON.stringify({ ...SEARCH, query: "" }),
    JSON.stringify({ ...SEARCH, scroll: "1" }),
    JSON.stringify({ ...SEARCH, path: "//evil.example" }),
    JSON.stringify({ ...SEARCH, path: "javascript:alert(1)" }),
  ]) {
    const { memory, values } = tab();
    values.set("volans.search", stored);
    assert.equal(memory.load(), null);
  }
});
