import assert from "node:assert/strict";
import { test } from "node:test";
import { PageCache } from "../src/pages.ts";

const settled = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));

test("a page is opened once and reused while it is in reach", async () => {
  const opened: number[] = [];
  const released: number[] = [];
  const cache = new PageCache(async (page) => {
    opened.push(page);
    return { page, release: () => released.push(page) };
  });

  const first = await cache.get(5);
  assert.equal(await cache.get(5), first);
  await cache.get(6);
  cache.keepOnly([6, 7]);
  await settled();

  assert.deepEqual(opened, [5, 6]);
  assert.deepEqual(released, [5]);
});

test("leaving aborts a page on its way, and one that still arrives is released", async () => {
  const released: number[] = [];
  let arrive = (): void => {};
  let aborted = false;
  const cache = new PageCache(async (page, signal) => {
    signal.addEventListener("abort", () => {
      aborted = true;
    });
    await new Promise<void>((resolve) => {
      arrive = resolve;
    });
    return { release: () => released.push(page) };
  });

  const page = cache.get(1);
  cache.keepOnly([50]);
  assert.equal(aborted, true);
  arrive();
  await page;
  await settled();
  assert.deepEqual(released, [1]);
});

test("a failed page is tried again", async () => {
  let attempts = 0;
  const cache = new PageCache(async () => {
    attempts += 1;
    if (attempts === 1) {
      throw new Error("offline");
    }
    return { release: () => {} };
  });

  await cache.get(1).catch(() => {});
  await cache.get(1);

  assert.equal(attempts, 2);
});
