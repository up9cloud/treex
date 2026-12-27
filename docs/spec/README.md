# Spec

What treex does, written to be read by a person and checked by a program. Why it does so is in [DECISIONS.md](../DECISIONS.md).

| file | about |
| --- | --- |
| [cli.md](cli.md) | arguments, printing, addresses |
| [tree.md](tree.md) | what the tree holds, the cursor, dimming, changes on disk |
| [files.md](files.md) | what is shown of a file, and its colors |
| [terminal.md](terminal.md) | keys, mouse, panes, scrolling, wrapping |
| [web.md](web.md) | sharing with the browser, what is served and what is refused |
| [limits.md](limits.md) | size, memory, CPU |

Every `###` heading is one requirement with an ID:

- **Scenario**: a table, whose rows the test reads from here, or steps a test repeats.
- **Invariant**: holds for every input; tested with random ones.
- **Limit**: measured, and compared with the recorded baseline.
- **Manual**: only a person can judge it.

The checks in [web.md](web.md) under "Real browsers" run in CI, not in `make gate`. For the rest, the test of `tree.order` is the Rust test named `tree_order`. `make gate` fails when a requirement has no test that ran and passed, when a table is not read by its test, and when a column of it is ignored. `node tool/spec.mjs` lists them all and how each one is checked.

Any other text explains and binds nobody. In a table, a backslash escape such as `\n` or `\x89` stands for that byte, `(none)` for nothing at all, and `(error)` for a refusal.
