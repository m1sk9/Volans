export interface Held {
  release: () => void;
}

interface Entry<T> {
  abort: AbortController;
  value: Promise<T>;
}

/** Pages that are ready or on their way, until they are out of reach. */
export class PageCache<T extends Held> {
  readonly #entries = new Map<number, Entry<T>>();
  readonly #open: (page: number, signal: AbortSignal) => Promise<T>;

  constructor(open: (page: number, signal: AbortSignal) => Promise<T>) {
    this.#open = open;
  }

  get(page: number): Promise<T> {
    const existing = this.#entries.get(page);
    if (existing) {
      return existing.value;
    }
    const abort = new AbortController();
    const entry: Entry<T> = { abort, value: this.#open(page, abort.signal) };
    this.#entries.set(page, entry);
    entry.value.catch(() => {
      // Forgotten, so that the next visit tries again.
      if (this.#entries.get(page) === entry) {
        this.#entries.delete(page);
      }
    });
    return entry.value;
  }

  keepOnly(pages: number[]): void {
    for (const [page, entry] of this.#entries) {
      if (!pages.includes(page)) {
        this.#entries.delete(page);
        entry.abort.abort();
        entry.value.then((value) => value.release(), () => {});
      }
    }
  }
}
