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

/** What a request changed, as the server answers it. Sent back as it is to take that back. */
export interface Changed {
  works: string[];
  folder: boolean;
}

/** `null` for anything but such an answer. */
export function changedOf(answer: unknown): Changed | null {
  const { works, folder } = (answer ?? {}) as Partial<Changed>;
  const isChanged =
    Array.isArray(works) && works.every((id) => typeof id === "string") && typeof folder === "boolean";
  return isChanged ? { works, folder } : null;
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
 * The name is at the end, where a long one cuts nothing else off.
 */
export function reportOf(name: string, hide: boolean, status: number): string {
  return `${outcomeOf(hide, status)} “${name}”`;
}

function outcomeOf(hide: boolean, status: number): string {
  if (status === 200) {
    return hide ? "Hidden:" : "Shown again:";
  }
  const failed = `Failed to ${hide ? "hide" : "show"}.`;
  switch (status) {
    case 404:
      return `${failed} It is no longer in the library:`;
    case 302:
    case 403:
      return `${failed} Your sign-in may have expired. Reload the page to sign in again:`;
    default:
      return `${failed} Check that the server is running:`;
  }
}
