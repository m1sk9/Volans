import assert from "node:assert/strict";
import { test } from "node:test";
import { type Place, PlaceMemory, isSameView, startFor, wasLeft } from "../src/place.ts";

const AUTHOR = `/authors/${"0a".repeat(16)}`;
const BOOK = "/works/1";
const OTHER = "/works/2";
const HOST = "https://volans.example";

function place(change: Partial<Place> = {}): Place {
  return {
    path: "/",
    opened: BOOK,
    card: BOOK,
    section: "all",
    top: 120,
    left: 0,
    scroll: 4000,
    shelf: 0,
    width: 1280,
    height: 800,
    covers: true,
    ...change,
  };
}

function tab(values = new Map<string, string>()) {
  const memory = new PlaceMemory(() => ({
    getItem: (key) => values.get(key) ?? null,
    setItem: (key, value) => void values.set(key, value),
  }));
  return { memory, values };
}

const back = (path: string) => ({
  navigationType: "traverse",
  destination: { url: HOST + path },
});

test("going back shows each list where it was left", () => {
  const { memory } = tab();
  const authors = memory.leave(place({ path: "/authors", opened: AUTHOR, card: AUTHOR, scroll: 1 }));
  const author = memory.leave(place({ path: AUTHOR, scroll: 2 }));

  assert.equal(memory.arrive(AUTHOR, "back_forward", author)?.scroll, 2);
  assert.equal(memory.arrive("/authors", "back_forward", authors)?.scroll, 1);
});

test("two entries of the same list keep their own places", () => {
  const { memory } = tab();
  const first = memory.leave(place({ scroll: 1 }));
  const second = memory.leave(place({ scroll: 2, opened: OTHER, card: OTHER }));

  assert.equal(memory.arrive("/", "back_forward", second)?.scroll, 2);
  assert.equal(memory.arrive("/", "back_forward", first)?.scroll, 1);
});

test("the button of the reader returns to where its book was opened, once", () => {
  const { memory } = tab();
  memory.leave(place({ scroll: 1 }));
  const first = memory.open(BOOK, "navigate", null);
  memory.leave(place({ scroll: 2 }));
  memory.open(BOOK, "navigate", null);

  memory.returnTo(first!.id);
  assert.equal(memory.arrive("/", "navigate", null)?.scroll, 1);
  assert.equal(memory.arrive("/", "navigate", null), null);
});

test("a book opened by its address does not know a place, even if it once had one", () => {
  const { memory } = tab();
  memory.leave(place());
  assert.equal(memory.open(BOOK, "navigate", null)?.scroll, 4000);

  assert.equal(memory.open(BOOK, "navigate", null), null);
});

test("a book opened by its address instead of the one chosen does not know a place", () => {
  const { memory } = tab();
  memory.leave(place());

  assert.equal(memory.open(OTHER, "navigate", null), null);
  assert.equal(memory.open(BOOK, "navigate", null), null);
});

test("a book still knows its place after reloading and after going forward to it", () => {
  const { memory } = tab();
  memory.leave(place());
  const { id } = memory.open(BOOK, "navigate", null)!;

  assert.equal(memory.open(BOOK, "reload", { place: id })?.scroll, 4000);
  assert.equal(memory.open(BOOK, "back_forward", { place: id })?.scroll, 4000);
});

test("a book still knows its place when a sign-in comes in between", () => {
  const { memory } = tab();
  memory.leave(place());
  const { id } = memory.open(BOOK, "navigate", null)!;

  memory.reopen(id);
  assert.equal(memory.open(BOOK, "navigate", null)?.scroll, 4000);
  memory.go(back(BOOK), "/");
  assert.equal(memory.open(BOOK, "navigate", null)?.scroll, 4000);
});

test("following a link or typing the address shows the top, whatever the state says", () => {
  const { memory } = tab();
  const state = memory.leave(place());

  assert.equal(memory.arrive("/", "navigate", state), null);
});

test("a list that loads in between uses up the way back", () => {
  const { memory } = tab();
  memory.leave(place());

  memory.returnTo(memory.open(BOOK, "navigate", null)!.id);
  assert.equal(memory.arrive("/authors", "navigate", null), null);
  assert.equal(memory.arrive("/", "navigate", null), null);
});

test("going back through a sign-in, which loses the state, still finds the place", () => {
  const { memory } = tab();
  memory.leave(place());

  memory.go(back("/"), BOOK);
  assert.equal(memory.arrive("/", "navigate", null)?.scroll, 4000);
});

test("opening another address from a book is not going back", () => {
  const { memory } = tab();
  memory.leave(place());

  memory.go({ ...back("/"), navigationType: "push" }, BOOK);
  assert.equal(memory.arrive("/", "navigate", null), null);
});

test("the state of the entry wins over the last place of the book", () => {
  const { memory } = tab();
  const first = memory.leave(place({ scroll: 1 }));
  memory.leave(place({ scroll: 2 }));

  memory.go(back("/"), BOOK);
  assert.equal(memory.arrive("/", "back_forward", first)?.scroll, 1);
});

test("a list left for a search is found by going back, but not from a book", () => {
  const { memory } = tab();
  const state = memory.leave(place({ opened: "", scroll: 7 }));

  assert.equal(memory.open(BOOK, "navigate", null), null);
  assert.equal(memory.arrive("/", "reload", state)?.scroll, 7);
});

test("going forward and back again finds the same place", () => {
  const { memory } = tab();
  const state = memory.leave(place({ opened: "", scroll: 7 }));

  for (let times = 0; times < 3; times += 1) {
    assert.equal(memory.arrive("/", "back_forward", state)?.scroll, 7);
  }
});

test("another tab knows nothing of the places", () => {
  const { memory } = tab();
  const state = memory.leave(place());

  assert.equal(tab().memory.arrive("/", "back_forward", state), null);
});

test("the history holds nothing but a random ID", () => {
  const { memory } = tab();
  const state = memory.leave(place());

  assert.deepEqual(Object.keys(state ?? {}), ["place"]);
  assert.equal(/^[0-9a-f]{16}$/.test(state?.place ?? ""), true);
  assert.equal(wasLeft(state), true);
  assert.equal(wasLeft({}), false);
  assert.equal(wasLeft(null), false);
  assert.equal(wasLeft({ search: "0123456789abcdef" }), false);
});

test("a tab keeps only the last 50 places", () => {
  const { memory } = tab();
  const states = Array.from({ length: 51 }, (_, scroll) => memory.leave(place({ scroll })));

  assert.equal(memory.arrive("/", "back_forward", states[0]), null);
  assert.equal(memory.arrive("/", "back_forward", states[1])?.scroll, 1);
});

test("without storage nothing is marked, so the browser keeps scrolling by itself", () => {
  const memory = new PlaceMemory(() => {
    throw new Error("blocked");
  });

  assert.equal(memory.leave(place()), null);
  assert.equal(memory.open(BOOK, "navigate", null), null);
  assert.equal(memory.arrive("/", "navigate", null), null);
});

test("damaged storage is ignored", () => {
  for (const stored of ["{", "null", "[]", '{"places":[{"id":"x"},null],"next":"x","from":"x"}']) {
    const { memory } = tab(new Map([["volans.places", stored]]));
    assert.equal(memory.arrive("/", "navigate", null), null);
  }
});

test("in the same view a card is where it was, even if partly out of sight", () => {
  assert.equal(startFor(120, 300, 800, true), 120);
  assert.equal(startFor(-200, 300, 800, true), -200);
  assert.equal(startFor(700, 300, 800, true), 700);
});

test("in another view all of the card is in sight, as near as possible to where it was", () => {
  assert.equal(startFor(120, 300, 800, false), 120);
  assert.equal(startFor(-200, 300, 800, false), 16);
  assert.equal(startFor(700, 300, 600, false), 284);
  assert.equal(startFor(100, 900, 600, false), 16);
});

test("a card that would be out of sight is shown even in the same view", () => {
  assert.equal(startFor(-200, 50, 800, true), 16);
  assert.equal(startFor(900, 300, 800, true), 484);
});

test("a view is another one after a change of the window or the covers", () => {
  const view = { width: 390, height: 800, covers: true };
  assert.equal(isSameView(view, { ...view }), true);
  assert.equal(isSameView(view, { ...view, width: 800 }), false);
  assert.equal(isSameView(view, { ...view, height: 390 }), false);
  assert.equal(isSameView(view, { ...view, height: 744 }), true);
  assert.equal(isSameView(view, { ...view, covers: false }), false);
});
