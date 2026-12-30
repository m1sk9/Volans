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
  /** This browser could not draw it. */
  | { kind: "failed" }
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

/** The files of pdf.js itself, which it would do without if one does not arrive. */
class Resources {
  readonly #signal: AbortSignal;
  isIncomplete = false;
  pending = 0;

  constructor(signal: AbortSignal) {
    this.#signal = signal;
  }

  async load(url: string): Promise<Uint8Array> {
    this.pending += 1;
    // As the fonts that are left out on purpose are.
    let isMissing = false;
    try {
      const response = await fetch(url, { redirect: "manual", signal: this.#signal });
      isMissing = response.status === 404;
      if (!response.ok) {
        throw new Error(`HTTP ${response.status}`);
      }
      return new Uint8Array(await response.arrayBuffer());
    } catch (error) {
      this.isIncomplete ||= !isMissing;
      throw error;
    } finally {
      this.pending -= 1;
    }
  }

  /** What pdf.js asks for them. */
  factory() {
    const load = (url: string): Promise<Uint8Array> => this.load(url);
    return class {
      fetch({ kind, filename }: { kind: string; filename: string }): Promise<Uint8Array> {
        return load(OPTIONS[kind as "cMapUrl" | "standardFontDataUrl" | "wasmUrl"] + filename);
      }
    };
  }
}

/** Draws the first pages of PDFs, one after another. */
export class Drawer {
  /** One for all, because each new one loads its script of 1.3 MB again. */
  #worker: PdfWorker | undefined;
  #taken = 0;

  /** Rejects when `signal` stops it. */
  async draw(url: string, signal: AbortSignal): Promise<Outcome> {
    // Ends with the cover, however that ends, unlike `signal`.
    const own = new AbortController();
    const parts = new FileParts(url, MAX_BYTES, own.signal, fetch);
    const resources = new Resources(own.signal);
    let isStarted = false;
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
      const isWaiting = !isStarted || parts.isWaiting || resources.pending > 0;
      drawing = isWaiting ? 0 : drawing + 1;
      waiting = isWaiting ? waiting + 1 : 0;
      if (drawing > MAX_DRAWING) {
        halt(new Halt("failed"));
      } else if (waiting > MAX_WAITING) {
        halt(new Halt("away"));
      }
    }, 1000);

    const steps = async (): Promise<Outcome> => {
      const { pdfjs, worker } = await this.#start();
      isStarted = true;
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
      task = pdfjs.getDocument({
        ...OPTIONS,
        rangeChunkSize: CHUNK,
        range: transport,
        worker,
        BinaryDataFactory: resources.factory(),
      });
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
      const cover = await new Promise<Blob | null>((resolve) => {
        canvas.toBlob(resolve, "image/jpeg", QUALITY);
      });
      return cover ? { kind: "drawn", cover } : { kind: "failed" };
    };

    let isAway = false;
    try {
      const work = steps();
      work.catch(() => {});
      const outcome = await Promise.race([work, halted]).catch((error: unknown): Outcome => {
        signal.throwIfAborted();
        return { kind: parts.trouble === "large" ? "unreadable" : reasonOf(error) };
      });
      isAway = outcome.kind === "away" || parts.trouble === "away" || resources.isIncomplete;
      return isAway ? { kind: "away" } : outcome;
    } finally {
      clearInterval(clock);
      signal.removeEventListener("abort", onAbort);
      own.abort();
      render?.cancel();
      discard(canvas);
      this.#taken += parts.loaded;
      await this.#close(task);
      // It keeps a file of pdf.js that did not arrive as missing, too.
      if (isAway || this.#taken > WORKER_BYTES) {
        this.rest();
      }
    }
  }

  /** Gives back the memory until the next cover. */
  rest(): void {
    this.#worker?.destroy();
    this.#worker = undefined;
    this.#taken = 0;
  }

  async #start(): Promise<{ pdfjs: PdfJs; worker: PdfWorker }> {
    try {
      const pdfjs = await loadPdfJs();
      const worker = (this.#worker ??= new pdfjs.PDFWorker({ verbosity: OPTIONS.verbosity }));
      await worker.promise;
      // Without a real worker pdf.js would decode on this page and block it.
      if (worker.port instanceof Worker) {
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
