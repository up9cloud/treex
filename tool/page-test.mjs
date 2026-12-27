// Runs the real script out of index.html against a real treex server, in a
// minimal DOM. It exists because the page can break silently: a renamed field
// arrives as `undefined` and every row quietly becomes a non-directory, which
// no Rust test would notice.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import vm from "node:vm";

const BIN = process.argv[2] ?? "target/debug/treex";
const PORT = 11790 + Math.floor(Math.random() * 100);
const ORIGIN = `http://localhost:${PORT}`;

const SOURCE = 'const x = 1 < 2 && "ok";\n// done\n';

const fixture = fs.mkdtempSync("/tmp/treex-page-");
fs.mkdirSync(`${fixture}/alpha/nested`, { recursive: true });
fs.writeFileSync(`${fixture}/alpha/inner.txt`, "x");
fs.writeFileSync(`${fixture}/top.txt`, "hello\nfrom treex\n");
fs.writeFileSync(`${fixture}/.hidden`, "x");
fs.writeFileSync(`${fixture}/od#d?name.txt`, "awkward name");
fs.writeFileSync(`${fixture}/big.txt`, "x".repeat(5000));
// Something with a syntax, and with the two characters that would end the
// span they are drawn inside.
fs.writeFileSync(`${fixture}/code.js`, SOURCE);
// Long enough that the shim's 1000px of scroll height divides into lines
// evenly: 50 lines of 20px.
fs.writeFileSync(`${fixture}/scroll.txt`,
                 Array.from({ length: 50 }, (_, i) => `line ${i + 1}`).join("\n") + "\n");
fs.writeFileSync(`${fixture}/blob.bin`, Buffer.from([0x7f, 0x45, 0x4c, 0x46, 0, 0, 0, 1]));
// Over the preview limit, which a picture is not held to.
// A video by its content, under a name that says nothing.
fs.writeFileSync(`${fixture}/clip.dat`,
                 Buffer.concat([Buffer.from("\0\0\0\x18ftypisom\0\0\0\0isomavc1", "latin1"),
                                Buffer.alloc(3000)]));
fs.writeFileSync(`${fixture}/pic.png`,
                 Buffer.concat([Buffer.from("\x89PNG\r\n\x1a\n", "latin1"), Buffer.alloc(3000)]));

// A repository, so that what git ignores has something to dim. The git
// directory is kept outside the fixture: a real `.git/` would add dozens of
// rows and churn files under a watcher, and `.git` here is then one static
// entry — still named `.git`, so it still has to come back dimmed.
const gitdir = fs.mkdtempSync("/tmp/treex-page-git-");
for (const args of [["init", "-q", `--separate-git-dir=${gitdir}`, "."],
                    ["add", "-f", "top.txt"]]) {
  spawnSync("git", args, { cwd: fixture, stdio: "ignore" });
}
fs.writeFileSync(`${fixture}/.gitignore`, "*.bin\n");

const startServer = () =>
  spawn(BIN, ["--web", String(PORT), "--no-tui", "--max-preview-size", "2k", fixture],
        { stdio: "ignore" });
let server = startServer();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// Watches from the side for the frame a quiet server owes the page: without
// it a socket wedged by a slept laptop looks open forever.
const beats = [];
let served = null;
const observer = new WebSocket(`ws://localhost:${PORT}/ws`);
observer.addEventListener("error", () => {});
observer.addEventListener("message", (m) => {
  if (typeof m.data !== "string") return;
  const msg = JSON.parse(m.data);
  if (msg.type === "alive") beats.push(m);
  else if (msg.type === "snapshot" && served === null) served = msg.version ?? null;
});

let failures = 0;
const check = (ok, what, detail = "") => {
  console.log(`${ok ? "  ok  " : "FAIL  "}${what}${detail && !ok ? ` — ${detail}` : ""}`);
  if (!ok) failures++;
};

class El {
  constructor(tag) {
    this.href = "";
    this.tag = tag; this.children = []; this.className = ""; this._text = "";
    this.onclick = null; this.disabled = false; this.hidden = false;
    this._scrollTop = 0; this.scrollHeight = 1000; this.clientHeight = 100;   // small enough that the fixture overflows it
    this.offsetHeight = 22; this.title = ""; this.style = {};
    this.id = ""; this.listeners = {};

    this.classList = {
      add: (c) => { if (!this.className.includes(c)) this.className += ` ${c}`; },
      remove: (c) => { this.className = this.className.replace(c, "").trim(); },
      // The second argument is a force, not a hint: `toggle(c, false)` removes
      // and never adds. Ignoring it here would have the harness disagree with
      // every browser.
      toggle: (c, force) => {
        const on = force === undefined ? !this.className.includes(c) : Boolean(force);
        return on ? this.classList.add(c) : this.classList.remove(c);
      },
      contains: (c) => this.className.includes(c),
    };
  }
  // A scroll past the end lands at the end, as it does in a browser. Letting
  // it through unclamped hid a real bug: the page reported the line it asked
  // for rather than the one it got, and dragged the other view up to meet it.
  set scrollTop(v) {
    this._scrollTop = Math.min(Math.max(0, Number(v) || 0),
                               Math.max(0, this.scrollHeight - this.clientHeight));
  }
  get scrollTop() { return this._scrollTop; }
  // The real DOM stringifies whatever you assign; matching that here keeps
  // the harness from disagreeing with the browser over numbers.
  set textContent(v) { this._text = String(v); this._html = ""; this.children = []; }
  get textContent() { return this._text || this.children.map((c) => c.textContent).join(""); }
  // Colored file contents arrive as one assignment of HTML. The harness only
  // has to know what text that amounts to — and reading it back through the
  // tags is what catches a span that was never closed.
  set innerHTML(v) {
    this._html = String(v);
    this._text = this._html
      .replace(/<[^>]*>/g, "")
      .replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
    this.children = [];
  }
  get innerHTML() { return this._html ?? ""; }
  appendChild(c) { this.children.push(c); }
  remove() { }
  // Recorded rather than dropped: the file viewer's scroll sync only exists
  // inside a scroll handler, so the harness has to be able to fire one.
  addEventListener(type, fn) { (this.listeners[type] ??= []).push(fn); }
  fire(type, event = {}) { for (const fn of this.listeners[type] ?? []) fn(event); }
  scrollIntoView() { this.scrolled = (this.scrolled ?? 0) + 1; }
  // Media elements: recorded, so a player left behind still playing shows.
  setAttribute(k, v) { this[k] = v; }
  removeAttribute(k) { delete this[k]; }
  pause() { this.paused = true; }
  load() { }
  replaceChildren(...nodes) {
    this.children = nodes.length === 1 && nodes[0]?.tag === "#frag" ? [...nodes[0].children] : nodes;
  }
}

// Unknown ids are created on demand, so adding an element to the page does not
// mean editing this file.
const ids = new Proxy({}, {
  get(store, id) {
    if (!(id in store)) { store[id] = new El("div"); store[id].id = id; }
    return store[id];
  },
});

const vars = {};
let fetches = 0;
const storage = new Map();
const sent = [];
let ws0;
const script = fs.readFileSync("src/web/assets/index.html", "utf8").match(/<script>([\s\S]*?)<\/script>/)[1];
const ctx = {
  WebSocket: class extends WebSocket {
    constructor(...a) { super(...a); ws0 = this; }
    send(data) { sent.push(JSON.parse(data)); super.send(data); }
  },
  // The page uses same-origin paths; node's fetch needs them absolute.
  fetch: (url, init) => { fetches++; return fetch(new URL(url, ORIGIN), init); },
  localStorage: {
    getItem: (k) => (storage.has(k) ? storage.get(k) : null),
    setItem: (k, v) => storage.set(k, String(v)),
  },
  document: {
    documentElement: { style: { setProperty: (k, v) => { vars[k] = v; } } },
    getElementById: (id) => ids[id],
    createElement: (t) => new El(t),
    createDocumentFragment: () => new El("#frag"),
    querySelectorAll: () => [],
    addEventListener: () => {},
    hidden: false,
  },
  window: { addEventListener: () => {} },
  location: { protocol: "http:", host: `localhost:${PORT}` },
  // The page reads its starting font size out of the stylesheet.
  getComputedStyle: () => ({ getPropertyValue: (k) => (k === "--fs" ? "10px" : "") }),
  setTimeout, clearTimeout, console, JSON, URL, encodeURIComponent, Promise, Object,
};

// Rows now live inside the spacer, and only the visible window exists.
const rows = () => ids.spacer.children.map((el) => el.textContent);
const rowFor = (name) => ids.spacer.children.find((el) => el.textContent.includes(name));
const viewerText = () => ids.vbody.children.map((c) => c.textContent).join("");
const lastSent = (type) => [...sent].reverse().find((c) => c.type === type);

try {
  await sleep(1200);
  vm.createContext(ctx);
  vm.runInContext(script, ctx);
  await sleep(700);

  check(rows().length > 0, "the page renders rows", "nothing rendered — is the server up?");
  check(rows().some((r) => r.includes("▸")), "directories render a collapsed marker",
        `isDir is not reaching the page: ${JSON.stringify(rows())}`);
  // The bidi marks around it are deliberate; the path between them is not.
  check(ids.root.textContent.replace(/[\u202a\u202c]/g, "") === fixture,
        "the header shows the root path intact", JSON.stringify(ids.root.textContent));

  // Dotfiles are shown by default, and the button is the same switch as `.`.
  check(rows().some((r) => r.includes(".hidden")), "dotfiles show by default",
        JSON.stringify(rows()));
  check(ids.hidden.className === "", "so the hide filter starts unlit", ids.hidden.className);
  ids.hidden.onclick();
  await sleep(600);
  check(!rows().some((r) => r.includes(".hidden")), "the button hides them",
        JSON.stringify(rows()));
  check(ids.hidden.className === "on", "and lights up while it is hiding them",
        ids.hidden.className);
  ids.hidden.onclick();
  await sleep(600);
  check(rows().some((r) => r.includes(".hidden")), "and brings them back");
  check(ids.hidden.className === "", "and goes unlit again", ids.hidden.className);

  const alpha = rowFor("alpha");
  check(!!alpha && alpha.className.includes("kind-d"), "a directory row is classed as one");

  // The bug this file exists for: one click, one expansion.
  sent.length = 0;
  const before = rows().length;
  alpha.onclick();
  await sleep(400);
  check(sent.length === 1 && sent[0].type === "toggle",
        "clicking a directory sends exactly one toggle", JSON.stringify(sent));
  check(rows().length > before, "one click expands it",
        `still ${rows().length} rows: ${JSON.stringify(rows())}`);
  check(rows().some((r) => r.includes("inner.txt")), "the children are now visible");
  check(rowFor("alpha").textContent.includes("▾"), "the marker flipped to expanded");

  // And clicking again collapses, as in VS Code.
  rowFor("alpha").onclick();
  await sleep(400);
  check(!rows().some((r) => r.includes("inner.txt")), "clicking again collapses it");

  // A file stays up when its folder closes, though it has no row any more.
  rowFor("alpha").onclick();
  await sleep(400);
  rowFor("inner.txt").onclick();
  await sleep(400);
  rowFor("alpha").onclick();
  await sleep(600);
  check(!rowFor("inner.txt") && !ids.viewer.hidden && ids.vname.textContent === "inner.txt",
        "closing its folder leaves a file open", ids.vname.textContent);
  ids.vclose.onclick();
  await sleep(400);
  check(ids.viewer.hidden, "and it can still be closed");

  // What git ignores is dimmed, never hidden — and the kind still decodes,
  // which is the half a mis-shifted `packed` would break.
  check(rowFor("blob.bin").className.includes("ignored"),
        "an ignored file is dimmed", rowFor("blob.bin").className);
  check(rowFor(".git").className.includes("ignored"),
        "and so is .git itself", rowFor(".git")?.className);
  check(!rowFor("top.txt").className.includes("ignored"),
        "a tracked file is not", rowFor("top.txt").className);
  check(rowFor("alpha").className.includes("kind-d"),
        "directories still decode as directories", rowFor("alpha").className);

  // A cursor move must not rebuild the tree: the same elements stay in place.
  // Opening the first file does change the window — tree beside file — so the
  // move that is measured is one from there to the next row.
  ws0.send(JSON.stringify({ type: "moveSelection", delta: 1 }));
  await sleep(600);
  const beforeEls = [...ids.spacer.children];
  const beforeSel = beforeEls.findIndex((e) => e.className.includes("sel"));
  sent.length = 0;
  ws0.send(JSON.stringify({ type: "moveSelection", delta: 1 }));
  await sleep(600);
  const afterEls = [...ids.spacer.children];
  check(afterEls.length === beforeEls.length && afterEls.every((e, i) => e === beforeEls[i]),
        "a cursor move reuses the row elements instead of rebuilding");
  const afterSel = afterEls.findIndex((e) => e.className.includes("sel"));
  check(afterSel === beforeSel + 1, "and the highlight moved by one",
        `${beforeSel} -> ${afterSel}`);
  // scrollIntoView cannot be used any more: the target row may not exist yet.
  // Reveal works from the index, so check the arithmetic instead.
  for (let i = 0; i < 40; i++) ws0.send(JSON.stringify({ type: "moveSelection", delta: 1 }));
  await sleep(700);
  const sel = ids.spacer.children.findIndex((e) => e.className.includes("sel"));
  check(sel >= 0, "the cursor stays rendered after moving far down",
        `scrollTop=${ids.tree.scrollTop}`);
  check(ids.tree.scrollTop > 0, "and the pane scrolled to keep it in view",
        `scrollTop=${ids.tree.scrollTop}`);
  ws0.send(JSON.stringify({ type: "selectRow", row: 0 }));
  await sleep(500);
  check(ids.tree.scrollTop === 0, "and back to the top when the cursor returns");

  // A file selects rather than toggles; the viewer follows from the snapshot.
  sent.length = 0;
  rowFor("top.txt").onclick();
  await sleep(800);
  check(sent.length === 1 && sent[0].type === "view",
        "clicking a file in the browser goes straight to reading it", JSON.stringify(sent));

  check(ids.viewer.hidden === false, "the viewer opens");
  check(ids.vname.textContent === "top.txt", "the viewer names the file", ids.vname.textContent);
  check(ids.vraw.href === "/f/top.txt", "the new-tab link points at the file's own URL",
        ids.vraw.href);
  check(ids.vraw.hidden === false, "and the floating button appears with the viewer");

  // `#` and `?` mean something in a URL; encodeURI leaves them alone.
  ids.vclose.onclick();
  rowFor("od#d?name.txt").onclick();
  await sleep(800);
  check(ids.vraw.href === "/f/od%23d%3Fname.txt",
        "awkward characters in a name are percent-encoded", ids.vraw.href);
  const reachable = await ctx.fetch(ids.vraw.href).then((r) => r.status);
  check(reachable === 200, "and the link actually resolves", String(reachable));
  ids.vclose.onclick();
  rowFor("top.txt").onclick();
  await sleep(800);
  check(ids.text.textContent.includes("hello\nfrom treex"), "the contents are shown",
        ids.text.textContent);

  // Line numbers, on by default.
  check(ids.gutter.hidden === false, "line numbers are on by default");
  check(ids.gutter.textContent.split("\n")[0] === "1", "the gutter starts at 1",
        JSON.stringify(ids.gutter.textContent));
  check(ids.gutter.textContent.split("\n").length ===
          ids.text.textContent.replace(/\n$/, "").split("\n").length,
        "the gutter has one number per line, and no phantom for the trailing newline",
        `${ids.gutter.textContent.split("\n").length} numbers vs ${ids.text.textContent}`);
  ids.vlines.onclick();
  check(ids.gutter.hidden === true, "the # button hides them");
  ids.vlines.onclick();
  check(ids.gutter.hidden === false, "and brings them back");

  // Font size: half-point steps from a default of 10, and content only.
  check(ids.fsnow.textContent === "10", "the font size starts at 10", ids.fsnow.textContent);
  ids.fsup.onclick();
  check(ids.fsnow.textContent === "10.5", "+ steps by 0.5", ids.fsnow.textContent);
  check(vars["--fs"] === "10.5px", "and it reaches the page", vars["--fs"]);
  check(ids.vfsnow.textContent === ids.fsnow.textContent, "both navs show the same size");
  ids.fsup.onclick();
  check(ids.fsnow.textContent === "11", "whole numbers lose the .0", ids.fsnow.textContent);
  ids.fsdown.onclick(); ids.fsdown.onclick();
  check(ids.fsnow.textContent === "10", "- steps back down");
  check(vars["--ui"] === undefined, "the nav's own size is never touched", String(vars["--ui"]));

  // Scroll buttons act on whichever pane is showing.
  ids.vbody.scrollTop = 40;
  ids.bottom.onclick();
  check(ids.vbody.scrollTop === ids.vbody.scrollHeight - ids.vbody.clientHeight,
        "scroll-to-bottom targets the viewer", String(ids.vbody.scrollTop));
  ids.top.onclick();
  check(ids.vbody.scrollTop === 0, "scroll-to-top targets the viewer");

  ids.vbody.scrollTop = 0;
  ids.pgdn.onclick();
  check(ids.vbody.scrollTop === Math.round(ids.vbody.clientHeight * 0.9),
        "page down moves just under one screen", String(ids.vbody.scrollTop));
  ids.pgup.onclick();
  check(ids.vbody.scrollTop === 0, "page up comes back");
  ids.pgup.onclick();
  check(ids.vbody.scrollTop === 0, "and never goes negative");

  sent.length = 0;
  ids.vclose.onclick();
  check(ids.viewer.hidden === true, "back closes the viewer");
  check(ids.vraw.hidden === true, "and the floating button goes with it");
  check(lastSent("view") && lastSent("view").path === null,
        "and tells the session nothing is open", JSON.stringify(sent));

  ids.tree.scrollTop = 40;
  ids.top.onclick();
  check(ids.tree.scrollTop === 0, "with the viewer closed they target the tree");

  rowFor("big.txt").onclick();
  await sleep(800);
  check(viewerText().includes("preview limit"), "a file over the limit says so", viewerText());
  check(!viewerText().includes("xxxx"), "and its contents are not sent");

  ids.vclose.onclick();
  rowFor("blob.bin").onclick();
  await sleep(800);
  check(viewerText().includes("binary"), "a binary file is refused", viewerText());
  check(!ids.vbody.className.includes("painted") && !ids.vbody.style.background,
        "and the last file's backdrop goes with it",
        `${ids.vbody.className} / ${ids.vbody.style.background}`);

  rowFor("pic.png").onclick();
  await sleep(800);
  const img = ids.vbody.children[0]?.children[0];
  check(ids.vbody.children[0]?.className === "picture" && /^\/f\/pic\.png\?m=\d+$/.test(img?.src),
        "a picture is handed to the browser to draw", `${img?.src}`);
  check(ids.vfsnow.textContent === "100%", "and the size control becomes its zoom",
        ids.vfsnow.textContent);

  rowFor("clip.dat").onclick();
  await sleep(800);
  const video = ids.vbody.children[0]?.children[0];
  check(video?.tag === "video" && /^\/f\/clip\.dat\?m=\d+$/.test(video.src) && video.controls,
        "a video is recognized by its content and given a player", `${video?.tag} ${video?.src}`);
  check(!ids.vfsnow.textContent.includes("%"), "which has no zoom", ids.vfsnow.textContent);
  rowFor("pic.png").onclick();
  await sleep(800);
  check(video.paused && !video.src, "and leaving it stops it", `${video.paused} ${video.src}`);

  // Coloring. The text has to survive the trip exactly: it is sliced by
  // UTF-16 length against runs the server counted in Rust, escaped, and put
  // back as HTML.
  ids.vclose.onclick();
  rowFor("code.js").onclick();
  await sleep(800);
  check(ids.text.textContent === SOURCE, "a colored file reads back exactly as written",
        JSON.stringify(ids.text.textContent));

  const painted = await ctx.fetch("/rpc", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ method: "preview", path: lastSent("view").path }),
  }).then((r) => r.json());

  if (painted.paint) {
    const covered = painted.paint.runs.reduce((n, [len]) => n + len, 0);
    check(covered === SOURCE.length, "the runs cover the file exactly",
          `${covered} of ${SOURCE.length} units`);
    check(painted.paint.runs.every(([, i]) => painted.paint.styles[i] !== undefined),
          "every run names a style that was sent");
    check(ids.text.innerHTML.includes('<span class="h'),
          "and the page draws them as spans", ids.text.innerHTML);
    // bat colors for a terminal whose background matches its theme; on a page
    // that has its own, the file needs one of its own too.
    check(ids.vbody.className.includes("painted") && ids.vbody.style.background,
          "a colored file gets the backdrop its theme assumes",
          `${ids.vbody.className} / ${ids.vbody.style.background}`);
    // Each token gets its own span, so the escaped characters are looked for
    // on their own rather than with the text around them.
    check(ids.text.innerHTML.includes("&lt;") && ids.text.innerHTML.includes("&amp;&amp;"),
          "with < and & escaped rather than opening a tag", ids.text.innerHTML);
  } else {
    console.log("  --  no bat here, so coloring is not exercised");
  }

  // Nothing is clicked: the watcher says the open file changed.
  fs.writeFileSync(`${fixture}/code.js`, "edited\n");
  await sleep(1000);
  check(ids.text.textContent === "edited\n", "a file written while open is shown as it is now",
        JSON.stringify(ids.text.textContent));
  fs.writeFileSync(`${fixture}/code.js`, SOURCE);
  await sleep(1000);

  // The line at the top of the file is shared state. Each side clamps it to
  // its own height, and only a scroll a person made is sent.
  ids.vclose.onclick();
  rowFor("scroll.txt").onclick();
  await sleep(800);
  check(ids.text.textContent.split("\n")[0] === "line 1", "a long file opens at the top",
        ids.text.textContent.slice(0, 20));

  sent.length = 0;
  ids.vbody.scrollTop = 200;           // 10 lines of 20px
  ids.vbody.fire("scroll");
  await sleep(400);                    // past the throttle
  const scrolled = lastSent("scrollView");
  check(scrolled && scrolled.line === 10, "scrolling the file tells the session which line",
        JSON.stringify(sent));

  // The other direction, through the real server: another client scrolls and
  // this page follows.
  observer.send(JSON.stringify({ type: "scrollView", line: 5 }));
  await sleep(600);
  check(ids.vbody.scrollTop === 100, "and a scroll from elsewhere moves this one",
        String(ids.vbody.scrollTop));

  sent.length = 0;
  await sleep(400);
  check(!lastSent("scrollView"), "without being echoed back as a scroll of its own",
        JSON.stringify(sent));

  // A line this window cannot reach lands at its end — and that landing is
  // not a scroll to report back, or the two views would drag each other.
  sent.length = 0;
  observer.send(JSON.stringify({ type: "scrollView", line: 48 }));
  await sleep(600);
  check(ids.vbody.scrollTop === ids.vbody.scrollHeight - ids.vbody.clientHeight,
        "a line past the end lands at the end", String(ids.vbody.scrollTop));
  ids.vbody.fire("scroll");
  await sleep(400);
  check(!lastSent("scrollView"), "and being clamped is not reported as a scroll",
        JSON.stringify(sent));

  // Wrapped lines are several rows each, so there is no line to share.
  ids.vwrap.onclick();
  sent.length = 0;
  ids.vbody.scrollTop = 400;
  ids.vbody.fire("scroll");
  await sleep(400);
  check(!lastSent("scrollView"), "wrapped text leaves the sync alone", JSON.stringify(sent));
  ids.vwrap.onclick();

  // Flipping back to a file already read must not go to the server again.
  const fetchesBefore = fetches;
  ids.vclose.onclick();
  rowFor("top.txt").onclick();
  await sleep(800);
  check(ids.text.textContent.includes("hello"), "a cached file still renders",
        ids.text.textContent);
  // One revalidation request is expected; the point is that it comes back
  // "unchanged" rather than carrying the file again.
  check(fetches === fetchesBefore + 1, "with exactly one revalidation",
        `${fetches - fetchesBefore} request(s)`);

  // One click is all it takes, and the row being read is marked.
  ids.vclose.onclick();
  rowFor("top.txt").onclick();
  await sleep(800);
  check(ids.viewer.hidden === false, "one click on a file shows it");
  check(rowFor("top.txt").className.includes("viewing"),
        "the row being read is marked", rowFor("top.txt").className);
  check(ids.panes.className.includes("split"),
        "and the window is a tree beside a file", ids.panes.className);

  // A directory has nothing of its own to show, so the file stays up.
  rowFor("alpha").onclick();
  await sleep(800);
  check(ids.viewer.hidden === false, "a directory leaves the last file up");
  check(rowFor("top.txt").className.includes("viewing"),
        "and the mark stays with it", rowFor("top.txt").className);
  check(rowFor("alpha").className.includes("sel"),
        "while the cursor is on the directory", rowFor("alpha").className);

  // ...until the file is touched, which is what says it is the subject again.
  ids.vbody.fire("click");
  await sleep(700);
  check(rowFor("top.txt").className.includes("sel"),
        "touching the file brings the cursor back to it", rowFor("top.txt").className);

  // A two-state button folds the tree away and brings it back, and says
  // which it will do next.
  check(ids.vside.textContent === "«", "the fold button points at the tree",
        ids.vside.textContent);
  ids.vside.onclick();
  check(ids.panes.className.includes("aside"), "clicking it folds the tree away",
        ids.panes.className);
  check(ids.vside.textContent === "»", "and it turns around", ids.vside.textContent);
  ids.vside.onclick();
  check(!ids.panes.className.includes("aside"), "and brings it back");
  check(rows().some((r) => r.includes("top.txt")),
        "with its rows built again rather than coming back empty");

  // The corner shows what the binary says it is, so a renamed placeholder has
  // to fail here rather than shipping `{{version}}` to the page.
  const home = await fetch(ORIGIN).then((r) => r.text());
  check(/id="version">web:\d+\.\d+\.\d+</.test(home),
        "the served page carries the build that served it",
        home.match(/id="version">[^<]*/)?.[0] ?? "no version element");
  check(/^\d+\.\d+\.\d+$/.test(served ?? ""),
        "and every snapshot names the build that sent it", String(served));

  for (let i = 0; i < 30 && !beats.length; i++) await sleep(500);
  check(beats.length > 0, "a server with nothing to report still says it is there",
        "no heartbeat arrived — a wedged socket would go unnoticed");
  observer.close();

  // Last, because it restarts the server underneath everything above.
  // The corner is defaced first: a reconnect can land on a rebuilt server, so
  // it has to come back from the socket rather than from the page's own HTML.
  ids.sv.textContent = "stale";
  server.kill("SIGKILL");
  await sleep(700);
  check(!ids.dot.className.includes("on"), "a stopped server shows as disconnected",
        ids.dot.className);
  server = startServer();
  for (let i = 0; i < 40 && !ids.dot.className.includes("on"); i++) await sleep(250);
  check(ids.dot.className.includes("on"), "and the page reconnects on its own once it is back");
  fs.writeFileSync(`${fixture}/after-restart.txt`, "x");
  await sleep(1500);
  check(rows().some((r) => r.includes("after-restart")),
        "live updates resume after reconnecting", JSON.stringify(rows()));
  check(ids.sv.textContent === ` / sv:${served}`,
        "and the corner is refreshed from the server it reconnected to",
        ids.sv.textContent);
} finally {
  server.kill();
  fs.rmSync(fixture, { recursive: true, force: true });
}

console.log(failures ? `\n${failures} failed` : "\nall page checks passed");
process.exit(failures ? 1 : 0);
