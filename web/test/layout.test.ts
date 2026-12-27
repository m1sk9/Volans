import assert from "node:assert/strict";
import { test } from "node:test";
import { canvasScale, fit, zoneAt } from "../src/layout.ts";

const view = { width: 1000, height: 600 };

test("a whole page fits in both directions", () => {
  assert.deepEqual(fit([0.5], view, "whole", 1), [{ width: 300, height: 600 }]);
  assert.deepEqual(fit([4], view, "whole", 1), [{ width: 1000, height: 250 }]);
});

test("two pages share the screen at the same height", () => {
  assert.deepEqual(fit([0.5, 0.7], view, "whole", 1), [
    { width: 300, height: 600 },
    { width: 420, height: 600 },
  ]);
  const wide = fit([1, 1.5], view, "whole", 1);
  assert.deepEqual(wide, [{ width: 400, height: 400 }, { width: 600, height: 400 }]);
});

test("fitting the width lets the page be taller than the screen", () => {
  assert.deepEqual(fit([0.5], view, "width", 1), [{ width: 1000, height: 2000 }]);
  assert.deepEqual(fit([0.5, 0.5], view, "width", 1), [
    { width: 500, height: 1000 },
    { width: 500, height: 1000 },
  ]);
});

test("sizes are whole device pixels and never exceed the screen", () => {
  for (const density of [1, 1.5, 2, 3]) {
    for (const ratios of [[0.7], [0.7071, 0.7071], [0.333, 0.91]]) {
      const boxes = fit(ratios, view, "whole", density);
      const total = boxes.reduce((sum, box) => sum + box.width, 0);
      assert.equal(total <= view.width + 1e-6, true);
      for (const length of boxes.flatMap(({ width, height }) => [width, height])) {
        assert.equal(Math.abs(length * density - Math.round(length * density)) < 1e-6, true);
      }
    }
  }
});

test("a canvas follows the density of the screen up to what browsers allow", () => {
  assert.equal(canvasScale({ width: 390, height: 550 }, 3), 3);
  const scale = canvasScale({ width: 3000, height: 6000 }, 2);
  assert.equal(3000 * scale * 6000 * scale <= 16_777_217, true);
});

test("the sides are 40% each, also when the page is pinched", () => {
  assert.equal(zoneAt(399, 0, 1000), "left");
  assert.equal(zoneAt(400, 0, 1000), "middle");
  assert.equal(zoneAt(599, 0, 1000), "middle");
  assert.equal(zoneAt(600, 0, 1000), "right");
  assert.equal(zoneAt(510, 500, 100), "left");
  assert.equal(zoneAt(590, 500, 100), "right");
});
