import {
  type LoadingTask,
  OPTIONS,
  type PdfJs,
  type PdfWorker,
  type RenderTask,
  discard,
  loadPdfJs,
} from "./pdf.ts";
import { FileParts } from "./ranges.ts";
import { hasColours, isBlank, isWhole, openForCover } from "./whole.ts";

/** The long edge of a cover. The server refuses more. */
const LONG_EDGE = 800;
const QUALITY = 0.92;
/** A cover is not worth more than this of a file, and phones have little memory. */
const MAX_BYTES = 32 * 1024 * 1024;
/**
 * How much pdf.js reads at least. Less than in the reader, because it looks at every
 * page before it opens a file whose pages are in one flat list, as in many scans.
 */
const CHUNK = 16 * 1024;
/** A worker keeps some of what it needed for the largest page it has decoded. */
const WORKER_BYTES = 64 * 1024 * 1024;
/** Seconds of drawing, and of waiting for the server. */
const MAX_DRAWING = 30;
const MAX_WAITING = 120;
const CLOSING = 2000;

export type Outcome =
  | { kind: "drawn"; cover: Blob }
  /** Nobody can draw it: it has a password, is broken or needs too much of the file. */
  | { kind: "unreadable" }
  /** This browser could not draw it, or not all of it. The next time it may. */
  | { kind: "failed" }
  /** Its first page is white, as far as can be told. */
  | { kind: "blank" }
  /** Something did not arrive. */
  | { kind: "away" };

class Halt extends Error {
  readonly outcome: Exclude<Outcome["kind"], "drawn">;

  constructor(outcome: Exclude<Outcome["kind"], "drawn">) {
    super(outcome);
    this.outcome = outcome;
  }
}

function reasonOf(error: unknown): Exclude<Outcome["kind"], "drawn"> {
  if (error instanceof Halt) {
    return error.outcome;
  }
  const name = error instanceof Error ? error.name : "";
  const isCertain = name === "PasswordException" || name === "InvalidPDFException";
  return isCertain ? "unreadable" : "failed";
}

/**
 * Whether the connection and the sign-in still give out the files of pdf.js, which
 * does not say why something is missing. One stands for all of them.
 */
async function canLoadFiles(signal: AbortSignal): Promise<boolean> {
  try {
    const url = `${OPTIONS.wasmUrl}openjpeg.wasm`;
    return (await fetch(url, { method: "HEAD", redirect: "manual", signal })).ok;
  } catch {
    return false;
  }
}

interface Tools {
  pdfjs: PdfJs;
  worker: PdfWorker;
}

/** Draws the first pages of PDFs, one after another. */
export class Drawer {
  /** One for all, because each new one loads its script of 1.3 MB again. */
  #worker: PdfWorker | undefined;
  #started: Promise<Tools> | undefined;
  #taken = 0;

  /** Rejects when `signal` stops it. */
  async draw(url: string, signal: AbortSignal): Promise<Outcome> {
    // Ends with the cover, however that ends, unlike `signal`.
    const own = new AbortController();
    const parts = new FileParts(url, MAX_BYTES, own.signal, fetch);
    let isReady = false;
    let task: LoadingTask | undefined;
    let render: RenderTask | undefined;
    const canvas = document.createElement("canvas");

    let halt!: (reason: unknown) => void;
    const halted = new Promise<never>((_, reject) => {
      halt = reject;
    });
    halted.catch(() => {});
    const onAbort = (): void => halt(signal.reason);
    signal.addEventListener("abort", onAbort);
    let drawing = 0;
    let waiting = 0;
    const clock = setInterval(() => {
      const isWaiting = !isReady || parts.isWaiting;
      drawing = isWaiting ? 0 : drawing + 1;
      waiting = isWaiting ? waiting + 1 : 0;
      if (drawing > MAX_DRAWING) {
        halt(new Halt("failed"));
      } else if (waiting > MAX_WAITING) {
        halt(new Halt("away"));
      }
    }, 1000);

    const steps = async (): Promise<Outcome> => {
      const { pdfjs, worker } = await (this.#started ??= this.#start());
      isReady = true;
      const transport = new pdfjs.PDFDataRangeTransport(await parts.open(), null);
      own.signal.throwIfAborted();
      transport.requestDataRange = (begin, end) => {
        // pdf.js cannot be told that a part does not arrive.
        parts.read(begin, end).then((bytes) => {
          if (!own.signal.aborted) {
            transport.onDataRange(begin, bytes);
          }
        }, halt);
      };
      task = openForCover(pdfjs, worker, { rangeChunkSize: CHUNK, range: transport });
      const pdf = await task.promise;
      const page = await pdf.getPage(1);
      own.signal.throwIfAborted();
      const natural = page.getViewport({ scale: 1 });
      const scale = LONG_EDGE / Math.max(natural.width, natural.height);
      const viewport = page.getViewport({ scale });
      canvas.width = Math.min(Math.max(Math.round(viewport.width), 1), LONG_EDGE);
      canvas.height = Math.min(Math.max(Math.round(viewport.height), 1), LONG_EDGE);
      render = page.render({ canvas, viewport });
      await render.promise;
      const pixels = canvas.getContext("2d")?.getImageData(0, 0, canvas.width, canvas.height);
      const kind = !pixels || !isWhole(page) ? "failed" : isBlank(pixels.data) ? "blank" : "drawn";
      if (kind !== "drawn") {
        isReady = false;
        return { kind: (await canLoadFiles(own.signal)) ? kind : "away" };
      }
      const cover = await new Promise<Blob | null>((resolve) => {
        canvas.toBlob(resolve, "image/jpeg", QUALITY);
      });
      return cover ? { kind: "drawn", cover } : { kind: "failed" };
    };

    let isSpoiled = false;
    try {
      const work = steps();
      work.catch(() => {});
      const outcome = await Promise.race([work, halted]).catch((error: unknown): Outcome => {
        signal.throwIfAborted();
        return { kind: parts.trouble === "large" ? "unreadable" : reasonOf(error) };
      });
      const isAway = parts.trouble === "away";
      isSpoiled = isAway || outcome.kind === "away" || outcome.kind === "failed";
      return isAway ? { kind: "away" } : outcome;
    } finally {
      clearInterval(clock);
      signal.removeEventListener("abort", onAbort);
      own.abort();
      render?.cancel();
      discard(canvas);
      this.#taken += parts.loaded;
      await this.#close(task);
      // A worker that ran out of memory, or misses a file of pdf.js, stays so. Not after
      // a white page: each new worker loads 1.4 MB, and somebody may have many of those.
      if (isSpoiled || this.#taken > WORKER_BYTES) {
        this.rest();
      }
    }
  }

  /** Gives back the memory until the next cover. */
  rest(): void {
    this.#worker?.destroy();
    this.#worker = undefined;
    this.#started = undefined;
    this.#taken = 0;
  }

  async #start(): Promise<Tools> {
    try {
      const pdfjs = await loadPdfJs();
      // Left over when the page went away while the script was loading.
      this.#worker?.destroy();
      const worker = new pdfjs.PDFWorker({ verbosity: OPTIONS.verbosity });
      this.#worker = worker;
      await worker.promise;
      // Without a real worker pdf.js would decode on this page and block it.
      if (worker.port instanceof Worker && (await hasColours(pdfjs, worker))) {
        return { pdfjs, worker };
      }
    } catch {}
    throw new Halt("away");
  }

  async #close(task: LoadingTask | undefined): Promise<void> {
    if (!task) {
      return;
    }
    let timer: ReturnType<typeof setTimeout> | undefined;
    const closed = task.destroy().then(
      () => true,
      () => false,
    );
    const late = new Promise<false>((resolve) => {
      timer = setTimeout(() => resolve(false), CLOSING);
    });
    // A worker busy with a huge page would answer only when it is done.
    if (!(await Promise.race([closed, late]))) {
      this.rest();
    }
    clearTimeout(timer);
  }
}
