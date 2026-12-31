import assert from "node:assert/strict";
import { test } from "node:test";
import { FileParts } from "../src/ranges.ts";

const FILE = Uint8Array.from({ length: 200_000 }, (_, at) => at % 251);

/** A server with one file. `answer` can replace what it says. */
function server(answer?: (range: string) => Response | undefined) {
  const asked: string[] = [];
  const get = async (_: unknown, init?: RequestInit): Promise<Response> => {
    const range = new Headers(init?.headers).get("Range") ?? "";
    asked.push(range);
    const [begin = 0, last = 0] = range.replace("bytes=", "").split("-").map(Number);
    const body = FILE.slice(begin, last + 1);
    return (
      answer?.(range) ??
      new Response(body, {
        status: 206,
        headers: { "Content-Range": `bytes ${begin}-${last}/${FILE.length}` },
      })
    );
  };
  return { asked, get: get as typeof fetch };
}

function parts(get: typeof fetch, limit = 1_000_000): FileParts {
  return new FileParts("/file", limit, new AbortController().signal, get);
}

async function fails(work: Promise<unknown>): Promise<boolean> {
  return work.then(
    () => false,
    () => true,
  );
}

test("only the parts asked for are requested, and the start only once", async () => {
  const { asked, get } = server();
  const file = parts(get);

  assert.equal(await file.open(), FILE.length);
  assert.deepEqual(await file.read(0, 100), FILE.slice(0, 100));
  assert.deepEqual(await file.read(60_000, 80_000), FILE.slice(60_000, 80_000));
  assert.deepEqual(await file.read(190_000, 200_000), FILE.slice(190_000));

  assert.deepEqual(asked, ["bytes=0-65535", "bytes=65536-79999", "bytes=190000-199999"]);
  assert.equal(file.trouble, undefined);
});

test("a file that needs more than the limit is given up without asking for it", async () => {
  const { asked, get } = server();
  const file = parts(get, 100_000);
  await file.open();

  assert.equal(await fails(file.read(100_000, 200_000)), true);

  assert.equal(file.trouble, "large");
  assert.equal(asked.length, 1);
});

test("a part that does not arrive whole is a passing trouble", async () => {
  const answers = [
    () => new Response("<html>", { status: 200 }),
    () => new Response(null, { status: 403 }),
    () =>
      new Response(FILE.slice(0, 10), {
        status: 206,
        headers: { "Content-Range": `bytes 0-65535/${FILE.length}` },
      }),
    () => {
      throw new TypeError("no network");
    },
  ];
  for (const answer of answers) {
    const file = parts(server(answer).get);
    assert.equal(await fails(file.open()), true);
    assert.equal(file.trouble, "away");
    assert.equal(file.isWaiting, false);
  }
});
