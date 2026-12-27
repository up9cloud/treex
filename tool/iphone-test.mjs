// A video in Safari in the iPhone simulator, which only a Mac with Xcode has.
// From another machine: DRIVER is a safaridriver tunneled here, and PORT one that
// is tunneled back.
import { execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { report } from "./report.mjs";
import { requirement, serve } from "./serve.mjs";

const DRIVER = process.env.DRIVER ?? "http://127.0.0.1:4599";
// 3 seconds of ffmpeg's testsrc, H.264 baseline.
const CLIP = "tool/clip.mp4";

async function command(method, path, body) {
  const res = await fetch(`${DRIVER}${path}`, { method, body: body && JSON.stringify(body) });
  const { value } = await res.json();
  if (value?.error) throw new Error(`${value.error}: ${value.message}`);
  return value;
}

/** Starts an iPhone and waits for it: the driver gives up long before a first start is done. */
function boot() {
  const simctl = (...args) => execFileSync("xcrun", ["simctl", ...args], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
  const phones = Object.entries(JSON.parse(simctl("list", "devices", "available", "-j")).devices)
    .filter(([runtime]) => runtime.includes("iOS"))
    .flatMap(([, devices]) => devices.filter(({ name }) => name.startsWith("iPhone")));
  const phone = phones.find(({ state }) => state === "Booted") ?? phones.at(-1);
  simctl("bootstatus", phone.udid, "-b");
  simctl("launch", phone.udid, "com.apple.mobilesafari");
  return { udid: phone.udid, stop: () => phone.state === "Booted" || simctl("shutdown", phone.udid) };
}

async function open(udid) {
  const phone = udid ? { "safari:deviceUDID": udid } : { "safari:deviceType": "iPhone" };
  const alwaysMatch = { browserName: "Safari", platformName: "iOS", "safari:useSimulator": true, ...phone };
  for (let left = 20; ; left--) {
    try {
      return `/session/${(await command("POST", "/session", { capabilities: { alwaysMatch } })).sessionId}`;
    } catch (e) {
      if (!left) throw e;
      await sleep(2000);
    }
  }
}

async function plays(origin, udid) {
  const session = await open(udid);
  const run = (script) => command("POST", `${session}/execute/sync`, { script, args: [] });
  const until = async (what, script) => {
    // A runner's simulator has taken over 10 seconds to seek.
    for (let i = 0; i < 600; i++) {
      if (await run(`const video = document.querySelector("video"); return ${script}`)) return;
      await sleep(100);
    }
    const state = await run('const v = document.querySelector("video"); return v && [v.currentTime, v.duration, v.readyState, v.error?.code, v.currentSrc]');
    throw new Error(`never ${what}: ${JSON.stringify(state)}`);
  };
  try {
    await command("POST", `${session}/url`, { url: origin });
    await until("listed the file", 'document.querySelectorAll(".row").length === 2');
    // Not a touch: the driver presses in the simulator and never lets go.
    await run('document.querySelector(".row:last-child").click()');
    await until("showed a player", "video !== null");
    // Only without sound may a script start it.
    await run('const video = document.querySelector("video"); video.muted = true; video.play()');
    await until("moved on", "video.currentTime > 0.3 && video.videoWidth === 160");
    await run('const video = document.querySelector("video"); video.pause(); video.currentTime = 2.5');
    await until("reached a point near its end", "!video.seeking && Math.abs(video.currentTime - 2.5) < 0.2 && video.readyState >= 2");
    const picture = `(() => {
      const context = Object.assign(document.createElement("canvas"), { width: 160, height: 120 }).getContext("2d");
      context.drawImage(video, 0, 0);
      return new Set(new Uint32Array(context.getImageData(0, 0, 160, 120).data.buffer)).size;
    })()`;
    await until("drew the picture there", `${picture} > 50`);
    await run('document.querySelector("video").play()');
    await until("ended", "video.ended");
    return [];
  } finally {
    await command("DELETE", session);
  }
}

const phone = process.env.DRIVER ? null : boot();
const driver = process.env.DRIVER ? null : spawn("safaridriver", ["-p", new URL(DRIVER).port], { stdio: "inherit" });
driver?.on("exit", (code) => code && report("safaridriver", [`it exited with ${code}`]));
try {
  await serve(
    (dir) => fs.copyFileSync(CLIP, `${dir}/clip.mp4`),
    (origin) => requirement("web.video-on-iphone", () => plays(origin, phone?.udid)),
  );
} finally {
  driver?.kill();
  phone?.stop();
}
