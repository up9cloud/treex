//! The program in a real terminal: tmux draws it, types and clicks in it, and
//! says what ended up on the screen.
#![cfg(all(unix, feature = "tui"))]

use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const TREEX: &str = env!("CARGO_BIN_EXE_treex");

fn installed(program: &str, version: &str) -> bool {
    Command::new(program).arg(version).output().is_ok()
}

/// A tmux server of its own, gone with this value.
struct Screen {
    at: tempfile::TempDir,
}

impl Screen {
    fn of(command: &[&str]) -> Self {
        let screen = Self {
            at: tempfile::tempdir().unwrap(),
        };
        let size = ["new-session", "-d", "-x", "120", "-y", "30"];
        screen.tmux(&[&size[..], command].concat());
        screen
    }

    fn treex(dir: &Path) -> Self {
        Self::of(&[TREEX, dir.to_str().unwrap()])
    }

    fn socket(&self) -> String {
        self.at.path().join("s").to_str().unwrap().to_string()
    }

    fn tmux(&self, args: &[&str]) -> String {
        let out = Command::new("tmux")
            // Without a UTF-8 locale, as in CI, it draws in ASCII.
            .args(["-u", "-f", "/dev/null", "-S", &self.socket()])
            .args(args)
            .env_remove("TMUX")
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "tmux {args:?}: {error}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn key(&self, key: &str) {
        self.tmux(&["send-keys", key]);
    }

    /// The bytes a terminal sends for the mouse, `at` counted from 0.
    fn mouse(&self, button: u8, at: (usize, usize), end: char) {
        let bytes = format!("\x1b[<{button};{};{}{end}", at.0 + 1, at.1 + 1);
        let hex: Vec<String> = bytes.bytes().map(|b| format!("{b:02x}")).collect();
        let hex: Vec<&str> = hex.iter().map(String::as_str).collect();
        self.tmux(&[&["send-keys", "-H"], &hex[..]].concat());
    }

    fn text(&self) -> String {
        self.tmux(&["capture-pane", "-p"])
    }

    /// Where `name` is first on screen, as column and row.
    fn find(&self, name: &str) -> (usize, usize) {
        let text = self.text();
        let found = text.lines().enumerate().find_map(|(row, line)| {
            let before = line.split_once(name)?.0;
            Some((before.chars().count(), row))
        });
        found.unwrap_or_else(|| panic!("no {name} in\n{text}"))
    }

    /// Reads the screen until `look` finds what it wants there.
    fn wait<T>(&self, what: &str, look: impl Fn(&Self) -> Option<T>) -> T {
        let started = Instant::now();
        loop {
            if let Some(found) = look(self) {
                return found;
            }
            let late = started.elapsed() > Duration::from_secs(10);
            assert!(!late, "never saw {what} in\n{}", self.text());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn shows(&self, text: &str) {
        self.wait(text, |screen| screen.text().contains(text).then_some(()));
    }

    /// Waits until the screen stops changing: half a redraw has rows that are
    /// about to move. With the colors, as every cell of a picture is a `▄`.
    fn settle(&self) {
        let last = std::cell::RefCell::new(String::new());
        self.wait("the same screen twice", |screen| {
            std::thread::sleep(Duration::from_millis(150));
            let now = screen.tmux(&["capture-pane", "-p", "-e"]);
            (last.replace(now.clone()) == now).then_some(())
        });
    }

    /// The color of every cell of a picture, `None` outside of it.
    fn colors(&self) -> Vec<Vec<Option<[u8; 3]>>> {
        let text = self.tmux(&["capture-pane", "-p", "-e"]);
        let mut back = None;
        let mut lines = Vec::new();
        for line in text.lines() {
            let mut cells = Vec::new();
            let mut rest = line;
            while let Some(c) = rest.chars().next() {
                rest = &rest[c.len_utf8()..];
                if c != '\x1b' {
                    cells.push(back.filter(|_| c == '▄'));
                    continue;
                }
                let (codes, after) = rest[1..].split_once('m').unwrap();
                rest = after;
                let codes: Vec<u8> = codes.split(';').map(|n| n.parse().unwrap_or(0)).collect();
                match codes[..] {
                    [48, 2, r, g, b] | [38, 2, _, _, _, 48, 2, r, g, b] => back = Some([r, g, b]),
                    [49] | [0, ..] => back = None,
                    _ => {}
                }
            }
            lines.push(cells);
        }
        lines
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = Command::new("tmux")
            .args(["-S", &self.socket(), "kill-server"])
            .output();
    }
}

/// `count` files that each say which one they are.
fn numbered(count: usize) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..count {
        std::fs::write(
            dir.path().join(format!("f{i:03}.txt")),
            format!("inside {i:03}"),
        )
        .unwrap();
    }
    dir
}

#[test]
fn terminal_tree_page() {
    if !installed("tmux", "-V") {
        return;
    }
    let dir = numbered(200);
    let screen = Screen::treex(dir.path());
    screen.shows("f000.txt");
    screen.key("Down");
    screen.shows("inside");

    let text = screen.text();
    let files = (0..200).filter(|i| text.contains(&format!("f{i:03}.txt")));
    let page = files.count() + 1; // and the root
    assert!(page > 20, "{page} rows on a screen of 30");
    for (key, file) in [
        ("PageDown", page),
        ("C-d", page + page / 2),
        ("C-u", page),
        ("PageUp", 0),
    ] {
        screen.key(key);
        screen.shows(&format!("inside·{file:03}"));
    }
}

#[test]
fn terminal_file_stays() {
    if !installed("tmux", "-V") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("sub/one.txt"), "inside one").unwrap();
    let screen = Screen::treex(dir.path());
    screen.shows("sub/");
    for key in ["Down", "Right", "Down"] {
        screen.key(key);
    }
    screen.shows("inside·one");

    screen.key("z");
    screen.shows("▸");
    screen.shows("inside·one");
    screen.key("Tab");
    screen.shows("← tree");
    let text = screen.text();
    assert!(text.contains("▸") && text.contains("inside·one"), "{text}");
}

#[test]
fn terminal_real_mouse() {
    if !installed("tmux", "-V") {
        return;
    }
    let dir = numbered(20);
    let click_every_file = |screen: &Screen| {
        screen.shows("f019.txt");
        screen.settle();
        for i in (0..20).rev() {
            let at = screen.find(&format!("f{i:03}.txt"));
            screen.mouse(0, at, 'M');
            screen.mouse(0, at, 'm');
            screen.shows(&format!("inside·{i:03}"));
        }
    };
    click_every_file(&Screen::treex(dir.path()));

    let inner = Screen::of(&["cat"]);
    for option in [["mouse", "on"], ["status-position", "top"]] {
        inner.tmux(&["set", "-g", option[0], option[1]]);
    }
    let path = dir.path().to_str().unwrap();
    inner.tmux(&["split-window", "-h", "-l", "90", TREEX, path]);
    let socket = inner.socket();
    let outer = Screen::of(&["env", "-u", "TMUX", "tmux", "-u", "-S", &socket, "attach"]);
    outer.shows("f019.txt");
    outer.settle();
    let (column, row) = outer.find("f000.txt");
    assert!(column > 29 && row > 1, "the pane is not off to the side");
    click_every_file(&outer);
}

const QUARTERS: [[u8; 3]; 4] = [[220, 0, 0], [0, 180, 0], [0, 0, 220], [220, 220, 0]];

/// A square PNG: red and green above blue and yellow.
fn quarters(side: usize) -> Vec<u8> {
    let mut pixels = Vec::new();
    for y in 0..side {
        pixels.push(0);
        for x in 0..side {
            pixels.extend(QUARTERS[usize::from(2 * y >= side) * 2 + usize::from(2 * x >= side)]);
        }
    }
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    packed.write_all(&pixels).unwrap();

    let side = (side as u32).to_be_bytes();
    let header = [&side[..], &side[..], &[8, 2, 0, 0, 0]].concat();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    for (name, data) in [
        (b"IHDR", header),
        (b"IDAT", packed.finish().unwrap()),
        (b"IEND", Vec::new()),
    ] {
        let chunk = [&name[..], &data[..]].concat();
        let mut crc = flate2::Crc::new();
        crc.update(&chunk);
        png.extend((data.len() as u32).to_be_bytes());
        png.extend(chunk);
        png.extend(crc.sum().to_be_bytes());
    }
    png
}

/// Where a quarter is drawn: its first column and row, and how many of each.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drawn {
    x: usize,
    y: usize,
    wide: usize,
    high: usize,
}

fn drawn(screen: &Screen) -> [Option<Drawn>; 4] {
    let colors = screen.colors();
    QUARTERS.map(|wanted| {
        let near = |cell: &Option<[u8; 3]>| {
            cell.is_some_and(|c| c.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) < 40))
        };
        let mut cells = Vec::new();
        for (y, line) in colors.iter().enumerate() {
            cells.extend((0..line.len()).filter(|&x| near(&line[x])).map(|x| (x, y)));
        }
        let x = cells.iter().map(|c| c.0).min()?;
        let y = cells.iter().map(|c| c.1).min()?;
        let wide = cells.iter().map(|c| c.0).max()? + 1 - x;
        let high = cells.iter().map(|c| c.1).max()? + 1 - y;
        // Text in one of the colors, or a quarter with holes in it, is neither.
        (cells.len() * 10 >= wide * high * 9).then_some(Drawn { x, y, wide, high })
    })
}

#[test]
fn terminal_real_picture() {
    if !installed("tmux", "-V") || !installed("chafa", "--version") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("pic.png"), quarters(400)).unwrap();
    let screen = Screen::treex(dir.path());
    screen.shows("pic.png");
    screen.key("Down");

    let all = |screen: &Screen| -> Option<[Drawn; 4]> {
        let [a, b, c, d] = drawn(screen);
        Some([a?, b?, c?, d?])
    };
    let fitted = screen.wait("a square of four quarters", |screen| {
        let now = all(screen)?;
        let [red, green, blue, yellow] = now;
        let (wide, high) = (red.wide + green.wide, red.high + blue.high);
        let square = wide.abs_diff(2 * high) <= 2;
        let across = green.x == red.x + red.wide && blue.x == red.x && yellow.x == green.x;
        let down = green.y == red.y
            && blue.y.abs_diff(red.y + red.high) <= 1
            && yellow.y.abs_diff(blue.y) <= 1;
        (square && across && down).then_some(now)
    });
    let [_, green, blue, _] = fitted;
    screen.settle();
    let before = screen.colors();

    screen.key("Tab");
    for _ in 0..3 {
        screen.key("+");
    }
    screen.shows("200%");
    // The old drawing stays up until the new one is there.
    screen.wait("a larger picture, still in the middle", |screen| {
        let now = all(screen)?;
        let cut_off = now[0].wide + now[1].wide > 85;
        let off = (now[1].x.abs_diff(green.x), now[2].y.abs_diff(blue.y));
        (cut_off && off.0 <= 2 && off.1 <= 1).then_some(())
    });
    screen.settle();
    let zoomed = screen.wait("four quarters", all);

    let from = (green.x, blue.y);
    let to = (from.0 - 6, from.1 - 3);
    screen.mouse(0, from, 'M');
    screen.mouse(32, to, 'M');
    screen.mouse(0, to, 'm');
    screen.wait("the picture 6 columns and 3 rows on", |screen| {
        let now = all(screen)?;
        let moved = now[1].x + 6 == zoomed[1].x && now[2].y + 3 == zoomed[2].y;
        moved.then_some(())
    });

    screen.key("0");
    screen.key("Tab");
    screen.wait("the first screen", |screen| {
        (all(screen)? == fitted && screen.colors() == before).then_some(())
    });
}
