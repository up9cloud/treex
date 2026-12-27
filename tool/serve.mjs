// Starts a treex server on a folder of its own, for the checks in a browser.
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

/** `fill` puts the files in the folder; `use` gets the address. */
export async function serve(fill, use) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "treex-browser-"));
  const origin = `http://127.0.0.1:${process.env.PORT ?? 11900 + Math.floor(Math.random() * 90)}`;
  fill(dir);
  const server = spawn(process.argv[2] ?? "target/debug/treex", [dir, "--no-tui", "--web", new URL(origin).host], { stdio: "inherit" });
  try {
    for (let i = 0; !(await fetch(origin).then((r) => r.ok, () => false)); i++) {
      if (i === 100) throw new Error(`treex did not answer on ${origin}`);
      await new Promise((r) => setTimeout(r, 50));
    }
    return await use(origin);
  } finally {
    server.kill();
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

/** Runs the check of one requirement of docs/spec, which returns what is wrong. */
export async function requirement(id, check) {
  const problems = await check().catch((e) => [e.message.split("\n").slice(0, 4).join(" ")]);
  console.log(problems.length ? `FAIL ${id}\n     ${problems.join("\n     ")}` : `ok   ${id}`);
  if (problems.length) process.exitCode = 1;
}
