import assert from "node:assert/strict";
import { test } from "node:test";
import { count } from "./comments.mjs";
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

test("comments have no measuring error", () => {
  assert.equal(isWorse("limits.comments", [7.31, 7.31, 7.31, 7.31, 7.31], 7.31), false);
  assert.equal(isWorse("limits.comments", [7.31, 7.31, 7.31, 7.31, 7.31], 7.32), true);
});

test("what counts as a comment", () => {
  const cases = [
    ["*.rs", "// why\nlet a = 1; // same line\n\n", 1, 1],
    ["*.rs", "//! docs\n/// docs\nfn a() {}", 0, 1],
    ["*.mjs", "/** one\n * two */\nlet a;\n// oxlint-disable-next-line x\nlet b;", 2, 2],
    ["*.html", "<!-- one\ntwo -->\n<p>\n/* css */\na {}", 3, 2],
    ["*.sh", "#!/bin/sh\n# why\n# shellcheck disable=SC1\nls", 1, 2],
  ];
  for (const [kind, text, comments, code] of cases) assert.deepEqual(count(text, kind), { comments, code }, text);
});
