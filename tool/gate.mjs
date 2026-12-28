// Every check that is quick enough to run before a commit, all at once.
// `make tools` installs what it needs, `make hooks` runs it on each commit.
import { spawn } from "node:child_process";
import fs from "node:fs";
import { comments } from "./comments.mjs";
import { baseline, isWorse, mean, pageSize } from "./limits.mjs";
import { report } from "./report.mjs";
import { check as checkSpec } from "./spec.mjs";

const NPM_BIN = ".tools/node_modules/.bin";
const PAGE = "src/web/assets/index.html";
const PAGE_SCRIPT = "target/page-script.js";

function run(cmd, args, env = {}) {
  return new Promise((resolve) => {
    const child = spawn(cmd, args, { env: { ...process.env, ...env }, stdio: ["ignore", "pipe", "pipe"] });
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (d) => (stdout += d));
    child.stderr.on("data", (d) => (stderr += d));
    child.on("error", (e) => resolve({ ok: false, stdout, stderr: `${cmd}: ${e.message}; run \`make tools\`` }));
    child.on("close", (code) => resolve({ ok: code === 0, stdout, stderr }));
  });
}

const plain = (cmd, args) => async () => {
  const { ok, stdout, stderr } = await run(cmd, args);
  return ok ? [] : [`${stdout}\n${stderr}`.trim()];
};

// Some tests return early without these, which would count as passed.
const PROGRAMS = [["git"], ["bat", "batcat"], ["chafa"], ["tmux"]];

async function tests() {
  const problems = [];
  for (const names of PROGRAMS) {
    const found = await Promise.all(names.map((name) => run(name, [name === "tmux" ? "-V" : "--version"])));
    if (!found.some(({ ok }) => ok)) problems.push(`${names.join(" or ")} is not installed, so some tests prove nothing`);
  }
  // `git commit <paths>` sets GIT_INDEX_FILE, and the tests' own repositories would write to it
  const env = { CARGO_TERM_COLOR: "never", GIT_INDEX_FILE: undefined };
  const { ok, stdout, stderr } = await run("cargo", ["test", "--all-features"], env);
  if (!ok) return [...problems, `${stdout}\n${stderr}`.trim()];
  return [...problems, ...checkSpec(stdout).problems];
}

async function page() {
  const [runs, now] = [baseline()["limits.page"] ?? [], pageSize()];
  return isWorse("limits.page", runs, now) ? [`${now} bytes compressed, the average was ${mean(runs)}; run \`make limits\``] : [];
}

// In a commit, limits.mjs compares and records it right after the gate.
async function commentsRecorded() {
  const [recorded, now] = [baseline()["limits.comments"]?.at(-1), comments().share];
  return process.argv.includes("--staged") || recorded === now ? [] : [`${now} per 100 lines of code, recorded: ${recorded}; run \`make limits\``];
}

async function javascript() {
  const script = /<script>([\s\S]*)<\/script>/.exec(fs.readFileSync(PAGE, "utf8"));
  if (!script) return [`no <script> in ${PAGE}`];
  fs.mkdirSync("target", { recursive: true });
  fs.writeFileSync(PAGE_SCRIPT, script[1]);
  return plain(`${NPM_BIN}/oxlint`, ["--config", "tool/oxlint.json", "--no-ignore", "--deny-warnings", "tool", PAGE_SCRIPT])();
}

const checks = {
  format: plain("cargo", ["fmt", "--all", "--check"]),
  "lint and function length": plain("cargo", [
    "clippy", "--all-features", "--all-targets", "--quiet", "--", "-D", "warnings", "-D", "clippy::too_many_lines",
  ]),
  "tests and spec": tests,
  "page size": page,
  comments: commentsRecorded,
  "limit rules": plain("node", ["--test", "tool/limits.test.mjs"]),
  javascript,
  "duplicated code": plain(`${NPM_BIN}/jscpd`, [
    "src", "tests", "tool", "--min-tokens", "70", "--similarity", "0.8", "--threshold", "0", "--reporters", "console",
  ]),
  "unused dependencies": plain(".tools/cargo-machete", ["."]),
  "leaked secrets": plain(".tools/gitleaks", [
    "git", "--no-banner", "--redact", ...(process.argv.includes("--staged") ? ["--staged"] : []), ".",
  ]),
  workflows: plain(".tools/actionlint", []),
  "file names": plain("node", ["tool/check-filenames.mjs"]),
};

await Promise.all(Object.entries(checks).map(async ([name, check]) => report(name, await check())));
