import type { PageView, Source } from "./images.ts";
import { type Box, canvasScale } from "./layout.ts";

// Only what is used here, instead of the 860 KB of declarations of pdf.js.
interface Viewport {
  width: number;
  height: number;
}
interface RenderTask {
  promise: Promise<void>;
  cancel: () => void;
}
interface PdfPage {
  getViewport: (options: { scale: number }) => Viewport;
  render: (options: { canvas: HTMLCanvasElement; viewport: Viewport }) => RenderTask;
  cleanup: () => boolean;
}
interface PdfDocument {
  numPages: number;
  getPage: (page: number) => Promise<PdfPage>;
}
interface PdfJs {
  GlobalWorkerOptions: { workerSrc: string };
  getDocument: (options: Record<string, unknown>) => { promise: Promise<PdfDocument> };
}

const PDFJS = "/static/pdfjs/";

export class PdfError extends Error {}

function explain(error: unknown): PdfError {
  switch (error instanceof Error ? error.name : "") {
    case "PasswordException":
      return new PdfError(
        "パスワード付きの PDF なので開けません．パスワードを外したファイルに置き換えてください．",
      );
    case "InvalidPDFException":
      return new PdfError("PDF が壊れているので開けません．ファイルを入れ直してください．");
    case "ResponseException":
      return new PdfError("PDF を読み込めません．一覧に戻って再スキャンしてください．");
    default:
      return new PdfError("PDF を開けませんでした．");
  }
}

export async function pdfSource(url: string): Promise<Source> {
  let document: PdfDocument;
  try {
    const pdfjs = (await import(`${PDFJS}pdf.min.mjs`)) as PdfJs;
    pdfjs.GlobalWorkerOptions.workerSrc = `${PDFJS}pdf.worker.min.mjs`;
    document = await pdfjs.getDocument({
      url,
      // Only the parts of the file that the shown pages need.
      disableAutoFetch: true,
      disableStream: true,
      // Keeps the browser cache out of it, which would let requests for the
      // same file through only one after another. pdf.js has no option for that.
      httpHeaders: { "If-Match": "*" },
      cMapUrl: `${PDFJS}cmaps/`,
      standardFontDataUrl: `${PDFJS}standard_fonts/`,
      wasmUrl: `${PDFJS}wasm/`,
      iccUrl: `${PDFJS}iccs/`,
      // Errors only: warnings can quote the content of the file.
      verbosity: 0,
    }).promise;
  } catch (error) {
    throw explain(error);
  }
  const wide = new Map<number, boolean>();

  async function load(number: number): Promise<{ page: PdfPage; ratio: number }> {
    const page = await document.getPage(number);
    const { width, height } = page.getViewport({ scale: 1 });
    wide.set(number, width > height);
    return { page, ratio: width / height };
  }

  return {
    pageCount: document.numPages,
    // A drawn page takes tens of megabytes, unlike a compressed picture.
    reach: { ahead: 1, behind: 0 },
    isWide: (page) => wide.get(page) ?? false,
    async survey() {
      let found = false;
      for (let number = 1; number <= document.numPages; number += 1) {
        if (!wide.has(number)) {
          await load(number).catch(() => wide.set(number, false));
          found ||= wide.get(number) === true;
        }
      }
      return found;
    },
    async open(number, signal) {
      const { page, ratio } = await load(number);
      signal.throwIfAborted();
      return new PdfPageView(number, page, ratio);
    },
  };
}

class PdfPageView implements PageView {
  readonly element = document.createElement("div");
  readonly ratio: number;
  readonly #page: PdfPage;
  #canvas: HTMLCanvasElement | undefined;
  #drawing: { width: number; task: RenderTask; done: Promise<void> } | undefined;

  constructor(number: number, page: PdfPage, ratio: number) {
    this.#page = page;
    this.ratio = ratio;
    this.element.role = "img";
    this.element.ariaLabel = `${number} ページ`;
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
  }
}

/** Frees the pixels at once instead of when the canvas is collected. */
function discard(canvas: HTMLCanvasElement | undefined): void {
  if (canvas) {
    canvas.width = 0;
    canvas.height = 0;
  }
}
