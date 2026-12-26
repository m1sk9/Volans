import { mkdirSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { crc32, deflateSync } from "node:zlib";

const GLYPHS = [
  "111101101101111",
  "010110010010111",
  "111001111100111",
  "111001111001111",
  "101101111001001",
  "111100111001111",
  "111100111101111",
  "111001001001001",
  "111101111101111",
  "111101111001111",
];
const WIDTH = 600;
const HEIGHT = 850;
const DOT = 40;
const BORDER = 6;
const INK = [40, 44, 52];

const WORKS = [
  { path: "作者 A/見本 1", pages: 12, paper: [250, 240, 220] },
  { path: "作者 A/見本 2", pages: 3, paper: [220, 240, 250] },
  { path: "作者 B/見本 10", pages: 5, paper: [225, 245, 225] },
];

function uint32(value) {
  const bytes = Buffer.alloc(4);
  bytes.writeUInt32BE(value);
  return bytes;
}

function chunk(type, data) {
  const body = Buffer.concat([Buffer.from(type), data]);
  return Buffer.concat([uint32(data.length), body, uint32(crc32(body))]);
}

function isInk(x, y, digits) {
  if (x < BORDER || y < BORDER || x >= WIDTH - BORDER || y >= HEIGHT - BORDER) {
    return true;
  }
  const column = Math.floor((x - (WIDTH - (digits.length * 4 - 1) * DOT) / 2) / DOT);
  const line = Math.floor((y - (HEIGHT - 5 * DOT) / 2) / DOT);
  if (line < 0 || line >= 5 || column < 0 || column % 4 === 3) {
    return false;
  }
  return GLYPHS[digits[Math.floor(column / 4)]]?.[line * 3 + (column % 4)] === "1";
}

function numberedPage(number, paper) {
  const digits = String(number);
  const pixels = Buffer.alloc(HEIGHT * (1 + WIDTH * 3));
  for (let y = 0; y < HEIGHT; y += 1) {
    for (let x = 0; x < WIDTH; x += 1) {
      pixels.set(isInk(x, y, digits) ? INK : paper, y * (1 + WIDTH * 3) + 1 + x * 3);
    }
  }
  return Buffer.concat([
    Buffer.from("\x89PNG\r\n\x1a\n", "latin1"),
    chunk("IHDR", Buffer.concat([uint32(WIDTH), uint32(HEIGHT), Buffer.from([8, 2, 0, 0, 0])])),
    chunk("IDAT", deflateSync(pixels)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

const root = process.argv[2];
if (!root) {
  console.error("usage: node tools/make-sample.mjs <folder>");
  process.exit(2);
}
// Not left at the current time: the scanner would defer the folders as copies
// in progress.
const settled = new Date(Date.now() - 10 * 60 * 1000);
for (const { path, pages, paper } of WORKS) {
  const folder = join(root, path);
  mkdirSync(folder, { recursive: true });
  for (let number = 1; number <= pages; number += 1) {
    const file = join(folder, `${number}.png`);
    writeFileSync(file, numberedPage(number, paper));
    utimesSync(file, settled, settled);
  }
  utimesSync(folder, settled, settled);
}
