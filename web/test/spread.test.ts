import assert from "node:assert/strict";
import { test } from "node:test";
import { indexOfPage, neighbours, pageToSave, spreads } from "../src/spread.ts";

function arranged(pageCount: number, options: { alone?: boolean; wide?: number[] } = {}) {
  const { alone = true, wide = [] } = options;
  const isWide = (page: number): boolean => wide.includes(page);
  return spreads(pageCount, { double: true, coverAlone: alone, isWide });
}

test("one page at a time when not in spreads", () => {
  const isWide = (): boolean => false;
  assert.deepEqual(spreads(3, { double: false, coverAlone: true, isWide }), [[1], [2], [3]]);
});

test("the cover stands alone unless the pairs are shifted by one page", () => {
  assert.deepEqual(arranged(6), [[1], [2, 3], [4, 5], [6]]);
  assert.deepEqual(arranged(6, { alone: false }), [[1, 2], [3, 4], [5, 6]]);
  assert.deepEqual(arranged(1), [[1]]);
  assert.deepEqual(arranged(1, { alone: false }), [[1]]);
});

test("a wide page is shown alone and pairs start again after it", () => {
  assert.deepEqual(arranged(8, { wide: [5] }), [[1], [2, 3], [4], [5], [6, 7], [8]]);
  assert.deepEqual(arranged(5, { wide: [1] }), [[1], [2, 3], [4, 5]]);
  assert.deepEqual(arranged(5, { alone: false, wide: [2, 3] }), [[1], [2], [3], [4, 5]]);
});

test("every page belongs to exactly one group, in order", () => {
  for (const alone of [true, false]) {
    for (const wide of [[], [1], [2], [3, 4, 9], [10]]) {
      const pages = arranged(10, { alone, wide }).flat();
      assert.deepEqual(pages, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    }
  }
});

test("a page is found in its group", () => {
  const groups = arranged(6);
  assert.equal(indexOfPage(groups, 1), 0);
  assert.equal(indexOfPage(groups, 3), 1);
  assert.equal(indexOfPage(groups, 99), 0);
});

test("whole groups are kept ready, those ahead first", () => {
  const singles = [[1], [2], [3], [4], [5]];
  assert.deepEqual(neighbours(singles, 2, { ahead: 2, behind: 1 }), [[4], [5], [2]]);
  assert.deepEqual(neighbours(singles, 4, { ahead: 2, behind: 1 }), [[4]]);
  assert.deepEqual(neighbours(singles, 0, { ahead: 1, behind: 0 }), [[2]]);
  const pairs = arranged(9);
  assert.deepEqual(neighbours(pairs, 1, { ahead: 2, behind: 1 }), [[4, 5], [1]]);
  assert.deepEqual(neighbours(pairs, 0, { ahead: 1, behind: 0 }), [[2, 3]]);
});

test("a work is finished once its last page was on the screen", () => {
  assert.equal(pageToSave([4, 5], 6), 4);
  assert.equal(pageToSave([5, 6], 6), 6);
  assert.equal(pageToSave([6], 6), 6);
});
