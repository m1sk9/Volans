import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { runInNewContext } from "node:vm";

const source = fileURLToPath(new URL("../src/list.ts", import.meta.url));
const script = stripTypeScriptTypes(readFileSync(source, "utf8"));

type Listener = (event: { target: unknown; detail: number }) => void;

class FakeElement {
  readonly classes = new Set<string>();
  readonly attributes = new Map<string, string>();
  title = "";
  blurred = 0;
  readonly classList = {
    contains: (name: string): boolean => this.classes.has(name),
    toggle: (name: string, force = !this.classes.has(name)): boolean => {
      this.classes[force ? "add" : "delete"](name);
      return force;
    },
  };
  closest(): this {
    return this;
  }
  setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }
  blur(): void {
    this.blurred += 1;
  }
}

/** Loads the page as the browser would, with what an earlier visit stored. */
function visit(storage: Pick<Storage, "getItem" | "setItem">) {
  const root = new FakeElement();
  const button = new FakeElement();
  const listeners = new Map<string, Listener>();
  runInNewContext(script, {
    Element: FakeElement,
    HTMLElement: FakeElement,
    HTMLImageElement: class {},
    localStorage: storage,
    document: {
      documentElement: root,
      getElementById: () => button,
      addEventListener: (type: string, listener: Listener) => listeners.set(type, listener),
    },
  });
  const hiddenBeforeBody = root.classes.has("no-thumbs");
  listeners.get("DOMContentLoaded")?.({ target: null, detail: 0 });
  return {
    hiddenBeforeBody,
    button,
    hidden: () => root.classes.has("no-thumbs"),
    click: (detail = 1) => listeners.get("click")?.({ target: button, detail }),
  };
}

function memory(): Pick<Storage, "getItem" | "setItem"> {
  const values = new Map<string, string>();
  return {
    getItem: (key) => values.get(key) ?? null,
    setItem: (key, value) => void values.set(key, value),
  };
}

test("thumbnails are shown at first, and the choice lasts across visits", () => {
  const storage = memory();

  const first = visit(storage);
  assert.equal(first.hiddenBeforeBody, false);
  assert.equal(first.button.title, "Hide covers");
  first.click();
  assert.equal(first.hidden(), true);

  const second = visit(storage);
  assert.equal(second.hiddenBeforeBody, true);
  assert.equal(second.button.title, "Show covers");
  assert.equal(second.button.attributes.get("aria-label"), "Show covers");
  second.click();

  assert.equal(visit(storage).hiddenBeforeBody, false);
});

test("the switch still works when the browser blocks storage", () => {
  const refuse = (): never => {
    throw new Error("blocked");
  };
  const page = visit({ getItem: refuse, setItem: refuse });
  page.click();
  assert.equal(page.hidden(), true);
});

test("only a mouse click gives up the focus", () => {
  const page = visit(memory());
  page.click(0);
  assert.equal(page.button.blurred, 0);
  page.click(1);
  assert.equal(page.button.blurred, 1);
});
