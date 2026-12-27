// Prints how a check went, and in CI says it in an annotation too: a job's log
// needs admin rights to read, its annotations do not.
//   node tool/report.mjs <command...>   runs a command and reports it
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const NOISE = /\.\.\. ok$|Compiling|Download|Running|^\s*$/;

// An annotation holds 4 KB: what went wrong comes first, then the end.
function short(told) {
  const why = told.split("\n").filter((line) => /panicked at|never saw|^error|assertion/.test(line));
  const text = [...why, told.replace(/[─│▄▀]{2,}/g, "…").slice(-2000)].join("\n");
  return Buffer.from(text).subarray(0, 3900).toString();
}

export function report(name, problems) {
  if (!problems.length) return console.log(`ok   ${name}`);
  const told = problems.join("\n").split("\n").filter((line) => !NOISE.test(line)).join("\n");
  if (process.env.GITHUB_ACTIONS) {
    console.log(`::error title=${name}::${short(told).replace(/%/g, "%25").replace(/\r/g, "").replace(/\n/g, "%0A")}`);
  }
  console.log(`FAIL ${name}\n${told.replace(/^/gm, "     ")}`);
  process.exitCode = 1;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [command, ...args] = process.argv.slice(2);
  const { status, stdout, stderr } = spawnSync(command, args, { encoding: "utf8", maxBuffer: 1 << 28 });
  report(args[0] ?? command, status === 0 ? [] : [`${stderr}\n${stdout}`]);
}
