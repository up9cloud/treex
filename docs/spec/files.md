# Files

### Scenario: what a file is shown as <!-- id: files.kind -->

Decided by its content, never by its name. A picture, a sound or a video is recognized at any size, since treex does not read the rest of it.

| content | size limit | => shown as |
| --- | ---: | --- |
| `hello\n` | 6 | text |
| `hello\n` | 5 | too large |
| (none) | 6 | text |
| `caf\xe9` | 100 | text with replaced characters |
| `a\x00b` | 100 | binary |
| `%PDF-1.4 readable` | 100 | binary |
| `PK\x03\x04rest` | 100 | binary |
| `\x89PNG\r\n\x1a\n` | 4 | image/png |
| `RIFF\x00\x00\x00\x00WEBPVP8 ` | 4 | image/webp |
| `RIFF\x00\x00\x00\x00ACONanih` | 100 | binary |

### Scenario: colors for other text are dropped <!-- id: files.color-mismatch -->

What `bat` prints, without its color codes, has to be the file byte for byte. Otherwise the file is shown without colors.

| file | bat prints | => colors |
| --- | --- | --- |
| `abc` | `\x1b[31mabc\x1b[0m` | yes |
| `\tx` | `\x1b[31m    x\x1b[0m` | no |
| `abc` | `\x1b[31mab\x1b[0m` | no |
| `abc` | `\x1b[31mabc\x1b[0m\n` | no |

### Scenario: colors are sent beside the file <!-- id: files.color-beside -->

Given a Rust file with Chinese in it, when the browser asks for it, then the content arrives unchanged, and the lengths of the colored runs add up to the file's length in UTF-16 units.

### Scenario: `--no-highlight` <!-- id: files.color-off -->

When treex runs with `--no-highlight`, then the file is served with no color information.

### Scenario: the open file is edited <!-- id: files.edited -->

Given `open.txt` is on display:

1. It is read, and `other.txt` is written: nothing is reported.
2. It is written: the browser is told to read it again.
3. Another file is renamed over it, the way editors save: the browser is told again, and it is still on display.
