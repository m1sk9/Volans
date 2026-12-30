const HEAD = 65_536;

/** Why a file cannot be read on. */
export type Trouble = "away" | "large";

interface Part {
  bytes: Uint8Array<ArrayBuffer>;
  /** The length of the whole file. */
  total: number;
}

/**
 * Reads parts of a file, and never more than `limit` bytes of it. pdf.js could
 * read the file by itself, but it draws what it has when a part does not arrive,
 * and a page with holes in it must not become a cover.
 */
export class FileParts {
  readonly #url: string;
  readonly #limit: number;
  readonly #signal: AbortSignal;
  readonly #fetch: typeof fetch;
  #head = new Uint8Array(0);
  #loaded = 0;
  #pending = 0;
  #trouble: Trouble | undefined;

  constructor(url: string, limit: number, signal: AbortSignal, get: typeof fetch) {
    this.#url = url;
    this.#limit = limit;
    this.#signal = signal;
    // Browsers refuse a `fetch` that is called as a method of something else.
    this.#fetch = (input, init) => get(input, init);
  }

  /** Bytes read so far. */
  get loaded(): number {
    return this.#loaded;
  }

  get isWaiting(): boolean {
    return this.#pending > 0;
  }

  get trouble(): Trouble | undefined {
    return this.#trouble;
  }

  /** Reads the start of the file, and returns the length of all of it. */
  async open(): Promise<number> {
    const { bytes, total } = await this.#request(0, HEAD);
    this.#head = bytes;
    return total;
  }

  async read(begin: number, end: number): Promise<Uint8Array> {
    if (begin >= this.#head.length) {
      return (await this.#request(begin, end)).bytes;
    }
    const known = this.#head.slice(begin, end);
    if (end <= this.#head.length) {
      return known;
    }
    const { bytes } = await this.#request(this.#head.length, end);
    const joined = new Uint8Array(known.length + bytes.length);
    joined.set(known);
    joined.set(bytes, known.length);
    return joined;
  }

  async #request(begin: number, end: number): Promise<Part> {
    if (this.#loaded + end - begin > this.#limit) {
      this.#trouble ??= "large";
      throw new Error("too much to read");
    }
    this.#loaded += end - begin;
    this.#pending += 1;
    try {
      const response = await this.#fetch(this.#url, {
        // `If-Match` for the same reason as in the reader.
        headers: { Range: `bytes=${begin}-${end - 1}`, "If-Match": "*" },
        // Cloudflare Access sends whoever is no longer signed in to another site.
        redirect: "manual",
        signal: this.#signal,
      });
      const total = Number(/\/(\d+)$/.exec(response.headers.get("Content-Range") ?? "")?.[1]);
      if (response.status !== 206 || !(total > 0)) {
        // Or the whole file would go on arriving.
        void response.body?.cancel().catch(() => {});
        throw new Error(`HTTP ${response.status}`);
      }
      const bytes = new Uint8Array(await response.arrayBuffer());
      if (bytes.length !== Math.min(end, total) - begin) {
        throw new Error("a part of the file is incomplete");
      }
      return { bytes, total };
    } catch (error) {
      this.#trouble ??= "away";
      throw error;
    } finally {
      this.#pending -= 1;
    }
  }
}
