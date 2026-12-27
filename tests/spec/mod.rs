//! Reads the tables in `docs/spec`, so a test runs the rows a person reads.

// Each test crate uses its own part of this.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::BTreeSet;

pub struct Row {
    cells: Vec<(String, String)>,
    unread: RefCell<BTreeSet<String>>,
}

impl Row {
    /// The cell under `column`, without its backticks. `(none)` is empty.
    pub fn get(&self, column: &str) -> &str {
        self.unread.borrow_mut().remove(column);
        let (_, cell) = self
            .cells
            .iter()
            .find(|(name, _)| name == column)
            .unwrap_or_else(|| panic!("no column {column:?}"));
        match cell.as_str() {
            "(none)" => "",
            cell => cell,
        }
    }

    pub fn number<T: std::str::FromStr>(&self, column: &str) -> T {
        self.maybe(column)
            .unwrap_or_else(|| panic!("{column} is empty"))
    }

    /// `None` for `-` and `(error)`.
    pub fn maybe<T: std::str::FromStr>(&self, column: &str) -> Option<T> {
        match self.get(column) {
            "-" | "(error)" => None,
            cell => Some(
                cell.parse()
                    .unwrap_or_else(|_| panic!("{column}: {cell:?} is not a number")),
            ),
        }
    }

    pub fn yes(&self, column: &str) -> bool {
        match self.get(column) {
            "yes" => true,
            "no" => false,
            cell => panic!("{column}: {cell:?} is neither yes nor no"),
        }
    }

    pub fn bytes(&self, column: &str) -> Vec<u8> {
        unescape(self.get(column))
    }

    pub fn text(&self, column: &str) -> String {
        String::from_utf8(self.bytes(column)).unwrap()
    }
}

/// A column no test looks at would be a promise nobody checks.
impl Drop for Row {
    fn drop(&mut self) {
        let unread = self.unread.borrow();
        if !std::thread::panicking() {
            assert!(unread.is_empty(), "columns not checked: {unread:?}");
        }
    }
}

pub fn table(id: &str) -> Vec<Row> {
    let (system, _) = id.split_once('.').expect("an ID is <system>.<name>");
    let path = format!("{}/docs/spec/{system}.md", env!("CARGO_MANIFEST_DIR"));
    let spec = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));

    let mut lines = spec
        .lines()
        .skip_while(|line| !line.contains(&format!("<!-- id: {id} -->")))
        .skip(1)
        .take_while(|line| !line.starts_with('#'))
        .skip_while(|line| !line.starts_with('|'))
        .take_while(|line| line.starts_with('|'));

    let header = cells(
        lines
            .next()
            .unwrap_or_else(|| panic!("{id} has no table in {path}")),
    );
    let rows: Vec<Row> = lines
        .skip(1)
        .map(|line| {
            let cells = cells(line);
            assert_eq!(cells.len(), header.len(), "{id}: {line}");
            Row {
                cells: header.iter().cloned().zip(cells).collect(),
                unread: RefCell::new(header.iter().cloned().collect()),
            }
        })
        .collect();
    assert!(!rows.is_empty(), "{id} has an empty table");
    rows
}

fn cells(line: &str) -> Vec<String> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(|cell| {
            let cell = cell.trim();
            cell.strip_prefix('`')
                .and_then(|cell| cell.strip_suffix('`'))
                .unwrap_or(cell)
                .to_string()
        })
        .collect()
}

fn unescape(cell: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = cell;
    while let Some((before, after)) = rest.split_once('\\') {
        out.extend(before.as_bytes());
        let (byte, used) = match after.as_bytes().first() {
            Some(b'n') => (b'\n', 1),
            Some(b'r') => (b'\r', 1),
            Some(b't') => (b'\t', 1),
            Some(b'x') => (u8::from_str_radix(&after[1..3], 16).unwrap(), 3),
            other => panic!("{cell:?}: unknown escape {other:?}"),
        };
        out.push(byte);
        rest = &after[used..];
    }
    out.extend(rest.as_bytes());
    out
}

/// Runs `check` on many random inputs. The seed of a failing one is printed,
/// and is the same on every run.
pub fn random(cases: u64, check: impl Fn(&mut Random)) {
    for seed in 0..cases {
        let case = std::panic::AssertUnwindSafe(|| check(&mut Random(seed)));
        if let Err(failure) = std::panic::catch_unwind(case) {
            eprintln!("failed with seed {seed}");
            std::panic::resume_unwind(failure);
        }
    }
}

/// SplitMix64.
pub struct Random(u64);

impl Random {
    /// From 0 up to and including `most`.
    pub fn up_to(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % (most as u64 + 1)) as usize
    }

    pub fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.up_to(from.len() - 1)]
    }

    pub fn coin(&mut self) -> bool {
        self.up_to(1) == 1
    }
}
