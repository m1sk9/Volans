import assert from "node:assert/strict";
import { test } from "node:test";
import { ListBefore } from "../src/before.ts";
import type { Place } from "../src/place.ts";

const BOX = 80;

/** A list below its search box, in a browser that scrolls to the box when it is used. */
class Page {
  readonly before = new ListBefore();
  scroll = 0;
  isSearching = false;

  readonly #look = (): Place | null =>
    this.isSearching ? null : ({ scroll: this.scroll } as Place);

  get #isBoxInSight(): boolean {
    return this.scroll < BOX;
  }

  get place(): number | null {
    return this.before.place?.scroll ?? null;
  }

  /** Somebody scrolls, or the browser does. */
  scrollTo(scroll: number): void {
    if (scroll !== this.scroll) {
      this.scroll = scroll;
      if (!this.isSearching) {
        this.before.scrolled(this.#isBoxInSight);
      }
    }
  }

  #reveal(): void {
    if (!this.#isBoxInSight) {
      this.scrollTo(0);
    }
  }

  /** The key `/`, the pointer or the key Tab. */
  focus(): void {
    this.before.enter(this.#look, this.#isBoxInSight);
    this.#reveal();
  }

  /** The focus event that comes when the window gets it back. */
  focusAgain(): void {
    this.before.enter(this.#look, this.#isBoxInSight);
  }

  blur(): void {
    this.before.exit();
  }

  search(): void {
    this.before.type(this.#look, this.#isBoxInSight);
    this.#reveal();
    this.isSearching = true;
  }

  /** Empties the box with the focus in it, which shows the list where it was. */
  clear(): void {
    const { place } = this.before;
    this.isSearching = false;
    this.scroll = place?.scroll ?? 0;
    this.before.ended(place);
  }
}

test("a search returns to where the list was before the box took the focus", () => {
  const page = new Page();
  page.scrollTo(5000);
  page.focus();
  page.search();
  assert.equal(page.place, 5000);
});

test("clicking the box that already has the focus changes nothing", () => {
  const page = new Page();
  page.scrollTo(5000);
  page.focus();
  page.focus();
  page.search();
  assert.equal(page.place, 5000);
});

test("switching to another window and back changes nothing", () => {
  const page = new Page();
  page.scrollTo(5000);
  page.focus();
  page.focusAgain();
  page.search();
  page.focusAgain();
  assert.equal(page.place, 5000);
  page.clear();
  page.focusAgain();
  page.scrollTo(0);
  page.search();
  assert.equal(page.place, 0);
});

test("after clearing a search, the next one starts from where somebody scrolled", () => {
  for (const scroll of [0, 40, 9000]) {
    const page = new Page();
    page.scrollTo(5000);
    page.focus();
    page.search();
    page.clear();
    page.scrollTo(scroll);
    page.search();
    assert.equal(page.place, scroll);
  }
});

test("after clearing a search and scrolling, there is nowhere to return to", () => {
  const page = new Page();
  page.scrollTo(5000);
  page.focus();
  page.search();
  page.clear();
  page.scrollTo(0);
  assert.equal(page.place, null);
});

test("after clearing a search, the next one returns to the same place", () => {
  const page = new Page();
  page.scrollTo(5000);
  page.focus();
  page.search();
  page.clear();
  page.search();
  assert.equal(page.place, 5000);
});

test("scrolling away from the box before typing counts", () => {
  const page = new Page();
  page.scrollTo(5000);
  page.focus();
  page.scrollTo(700);
  page.search();
  assert.equal(page.place, 700);
});

test("leaving the box without a search and scrolling starts anew", () => {
  const page = new Page();
  page.scrollTo(5000);
  page.focus();
  page.blur();
  page.scrollTo(300);
  page.focus();
  page.search();
  assert.equal(page.place, 300);
});
