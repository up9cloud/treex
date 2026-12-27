# Tree

One tree, shared by every view of it.

## What it holds

### Scenario: order <!-- id: tree.order -->

Folders first, then by name without regard to case. Names starting with a dot are shown.

| on disk | => shown |
| --- | --- |
| `b.txt a.txt` | `a.txt b.txt` |
| `a.txt z/` | `z/ a.txt` |
| `b.txt C.txt a.txt` | `a.txt b.txt C.txt` |
| `one.txt .env .git/ src/` | `.git/ src/ .env one.txt` |
| `10 9` | `10 9` |

### Scenario: a folder with too many entries <!-- id: tree.entry-limit -->

| entries | limit | => shown | => counted as more |
| ---: | ---: | ---: | ---: |
| 9 | 10 | 9 | 0 |
| 10 | 10 | 10 | 0 |
| 11 | 10 | 10 | 1 |
| 5001 | default | 5000 | 1 |

### Scenario: what is open at the start <!-- id: tree.start -->

Given a folder `a` with something in it and a file `top.txt`, when the tree opens, then the root is open, `a` is closed, and the three of them are the only rows.

### Scenario: a root behind a link <!-- id: tree.linked-root -->

Given `link`, a symbolic link to the folder `real`, when the tree opens on `link`, then the root and every path in it are under `real`.

### Scenario: hiding dotfiles <!-- id: tree.dotfiles -->

Given `.env` and `visible.txt`, when the browser hides dotfiles, then `.env` leaves the tree and `visible.txt` stays; when the terminal shows them again, `.env` is back in the browser.

## Cursor

### Invariant: the cursor is on a row <!-- id: tree.cursor-on-a-row -->

`cursor < number of rows`, after every command.

### Scenario: the cursor's row goes away <!-- id: tree.cursor-loses-row -->

The cursor goes to the nearest folder above it that is still there. `a` and `a/b` are open.

| cursor on | then | => cursor on |
| --- | --- | --- |
| `a/b/deep.txt` | close a/b | `a/b` |
| `a/b/deep.txt` | close a | `a` |
| `a/b/deep.txt` | close everything | `a` |
| `a/b/deep.txt` | delete a/b/deep.txt | `a/b` |
| `a/b/deep.txt` | delete a/b | `a` |
| `top.txt` | delete top.txt | the root |
| `top.txt` | close a | `top.txt` |

### Invariant: only a file is on display <!-- id: tree.only-files-shown -->

`shown is nothing, or a file that is in the tree`, after every command. Its folder may be closed.

### Scenario: the cursor shows files <!-- id: tree.cursor-shows -->

Given `top.txt` and the folder `a`:

1. The cursor goes to `top.txt`: `top.txt` is on display.
2. The cursor goes to `a`: `top.txt` is still on display.
3. The file on display is used: the cursor is back on `top.txt`.

### Scenario: closing the folder of the file on display <!-- id: tree.shown-in-closed -->

Given `a/one.txt` is on display:

1. `a` is closed: `a/one.txt` is still on display in every view, and the cursor is on `a`.
2. The file is written: every view is told to read it again.
3. The file is scrolled: it is still on display, and `a` is still closed.
4. The file is deleted: no file is on display.

### Scenario: a file opens at its first line <!-- id: tree.scroll-line -->

1. With no file open, scrolling to line 12 leaves the line at 0.
2. With a file open, scrolling to line 12 sets the line to 12, and every view is told once.
3. Scrolling to line 12 again tells nobody.
4. Another file opens at line 0.

## Changes

### Invariant: a view never keeps old rows <!-- id: tree.shape -->

`rows before != rows after  =>  shape before != shape after`, for every command. The browser only asks for the rows again when the shape changes.

### Scenario: a command that changes nothing <!-- id: tree.no-news -->

When a command names a path that is not in the tree, then no view is told anything.

### Scenario: folders stay open <!-- id: tree.stays-open -->

Given `a` and `a/b` are open, when a file appears in `a`, then it is listed and `a/b` is still open.

### Scenario: a deleted folder <!-- id: tree.deleted -->

Given `a/b` is open, when it is deleted on disk, then it and everything in it leave the tree.

### Scenario: a deleted file that is on display <!-- id: tree.deleted-shown -->

When the file on display is deleted, then no file is on display.

### Scenario: a closed folder is read again when opened <!-- id: tree.reopened -->

Given `a` was open and is closed, when a file is written in it and `a` is opened, then the file is listed.

### Scenario: changes nobody can see <!-- id: tree.unseen -->

Given `a` was never opened, when something is written below it, then no view is told anything.

### Scenario: changes on disk arrive by themselves <!-- id: tree.watched -->

When a file is created and then deleted in an open folder, then the browser shows it and then drops it, with no command from anyone.

### Scenario: only open folders are watched <!-- id: tree.watched-when-open -->

1. A file written in a closed folder does not appear.
2. The folder is opened: the file is there.
3. Another file written in it appears by itself.

## What git ignores

Ignored rows are dimmed and never hidden.

### Scenario: dimmed all the way down <!-- id: tree.dimmed -->

Given a repository whose `.gitignore` says `build/`, then `build`, everything below it and `.git` are dimmed; `kept.txt` and `.gitignore` are not.

### Scenario: a tracked file <!-- id: tree.tracked -->

Given `*.tmp` is ignored and `tracked.tmp` is already in git, then `junk.tmp` is dimmed and `tracked.tmp` is not.

### Scenario: `.gitignore` changes <!-- id: tree.rules-changed -->

When `*.log` is added to `.gitignore` and the folder is read again, then `notes.log` becomes dimmed.

### Scenario: `--no-git-ignore` <!-- id: tree.not-dimmed -->

Given an ignored file, when treex runs with `--no-git-ignore`, then nothing is dimmed.
