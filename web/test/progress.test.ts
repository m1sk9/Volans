import assert from "node:assert/strict";
import { test } from "node:test";
import { ProgressSaver } from "../src/progress.ts";

const wait = (ms: number): Promise<void> => new Promise((resolve) => setTimeout(resolve, ms));

test("only the last page of a quick run is sent", async () => {
  const sent: number[] = [];
  const saver = new ProgressSaver(1, async (page) => void sent.push(page), 5);

  saver.turnedTo(2);
  saver.turnedTo(3);
  saver.turnedTo(4);
  await wait(50);

  assert.deepEqual(sent, [4]);
});

test("flushing sends at once, and only once", async () => {
  const sent: number[] = [];
  const saver = new ProgressSaver(1, async (page) => void sent.push(page));

  saver.turnedTo(2);
  await Promise.all([saver.flush(), saver.flush()]);

  assert.deepEqual(sent, [2]);
});

test("nothing is sent when the page did not change", async () => {
  const sent: number[] = [];
  const saver = new ProgressSaver(3, async (page) => void sent.push(page));

  await saver.flush();
  saver.turnedTo(4);
  saver.turnedTo(3);
  await saver.flush();

  assert.deepEqual(sent, []);
});

test("a page that could not be sent is sent by the next flush", async () => {
  const sent: number[] = [];
  let online = false;
  const saver = new ProgressSaver(1, async (page) => {
    if (!online) {
      throw new Error("offline");
    }
    sent.push(page);
  });

  saver.turnedTo(2);
  await saver.flush();
  online = true;
  await saver.flush();

  assert.deepEqual(sent, [2]);
});
