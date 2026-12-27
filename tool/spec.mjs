// Holds docs/spec against the tests: every requirement needs a check that ran
// and passed. Run on its own, it lists how each one is checked.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { fileURLToPath } from "node:url";
import { LIMITS, baseline } from "./limits.mjs";

const HEADING = /^### (Scenario|Invariant|Limit|Manual): (.+) <!-- id: ([a-z]+\.[a-z0-9-]+) -->$/;

// These need a browser, so the gate only sees that they exist; CI runs them.
const IN_BROWSERS = ["tool/browser-test.mjs", "tool/iphone-test.mjs"];

const files = (dir, ending) =>
  fs.readdirSync(dir, { recursive: true }).filter((f) => f.endsWith(ending)).map((f) => `${dir}/${f}`);

export function requirements(dir = "docs/spec") {
  const items = [];
  const problems = [];
  for (const file of files(dir, ".md")) {
    if (file.endsWith("README.md")) continue;
    for (const section of fs.readFileSync(file, "utf8").split(/^(?=#{1,3} )/m)) {
      const heading = section.split("\n", 1)[0];
      if (section.includes("NEEDS CLARIFICATION")) problems.push(`${file}: undecided: ${heading}`);
      if (!heading.startsWith("### ")) continue;
      const [, kind, title, id] = HEADING.exec(heading) ?? [];
      if (!id) problems.push(`${file}: no kind or ID: ${heading}`);
      else if (`${dir}/${id.split(".")[0]}.md` !== file) problems.push(`${file}: ${id} belongs in another file`);
      else if (items.some((item) => item.id === id)) problems.push(`${file}: ${id} is there twice`);
      else items.push({ id, kind, title, table: /^\|.*=>/m.test(section) || id === "terminal.copy-mode" });
    }
  }
  if (!items.length) problems.push(`no requirements found in ${dir}`);
  return { items, problems };
}

/** `output` is what `cargo test` printed. */
export function check(output, { items, problems } = requirements()) {
  const passed = new Map();
  for (const [, name, result] of output.matchAll(/^test (\S+) \.\.\. (\S+)/gm)) {
    const leaf = name.split("::").pop();
    passed.set(leaf, [...(passed.get(leaf) ?? []), result]);
  }
  const code = [...files("src", ".rs"), ...files("tests", ".rs")].map((f) => fs.readFileSync(f, "utf8")).join("\n");
  const measured = baseline();
  const inBrowsers = IN_BROWSERS.flatMap((f) => [...fs.readFileSync(f, "utf8").matchAll(/requirement\("([^"]+)"/g)].map(([, id]) => id));
  const groups = { "read from the spec": [], "random inputs": [], translated: [], "in a browser, by CI": [], measured: [], manual: [] };
  const fail = (item, why) => problems.push(`${item.id}: ${why}`);

  for (const item of items) {
    if (item.kind === "Manual") groups.manual.push(item);
    else if (item.kind === "Limit") {
      if (!(item.id in LIMITS)) fail(item, "nothing in tool/limits.mjs measures it");
      else if (!(item.id in measured)) fail(item, "never measured; run `make limits`");
      item.title += `: ${measured[item.id]?.at(-1)} ${LIMITS[item.id]?.unit}`;
      groups.measured.push(item);
    } else if (inBrowsers.includes(item.id)) groups["in a browser, by CI"].push(item);
    else {
      const name = item.id.replace(/[.-]/g, "_");
      const results = passed.get(name) ?? [];
      if (results.length !== 1) fail(item, `${results.length || "no"} tests named ${name} ran`);
      else if (results[0] !== "ok") fail(item, `its test: ${results[0]}`);
      const body = new RegExp(`fn ${name}\\(\\) \\{\\n[\\s\\S]*?\\n(?:    )?\\}\\n`).exec(code)?.[0] ?? "";
      const reads = body.includes(`spec::table("${item.id}")`);
      if (item.table && !reads) fail(item, `${name} does not read its table`);
      if (item.kind === "Invariant" && !/random\(|wander\(/.test(body)) fail(item, `${name} tries no random input`);
      groups[reads ? "read from the spec" : item.kind === "Invariant" ? "random inputs" : "translated"].push(item);
    }
  }
  for (const id of inBrowsers) {
    if (!items.some((item) => item.id === id)) problems.push(`${id} is checked in a browser but not in the spec`);
  }
  for (const id of Object.keys(LIMITS)) {
    if (!items.some((item) => item.id === id)) problems.push(`${id} is measured but not in the spec`);
  }
  return { problems, groups };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const output = execFileSync("cargo", ["test", "--all-features"], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
  const { problems, groups } = check(output);
  for (const [name, items] of Object.entries(groups)) {
    console.log(`\n${name} (${items.length})`);
    for (const { id, title } of items) console.log(`  ${id.padEnd(28)} ${title}`);
  }
  for (const problem of problems) console.error(`FAIL ${problem}`);
  process.exitCode = problems.length ? 1 : 0;
}
