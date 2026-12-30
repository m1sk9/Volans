import { type LoadingTask, OPTIONS, type PdfJs, type PdfPage, type PdfWorker } from "./pdf.ts";

/** Magenta, in the ink colours whose conversion takes two files of pdf.js. */
const INK = `%PDF-1.4
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj
2 0 obj<</Type/Pages/Count 1/Kids[3 0 R]>>endobj
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 9 9]/Contents 4 0 R/Resources<<>>>>endobj
4 0 obj<</Length 24>>stream
0 1 0 0 k 0 0 9 9 re f  
endstream endobj
trailer<</Root 1 0 R/Size 5>>
%%EOF`;
/** Magenta has next to no green, but 49 when pdf.js converts it by itself. */
const MAX_GREEN = 24;
/** The fonts that pdf.js brings along. */
const OWN_FONTS = ["Symbol", "ZapfDingbats"];

/** How covers are opened. */
export function openForCover(
  pdfjs: PdfJs,
  worker: PdfWorker,
  source: Record<string, unknown>,
): LoadingTask {
  // Without `useWorkerFetch` pdf.js converts colours roughly, unlike in the reader.
  return pdfjs.getDocument({ ...OPTIONS, useWorkerFetch: true, worker, ...source });
}

/**
 * Whether a worker has what it needs to convert colours. It asks for the files once,
 * and would go on without them for as long as it lives, without telling anybody.
 */
export async function hasColours(pdfjs: PdfJs, worker: PdfWorker): Promise<boolean> {
  const task = openForCover(pdfjs, worker, { data: new TextEncoder().encode(INK) });
  try {
    const page = await (await task.promise).getPage(1);
    const { argsArray } = await page.getOperatorList();
    const colour = argsArray.flat().find((arg) => /^#[0-9a-f]{6}$/.test(String(arg)));
    return Number.parseInt(String(colour).slice(3, 5), 16) <= MAX_GREEN;
  } finally {
    await task.destroy();
  }
}

/**
 * Whether a drawn page has all its images and fonts. pdf.js leaves out those that do
 * not fit in the memory or do not arrive, and still reports success.
 */
export function isWhole(page: PdfPage): boolean {
  return [...page.objs, ...page.commonObjs].every(([, item]) => {
    // An image that is missing is null, and a font the message of an error.
    if (item === null || typeof item === "string") {
      return false;
    }
    const { baseFontName } = (item as { systemFontInfo?: { baseFontName?: string } })
      .systemFontInfo ?? {};
    return !baseFontName || !OWN_FONTS.includes(baseFontName);
  });
}

/** Whether nothing was drawn, as when a stencil is left out, which leaves no trace. */
export function isBlank(pixels: Uint8ClampedArray): boolean {
  return pixels.every((value) => value === 255);
}
