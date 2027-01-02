import assert from "node:assert/strict";
import { test } from "node:test";
import type { Place } from "../src/place.ts";
import { SearchMemory } from "../src/remember.ts";
import { type Asking, SearchTrail, goesBackTo } from "../src/trail.ts";

const X = `/authors/${"0a".repeat(16)}`;
const ORIGIN = "https://volans.example";

function place(scroll: number): Place {
  return {
    path: "/",
    opened: "",
    card: "/works/a",
    section: "all",
    top: 10,
    left: 0,
    scroll,
    shelf: 0,
    width: 1280,
    height: 800,
    covers: true,
  };
}

interface Entry {
  path: string;
  state: unknown;
  /** The search in the URL of a book. */
  search?: string | null;
}

/** A tab of a browser, with the pages of Volans as `search.ts` and `reader.ts` drive them. */
class Tab {
  readonly values = new Map<string, string>();
  entries: Entry[] = [];
  at = -1;
  /** Sends the next page through a sign-in, which replaces its entry. */
  expired = false;
  trail!: SearchTrail;
  readonly #memory = new SearchMemory(() => ({
    getItem: (key) => this.values.get(key) ?? null,
    setItem: (key, value) => void this.values.set(key, value),
    removeItem: (key) => void this.values.delete(key),
  }));

  constructor(path = "/") {
    this.visit(path);
  }

  get entry(): Entry {
    return this.entries[this.at]!;
  }

  /** The words of the results on the screen. */
  get words(): string | null {
    return this.trail.current?.query ?? null;
  }

  visit(path: string, search?: string | null): void {
    this.entries = [...this.entries.slice(0, this.at + 1), { path, state: null, search }];
    this.at += 1;
    this.#load("navigate");
  }

  /** Follows a link to the page it is on, which replaces the entry but keeps its state. */
  visitAgain(): void {
    this.#load("navigate");
  }

  #load(type: string): void {
    if (this.expired) {
      this.expired = false;
      this.entry.state = null;
      type = "navigate";
    }
    if (this.entry.path.startsWith("/works/")) {
      return;
    }
    const tab = this;
    const history = {
      get state(): unknown {
        return tab.entry.state;
      },
      replaceState: (state: unknown) => void (this.entry.state = state),
      pushState: (state: unknown) => {
        this.entries = [...this.entries.slice(0, this.at + 1), { path: this.entry.path, state }];
        this.at += 1;
      },
    };
    this.trail = new SearchTrail(this.#memory, history, this.entry.path);
    const left = this.trail.arrive(type);
    if (left) {
      this.answer(this.trail.ask(left.query, left));
    }
  }

  ask(query: string, hidden = false): Asking {
    return this.trail.ask(query, undefined, null, hidden);
  }

  answer({ search, signal }: Asking): void {
    if (!signal.aborted) {
      this.trail.show(search);
    }
  }

  search(query: string, hidden = false): void {
    this.answer(this.ask(query, hidden));
  }

  get includesHidden(): boolean | undefined {
    return this.trail.current?.hidden;
  }

  /** Empties the search box. */
  end(): void {
    if (this.trail.end()) {
      this.go(-1);
    }
  }

  openBook(name = "a"): void {
    const search = this.trail.current?.id;
    this.trail.open(`/works/${name}`, null, 50, false);
    this.visit(`/works/${name}`, search ?? null);
  }

  openAuthor(path: string): void {
    if (!this.trail.open("/works/a", path, 50, false)) {
      this.visit(path);
    }
  }

  /** `Esc` in the reader. */
  escape(): void {
    const search = this.#memory.load(this.entry.search ?? null);
    if (search) {
      this.#memory.returnTo(search.id);
    }
    this.visit(search?.path ?? "/");
  }

  go(by: number): void {
    const target = this.entries[this.at + by]!;
    const event = { navigationType: "traverse", destination: { url: ORIGIN + target.path } };
    const inBook = this.entry.path.startsWith("/works/");
    if (inBook) {
      const search = this.#memory.load(this.entry.search ?? null);
      if (search && goesBackTo(search.path, event)) {
        this.#memory.returnTo(search.id);
      }
    } else {
      this.trail.leave(event);
    }
    const samePage = !inBook && this.entry.path === target.path;
    this.at += by;
    if (!samePage || this.trail.isElsewhere()) {
      this.#load("back_forward");
    } else {
      this.trail.returned();
    }
  }

  reload(): void {
    this.#load("reload");
  }

  get stored(): string {
    return [...this.values.values()].join();
  }
}

test("a book returns to its own search after another one", () => {
  const tab = new Tab();
  tab.search("wave");
  tab.openBook();
  tab.escape();
  assert.equal(tab.words, "wave");
  tab.search("stone");
  tab.go(-1);
  tab.escape();
  assert.equal(tab.words, "wave");
});

test("going back passes the results of each search", () => {
  const tab = new Tab();
  tab.search("wave");
  tab.openAuthor(X);
  assert.equal(tab.words, null);
  tab.search("stone");
  tab.openBook();
  tab.go(-1);
  assert.equal(tab.words, "stone");
  tab.go(-1);
  assert.equal(tab.words, null);
  tab.go(-1);
  assert.equal(tab.words, "wave");
  tab.go(2);
  assert.equal(tab.words, "stone");
});

test("ending a search keeps the one that led to the page", () => {
  const tab = new Tab();
  tab.search("wave");
  tab.openAuthor(X);
  tab.search("stone");
  tab.end();
  assert.equal(tab.stored.includes("stone"), false);
  tab.go(-1);
  assert.equal(tab.words, "wave");
});

test("results come back after a sign-in on the way", () => {
  for (const leave of [
    (tab: Tab) => tab.escape(),
    (tab: Tab) => tab.go(-1),
  ]) {
    const tab = new Tab();
    tab.search("wave");
    tab.openBook();
    tab.expired = true;
    leave(tab);
    assert.equal(tab.words, "wave");
  }

  const tab = new Tab();
  tab.search("wave");
  tab.openAuthor(X);
  tab.expired = true;
  tab.go(-1);
  assert.equal(tab.words, "wave");
});

test("opening a list by its address from a book does not bring the search back", () => {
  for (const path of ["/", "/authors"]) {
    const tab = new Tab();
    tab.search("wave");
    tab.openBook();
    tab.visit(path);
    assert.equal(tab.words, null);
    assert.equal(tab.values.size, 0);
  }
});

test("reloading keeps the results", () => {
  const tab = new Tab();
  tab.search("wave");
  tab.reload();
  assert.equal(tab.words, "wave");
});

test("a link to the page of the results leaves the search", () => {
  const tab = new Tab();
  tab.search("wave");
  tab.openBook();
  tab.escape();
  tab.visitAgain();
  assert.equal(tab.words, null);
  assert.equal(tab.values.size, 0);
});

test("a sign-in that keeps the kind of navigation still leads to the results", () => {
  const tab = new Tab();
  tab.search("wave");
  tab.openBook();
  tab.entries[1]!.state = null;
  tab.go(-1);
  assert.equal(tab.words, "wave");
});

test("going back to before the search forgets it", () => {
  const tab = new Tab("/authors");
  tab.visit("/");
  tab.search("wave");
  tab.go(-1);
  assert.equal(tab.words, null);
  assert.equal(tab.values.size, 0);
});

test("going from a book past its search shows the plain list", () => {
  const tab = new Tab();
  tab.visit("/authors");
  tab.visit("/");
  tab.search("wave");
  tab.openBook();
  tab.go(-3);
  assert.equal(tab.words, null);
  assert.equal(tab.values.size, 0);
});

test("a late answer does not cover the author opened on the same page", () => {
  const tab = new Tab(X);
  tab.search("wave");
  const late = tab.ask("stone");
  tab.openAuthor(X);
  tab.answer(late);
  assert.equal(tab.words, null);
  assert.deepEqual(tab.entry.state, {});
  tab.go(-1);
  assert.equal(tab.words, "wave");
});

test("going back within one page changes the results", () => {
  const tab = new Tab(X);
  tab.search("wave");
  tab.openAuthor(X);
  tab.search("stone");
  tab.openBook();
  tab.escape();
  assert.equal(tab.words, "stone");
  tab.go(-2);
  assert.equal(tab.words, "stone");
  tab.go(-2);
  assert.equal(tab.words, "wave");
});

test("a book opened while the next answer is awaited belongs to the results shown", () => {
  for (const leave of [
    (tab: Tab) => tab.escape(),
    (tab: Tab) => tab.go(-1),
  ]) {
    const tab = new Tab();
    tab.search("stone");
    const late = tab.ask("wavelet");
    tab.openBook();
    tab.answer(late);
    leave(tab);
    assert.equal(tab.words, "stone");
  }
});

test("words that led nowhere are not kept", () => {
  const tab = new Tab();
  for (const words of ["w", "wa", "wave"]) {
    tab.search(words);
  }
  assert.equal(tab.stored.match(/"query"/g)?.length, 1);
  tab.end();
  assert.equal(tab.values.size, 0);
  assert.deepEqual(tab.entry.state, {});
});

test("the history holds only the ID", () => {
  const tab = new Tab();
  tab.search("wave");
  tab.openBook();
  tab.escape();
  const [, first, , last] = tab.entries;
  assert.equal(/^{"search":"[0-9a-f]{16}","onList":true}$/.test(JSON.stringify(first?.state)), true);
  assert.equal(/^{"search":"[0-9a-f]{16}"}$/.test(JSON.stringify(last?.state)), true);
  assert.equal(JSON.stringify(tab.entries).includes("wave"), false);
});

test("a search is one step above its list, whatever is typed next", () => {
  const tab = new Tab();
  tab.search("wave");
  tab.search("stone");
  assert.equal(tab.at, 1);
  tab.go(-1);
  assert.equal(tab.words, null);
  assert.equal(tab.values.size, 0);
});

test("ending a search goes down to its list instead of putting another above", () => {
  const tab = new Tab();
  tab.search("wave");
  tab.end();
  assert.equal(tab.at, 0);
  tab.search("stone");
  assert.equal(tab.at, 1);
  assert.equal(tab.entries.length, 2);
});

test("ending a search that is not right above its list stays where it is", () => {
  const tab = new Tab();
  tab.search("wave");
  tab.openBook();
  tab.escape();
  tab.end();
  assert.equal(tab.at, 3);
  assert.equal(tab.words, null);
  assert.deepEqual(tab.entry.state, {});
});

test("a search still knows its list after going back to it and reloading", () => {
  const tab = new Tab();
  tab.search("wave");
  tab.openBook();
  tab.go(-1);
  tab.reload();
  tab.end();
  assert.equal(tab.at, 0);
});

test("ending a search made on the way back does not leave the way open", () => {
  const tab = new Tab(X);
  tab.search("wave");
  tab.openAuthor(X);
  tab.search("stone");
  tab.end();
  tab.visitAgain();
  assert.equal(tab.words, null);
});

test("every search on a list remembers where the list was before the first", () => {
  const tab = new Tab();
  tab.answer(tab.trail.ask("wave", undefined, place(300)));
  tab.answer(tab.trail.ask("stone", undefined, place(0)));
  assert.equal(tab.trail.current?.before?.scroll, 300);
  tab.openBook();
  tab.escape();
  assert.equal(tab.trail.current?.before?.scroll, 300);
});

test("results return to the opened book, unless somebody scrolled since", () => {
  const tab = new Tab();
  tab.search("wave");
  tab.trail.open("/works/a", null, 50, false, place(50));
  tab.reload();
  assert.equal(tab.trail.current?.place?.top, 10);
  tab.trail.scrolled(90);
  tab.reload();
  assert.equal(tab.trail.current?.place, null);
  assert.equal(tab.trail.current?.scroll, 90);
});

test("a result opened in another tab does not move this one", () => {
  const tab = new Tab();
  tab.search("wave");
  tab.trail.open("/works/a", null, 50, true, place(50));
  assert.equal(tab.trail.current?.place, null);
});

test("returning to a search includes hidden books as before", () => {
  const tab = new Tab();
  tab.search("wave", true);
  for (const leave of [() => tab.openBook(), () => tab.openAuthor(X)]) {
    leave();
    tab.go(-1);
    assert.equal(tab.words, "wave");
    assert.equal(tab.includesHidden, true);
  }
  tab.openBook();
  tab.escape();
  assert.equal(tab.includesHidden, true);
});

test("a new search does not include hidden books", () => {
  const tab = new Tab();
  tab.search("wave", true);
  tab.end();
  tab.search("wave");
  assert.equal(tab.includesHidden, false);
});

test("loading the page again keeps the words but not the hidden books", () => {
  const tab = new Tab();
  tab.search("wave", true);
  tab.reload();
  assert.equal(tab.words, "wave");
  assert.equal(tab.includesHidden, false);
  // Nor do they come back with the next book.
  tab.openBook();
  tab.go(-1);
  assert.equal(tab.includesHidden, false);
});

test("a page loaded again to sign in keeps the words but not the hidden books", () => {
  for (const expired of [false, true]) {
    const tab = new Tab();
    tab.search("wave", true);
    tab.trail.comeBackAnew();
    tab.expired = expired;
    tab.reload();
    assert.equal(tab.words, "wave");
    assert.equal(tab.includesHidden, false);
  }
});

test("a page that loads itself again keeps the hidden books, only once", () => {
  const tab = new Tab();
  tab.search("wave", true);
  tab.trail.reload();
  tab.reload();
  assert.equal(tab.includesHidden, true);
  tab.reload();
  assert.equal(tab.includesHidden, false);
});
