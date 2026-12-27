import assert from "node:assert/strict";
import { test } from "node:test";
import { Renewer } from "../src/renewal.ts";

const settled = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));

function fake(bytes = 0) {
  const copy = {
    bytes,
    destroyed: 0,
    loaded: () => copy.bytes,
    destroy: () => {
      copy.destroyed += 1;
    },
  };
  return copy;
}

test("one copy serves until it has taken in its budget", async () => {
  const first = fake(30);
  const renewer = new Renewer(first, () => Promise.reject(new Error("not needed")), 100);
  first.bytes = 129;
  renewer.acquire().release();
  await settled();
  assert.equal(renewer.acquire().value, first);
  assert.equal(first.destroyed, 0);
});

test("the old copy serves until the new one is ready and lives until its last user is gone", async () => {
  const [first, second] = [fake(), fake()];
  let opened = 0;
  let ready = (): void => {};
  const open = async () => {
    opened += 1;
    await new Promise<void>((resolve) => {
      ready = resolve;
    });
    return second;
  };
  const renewer = new Renewer(first, open, 100);
  const shown = renewer.acquire();
  first.bytes = 100;
  const next = renewer.acquire();
  assert.equal(next.value, first);
  renewer.acquire().release();
  assert.equal(opened, 1);

  ready();
  await settled();
  assert.equal(renewer.acquire().value, second);
  shown.release();
  shown.release();
  assert.equal(first.destroyed, 0);
  next.release();
  assert.equal(first.destroyed, 1);
  assert.equal(second.destroyed, 0);
});

test("an unused old copy is destroyed as soon as it is replaced", async () => {
  const [first, second] = [fake(), fake()];
  const renewer = new Renewer(first, async () => second, 100);
  first.bytes = 100;
  renewer.acquire().release();
  await settled();
  assert.equal(first.destroyed, 1);
});

test("after a failure the old copy stays, and the next try waits for another budget", async () => {
  const first = fake();
  let opened = 0;
  const open = async () => {
    opened += 1;
    throw new Error("offline");
  };
  const renewer = new Renewer(first, open, 100);
  for (const [bytes, tries] of [[100, 1], [199, 1], [200, 2]] as const) {
    first.bytes = bytes;
    const { value, release } = renewer.acquire();
    assert.equal(value, first);
    release();
    await settled();
    assert.equal(opened, tries);
  }
  assert.equal(first.destroyed, 0);
});
