# Limits

No number here is a wish. `tool/baseline.json` holds the best result so far, and every commit that touches the program is measured against it:

| result | what happens |
| --- | --- |
| better by more than the measuring error | the baseline is lowered in the same commit |
| within the measuring error | nothing |
| worse by more than that | the commit is refused until its message has a line `Slower: <why>`; the baseline then moves to the new value |

`make limits` measures without committing. The numbers belong to the machine they were taken on, so another one compares only the size of the page, which is the same everywhere.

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
