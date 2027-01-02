import { type Place, newId } from "./place.ts";
import type { Search, SearchMemory } from "./remember.ts";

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
 *
 * The first search on a list gets an entry of its own, which says that the list
 * is right below it.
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
    const onList = !isNew && this.#isOnList();
    const search = isNew ? next : this.#memory.load(id);
    if (search?.path === this.#path) {
      // Somebody who loads the page again starts over without hidden books.
      const isOver = type === "reload" && next?.id !== search.id;
      this.#current = isOver ? { ...search, hidden: false } : search;
      this.#memory.save(this.#current);
      this.#mark(search, onList);
      return this.#current;
    }
    // Not on the way between results and what was opened from them.
    if (id === null && !this.#memory.leadingTo(this.#path)) {
      this.#memory.clear();
    }
    this.#mark(null);
    return null;
  }

  /**
   * Starts to ask for the results of new words, or again for those of `again`.
   * `before` is where the list is, unless another search is already there.
   */
  ask(query: string, again?: Search, before: Place | null = null, hidden = false): Asking {
    this.stop();
    this.#asking = new AbortController();
    const search = again ?? {
      id: newId(),
      path: this.#path,
      query,
      hidden,
      scroll: 0,
      chosen: null,
      followed: null,
      place: null,
      before: this.#current ? this.#current.before : before,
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
    if (before) {
      this.#mark(search, this.#isOnList());
    } else {
      this.#history.pushState({ search: search.id, onList: true }, "");
    }
  }

  /**
   * The search box was emptied. Returns whether the list is the entry below,
   * to go back to. Another one on top of it would need a second press to pass.
   */
  end(): boolean {
    this.stop();
    const onList = this.#current !== null && this.#isOnList();
    if (this.#current) {
      this.#memory.drop(this.#current.id);
    }
    this.#current = null;
    if (!onList) {
      this.#mark(null);
    }
    return onList;
  }

  /** The browser went back to the list, which is already on the screen. */
  returned(): void {
    this.#memory.takeNext();
  }

  /**
   * A result was opened. Returns whether it is the page the results are on: the
   * browser would replace the page by itself then, and the results could not be
   * reached by going back.
   */
  open(
    chosen: string | null,
    followed: string | null,
    scroll: number,
    elsewhere: boolean,
    place: Place | null = null,
  ): boolean {
    if (!this.#current) {
      return false;
    }
    this.#current = { ...this.#current, chosen, followed, scroll, place: elsewhere ? null : place };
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
      this.#current = { ...this.#current, scroll, place: null };
      this.#memory.save(this.#current);
    }
  }

  /** The next page is this one again, loaded anew. */
  comeBack(): void {
    if (this.#current) {
      this.#memory.returnTo(this.#current.id);
    }
  }

  /**
   * The next page is this one after a sign-in. Whoever loads the page for it
   * starts over without hidden books, as with any page loaded by hand.
   */
  comeBackAnew(): void {
    if (this.#current) {
      this.#current = { ...this.#current, hidden: false };
      this.#memory.save(this.#current);
      this.#memory.returnTo(this.#current.id);
    }
  }

  /** The page is about to load itself again, which is not for somebody to start over. */
  reload(): void {
    const id = this.#stateId();
    if (id !== null) {
      this.#memory.returnTo(id);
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

  #isOnList(): boolean {
    return (this.#history.state as { onList?: unknown } | null)?.onList === true;
  }

  #mark(search: Search | null, onList = false): void {
    const state = search ? { search: search.id, ...(onList && { onList }) } : {};
    this.#history.replaceState(state, "");
  }
}
