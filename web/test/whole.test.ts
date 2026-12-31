import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { mock, test } from "node:test";
import { fileURLToPath } from "node:url";
import type { PdfJs, PdfPage, PdfWorker } from "../src/pdf.ts";
import { hasColours, isBlank, isWhole, openForCover } from "../src/whole.ts";

// With pdf.js itself, so that an update that reports these things in another way,
// or not at all, is noticed here and not on the covers.
const VENDOR = new URL("../vendor/pdfjs/", import.meta.url);
let isMissing = (_name: string): boolean => false;

function vendored(url: string): Uint8Array<ArrayBuffer> | undefined {
  const name = url.replace("/static/pdfjs/", "");
  return isMissing(name)
    ? undefined
    : new Uint8Array(readFileSync(fileURLToPath(new URL(name, VENDOR))));
}

mock.method(globalThis, "fetch", async (url: string) => {
  const body = vendored(url);
  return new Response(body ?? null, { status: body ? 200 : 503 });
});
Object.assign(globalThis, {
  XMLHttpRequest: class {
    response = new ArrayBuffer(0);
    #url = "";

    open(_method: string, url: string): void {
      this.#url = url;
    }

    send(): void {
      this.response = vendored(this.#url)?.buffer ?? this.response;
    }
  },
});
// pdf.js says there that it cannot draw without a package, which nothing here does.
mock.method(console, "warn", () => {});

let copies = 0;

/** A copy that has not loaded any files, as a new worker has not. */
async function start(): Promise<{ pdfjs: PdfJs; worker: PdfWorker }> {
  copies += 1;
  const from = (name: string): string => new URL(`${name}?${copies}`, VENDOR).href;
  Reflect.deleteProperty(globalThis, "pdfjsWorker");
  const pdfjs = (await import(from("pdf.min.mjs"))) as PdfJs;
  pdfjs.GlobalWorkerOptions.workerSrc = from("pdf.worker.min.mjs");
  return { pdfjs, worker: new pdfjs.PDFWorker({ verbosity: 0 }) };
}

function pdf(content: string, resources: string, ...more: string[]): Uint8Array {
  const objects = [
    "<</Type/Catalog/Pages 2 0 R>>",
    "<</Type/Pages/Count 1/Kids[3 0 R]>>",
    `<</Type/Page/Parent 2 0 R/MediaBox[0 0 99 99]/Contents 4 0 R/Resources<<${resources}>>>>`,
    `<</Length ${content.length}>>stream\n${content}\nendstream`,
    ...more,
  ];
  let body = "%PDF-1.4\n";
  let table = `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  objects.forEach((object, at) => {
    table += `${String(body.length).padStart(10, "0")} 00000 n \n`;
    body += `${at + 1} 0 obj${object}endobj\n`;
  });
  const trailer = `trailer<</Root 1 0 R/Size ${objects.length + 1}>>`;
  const end = `${table}${trailer}\nstartxref\n${body.length}\n%%EOF`;
  return new TextEncoder().encode(body + end);
}

function image(filter: string, bytes: number): string {
  const kind = "/Type/XObject/Subtype/Image/Width 400/Height 400/ColorSpace/DeviceGray";
  const data = "0".repeat(bytes * 2);
  return `<<${kind}/BitsPerComponent 8/Filter[/ASCIIHexDecode${filter}]/Length ${data.length}>>stream\n${data}\nendstream`;
}

const IMAGE = "/XObject<</I 5 0 R>>";
/** The images of such fonts are kept with those that several pages share. */
const LETTER = [
  "<</Type/Font/Subtype/Type3/FontBBox[0 0 1 1]/FontMatrix[1 0 0 1 0 0]/FirstChar 97/LastChar 97/Widths[1]/Encoding<</Differences[97/a]>>/CharProcs<</a 6 0 R>>/Resources<</XObject<</I 7 0 R>>>>>>",
  "<</Length 12>>stream\n1 0 d0 /I Do\nendstream",
];
const JAPANESE = [
  "<</Type/Font/Subtype/Type0/BaseFont/HeiseiMin-W3/Encoding/UniJIS-UTF16-H/DescendantFonts[6 0 R]>>",
  "<</Type/Font/Subtype/CIDFontType0/BaseFont/HeiseiMin-W3/CIDSystemInfo<</Registry(Adobe)/Ordering(Japan1)/Supplement 2>>/FontDescriptor 7 0 R>>",
  "<</Type/FontDescriptor/FontName/HeiseiMin-W3/Flags 4/FontBBox[0 0 1 1]/ItalicAngle 0/Ascent 1/Descent 0/CapHeight 1/StemV 1>>",
];
const FONT = "/Font<</F 5 0 R>>";
const text = (code: string): string => `BT /F 9 Tf ${code} Tj ET`;

/** What `isWhole` says once everything the page needs has come from the worker. */
async function wholeness(data: Uint8Array): Promise<boolean> {
  const { pdfjs, worker } = await start();
  const task = openForCover(pdfjs, worker, {
    data: data.slice(),
    // As in browsers.
    useSystemFonts: true,
  });
  const page = await (await task.promise).getPage(1);
  const { argsArray, fnArray } = (await page.getOperatorList()) as Awaited<
    ReturnType<PdfPage["getOperatorList"]>
  > & { fnArray: number[] };
  const { OPS } = pdfjs as unknown as { OPS: { dependency: number } };
  const needed = argsArray.filter((_, at) => fnArray[at] === OPS.dependency).flat();
  const arrived = (): unknown[] => [...page.objs, ...page.commonObjs].map(([name]) => name);
  while (!needed.every((name) => arrived().includes(name))) {
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
  const answer = isWhole(page);
  await task.destroy();
  worker.destroy();
  return answer;
}

test("a page with an image that cannot be decoded is not whole", async () => {
  assert.equal(await wholeness(pdf("/I Do", IMAGE, image("", 160_000))), true);
  assert.equal(await wholeness(pdf("/I Do", IMAGE, image("/DCTDecode", 160_000))), false);
});

test("nor is one whose undecodable image is kept for all pages", async () => {
  const page = (filter: string) => pdf(text("(a)"), FONT, ...LETTER, image(filter, 160_000));
  assert.equal(await wholeness(page("")), true);
  assert.equal(await wholeness(page("/DCTDecode")), false);
});

test("a page is not whole when the characters of a font did not arrive", async () => {
  const page = pdf(text("<65E5>"), FONT, ...JAPANESE);
  assert.equal(await wholeness(page), true);
  isMissing = (name) => name.startsWith("cmaps/");
  assert.equal(await wholeness(page), false);
  isMissing = () => false;
});

test("a page is not whole when a font of pdf.js did not arrive", async () => {
  for (const name of ["Symbol", "ZapfDingbats"]) {
    const page = pdf(text("(a)"), FONT, `<</Type/Font/Subtype/Type1/BaseFont/${name}>>`);
    assert.equal(await wholeness(page), true);
    isMissing = (file) => file.startsWith("standard_fonts/");
    assert.equal(await wholeness(page), false);
    isMissing = () => false;
  }
});

test("a font that comes from the device leaves a page whole", async () => {
  const page = pdf(text("(a)"), FONT, "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>");
  assert.equal(await wholeness(page), true);
});

test("only a canvas without a mark is blank", () => {
  const pixels = new Uint8ClampedArray(400).fill(255);
  assert.equal(isBlank(pixels), true);
  pixels[201] = 250;
  assert.equal(isBlank(pixels), false);
});

test("a worker converts colours well only when both files for it arrived", async () => {
  for (const missing of ["", "wasm/qcms_bg.wasm", "iccs/CGATS001Compat-v2-micro.icc"]) {
    isMissing = (name) => name === missing;
    const { pdfjs, worker } = await start();
    assert.equal(await hasColours(pdfjs, worker), missing === "");
    worker.destroy();
  }
  isMissing = () => false;
});
