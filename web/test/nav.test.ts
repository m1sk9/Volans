import assert from "node:assert/strict";
import { test } from "node:test";
import {
  type Key,
  actionForKey,
  actionForSide,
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

test("the left arrow and the left side go forward", () => {
  assert.equal(actionForKey(key("ArrowLeft")), "next");
  assert.equal(actionForKey(key("ArrowRight")), "previous");
  assert.equal(actionForSide("left"), "next");
  assert.equal(actionForSide("right"), "previous");
});

test("the other keys", () => {
  assert.equal(actionForKey(key(" ")), "next");
  assert.equal(actionForKey(key(" ", { shiftKey: true })), "previous");
  assert.equal(actionForKey(key("Home")), "first");
  assert.equal(actionForKey(key("End")), "last");
  assert.equal(actionForKey(key("f")), "fullscreen");
  assert.equal(actionForKey(key("F", { shiftKey: true })), "fullscreen");
  assert.equal(actionForKey(key("Escape")), "list");
  assert.equal(actionForKey(key("d")), null);
});

test("browser shortcuts are left alone", () => {
  assert.equal(actionForKey(key("f", { metaKey: true })), null);
  assert.equal(actionForKey(key("f", { ctrlKey: true })), null);
  assert.equal(actionForKey(key("ArrowLeft", { altKey: true })), null);
});

test("page turns stop at both ends", () => {
  assert.equal(targetPage("next", 4, 5), 5);
  assert.equal(targetPage("next", 5, 5), 5);
  assert.equal(targetPage("previous", 1, 5), 1);
  assert.equal(targetPage("first", 3, 5), 1);
  assert.equal(targetPage("last", 3, 5), 5);
  assert.equal(targetPage("fullscreen", 3, 5), 3);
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
