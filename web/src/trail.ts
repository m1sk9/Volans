import { type Search, type SearchMemory, newId } from "./remember.ts";

type History = Pick<globalThis.History, "state" | "replaceState" | "pushState">;

interface Navigation {
  navigationType: string;
  destination: { url: string };
}

/**
 * Whether the browser moves through its history to a page. Opening an address
 * by hand is not told to the page at all.
 */
export function goesBackTo(path: string, { navigationType, destination }: Navigation): boolean {
  return navigationType === "traverse" && new URL(destination.url).pathname === path;
}

export interface Asking {
  search: Search;
  signal: AbortSignal;
}

/**
 * Decides which search a list shows as the tab moves through its history.
 *
 * Every entry of a list says in its state whether it shows a search, and which.
 * An entry without a state is new, or was replaced by a sign-in on the way. The
 * state says nothing after following a link: browsers keep it when the link leads
 * to the page it is on, which leaves the search.
 */
export class SearchTrail {
  readonly #memory: SearchMemory;
  readonly #history: History;
  readonly #path: string;
  #asking = new AbortController();
  #current: Search | null = null;

  constructor(memory: SearchMemory, history: History, path: string) {
    this.#memory = memory;
    this.#history = history;
    this.#path = path;
  }

  /** The search on the screen. One that is still being asked is not. */
  get current(): Search | null {
    return this.#current;
  }

  /** The search to show again on a page that has just loaded, by a navigation of this type. */
  arrive(type: string): Search | null {
    const isNew = type === "navigate" || this.#history.state === null;
    const next = this.#memory.takeNext();
    const id = isNew ? null : this.#stateId();
    const search = isNew ? next : this.#memory.load(id);
    if (search?.path === this.#path) {
      this.#current = search;
      this.#mark(search);
      return search;
    }
    // Not on the way between results and what was opened from them.
    if (id === null && !this.#memory.leadingTo(this.#path)) {
      this.#memory.clear();
    }
    this.#mark(null);
    return null;
  }

  /** Starts to ask for the results of new words, or again for those of `again`. */
  ask(query: string, again?: Search): Asking {
    this.stop();
    this.#asking = new AbortController();
    const search = again ?? {
      id: newId(),
      path: this.#path,
      query,
      scroll: 0,
      chosen: null,
      followed: null,
    };
    return { search, signal: this.#asking.signal };
  }

  stop(): void {
    this.#asking.abort();
  }

  /** The answer is on the screen, be it results or a failure. */
  show(search: Search): void {
    const before = this.#current;
    // Nothing was opened from it, so nothing can return to it.
    if (before && before.id !== search.id && before.chosen === null) {
      this.#memory.drop(before.id);
    }
    this.#current = search;
    this.#memory.save(search);
    this.#mark(search);
  }

  /** The search box was emptied. */
  end(): void {
    this.stop();
    if (this.#current) {
      this.#memory.drop(this.#current.id);
    }
    this.#current = null;
    this.#mark(null);
  }

  /**
   * A result was opened. Returns whether it is the page the results are on: the
   * browser would replace the page by itself then, and the results could not be
   * reached by going back.
   */
  open(chosen: string | null, followed: string | null, scroll: number, elsewhere: boolean): boolean {
    if (!this.#current) {
      return false;
    }
    this.#current = { ...this.#current, chosen, followed, scroll };
    this.#memory.save(this.#current);
    if (elsewhere) {
      return false;
    }
    // An answer still on its way would take the place of these results.
    this.stop();
    if (followed !== this.#path) {
      return false;
    }
    this.#current = null;
    this.#history.pushState({}, "");
    return true;
  }

  scrolled(scroll: number): void {
    if (this.#current) {
      this.#current = { ...this.#current, scroll };
      this.#memory.save(this.#current);
    }
  }

  /** The next page is this one again, loaded anew. */
  comeBack(): void {
    if (this.#current) {
      this.#memory.returnTo(this.#current.id);
    }
  }

  /** A sign-in on the way makes the browser lose the state of the entry it goes to. */
  leave(navigation: Navigation): void {
    const search = this.#memory.leadingTo(this.#path);
    if (search && goesBackTo(search.path, navigation)) {
      this.#memory.returnTo(search.id);
    }
  }

  /** Whether the entry the browser went to shows something else than the screen. */
  isElsewhere(): boolean {
    return this.#stateId() !== (this.#current?.id ?? null);
  }

  #stateId(): string | null {
    const id: unknown = (this.#history.state as { search?: unknown } | null)?.search;
    return typeof id === "string" ? id : null;
  }

  #mark(search: Search | null): void {
    this.#history.replaceState(search ? { search: search.id } : {}, "");
  }
}
