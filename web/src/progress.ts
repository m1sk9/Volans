export class ProgressSaver {
  #saved: number;
  #page: number;
  #timer: ReturnType<typeof setTimeout> | undefined;
  readonly #send: (page: number) => Promise<void>;
  readonly #delay: number;

  constructor(saved: number, send: (page: number) => Promise<void>, delay = 3000) {
    this.#saved = saved;
    this.#page = saved;
    this.#send = send;
    this.#delay = delay;
  }

  turnedTo(page: number): void {
    this.#page = page;
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => void this.flush(), this.#delay);
  }

  async flush(): Promise<void> {
    clearTimeout(this.#timer);
    const page = this.#page;
    const before = this.#saved;
    if (page === before) {
      return;
    }
    // Not after the reply: leaving a page flushes twice in a row
    // (visibilitychange, then pagehide).
    this.#saved = page;
    try {
      await this.#send(page);
    } catch {
      if (this.#saved === page) {
        this.#saved = before;
      }
    }
  }
}
