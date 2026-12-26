import assert from "node:assert/strict";
import { test } from "node:test";
import {
  type Key,
  actionForKey,
  actionForSide,
  opposite,
  pagesToKeep,
  parsePage,
  targetPage,
} from "../src/nav.ts";

function key(name: string, modifiers: Partial<Key> = {}): Key {
  return {
    key: name,
    shiftKey: false,
    ctrlKey: false,
    metaKey: false,
    altKey: false,
    ...modifiers,
  };
}

test("in a right-bound work the left arrow goes forward", () => {
  assert.equal(actionForKey(key("ArrowLeft"), "rtl"), "next");
  assert.equal(actionForKey(key("ArrowRight"), "rtl"), "previous");
});

test("in a left-bound work the right arrow goes forward", () => {
  assert.equal(actionForKey(key("ArrowLeft"), "ltr"), "previous");
  assert.equal(actionForKey(key("ArrowRight"), "ltr"), "next");
});

test("on-screen buttons follow the same sides as the arrows", () => {
  assert.equal(actionForSide("left", "rtl"), "next");
  assert.equal(actionForSide("right", "rtl"), "previous");
  assert.equal(actionForSide("left", "ltr"), "previous");
  assert.equal(actionForSide("right", "ltr"), "next");
});

test("the other keys do not depend on the direction", () => {
  for (const direction of ["rtl", "ltr"] as const) {
    assert.equal(actionForKey(key(" "), direction), "next");
    assert.equal(actionForKey(key(" ", { shiftKey: true }), direction), "previous");
    assert.equal(actionForKey(key("Home"), direction), "first");
    assert.equal(actionForKey(key("End"), direction), "last");
    assert.equal(actionForKey(key("f"), direction), "fullscreen");
    assert.equal(actionForKey(key("D", { shiftKey: true }), direction), "direction");
    assert.equal(actionForKey(key("Escape"), direction), "list");
    assert.equal(actionForKey(key("x"), direction), null);
  }
});

test("browser shortcuts are left alone", () => {
  assert.equal(actionForKey(key("f", { metaKey: true }), "rtl"), null);
  assert.equal(actionForKey(key("d", { ctrlKey: true }), "rtl"), null);
  assert.equal(actionForKey(key("ArrowLeft", { altKey: true }), "rtl"), null);
});

test("switching the direction twice returns to the start", () => {
  assert.equal(opposite("rtl"), "ltr");
  assert.equal(opposite("ltr"), "rtl");
});

test("page turns stop at both ends", () => {
  assert.equal(targetPage("next", 4, 5), 5);
  assert.equal(targetPage("next", 5, 5), 5);
  assert.equal(targetPage("previous", 1, 5), 1);
  assert.equal(targetPage("first", 3, 5), 1);
  assert.equal(targetPage("last", 3, 5), 5);
  assert.equal(targetPage("direction", 3, 5), 3);
});

test("a typed page is clamped, and anything but digits is refused", () => {
  assert.equal(parsePage(" 3 ", 5), 3);
  assert.equal(parsePage("\uff13", 5), 3);
  assert.equal(parsePage("0", 5), 1);
  assert.equal(parsePage("99", 5), 5);
  for (const input of ["", "-1", "1.5", "1e1", "abc"]) {
    assert.equal(parsePage(input, 5), null);
  }
});

test("two pages ahead and one behind are kept, nearest first", () => {
  assert.deepEqual(pagesToKeep(5, 10), [5, 6, 7, 4]);
  assert.deepEqual(pagesToKeep(1, 10), [1, 2, 3]);
  assert.deepEqual(pagesToKeep(10, 10), [10, 9]);
  assert.deepEqual(pagesToKeep(1, 1), [1]);
});
