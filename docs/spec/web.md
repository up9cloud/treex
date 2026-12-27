# Browser

## One session

### Scenario: one cursor <!-- id: web.one-cursor -->

Given `a.txt` and `b.txt`, when the terminal's cursor moves down twice, then the browser's cursor is on `b.txt`.

### Scenario: opening a file in the browser <!-- id: web.open -->

When the browser opens `a.txt`, then the terminal's cursor is on it and it is on display. Opening a folder displays nothing.

### Scenario: two tabs <!-- id: web.two-tabs -->

When one browser tab sends a command, then another tab shows the result.

### Scenario: one scroll position <!-- id: web.one-scroll -->

1. The terminal scrolls the open file to line 40: the browser goes to line 40, and the tree is not sent again.
2. The browser scrolls to line 7: the terminal goes to line 7.
3. Another file is opened: both are at line 0.

## What is served

### Scenario: only what the tree shows <!-- id: web.only-shown -->

Given the folder `shut` is closed:

| asked for | => status |
| --- | ---: |
| `visible.txt` | 200 |
| `shut` | 404 |
| `shut/hidden-away.txt` | 404 |
| `../../../etc/passwd` | 404 |
| `/etc/passwd` | 404 |

`shut/hidden-away.txt` answers 200 once `shut` is open.

### Scenario: `--no-preview` <!-- id: web.no-contents -->

When treex runs with `--no-preview`, then asking for a file answers 403 without its content, both as a preview and under `/f/`.

### Scenario: a served page cannot reach treex <!-- id: web.sandbox -->

| file | => sandboxed |
| --- | --- |
| `evil.html` | yes |
| `evil.svg` | yes |
| `evil.txt` | no |
| `clip.mp4` | no |

Every one of them forbids the browser to guess another type.

### Scenario: content types <!-- id: web.content-type -->

| file | => content type |
| --- | --- |
| `a.json` | `application/json` |
| `a.yaml` | `application/yaml` |
| `a.yml` | `application/yaml` |
| `a.csv` | `text/csv; charset=utf-8` |
| `a.xml` | `application/xml` |
| `a.css` | `text/css; charset=utf-8` |
| `a.js` | `text/javascript; charset=utf-8` |
| `a.md` | `text/markdown; charset=utf-8` |
| `a.toml` | `application/toml` |
| `a.rs` | `text/plain; charset=utf-8` |
| `noext` | `text/plain; charset=utf-8` |

### Scenario: part of a file <!-- id: web.range -->

Safari plays no video without this. `whole file` is what HTTP allows for a range the server does not support.

| Range header | file size | => answer |
| --- | ---: | --- |
| `bytes=0-` | 100 | 0 to 99 |
| `bytes=10-19` | 100 | 10 to 19 |
| `bytes=90-500` | 100 | 90 to 99 |
| `bytes=-10` | 100 | 90 to 99 |
| `bytes=-500` | 100 | 0 to 99 |
| `bytes=99-` | 100 | 99 to 99 |
| `bytes=100-` | 100 | refused |
| `bytes=-0` | 100 | refused |
| `bytes=0-` | 0 | refused |
| `bytes=5-1` | 100 | whole file |
| `bytes=0-1,5-6` | 100 | whole file |
| `items=0-1` | 100 | whole file |

### Invariant: a part is inside the file <!-- id: web.range-inside -->

`first <= last < size`, for every range that is answered.

### Scenario: names in an address <!-- id: web.escapes -->

| address | => path |
| --- | --- |
| `/f/a%20b.txt` | `/f/a b.txt` |
| `/f/hash%23q%3F.txt` | `/f/hash#q?.txt` |
| `/f/%E4%B8%AD%E6%96%87.txt` | `/f/中文.txt` |
| `/f/100%` | `/f/100%` |
| `/f/%zz` | `/f/%zz` |

## What is sent

### Scenario: moving the cursor is cheap <!-- id: web.cursor-message -->

Given 300 files are listed, when the cursor moves, then the message holds no rows and is less than a 50th of the whole tree's.

### Scenario: large messages are compressed <!-- id: web.compressed -->

Given 400 files are listed, then the tree arrives compressed to less than half its size, and a cursor move arrives as plain text.

## Real browsers

### Scenario: on a desktop <!-- id: web.on-a-desktop -->

In Chromium, in light and in dark: a click opens a folder and another shows a file in it, no error reaches the console, and there is no accessibility problem.

### Scenario: on a phone <!-- id: web.on-a-phone -->

With the engine of Safari, on an iPhone's screen, in light and in dark:

1. The tree fills the width, and nothing is wider than the screen.
2. A tap on a file: the file fills the width instead, and nothing is wider than the screen. A long line scrolls inside the file.
3. `←` brings the tree back.
4. In the tree and in the file, there is no accessibility problem: text stands out enough from its background, and buttons are large enough to tap.

### Scenario: a video plays on an iPhone <!-- id: web.video-on-iphone -->

Given an MP4 is opened in Safari in the iPhone simulator, when it is played, then it moves on, shows its picture at a point near its end when moved there, and plays to the end.
