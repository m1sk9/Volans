const KEY = "volans.search";
const LIST = /^\/(authors(\/[0-9a-f]{32})?)?$/;

/** A search to return to from a book. */
export interface Search {
  /** The page it was made on. */
  path: string;
  query: string;
  scroll: number;
  /** The link of the result opened last. */
  chosen: string | null;
  /** The page of an author opened from there; it does not end the search. */
  followed: string | null;
  /** Whether the next page to load is on the way back to it. */
  returning: boolean;
}

type Storage = Pick<globalThis.Storage, "getItem" | "setItem" | "removeItem">;

function isSearch(value: unknown): value is Search {
  const search = value as Search | null;
  return (
    typeof search === "object" &&
    search !== null &&
    typeof search.path === "string" &&
    LIST.test(search.path) &&
    typeof search.query === "string" &&
    search.query !== "" &&
    typeof search.scroll === "number" &&
    (search.chosen === null || typeof search.chosen === "string") &&
    (search.followed === null || typeof search.followed === "string") &&
    typeof search.returning === "boolean"
  );
}

/**
 * Keeps the search of this tab. Not in the URL or `history.state`, because the
 * browser writes both to its history.
 *
 * `open` instead of the storage itself: a browser that blocks storage throws as
 * soon as it is looked up. Then nothing is kept.
 */
export class SearchMemory {
  readonly #open: () => Storage;

  constructor(open: () => Storage) {
    this.#open = open;
  }

  load(): Search | null {
    try {
      const search: unknown = JSON.parse(this.#open().getItem(KEY) ?? "null");
      return isSearch(search) ? search : null;
    } catch {
      return null;
    }
  }

  save(search: Search): void {
    try {
      this.#open().setItem(KEY, JSON.stringify(search));
    } catch {}
  }

  forget(): void {
    try {
      this.#open().removeItem(KEY);
    } catch {}
  }

  /** The search to show again on a page that has just loaded. One that was left is dropped. */
  resume(page: { path: string; navigation: string; searched: boolean }): Search | null {
    const search = this.load();
    // A page can also be reached by going back to before the search, or by
    // choosing the list itself, which leaves the search.
    const again = page.navigation === "reload" || page.navigation === "back_forward";
    if (search?.path === page.path && (search.returning || (again && page.searched))) {
      return { ...search, returning: false };
    }
    if (search?.followed !== page.path) {
      this.forget();
    }
    return null;
  }
}
