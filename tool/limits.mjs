// Measures every Limit of docs/spec/limits.md against the average of its last runs.
//   (nothing)         measure, and record what changed
//   --staged          the same for a commit, only when it touches the program
//   --message <file>  refuse a commit that records a worse result without a reason
import { execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";

const BASELINE = "tool/baseline.json";
const TREEX = path.resolve("target/release/treex");
// The baseline too: a refused commit leaves its new numbers staged.
const AFFECTS = /^(src\/|Cargo\.(toml|lock)$|tool\/(limits\.mjs|baseline\.json)$)/;

const KEEP = 5;

// `share` is relative to the average, `plus` is in the unit itself.
export const LIMITS = {
  "limits.binary": { unit: "bytes", share: 0.01 },
  "limits.page": { unit: "bytes", share: 0.01 },
  "limits.print": { unit: "instructions", share: 0.01 },
  "limits.memory": { unit: "KiB", share: 0.1 },
  "limits.idle": { unit: "ms", plus: 20 },
};

const git = (...args) => execFileSync("git", args, { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
const read = (file) => fs.readFileSync(file, "utf8");
const machine = os.cpus()[0].model;

export const pageSize = () => zlib.gzipSync(fs.readFileSync("src/web/assets/index.html")).length;

export const mean = (runs) => runs.reduce((sum, run) => sum + run, 0) / runs.length;

export function isWorse(id, runs, now) {
  const { share = 0, plus = 0 } = LIMITS[id];
  return runs.length > 0 && now > mean(runs) * (1 + share) + plus;
}

/** The runs to compare the next one with. A worse one starts over: with a reason given, the old speed is not coming back. */
export const settle = (id, runs, now) => (isWorse(id, runs, now) ? [now] : [...runs, now].slice(-KEEP));

export function baseline(revision) {
  try {
    const { machine: from, ...runs } = JSON.parse(revision === undefined ? read(BASELINE) : git("show", `${revision}:${BASELINE}`));
    // commits up to 5472568 hold one number instead of a list
    return { machine: from, ...Object.fromEntries(Object.entries(runs).map(([id, all]) => [id, [all].flat()])) };
  } catch {
    return {};
  }
}

function folders() {
  // Not `os.tmpdir()`: a longer path is more work.
  const at = fs.mkdtempSync("/tmp/treex-limits-");
  for (let d = 0; d < 1000; d++) {
    fs.mkdirSync(`${at}/d${d}`);
    for (let f = 0; f < 20; f++) fs.writeFileSync(`${at}/d${d}/f${f}`, "");
  }
  return at;
}

function instructions(at) {
  const runs = [];
  for (let i = 0; i < 15; i++) {
    const out = `${at}.perf`;
    const perf = ["stat", "-x,", "-e", "instructions:u", "-o", out, "taskset", "-c", "2"];
    execFileSync("perf", [...perf, TREEX, "-p", "-L", "9", "--no-git-ignore", at], { stdio: "ignore" });
    // a processor with two kinds of cores has a line for each; one did the work
    const counts = read(out).split("\n").map((line) => Number.parseInt(line, 10)).filter(Number.isFinite);
    runs.push(Math.max(...counts));
    fs.rmSync(out);
  }
  return Math.min(...runs);
}

async function serving(at) {
  const child = spawn(TREEX, ["--web", "127.0.0.1:0", "--no-tui", "-L", "9", at], { stdio: "ignore" });
  // user and system time, in the 10 ms ticks Linux counts them in
  const used = () => {
    const [user, system] = read(`/proc/${child.pid}/stat`).split(") ")[1].split(" ").slice(11, 13);
    return (Number(user) + Number(system)) * 10;
  };
  try {
    await sleep(1000);
    // starting up is not idling; one that never settles is measured as it is
    for (let before = -1, tries = 0; used() !== before && tries < 20; tries++) {
      before = used();
      await sleep(1000);
    }
    const start = used();
    await sleep(5000);
    const memory = Number(/VmHWM:\s+(\d+)/.exec(read(`/proc/${child.pid}/status`))[1]);
    return { "limits.memory": memory, "limits.idle": used() - start };
  } finally {
    child.kill();
  }
}

async function measure() {
  if (process.platform !== "linux") return { "limits.page": pageSize() };
  execFileSync("cargo", ["build", "--release", "--all-features", "--quiet"], { stdio: "inherit" });
  const at = folders();
  try {
    return {
      "limits.binary": fs.statSync(TREEX).size,
      "limits.page": pageSize(),
      "limits.print": instructions(at),
      ...(await serving(at)),
    };
  } finally {
    fs.rmSync(at, { recursive: true });
  }
}

async function main(staged) {
  if (staged && !git("diff", "--cached", "--name-only").split("\n").some((file) => AFFECTS.test(file))) return;
  // Always from the last commit, so that trying again starts from its numbers.
  const before = baseline("HEAD");
  const after = { machine, ...before };
  for (const [id, now] of Object.entries(await measure())) {
    const { unit } = LIMITS[id];
    if (before.machine && before.machine !== machine && id !== "limits.page") {
      console.log(`     ${id}: ${now} ${unit}, not compared: the baseline is from another machine`);
      continue;
    }
    const runs = before[id] ?? [];
    after[id] = settle(id, runs, now);
    const average = runs.length ? `average of the last ${runs.length}: ${Math.round(mean(runs))}` : "never measured before";
    console.log(`     ${id}: ${now} ${unit}, ${average}: ${isWorse(id, runs, now) ? "WORSE" : "ok"}`);
  }
  fs.writeFileSync(BASELINE, `${JSON.stringify(after, null, 2)}\n`);
  if (staged) git("add", BASELINE);
}

function message(file) {
  const [before, after] = [baseline("HEAD"), baseline("")];
  const worse = Object.keys(LIMITS).filter((id) => id in before && !(id in after && !isWorse(id, before[id], after[id].at(-1))));
  if (!worse.length || /^Slower: \S/m.test(read(file))) return;
  console.error("This commit makes treex slower or bigger:");
  for (const id of worse) console.error(`  ${id}: ${Math.round(mean(before[id]))} -> ${after[id]?.at(-1)} ${LIMITS[id].unit}`);
  console.error("Make it cheaper. If the cost is needed, add a line `Slower: <why>` to the message.");
  process.exitCode = 1;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [flag, file] = process.argv.slice(2);
  if (flag === "--message") message(file);
  else await main(flag === "--staged");
}
