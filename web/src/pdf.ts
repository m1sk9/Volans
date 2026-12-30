import type { PageView, Source } from "./images.ts";
import { type Box, canvasScale } from "./layout.ts";
import { type Renewable, Renewer } from "./renewal.ts";

// Only what is used here, instead of the 860 KB of declarations of pdf.js.
export interface Viewport {
  width: number;
  height: number;
}
export interface RenderTask {
  promise: Promise<void>;
  cancel: () => void;
}
export interface PdfPage {
  getViewport: (options: { scale: number }) => Viewport;
  render: (options: { canvas: HTMLCanvasElement; viewport: Viewport }) => RenderTask;
  cleanup: () => boolean;
  getOperatorList: () => Promise<{ argsArray: (unknown[] | null)[] }>;
  /** The images of the page, and the fonts and images it shares with others. */
  objs: Iterable<[string, unknown]>;
  commonObjs: Iterable<[string, unknown]>;
}
export interface PdfDocument {
  numPages: number;
  getPage: (page: number) => Promise<PdfPage>;
}
export interface PdfJs {
  GlobalWorkerOptions: { workerSrc: string };
  PDFWorker: new (options: { verbosity: number }) => PdfWorker;
  PDFDataRangeTransport: new (length: number, initialData: null) => RangeTransport;
  getDocument: (options: Record<string, unknown>) => LoadingTask;
}
export interface LoadingTask {
  promise: Promise<PdfDocument>;
  onProgress: ((progress: { loaded: number }) => void) | null;
  destroy: () => Promise<void>;
}
export interface PdfWorker {
  promise: Promise<void>;
  port: unknown;
  destroy: () => void;
}
export interface RangeTransport {
  requestDataRange: (begin: number, end: number) => void;
  onDataRange: (begin: number, chunk: Uint8Array) => void;
}

const PDFJS = "/static/pdfjs/";

/** What every document is opened with. */
export const OPTIONS = {
  // Only the parts of the file that the shown pages need.
  disableAutoFetch: true,
  disableStream: true,
  cMapUrl: `${PDFJS}cmaps/`,
  standardFontDataUrl: `${PDFJS}standard_fonts/`,
  wasmUrl: `${PDFJS}wasm/`,
  iccUrl: `${PDFJS}iccs/`,
  // Errors only: warnings can quote the content of the file.
  verbosity: 0,
};

export async function loadPdfJs(): Promise<PdfJs> {
  const pdfjs = (await import(`${PDFJS}pdf.min.mjs`)) as PdfJs;
  pdfjs.GlobalWorkerOptions.workerSrc = `${PDFJS}pdf.worker.min.mjs`;
  return pdfjs;
}

interface OpenPdf extends Renewable {
  document: PdfDocument;
}

/** pdf.js never lets go of a part of the file it has read. */
const BYTES_KEPT = 64 * 1024 * 1024;

export class PdfError extends Error {}

function explain(error: unknown): PdfError {
  switch (error instanceof Error ? error.name : "") {
    case "PasswordException":
      return new PdfError(
        "This PDF has a password. Replace it with a copy that has none.",
      );
    case "InvalidPDFException":
      return new PdfError("This PDF is broken. Replace it with a working copy.");
    case "ResponseException":
      return new PdfError("Failed to load the PDF. Return to the list and rescan.");
    default:
      return new PdfError("Failed to open the PDF.");
  }
}

async function openPdf(url: string): Promise<OpenPdf> {
  const pdfjs = await loadPdfJs();
  const task = pdfjs.getDocument({
    ...OPTIONS,
    url,
    // Keeps the browser cache out of it, which would let requests for the
    // same file through only one after another. pdf.js has no option for that.
    httpHeaders: { "If-Match": "*" },
  });
  let loaded = 0;
  task.onProgress = (progress) => {
    loaded = progress.loaded;
  };
  const destroy = (): void => {
    task.destroy().catch(() => {});
  };
  try {
    return { document: await task.promise, loaded: () => loaded, destroy };
  } catch (error) {
    destroy();
    throw error;
  }
}

export async function pdfSource(url: string): Promise<Source> {
  const first = await openPdf(url).catch((error: unknown) => {
    throw explain(error);
  });
  const pageCount = first.document.numPages;
  const pdf = new Renewer(first, () => openPdf(url), BYTES_KEPT);
  const wide = new Map<number, boolean>();

  async function load(number: number): Promise<PdfPageView> {
    const { value, release } = pdf.acquire();
    try {
      const page = await value.document.getPage(number);
      const { width, height } = page.getViewport({ scale: 1 });
      wide.set(number, width > height);
      return new PdfPageView(number, page, width / height, release);
    } catch (error) {
      release();
      throw error;
    }
  }

  return {
    pageCount,
    // A drawn page takes tens of megabytes, unlike a compressed picture.
    reach: { ahead: 1, behind: 0 },
    isWide: (page) => wide.get(page) ?? false,
    async survey() {
      let found = false;
      for (let number = 1; number <= pageCount; number += 1) {
        if (!wide.has(number)) {
          await load(number).then(
            (page) => page.release(),
            () => wide.set(number, false),
          );
          found ||= wide.get(number) === true;
        }
      }
      return found;
    },
    // The cache releases a page that arrives after it was given up.
    open: load,
  };
}

class PdfPageView implements PageView {
  readonly element = document.createElement("div");
  readonly ratio: number;
  readonly #page: PdfPage;
  readonly #letGo: () => void;
  #canvas: HTMLCanvasElement | undefined;
  #drawing: { width: number; task: RenderTask; done: Promise<void> } | undefined;

  constructor(number: number, page: PdfPage, ratio: number, letGo: () => void) {
    this.#page = page;
    this.#letGo = letGo;
    this.ratio = ratio;
    this.element.role = "img";
    this.element.ariaLabel = `Page ${number}`;
  }

  draw(box: Box): Promise<void> {
    const scale = canvasScale(box, devicePixelRatio);
    const width = Math.round(box.width * scale);
    if (this.#drawing?.width === width) {
      return this.#drawing.done;
    }
    this.#drawing?.task.cancel();
    // A new canvas, so that the old picture stays until this one is complete.
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = Math.round(box.height * scale);
    const natural = this.#page.getViewport({ scale: 1 });
    const viewport = this.#page.getViewport({ scale: width / natural.width });
    const task = this.#page.render({ canvas, viewport });
    const done = task.promise.then(
      () => {
        discard(this.#canvas);
        this.#canvas = canvas;
        this.element.replaceChildren(canvas);
      },
      (error: unknown) => {
        discard(canvas);
        throw error;
      },
    );
    const drawing = { width, task, done };
    this.#drawing = drawing;
    done.catch(() => {
      if (this.#drawing === drawing) {
        this.#drawing = undefined;
      }
    });
    return done;
  }

  release(): void {
    this.#drawing?.task.cancel();
    this.#drawing = undefined;
    discard(this.#canvas);
    this.#canvas = undefined;
    this.#page.cleanup();
    this.#letGo();
  }
}

/** Frees the pixels at once instead of when the canvas is collected. */
export function discard(canvas: HTMLCanvasElement | undefined): void {
  if (canvas) {
    canvas.width = 0;
    canvas.height = 0;
  }
}
