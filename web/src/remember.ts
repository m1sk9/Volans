import { type Place, isPlace } from "./place.ts";

const KEY = "volans.searches";
const KEPT = 5;
const LIST = /^\/(hidden|(hidden\/)?authors(\/[0-9a-f]{32})?)?$/;
const ID = /^[0-9a-f]{16}$/;

/** A search to return to from a book or an author. */
export interface Search {
  /** Random. It stands for the words in the history and in the URLs of books. */
  id: string;
  /** The page it was made on. */
  path: string;
  query: string;
  /** Whether it looked for hidden books too. */
  hidden: boolean;
  scroll: number;
  /** The link of the book in the result used last, even if its author was opened. */
  chosen: string | null;
  /** The page of the author opened last, unless a book was opened since. */
  followed: string | null;
  /** Where the results were then, unless somebody has scrolled since. */
  place: Place | null;
  /** Where the list was before the search. */
  before: Place | null;
}

interface Stored {
  /** The one used last is at the end. */
  searches: Search[];
  /** The search that the next list to load returns to. */
  next: string | null;
}

type Storage = Pick<globalThis.Storage, "getItem" | "setItem" | "removeItem">;

function isSearch(value: unknown): value is Search {
  const search = value as Search | null;
  return (
    typeof search === "object" &&
    search !== null &&
    typeof search.id === "string" &&
    ID.test(search.id) &&
    typeof search.path === "string" &&
    LIST.test(search.path) &&
    typeof search.query === "string" &&
    search.query.trim() !== "" &&
    typeof search.hidden === "boolean" &&
    typeof search.scroll === "number" &&
    (search.chosen === null || typeof search.chosen === "string") &&
    (search.followed === null || typeof search.followed === "string") &&
    (search.place === null || isPlace(search.place)) &&
    (search.before === null || isPlace(search.before))
  );
}

/** A search kept by a version that knew no hidden books did not look for them. */
function withHidden(value: unknown): unknown {
  return typeof value === "object" && value !== null ? { hidden: false, ...value } : value;
}

/**
 * Keeps the last searches of this tab. The words are only here and not in URLs
 * or `history.state`, because the browser writes both to its history.
 *
 * `open` instead of the storage itself: a browser that blocks storage throws as
 * soon as it is looked up. Then nothing is kept.
 */
export class SearchMemory {
  readonly #open: () => Storage;

  constructor(open: () => Storage) {
    this.#open = open;
  }

  load(id: string | null): Search | null {
    return this.#read().searches.find((search) => search.id === id) ?? null;
  }

  save(search: Search): void {
    const { searches, next } = this.#read();
    const others = searches.filter(({ id }) => id !== search.id);
    this.#write({ searches: [...others, search].slice(-KEPT), next });
  }

  drop(id: string): void {
    const { searches, next } = this.#read();
    this.#write({ searches: searches.filter((search) => search.id !== id), next });
  }

  clear(): void {
    this.#write({ searches: [], next: null });
  }

  /** Makes the next list to load return to a search. */
  returnTo(id: string): void {
    this.#write({ ...this.#read(), next: id });
  }

  /** The search to return to, only once. */
  takeNext(): Search | null {
    const { searches, next } = this.#read();
    if (next !== null) {
      this.#write({ searches, next: null });
    }
    return this.load(next);
  }

  /** The search whose results led to the page of an author. */
  leadingTo(path: string): Search | null {
    return this.#read().searches.findLast(({ followed }) => followed === path) ?? null;
  }

  #read(): Stored {
    try {
      const stored = JSON.parse(this.#open().getItem(KEY) ?? "null") as Partial<Stored> | null;
      return {
        searches: Array.isArray(stored?.searches) ? stored.searches.map(withHidden).filter(isSearch) : [],
        next: typeof stored?.next === "string" ? stored.next : null,
      };
    } catch {
      return { searches: [], next: null };
    }
  }

  #write(stored: Stored): void {
    try {
      if (stored.searches.length === 0) {
        this.#open().removeItem(KEY);
      } else {
        this.#open().setItem(KEY, JSON.stringify(stored));
      }
    } catch {}
  }
}
