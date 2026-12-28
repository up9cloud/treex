# Limits

No number here is a wish. `tool/baseline.json` holds the last five accepted runs, and every commit that touches the program is compared with their average:

| result | what happens |
| --- | --- |
| better, or within the measuring error | it joins the last five in the same commit |
| worse by more than that | the commit is refused until its message has a line `Slower: <why>`, or `Comments: <why>` for comments; the average then starts over from the new value |

Never the best run ever: it may have been luck, and once a slowdown has a reason, the old speed is no longer what to expect. Small losses can add up without being refused; `git log -p tool/baseline.json` shows every run.

`make limits` measures without committing. The numbers belong to the machine they were taken on, so another one compares only the size of the page and the comments, which are the same everywhere.

### Limit: size of the program <!-- id: limits.binary -->

Bytes of the Linux release build. Measuring error: 1%.

### Limit: size of the page <!-- id: limits.page -->

Bytes of `index.html`, compressed. Measuring error: 1%.

### Limit: work to print a large tree <!-- id: limits.print -->

Processor instructions to read and print 1,000 folders of 20 files, without asking git: the fewest of 15 runs on one core. Instructions, because the time for the same work varies twofold from run to run. The system's own share is not counted. Measuring error: 1%.

### Limit: memory for a large tree <!-- id: limits.memory -->

The most KiB used while serving those 1,000 folders, all open. Measuring error: 10%.

### Limit: doing nothing costs nothing <!-- id: limits.idle -->

Milliseconds of processor time in 5 seconds, serving and watching those folders while nothing changes. Measuring error: 20 ms.

### Limit: comments <!-- id: limits.comments -->

Comment lines per 100 lines of code, in every `.rs`, `.mjs`, `.html` and `.sh` file; compared in every commit that touches one. Not counted: rustdoc, instructions to a checker, and a comment after code on the same line. Measuring error: none. A commit that adds no comment lines is not refused, since deleting code raises the number too.
