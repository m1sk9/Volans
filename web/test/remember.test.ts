import assert from "node:assert/strict";
import { test } from "node:test";
import { type Place, newId } from "../src/place.ts";
import { type Search, SearchMemory } from "../src/remember.ts";

const AUTHOR = `/authors/${"0f".repeat(16)}`;
const ID = "0123456789abcdef";
const PLACE: Place = {
  path: "/",
  opened: "/works/a",
  card: "/works/a#page=2",
  section: "files",
  top: 80,
  left: 0,
  scroll: 120,
  shelf: 0,
  width: 390,
  height: 800,
  covers: true,
};
const SEARCH: Search = {
  id: ID,
  path: "/",
  query: "made up",
  hidden: false,
  scroll: 120,
  chosen: `/works/a?search=${ID}`,
  followed: null,
  place: PLACE,
  before: null,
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

test("a search is found by its ID on every kind of list", () => {
  for (const path of ["/", "/authors", AUTHOR, "/hidden", "/hidden/authors", `/hidden${AUTHOR}`]) {
    const { memory } = tab();
    memory.save({ ...SEARCH, path });
    assert.deepEqual(memory.load(ID), { ...SEARCH, path });
    assert.equal(memory.load(newId()), null);
    assert.equal(memory.load(null), null);
  }
});

test("only the five searches used last are kept", () => {
  const { memory } = tab();
  const ids = Array.from({ length: 6 }, newId);
  assert.equal(new Set(ids).size, 6);
  for (const id of ids.slice(0, 5)) {
    memory.save({ ...SEARCH, id });
  }
  memory.save({ ...SEARCH, id: ids[0]!, scroll: 7 });
  memory.save({ ...SEARCH, id: ids[5]! });
  assert.deepEqual(
    ids.map((id) => memory.load(id) !== null),
    [true, false, true, true, true, true],
  );
  assert.equal(memory.load(ids[0]!)?.scroll, 7);
});

test("the search to return to is given once", () => {
  const { memory } = tab();
  memory.save(SEARCH);
  assert.equal(memory.takeNext(), null);
  memory.returnTo(ID);
  assert.deepEqual(memory.takeNext(), SEARCH);
  assert.equal(memory.takeNext(), null);
});

test("nothing is left in the storage after the last search", () => {
  for (const end of ["drop", "clear"] as const) {
    const { memory, values } = tab();
    memory.save(SEARCH);
    memory.returnTo(ID);
    memory[end](ID);
    assert.equal(values.size, 0);
  }
});

test("each tab has searches of its own", () => {
  const [one, other] = [tab().memory, tab().memory];
  one.save(SEARCH);
  assert.equal(other.load(ID), null);
  other.clear();
  assert.deepEqual(one.load(ID), SEARCH);
});

test("without storage nothing is kept and nothing fails", () => {
  const memory = new SearchMemory(() => {
    throw new Error("blocked");
  });
  memory.save(SEARCH);
  memory.returnTo(ID);
  assert.equal(memory.load(ID), null);
  assert.equal(memory.takeNext(), null);
});

test("anything but a search made on a list is ignored", () => {
  const { memory, values } = tab();
  memory.save(SEARCH);
  const [key] = values.keys();
  for (const stored of ["{", "null", "1", "{}", '{"searches":1}', '{"searches":[null,1,{}]}']) {
    values.set(key!, stored);
    assert.equal(memory.load(ID), null);
  }
  for (const wrong of [
    { id: "made up" },
    { query: "" },
    { query: " \u3000\t" },
    { scroll: "1" },
    { path: "//evil.example" },
    { path: "javascript:alert(1)" },
  ]) {
    values.set(key!, JSON.stringify({ searches: [{ ...SEARCH, ...wrong }], next: ID }));
    assert.equal(memory.load(ID), null);
    assert.equal(memory.takeNext(), null);
  }
});

test("a search kept before hidden books could be included is one without them", () => {
  const { values, memory } = tab();
  const { hidden: _, ...old } = SEARCH;
  values.set("volans.searches", JSON.stringify({ searches: [old, null, "wave"], next: ID }));
  assert.deepEqual(memory.load(ID), SEARCH);
  assert.deepEqual(memory.takeNext(), SEARCH);
  memory.save({ ...SEARCH, hidden: true });
  assert.equal(memory.load(ID)?.hidden, true);
});
