import assert from "node:assert/strict";
import { test } from "node:test";
import { type Swipe, actionForSwipe } from "../src/swipe.ts";

function swipe(change: Partial<Swipe>): Swipe {
  return {
    dx: 120,
    dy: 10,
    duration: 200,
    fingers: 1,
    startX: 150,
    width: 390,
    zoomed: false,
    ...change,
  };
}

test("pushing the page to the right goes on in a right-bound work", () => {
  assert.equal(actionForSwipe(swipe({ dx: 120 })), "next");
  assert.equal(actionForSwipe(swipe({ dx: -120 })), "previous");
});

test("taps, scrolling and slanted moves do not turn pages", () => {
  assert.equal(actionForSwipe(swipe({ dx: 5, dy: 0 })), null);
  assert.equal(actionForSwipe(swipe({ dx: 47 })), null);
  assert.equal(actionForSwipe(swipe({ dx: 10, dy: 300 })), null);
  assert.equal(actionForSwipe(swipe({ dx: 100, dy: -60 })), null);
});

test("a slow drag, a pinch and an enlarged page do not turn pages", () => {
  assert.equal(actionForSwipe(swipe({ duration: 1500 })), null);
  assert.equal(actionForSwipe(swipe({ fingers: 2 })), null);
  assert.equal(actionForSwipe(swipe({ zoomed: true })), null);
});

test("swipes from the edges are left to the browser", () => {
  assert.equal(actionForSwipe(swipe({ startX: 5 })), null);
  assert.equal(actionForSwipe(swipe({ startX: 385, dx: -120 })), null);
});
