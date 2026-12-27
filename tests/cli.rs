//! The program from the outside, with its output in a pipe.

mod spec;

use std::path::Path;
use std::process::{Command, Output};

fn folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("a/b")).unwrap();
    for file in ["a/b/deep.txt", "a/one.txt", "top.txt"] {
        std::fs::write(dir.path().join(file), "x").unwrap();
    }
    dir
}

fn treex<'a>(at: &Path, args: impl IntoIterator<Item = &'a str>) -> Output {
    Command::new(env!("CARGO_BIN_EXE_treex"))
        .args(args)
        .arg(at)
        .output()
        .unwrap()
}

/// What was printed below the folder's own path.
fn below(output: &Output, at: &Path) -> String {
    let printed = String::from_utf8(output.stdout.clone()).unwrap();
    let (path, rest) = printed.split_once('\n').unwrap();
    assert_eq!(Path::new(path).file_name(), at.file_name());
    rest.to_string()
}

#[test]
fn cli_print() {
    let dir = folder();
    for row in spec::table("cli.print") {
        let arguments = row.get("arguments");
        let output = treex(dir.path(), arguments.split_whitespace());
        assert_eq!(output.status.code(), Some(0), "{arguments}");
        let entries: Vec<String> = below(&output, dir.path())
            .lines()
            .map(|line| line.trim_start_matches(['│', '├', '└', '─', ' ']).into())
            .collect();
        assert_eq!(entries.join(" "), row.get("=> entries"), "{arguments}");
    }
}

#[test]
fn cli_drawing() {
    let dir = folder();
    let output = treex(dir.path(), ["-p", "-L", "9"]);
    assert_eq!(
        below(&output, dir.path()),
        "\
├── a/
│   ├── b/
│   │   └── deep.txt
│   └── one.txt
└── top.txt
"
    );
}

#[test]
fn cli_bad_path() {
    let dir = folder();
    for name in ["missing", "top.txt"] {
        let output = treex(&dir.path().join(name), []);
        assert_eq!(output.status.code(), Some(1), "{name}");
        assert!(output.stdout.is_empty(), "{name}");
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(said.contains(name), "{said}");
    }
}
