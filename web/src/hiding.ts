import { newId } from "./place.ts";

const KEY = "volans.hiding";

type Storage = Pick<globalThis.Storage, "getItem" | "setItem">;

/**
 * Tells a list that the browser kept from before books were hidden or shown, in
 * this tab or another one. Only a random value is stored.
 *
 * `open` may throw, as in `SearchMemory`. Every kept list counts as stale then.
 */
export class Changes {
  readonly #open: () => Storage;
  readonly #seen: string | null | undefined;

  constructor(open: () => Storage) {
    this.#open = open;
    this.#seen = this.#read();
  }

  mark(): void {
    try {
      this.#open().setItem(KEY, newId());
    } catch {}
  }

  isStale(): boolean {
    const now = this.#read();
    return now === undefined || now !== this.#seen;
  }

  #read(): string | null | undefined {
    try {
      return this.#open().getItem(KEY);
    } catch {
      return undefined;
    }
  }
}

/**
 * How it was before a request, as the server answers it: whether the request
 * changed anything, the books it left as they were, and whether the author was
 * hidden. Not the books it changed: a scan may find more before it is taken back.
 */
export interface Before {
  changed: boolean;
  kept: string[];
  rule: boolean;
}

/** `null` for anything but such an answer. */
export function beforeOf(answer: unknown): Before | null {
  const { changed, kept, rule } = (answer ?? {}) as Partial<Before>;
  const isBefore =
    typeof changed === "boolean" &&
    Array.isArray(kept) &&
    kept.every((id) => typeof id === "string") &&
    typeof rule === "boolean";
  return isBefore ? { changed, kept, rule } : null;
}

/**
 * What to send to take a request back, or `undefined` to ask for the opposite
 * instead. A request that changed nothing has nothing to take back: sent back,
 * it would be answered as done while everything stays as it is.
 */
export function backOf(before: Before | null | undefined): Pick<Before, "kept" | "rule"> | undefined {
  return before?.changed ? { kept: before.kept, rule: before.rule } : undefined;
}

/** The ID of the book that a button asks about, or `null` for that of an author. */
export function bookOf(url: string): string | null {
  return /^\/api\/works\/([^/]+)\/hidden$/.exec(url)?.[1] ?? null;
}

/** Browsers send at most 64 KiB in requests that outlive their page, all of them together. */
const OUTLIVING = 60_000;

/** Whether a request with this body may be sent to outlive the page. A larger one would fail at once. */
export function canOutlive(body: string): boolean {
  return new TextEncoder().encode(body).length <= OUTLIVING;
}

/** What a button does next. `again`: it takes back what it did before. */
export function labelOf(isHidden: boolean, again: boolean, name = ""): string {
  return [isHidden ? "Show" : "Hide", name, again ? "again" : ""].filter(Boolean).join(" ");
}

/** The page of an author on the side where one of the books is. */
export function authorOn(path: string, isHidden: boolean): string {
  return (isHidden ? "/hidden" : "") + path.replace(/^\/hidden(?=\/)/, "");
}

/**
 * What to say after asking to hide or to show. The status is 0 without an answer.
 * Only what was done is named, at the end, where a long name cuts nothing off.
 */
export function reportOf(name: string, hide: boolean, status: number): string {
  if (status === 200 || status === 204) {
    return `${hide ? "Hidden:" : "Shown again:"} “${name}”`;
  }
  const failed = `Failed to ${hide ? "hide" : "show"}.`;
  switch (status) {
    case 404:
      return `${failed} It is no longer in the library.`;
    case 302:
    case 403:
      return `${failed} Your sign-in may have expired. Reload the page to sign in again.`;
    default:
      return `${failed} Check that the server is running.`;
  }
}

/**
 * Runs one job after another, in the order they were added. Requests sent side
 * by side could arrive, or be answered, in another order than they were asked
 * in: a book and then its author would end as the author and then the book.
 */
export class Line {
  #last: Promise<unknown> = Promise.resolve();
  #waiting = 0;

  /** A job that throws does not hold up those after it. */
  add<T>(job: () => Promise<T>): Promise<T> {
    this.#waiting += 1;
    const done = this.#last.then(job).finally(() => {
      this.#waiting -= 1;
    });
    this.#last = done.catch(() => {});
    return done;
  }

  get isBusy(): boolean {
    return this.#waiting > 0;
  }
}
