import assert from "node:assert/strict";
import { test } from "node:test";
import { Undrawn, VersionList, versionsIn } from "../src/undrawn.ts";

function memory() {
  const values = new Map<string, string>();
  return () => ({
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => void values.set(key, value),
  });
}

const blocked = (): never => {
  throw new Error("blocked");
};

test("a card names the versions of its PDFs", () => {
  assert.deepEqual(versionsIn("a/1 b/2"), ["a/1", "b/2"]);
  assert.deepEqual(versionsIn(""), []);
  assert.deepEqual(versionsIn(undefined), []);
});

test("an author goes on to the next PDF when one cannot be drawn", () => {
  const undrawn = new Undrawn(memory(), memory());
  assert.equal(undrawn.choose(["a/1", "b/2"]), "a/1");
  undrawn.fail("a/1");
  assert.equal(undrawn.choose(["a/1", "b/2"]), "b/2");
  undrawn.settle("b/2");
  assert.equal(undrawn.choose(["a/1", "b/2"]), undefined);
});

test("a PDF that failed is not tried on later visits until it changes", () => {
  const lasting = memory();
  new Undrawn(lasting, memory()).fail("a/1");

  const later = new Undrawn(lasting, memory());
  assert.equal(later.choose(["a/1"]), undefined);
  assert.equal(later.choose(["a/2"]), "a/2");
});

test("a server that was away is not held against the PDF", () => {
  const [lasting, tab] = [memory(), memory()];
  const undrawn = new Undrawn(lasting, tab);
  undrawn.miss("a/1");
  assert.equal(undrawn.choose(["a/1"]), undefined);
  assert.equal(undrawn.choose(["b/1"]), "b/1");

  undrawn.retry();
  assert.equal(undrawn.choose(["a/1"]), "a/1");
  assert.equal(new Undrawn(lasting, tab).choose(["a/1"]), "a/1");
});

test("after three failures in a row to reach the server, nothing is tried", () => {
  const undrawn = new Undrawn(memory(), memory());
  undrawn.miss("a/1");
  undrawn.miss("b/1");
  undrawn.settle("c/1");
  undrawn.miss("d/1");
  undrawn.miss("e/1");
  assert.equal(undrawn.choose(["f/1"]), "f/1");
  undrawn.miss("f/1");
  assert.equal(undrawn.choose(["g/1"]), undefined);
  undrawn.retry();
  assert.equal(undrawn.choose(["g/1"]), "g/1");
});

test("a PDF that took the page down is left alone in that tab only", () => {
  const [lasting, tab] = [memory(), memory()];
  new Undrawn(lasting, tab).start("a/1");

  for (let visit = 0; visit < 2; visit += 1) {
    assert.equal(new Undrawn(lasting, tab).choose(["a/1"]), undefined);
  }
  assert.equal(new Undrawn(lasting, memory()).choose(["a/1"]), "a/1");
});

test("a PDF given up in the middle is tried again", () => {
  const tab = memory();
  const undrawn = new Undrawn(memory(), tab);
  undrawn.start("a/1");
  undrawn.stop("a/1");
  assert.equal(new Undrawn(memory(), tab).choose(["a/1"]), "a/1");
});

test("without storage, failures are remembered for the page", () => {
  const undrawn = new Undrawn(blocked, blocked);
  undrawn.fail("a/1");
  assert.equal(undrawn.choose(["a/1", "b/1"]), "b/1");
});

test("the browser keeps only the latest failures", () => {
  const open = memory();
  const list = new VersionList("key", open);
  for (let number = 0; number < 310; number += 1) {
    list.add(`${number}/1`);
  }
  assert.equal(new VersionList("key", open).has("0/1"), false);
  assert.equal(new VersionList("key", open).has("309/1"), true);
});
