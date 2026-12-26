import assert from "node:assert/strict";
import { test } from "node:test";
import { PageCache } from "../src/pages.ts";

test("neighbours are loaded after the page itself and reused", async () => {
  const loaded: number[] = [];
  const pages = new PageCache(10, async (page) => {
    loaded.push(page);
    return new Blob([]);
  });

  await pages.open(5);
  assert.deepEqual(loaded, [5, 6, 7, 4]);

  await pages.open(6);
  assert.deepEqual(loaded, [5, 6, 7, 4, 8]);
});

test("jumping away aborts the loads that are out of range", async () => {
  const aborted: number[] = [];
  const pages = new PageCache(100, (page, signal) => {
    if (page === 50) {
      return Promise.resolve(new Blob([]));
    }
    return new Promise((_, reject) => {
      signal.addEventListener("abort", () => {
        aborted.push(page);
        reject(new Error("aborted"));
      });
    });
  });

  pages.open(1).catch(() => {});
  await pages.open(50);

  assert.deepEqual(aborted, [1]);
});

test("a failed page is tried again", async () => {
  let attempts = 0;
  const pages = new PageCache(1, async () => {
    attempts += 1;
    if (attempts === 1) {
      throw new Error("offline");
    }
    return new Blob([]);
  });

  await pages.open(1).catch(() => {});
  await pages.open(1);

  assert.equal(attempts, 2);
});
