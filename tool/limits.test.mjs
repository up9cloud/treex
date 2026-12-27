import assert from "node:assert/strict";
import { test } from "node:test";
import { isWorse, settle } from "./limits.mjs";

const print = (runs, now) => settle("limits.print", runs, now); // measuring error: 1%

test("a better run and one within the error join the last runs", () => {
  assert.deepEqual(print([1000], 500), [1000, 500]);
  assert.deepEqual(print([1000], 1010), [1000, 1010]);
});

test("only the last five are kept", () => {
  assert.deepEqual(print([1000, 1001, 1002, 1003, 1004], 1005), [1001, 1002, 1003, 1004, 1005]);
});

test("the average decides, not the best run", () => {
  assert.equal(isWorse("limits.print", [900, 1000, 1100], 1005), false);
  assert.equal(isWorse("limits.print", [900, 1000, 1100], 1011), true);
});

test("a worse run starts the average over", () => {
  assert.deepEqual(print([1000, 1000, 1000], 1011), [1011]);
});

test("a first run has nothing to be worse than", () => {
  assert.deepEqual(print([], 1000), [1000]);
});

test("an error in the unit itself", () => {
  assert.equal(isWorse("limits.idle", [0], 20), false);
  assert.equal(isWorse("limits.idle", [0], 30), true);
});
