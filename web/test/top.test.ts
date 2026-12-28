import assert from "node:assert/strict";
import { test } from "node:test";

const SCREEN = 800;

class FakeElement {
  hidden = true;
  readonly listeners = new Map<string, () => void>();
  readonly #page: { activeElement: unknown };

  constructor(page: { activeElement: unknown }) {
    this.#page = page;
  }
  addEventListener(type: string, listener: () => void): void {
    this.listeners.set(type, listener);
  }
  focus(): void {
    this.#page.activeElement = this;
  }
}

let visits = 0;

/** Loads the script on a page that is already scrolled this far. */
async function visit({ scroll = 0, reducedMotion = false } = {}) {
  const listeners = new Map<string, () => void>();
  const page = {
    activeElement: null as unknown,
    getElementById: (id: string) => (id === "to-top" ? button : header),
    addEventListener: (type: string, listener: () => void) => listeners.set(type, listener),
  };
  const button = new FakeElement(page);
  const header = new FakeElement(page);
  const asked: ScrollToOptions[] = [];
  const globals = {
    document: page,
    window: page,
    innerHeight: SCREEN,
    scrollY: scroll,
    matchMedia: () => ({ matches: reducedMotion }),
    scrollTo: (options: ScrollToOptions) => asked.push(options),
  };
  Object.assign(globalThis, globals);
  // Another address, because a module runs only once for each.
  visits += 1;
  await import(`../src/top.ts?visit=${visits}`);
  return {
    document: page,
    button,
    header,
    asked,
    scrollTo: (scrollY: number) => {
      Object.assign(globalThis, { scrollY });
      listeners.get("scroll")?.();
    },
    resizeTo: (innerHeight: number) => {
      Object.assign(globalThis, { innerHeight });
      listeners.get("resize")?.();
    },
    click: () => button.listeners.get("click")?.(),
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

test("a click scrolls smoothly to the top, or at once with reduced motion", async () => {
  const page = await visit({ scroll: 5000 });
  page.click();
  assert.deepEqual(page.asked, [{ top: 0, behavior: "smooth" }]);

  const calm = await visit({ scroll: 5000, reducedMotion: true });
  calm.click();
  assert.deepEqual(calm.asked, [{ top: 0, behavior: "instant" }]);
});

test("the focus moves to the header when its button is about to hide", async () => {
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
