# Terminal

## Keys

### Scenario: keys in the tree <!-- id: terminal.tree-keys -->

The keyboard is in the tree. The rows are the root, an open folder, a closed folder and a file, in that order.

| keys | on | => does |
| --- | --- | --- |
| `↓ j` | file | cursor +1 |
| `↑ k` | file | cursor -1 |
| `PgDn` | file | cursor +1 page |
| `PgUp` | file | cursor -1 page |
| `Ctrl-d` | file | cursor +1 half |
| `Ctrl-u` | file | cursor -1 half |
| `g Home` | file | cursor to row 0 |
| `G End` | file | cursor to row 3 |
| `→ l` | closed folder | open the folder |
| `→ l` | open folder | cursor +1 |
| `→ l` | file | go into the file |
| `← h` | open folder | close the folder |
| `← h` | closed folder | cursor to the parent |
| `← h` | file | cursor to the parent |
| `Enter Space` | closed folder | open or close the folder |
| `Enter Space` | open folder | open or close the folder |
| `Enter Space` | file | go into the file |
| `2` | file | open 2 levels |
| `3` | file | open 3 levels |
| `E` | file | open 99 levels |
| `z` | file | close everything |
| `r` | file | read again |
| `.` | file | hide dotfiles |
| `q Esc Ctrl-c` | file | quit |
| `x Ctrl-b Ctrl-m` | file | nothing |

### Scenario: a page of the tree <!-- id: terminal.tree-page -->

A page is as many rows as the tree shows. Given 200 files and the cursor on the first, `PgDn` moves it down one page and `Ctrl-d` half a page more, rounded down; `Ctrl-u` and `PgUp` bring it back.

### Scenario: keys in the file <!-- id: terminal.file-keys -->

The keyboard is in the file. Keys that do not move through a file do what they do in the tree.

| keys | => does |
| --- | --- |
| `↓ j` | file +1 line |
| `↑ k` | file -1 line |
| `PgDn` | file +1 page |
| `PgUp` | file -1 page |
| `Ctrl-d` | file +1 half |
| `Ctrl-u` | file -1 half |
| `g Home` | file to the top |
| `G End` | file to the end |
| `← h` | keyboard to the tree |
| `Shift-→` | picture 4 right |
| `Shift-←` | picture 4 left |
| `.` | hide dotfiles |
| `r` | read again |
| `q Esc Ctrl-c` | quit |

### Scenario: keys for how a file is shown <!-- id: terminal.view-keys -->

The same wherever the keyboard is.

| keys | file open | => does |
| --- | --- | --- |
| `b` | yes | fold the tree |
| `#` | yes | line numbers |
| `,` | yes | whitespace marks |
| `w` | yes | wrap |
| `c` | yes | copy mode |
| `m` | yes | mouse |
| `+ =` | yes | zoom in |
| `-` | yes | zoom out |
| `0` | yes | zoom to fit |
| `m` | no | mouse |
| `b # , w c + - 0 Tab` | no | nothing |

### Scenario: `Tab` <!-- id: terminal.tab -->

Given a file is open, `Tab` moves the keyboard from the tree to the file and from the file to the tree.

### Scenario: copy mode <!-- id: terminal.copy-mode -->

`c` folds the tree, hides line numbers and marks, and gives the mouse back. `c` again puts each of them back as it was, not to the default.

| when | tree folded | numbers | marks | mouse |
| --- | --- | --- | --- | --- |
| before | no | yes | yes | yes |
| after `c` | yes | no | no | no |
| after `c` `c` | no | yes | yes | yes |
| before | yes | no | yes | no |
| after `c` | yes | no | no | no |
| after `c` `c` | yes | no | yes | no |

### Scenario: moving the cursor never waits for the disk <!-- id: terminal.no-waiting -->

`↑`, `↓`, `Home` and `End` run at once. Opening levels, reading again and showing dotfiles read the disk, so they run beside the interface.

## Mouse

### Scenario: a click in the tree <!-- id: terminal.click -->

| button | on | room for both panes | => does |
| --- | --- | --- | --- |
| left | folder | yes | open or close the folder |
| left | file | yes | cursor to the file |
| left | folder | no | open or close the folder |
| left | file | no | go into the file |
| right | folder | yes | nothing |
| right | file | yes | nothing |

### Scenario: a click lands on what is under the pointer <!-- id: terminal.real-mouse -->

In a real terminal, and again in a tmux pane that starts neither at the top nor at the left: a click on the name of any file on screen shows that file.

### Scenario: the wheel <!-- id: terminal.wheel -->

The wheel moves the pane it is over by 3 rows, whichever pane has the keyboard, and never moves the cursor.

### Scenario: dragging the divider <!-- id: terminal.divider -->

A press on either column of the divider takes hold of it. A drag then moves it, and the button coming up lets go. A drag that did not start on it moves nothing.

## Panes

### Scenario: how the width is shared <!-- id: terminal.panes -->

Both fit from 72 columns on: 26 for the tree and 46 for the file. The tree's share is a quarter, at most 44, unless the divider was dragged.

| width | file open | divider at | folded | keyboard | => tree | => file |
| ---: | --- | ---: | --- | --- | ---: | ---: |
| 120 | no | - | no | tree | 120 | 0 |
| 120 | yes | - | no | tree | 30 | 90 |
| 200 | yes | - | no | tree | 44 | 156 |
| 80 | yes | - | no | tree | 26 | 54 |
| 72 | yes | - | no | tree | 26 | 46 |
| 71 | yes | - | no | tree | 71 | 0 |
| 71 | yes | - | no | file | 0 | 71 |
| 71 | yes | - | yes | tree | 71 | 0 |
| 120 | yes | - | yes | file | 0 | 120 |
| 120 | yes | 70 | no | tree | 70 | 50 |
| 120 | yes | 5 | no | tree | 26 | 94 |
| 120 | yes | 119 | no | tree | 74 | 46 |

### Scenario: closing the folder of the open file <!-- id: terminal.file-stays -->

Given `sub/one.txt` is open, when `sub` is closed, then the file is still beside the tree, `Tab` still goes to it, and `sub` stays closed.

### Invariant: no column is lost <!-- id: terminal.panes-fill -->

`tree + file == width`, and when both are shown `tree >= 26` and `file >= 46`.

## Scrolling

### Scenario: the tree follows the cursor <!-- id: terminal.follow-cursor -->

`-` is a cursor that did not move: the wheel can then leave it off screen.

| first row | cursor | height | rows | => first row |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 5 | 10 | 100 | 0 |
| 0 | 9 | 10 | 100 | 0 |
| 0 | 10 | 10 | 100 | 1 |
| 0 | 30 | 10 | 100 | 21 |
| 50 | 3 | 10 | 100 | 3 |
| 40 | - | 10 | 100 | 40 |
| 99 | - | 10 | 20 | 10 |
| 5 | - | 10 | 3 | 0 |

### Invariant: a cursor that moved is on screen <!-- id: terminal.cursor-visible -->

`first row <= cursor < first row + height`.

### Scenario: scrolling a file <!-- id: terminal.scroll -->

`-` is a move this pane cannot make. It is not shared, so a short terminal does not pull a tall browser back.

| from | lines | height | move | => line |
| ---: | ---: | ---: | --- | ---: |
| 0 | 100 | 10 | +1 line | 1 |
| 0 | 100 | 10 | +1 page | 10 |
| 0 | 100 | 10 | +20 page | 90 |
| 0 | 100 | 10 | +1 half | 5 |
| 20 | 100 | 11 | -1 half | 15 |
| 0 | 100 | 1 | +1 half | 1 |
| 0 | 100 | 10 | end | 90 |
| 90 | 100 | 10 | top | 0 |
| 90 | 100 | 10 | +1 line | - |
| 90 | 100 | 10 | end | - |
| 0 | 100 | 10 | -1 line | - |
| 0 | 5 | 40 | end | - |

### Invariant: a file never scrolls out of sight <!-- id: terminal.scroll-range -->

`0 <= line <= max(0, lines - height)`.

## Text

### Scenario: whitespace <!-- id: terminal.marks -->

A tab reaches the next multiple of 4.

| line | marks | => drawn |
| --- | --- | --- |
| `\ta b\r\n` | yes | `→   a·b␍␊` |
| `\ta b\r\n` | no | `    a b` |
| `  c\n` | yes | `··c␊` |
| `\tx\ty\n` | no | `    x   y` |
| `end` | yes | `end` |

### Scenario: wrapping <!-- id: terminal.wrap -->

Cut at the width, not at words. A wide character takes two cells and is never cut.

| line | width | => rows |
| --- | ---: | --- |
| `abcdefg` | 3 | `abc/def/g` |
| `abc` | 3 | `abc` |
| `a漢字` | 4 | `a漢/字` |
| (none) | 5 | (none) |

### Invariant: wrapping loses nothing <!-- id: terminal.wrap-complete -->

`all rows joined == the line`, and every row is at most `width` cells, for a width of 2 or more.

## Pictures

### Scenario: how far a picture zooms <!-- id: terminal.zoom -->

100 is fitted to the pane. In until every pixel has its own half cell, out until it is a few cells across.

| picture | pane | => out to | => in to |
| --- | --- | ---: | ---: |
| `160x90` | `80x24` | 20 | 200 |
| `330x180` | `80x24` | 20 | 500 |
| `8000x6000` | `80x24` | 20 | 2500 |
| `16x16` | `80x24` | 20 | 100 |

### Scenario: a picture on screen <!-- id: terminal.real-picture -->

Given a square picture whose quarters are red, green, blue and yellow, in a real terminal:

1. All four are drawn, each in its own corner, and the picture is square: twice as many columns as rows.
2. After `+` `+` `+`, however fast, it is at 200% and its middle is still in the middle of the pane.
3. A drag of 6 columns and 3 rows moves the picture by 6 columns and 3 rows.
4. After `0`, the screen is what it was at first.
