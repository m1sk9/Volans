import assert from "node:assert/strict";
import { mock, test } from "node:test";
import { comeBack, placeOfList } from "../src/comeback.ts";
import type { Place } from "../src/place.ts";

const SCREEN = 800;
const CARD = 3000;

class FakeElement extends EventTarget {
  hidden = true;
  readonly #page: { activeElement: unknown };

  constructor(page: { activeElement: unknown }) {
    super();
    this.#page = page;
  }
  focus(): void {
    this.#page.activeElement = this;
  }
}

/** A list with one card, this far below the top of the page. */
class FakeList {
  hidden = false;
  offsetHeight = 9000;
  readonly #link = { pathname: "/works/1", hash: "", focus: (): void => {} };
  readonly #card = {
    isConnected: true,
    parentElement: { getBoundingClientRect: () => ({ left: 0 }) },
    querySelector: () => this.#link,
    closest: () => null,
    getBoundingClientRect: () => {
      const top = this.cardAt - scrollY;
      return { top, bottom: top + 300, left: 0, width: 200, height: 300 };
    },
  };
  cardAt = CARD;

  querySelector(): null {
    return null;
  }
  querySelectorAll(): unknown[] {
    return [this.#card];
  }
  addEventListener(): void {}
}

let visits = 0;
let last: EventTarget | undefined;

mock.timers.enable({ apis: ["setTimeout"] });

/** Loads the script on a page that is already scrolled this far. */
async function visit({ scroll = 0, reducedMotion = false } = {}) {
  const page = Object.assign(new EventTarget(), {
    activeElement: null as unknown,
    documentElement: { classList: { contains: () => false } },
    getElementById: (id: string) => (id === "to-top" ? button : header),
  });
  const button = new FakeElement(page);
  const header = new FakeElement(page);
  const list = new FakeList();
  const asked: ScrollToOptions[] = [];
  let resized = (): void => {};
  const scrollTo = (scrollY: number): void => {
    Object.assign(globalThis, { scrollY });
    page.dispatchEvent(new Event("scroll"));
  };
  Object.assign(globalThis, {
    document: page,
    window: page,
    location: { pathname: "/" },
    innerWidth: 390,
    innerHeight: SCREEN,
    scrollY: scroll,
    matchMedia: () => ({ matches: reducedMotion }),
    // The smooth way there takes a while, so the tests make its steps.
    scrollTo: (to: ScrollToOptions | number, top?: number) => {
      if (typeof to === "object") {
        asked.push(to);
      } else {
        scrollTo(top ?? 0);
      }
    },
    ResizeObserver: class {
      #isWatching = true;
      constructor(callback: () => void) {
        resized = () => this.#isWatching && callback();
      }
      observe(): void {}
      disconnect(): void {
        this.#isWatching = false;
      }
    },
  });
  // Another address, because a module runs only once for each.
  visits += 1;
  // `comeback.ts` has only one, so the way up on the last page has to end.
  last?.dispatchEvent(new Event("scrollend"));
  last = page;
  await import(`../src/top.ts?visit=${visits}`);
  return {
    document: page,
    button,
    header,
    list: list as unknown as HTMLElement,
    asked,
    scrollTo,
    stopScrolling: () => page.dispatchEvent(new Event("scrollend")),
    resizeTo: (innerHeight: number) => {
      Object.assign(globalThis, { innerHeight });
      page.dispatchEvent(new Event("resize"));
    },
    /** Something above the card gets this much taller. */
    growBy: (height: number) => {
      list.cardAt += height;
      list.offsetHeight += height;
      resized();
    },
    press: () => {
      button.dispatchEvent(new Event("pointerdown"));
      button.dispatchEvent(new Event("click"));
    },
    pressKey: () => button.dispatchEvent(new Event("click")),
  };
}

test("the button shows only further down than one screen", async () => {
  const page = await visit();
  assert.equal(page.button.hidden, true);
  page.scrollTo(SCREEN);
  assert.equal(page.button.hidden, true);
  page.scrollTo(SCREEN + 1);
  assert.equal(page.button.hidden, false);
  page.scrollTo(0);
  assert.equal(page.button.hidden, true);
});

test("the button shows at once on a page that is already far down", async () => {
  assert.equal((await visit({ scroll: 5000 })).button.hidden, false);
});

test("the button follows the height of the window", async () => {
  const page = await visit({ scroll: 1000 });
  page.resizeTo(1200);
  assert.equal(page.button.hidden, true);
  page.resizeTo(600);
  assert.equal(page.button.hidden, false);
});

test("a press scrolls smoothly to the top, or at once with reduced motion", async () => {
  const page = await visit({ scroll: 5000 });
  page.press();
  assert.deepEqual(page.asked, [{ top: 0, behavior: "smooth" }]);

  const calm = await visit({ scroll: 5000, reducedMotion: true });
  calm.press();
  assert.deepEqual(calm.asked, [{ top: 0, behavior: "instant" }]);
});

test("after a press the button stays a moment to take a second one", async () => {
  const page = await visit({ scroll: 5000 });
  page.press();
  page.scrollTo(0);
  mock.timers.tick(400);
  assert.equal(page.button.hidden, false);
  page.press();
  mock.timers.tick(400);
  assert.equal(page.button.hidden, false);
  mock.timers.tick(100);
  assert.equal(page.button.hidden, true);
});

test("the button stays when somebody scrolls down again before it hides", async () => {
  const page = await visit({ scroll: 5000 });
  page.press();
  page.scrollTo(0);
  page.scrollTo(2000);
  mock.timers.tick(1000);
  assert.equal(page.button.hidden, false);

  page.press();
  page.scrollTo(0);
  mock.timers.tick(500);
  assert.equal(page.button.hidden, true);
});

test("the button hides at once after a key", async () => {
  const page = await visit({ scroll: 5000 });
  page.pressKey();
  page.scrollTo(0);
  assert.equal(page.button.hidden, true);
});

test("the focus moves to the header with a press, even if the button never had it", async () => {
  const page = await visit({ scroll: 5000 });
  page.press();
  assert.equal(page.document.activeElement, page.header);
});

test("the focus moves to the header when its button hides without a press", async () => {
  const page = await visit({ scroll: 5000 });
  page.button.focus();
  page.scrollTo(SCREEN + 1);
  assert.equal(page.document.activeElement, page.button);
  page.scrollTo(0);
  assert.equal(page.document.activeElement, page.header);
});

test("the focus stays where it is when it is not on the button", async () => {
  const page = await visit({ scroll: 5000 });
  const card = {};
  page.document.activeElement = card;
  page.scrollTo(0);
  assert.equal(page.document.activeElement, card);
});

test("a list brought back to a place is no longer held there after a press", async () => {
  const page = await visit({ scroll: CARD - 100 });
  const place: Place = placeOfList(page.list);
  comeBack(page.list, place);
  page.growBy(50);
  assert.equal(scrollY, CARD - 50);

  page.press();
  page.growBy(50);
  assert.equal(scrollY, CARD - 50);
});

test("on the way up the place of the list is its top", async () => {
  const page = await visit({ scroll: 5000 });
  page.press();
  page.scrollTo(CARD);
  const { scroll, card } = placeOfList(page.list);
  assert.deepEqual({ scroll, card }, { scroll: 0, card: "" });
});

test("the place of the list is where somebody stopped the way up", async () => {
  const stopped = await visit({ scroll: 5000 });
  stopped.press();
  stopped.scrollTo(CARD);
  stopped.stopScrolling();
  assert.equal(placeOfList(stopped.list).scroll, CARD);

  const turned = await visit({ scroll: 5000 });
  turned.press();
  turned.scrollTo(CARD - 100);
  turned.scrollTo(CARD);
  assert.equal(placeOfList(turned.list).scroll, CARD);
});
