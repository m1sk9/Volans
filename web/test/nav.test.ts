import assert from "node:assert/strict";
import { test } from "node:test";
import {
  type Key,
  actionForKey,
  actionForSide,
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
  assert.equal(actionForKey(key("s")), "spread");
  assert.equal(actionForKey(key("c")), "cover");
  assert.equal(actionForKey(key("Z", { shiftKey: true })), "zoom");
  assert.equal(actionForKey(key("d")), null);
});

test("browser shortcuts are left alone", () => {
  assert.equal(actionForKey(key("c", { metaKey: true })), null);
  assert.equal(actionForKey(key("s", { ctrlKey: true })), null);
  assert.equal(actionForKey(key("f", { metaKey: true })), null);
  assert.equal(actionForKey(key("f", { ctrlKey: true })), null);
  assert.equal(actionForKey(key("ArrowLeft", { altKey: true })), null);
});

test("page turns move by what is shown together and stop at both ends", () => {
  const groups = [[1], [2, 3], [4, 5]];
  assert.equal(targetPage("next", 1, groups), 2);
  assert.equal(targetPage("next", 3, groups), 4);
  assert.equal(targetPage("next", 4, groups), 4);
  assert.equal(targetPage("previous", 4, groups), 2);
  assert.equal(targetPage("previous", 1, groups), 1);
  assert.equal(targetPage("first", 5, groups), 1);
  assert.equal(targetPage("last", 1, groups), 4);
  assert.equal(targetPage("zoom", 3, groups), 3);
});
