# Command line

### Scenario: a tree is printed when there is no terminal <!-- id: cli.print -->

Given a folder holding `a/b/deep.txt`, `a/one.txt` and `top.txt`, `treex <arguments>` with its output in a pipe prints the folder's path, then these entries in this order, and exits with 0.

| arguments | => entries |
| --- | --- |
| (none) | `a/ top.txt` |
| `-L 1` | `a/ top.txt` |
| `-L 2` | `a/ b/ one.txt top.txt` |
| `-L 9` | `a/ b/ deep.txt one.txt top.txt` |
| `-L 9 --dirs-only` | `a/ b/` |

### Scenario: how a printed tree is drawn <!-- id: cli.drawing -->

Given the same folder, when `treex -p -L 9` runs, then the lines after the path are exactly:

```text
├── a/
│   ├── b/
│   │   └── deep.txt
│   └── one.txt
└── top.txt
```

### Scenario: a path that cannot be browsed <!-- id: cli.bad-path -->

When treex is given a path that does not exist, or a file, then it exits with 1, prints nothing to standard output, and names the path on standard error.

### Scenario: the address of `--web` <!-- id: cli.address -->

A bare port stays on this machine. Other devices only get in when the address says so.

| written | => listens on |
| --- | --- |
| `11711` | `127.0.0.1:11711` |
| `:11711` | `127.0.0.1:11711` |
| `127.0.0.1:9` | `127.0.0.1:9` |
| `0.0.0.0:8080` | `0.0.0.0:8080` |
| `65535` | `127.0.0.1:65535` |
| `65536` | (error) |
| `1.2.3.4` | (error) |
| `host:notaport` | (error) |
| `not a port` | (error) |
| (none) | (error) |

### Scenario: a port that is taken <!-- id: cli.port-taken -->

Given a port that is in use, when treex is told to listen on it, then it listens on one of the 20 ports after it instead.

### Scenario: the size of `--max-preview-size` <!-- id: cli.size -->

| written | => bytes |
| --- | ---: |
| `4096` | 4096 |
| `512k` | 524288 |
| `1m` | 1048576 |
| `1M` | 1048576 |
| `2MiB` | 2097152 |
| `3gb` | 3221225472 |
| `1` | 1 |
| `0` | (error) |
| `1x` | (error) |
| `abc` | (error) |
| (none) | (error) |
