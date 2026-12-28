// commit-msg: when a commit adds more code than it removes, its message says why.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { CODE } from "./comments.mjs";

const git = (...args) => execFileSync("git", args, { encoding: "utf8", maxBuffer: 1 << 28 });

const byFile = new Map();
let file;
for (const line of git("diff", "--cached", "--unified=0", "--no-renames", "--no-color", "--no-ext-diff", "--", ...CODE).split("\n")) {
  const header = /^(?:---|\+\+\+) (?:[ab]\/(.*)|\/dev\/null)$/.exec(line);
  if (header) file = header[1] ?? file;
  else if (/^[+-]\s*\S/.test(line)) byFile.set(file, (byFile.get(file) ?? 0) + (line[0] === "+" ? 1 : -1));
}

const total = [...byFile.values()].reduce((a, b) => a + b, 0);
if (total > 0 && !/^Growth: \S/m.test(fs.readFileSync(process.argv[2], "utf8"))) {
  console.error(`This commit adds ${total} lines of code, most of them in:`);
  for (const [name, n] of [...byFile].sort((a, b) => b[1] - a[1]).slice(0, 5)) if (n > 0) console.error(`  +${n} ${name}`);
  console.error("See what can be shared or deleted. If it is needed, add a line `Growth: <why>` to the message.");
  process.exitCode = 1;
}
