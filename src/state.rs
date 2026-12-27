//! The shared session. Every view — the TUI, each browser tab, the filesystem
//! watcher — drives the same `Tree` through [`Command`] and observes it through
//! [`Snapshot`]. That is what keeps the terminal and the browser in step.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::tree::{Row, ScanOptions, Tree};

/// Views address nodes by path rather than by `NodeId`: ids are recycled when a
/// refresh drops a subtree, and a browser tab may well send a command based on
/// a snapshot that is already one revision stale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Command {
    Toggle {
        path: PathBuf,
    },
    Expand {
        path: PathBuf,
    },
    Collapse {
        path: PathBuf,
    },
    Select {
        path: PathBuf,
    },
    /// Show a file, or `None` to stop. Showing one selects it too: a click in
    /// the browser goes straight to reading, with no separate step.
    View {
        path: Option<PathBuf>,
    },
    SelectRow {
        row: usize,
    },
    /// Move the open file to this first visible line. Each view clamps it to
    /// what it can actually show.
    ScrollView {
        line: usize,
    },
    MoveSelection {
        delta: i64,
    },
    ExpandDepth {
        depth: usize,
    },
    CollapseAll,
    /// Show or hide dotfiles, and re-read everything on screen.
    SetHidden {
        show: bool,
    },
    Refresh,
    RefreshPath {
        path: PathBuf,
    },
    /// Re-read a directory and everything loaded under it. A changed
    /// `.gitignore` changes no listing, so nothing else would notice it.
    RefreshSubtree {
        path: PathBuf,
    },
}

impl Command {
    /// Whether applying this reads the filesystem. Callers on an async runtime
    /// use it to decide what has to go to a blocking thread; moving the cursor
    /// does not deserve a thread hop.
    pub fn may_block(&self) -> bool {
        matches!(
            self,
            Command::Toggle { .. }
                | Command::Expand { .. }
                | Command::ExpandDepth { .. }
                | Command::SetHidden { .. }
                | Command::Refresh
                | Command::RefreshPath { .. }
                | Command::RefreshSubtree { .. }
        )
    }
}

/// The cheap half of a [`Snapshot`]: where the cursor is, and whether the rows
/// need resending at all.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cursor {
    pub revision: u64,
    #[serde(skip)]
    pub shape: u64,
    pub selected: Option<usize>,
    pub viewing: Option<usize>,
    pub view_line: usize,
    pub edited: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub revision: u64,
    /// Bumped only when `rows` differs from the previous snapshot. Not sent on
    /// the wire: it exists so a server can tell a cursor move from a reshape.
    #[serde(skip)]
    pub shape: u64,
    pub root: PathBuf,
    pub rows: Vec<Row>,
    /// Index into `rows`, absent when the selection is currently hidden.
    pub selected: Option<usize>,
    /// Index into `rows` of the file being read, which need not be `selected`.
    /// Absent while its folder is closed; [`Tree::viewing`] still names it.
    pub viewing: Option<usize>,
    /// Whether dotfiles are currently listed, so a view can show its toggle.
    pub show_hidden: bool,
    /// First visible line of the file being read.
    pub view_line: usize,
    /// Changes when the file being read was written; time to read it again.
    pub edited: u64,
}

#[cfg(any(feature = "tui", feature = "web"))]
#[derive(Debug, Clone, Serialize)]
pub(crate) struct OpenFile {
    #[serde(serialize_with = "as_path")]
    pub path: Arc<Path>,
    pub name: String,
    pub ignored: bool,
}

#[cfg(any(feature = "tui", feature = "web"))]
fn as_path<S: serde::Serializer>(path: &Arc<Path>, to: S) -> Result<S::Ok, S::Error> {
    path.as_ref().serialize(to)
}

pub struct Session {
    tree: Mutex<Tree>,
    changed: broadcast::Sender<u64>,
}

impl Session {
    pub fn new(root: impl AsRef<Path>, opts: ScanOptions) -> crate::Result<Arc<Self>> {
        let tree = Tree::new(root, opts)?;
        let (changed, _) = broadcast::channel(64);
        Ok(Arc::new(Self {
            tree: Mutex::new(tree),
            changed,
        }))
    }

    pub fn root(&self) -> PathBuf {
        self.tree.lock().unwrap().root_path().to_path_buf()
    }

    /// Fires on every revision bump. Receivers that fall behind get
    /// `Lagged` and should simply take a fresh snapshot.
    pub fn subscribe(&self) -> broadcast::Receiver<u64> {
        self.changed.subscribe()
    }

    /// The canonical path of `path`, but only if it is a file the tree is
    /// currently showing.
    ///
    /// This is the authorization check for serving file contents: membership in
    /// the tree already means the path is under the root and passed whatever
    /// hidden/ignore rules are in force, so no separate traversal check is
    /// needed and none can be forgotten.
    pub fn visible_file(&self, path: &Path) -> Option<Arc<Path>> {
        let tree = self.tree.lock().unwrap();
        let id = tree.id_for_path(path)?;
        let node = tree.get(id)?;
        (!node.is_dir()).then(|| node.path.clone())
    }

    /// The file on display, which is in no row while its folder is closed.
    #[cfg(any(feature = "tui", feature = "web"))]
    pub(crate) fn open_file(&self) -> Option<OpenFile> {
        let tree = self.tree.lock().unwrap();
        let path = tree.viewing.clone()?;
        let node = tree.get(tree.id_for_path(&path)?)?;
        Some(OpenFile {
            name: node.name.clone(),
            ignored: node.ignored,
            path,
        })
    }

    /// Everything a view needs when the tree itself has not changed.
    ///
    /// Deliberately does not flatten: after the cursor/snapshot split this is
    /// the common case, and building the rows only to read four numbers was the
    /// remaining cost of moving the cursor on a large tree.
    pub fn cursor(&self) -> Cursor {
        let tree = self.tree.lock().unwrap();
        Cursor {
            revision: tree.revision,
            shape: tree.shape,
            selected: tree.visible_index(tree.selected),
            viewing: tree
                .viewing
                .as_ref()
                .and_then(|p| tree.id_for_path(p))
                .and_then(|id| tree.visible_index(id)),
            view_line: tree.view_line,
            edited: tree.edited,
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let tree = self.tree.lock().unwrap();
        let rows = tree.rows();
        Snapshot {
            revision: tree.revision,
            shape: tree.shape,
            root: tree.root_path().to_path_buf(),
            selected: tree.selected_row(&rows),
            viewing: tree
                .viewing
                .as_ref()
                .and_then(|p| rows.iter().position(|r| &r.path == p)),
            show_hidden: tree.opts.show_hidden,
            view_line: tree.view_line,
            edited: tree.edited,
            rows,
        }
    }

    /// Runs `f` against the tree and notifies subscribers if it bumped the
    /// revision. Callers that need several mutations seen as one update should
    /// do them all inside a single `with_tree`.
    pub fn with_tree<T>(&self, f: impl FnOnce(&mut Tree) -> T) -> T {
        let (out, revision, changed) = {
            let mut tree = self.tree.lock().unwrap();
            let before = tree.revision;
            let out = f(&mut tree);
            (out, tree.revision, tree.revision != before)
        };
        if changed {
            let _ = self.changed.send(revision);
        }
        out
    }

    pub fn apply(&self, cmd: Command) {
        self.with_tree(|tree| {
            let lookup = |tree: &Tree, path: &Path| tree.id_for_path(path);
            match cmd {
                Command::Toggle { path } => {
                    if let Some(id) = lookup(tree, &path) {
                        tree.toggle(id);
                        tree.select(id);
                    }
                }
                Command::Expand { path } => {
                    if let Some(id) = lookup(tree, &path) {
                        tree.expand(id);
                    }
                }
                Command::Collapse { path } => {
                    if let Some(id) = lookup(tree, &path) {
                        tree.collapse(id);
                    }
                }
                Command::Select { path } => {
                    if let Some(id) = lookup(tree, &path) {
                        tree.select(id);
                    }
                }
                Command::View { path } => {
                    let file = path.and_then(|p| {
                        let id = lookup(tree, p.as_path())?;
                        tree.get(id)
                            .filter(|n| !n.is_dir())
                            .map(|n| (id, n.path.clone()))
                    });
                    match file {
                        Some((id, path)) => {
                            tree.select(id);
                            tree.view(Some(path));
                        }
                        None => tree.view(None),
                    }
                }
                Command::ScrollView { line } => {
                    tree.scroll_view(line);
                    // Working the pane is what says the file is the subject,
                    // not the directory the cursor was left on.
                    tree.select_viewed();
                }
                Command::SelectRow { row } => {
                    let rows = tree.rows();
                    if let Some(r) = rows.get(row) {
                        tree.select(r.id);
                    }
                }
                Command::MoveSelection { delta } => {
                    let rows = tree.rows();
                    if rows.is_empty() {
                        return;
                    }
                    let cur = tree.selected_row(&rows).unwrap_or(0) as i64;
                    let next = (cur + delta).clamp(0, rows.len() as i64 - 1) as usize;
                    tree.select(rows[next].id);
                }
                Command::ExpandDepth { depth } => {
                    let root = tree.root();
                    tree.expand_to_depth(root, depth);
                }
                Command::CollapseAll => tree.collapse_all(),
                Command::SetHidden { show } => {
                    if tree.opts.show_hidden != show {
                        tree.opts.show_hidden = show;
                        tree.refresh_all();
                    }
                }
                Command::Refresh => tree.refresh_all(),
                Command::RefreshPath { path } => tree.refresh_path(&path),
                Command::RefreshSubtree { path } => tree.refresh_subtree(&path),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Random commands on a small tree whose files come and go, with the
    /// snapshot from before and after each one.
    fn wander(check: impl Fn(&Session, &Snapshot, &Snapshot)) {
        crate::spec::random(40, |random| {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dir.path().join("a/b")).unwrap();
            for name in ["a/b/deep.txt", "a/one.txt", ".env", "top.txt"] {
                std::fs::write(dir.path().join(name), "x").unwrap();
            }
            let session = Session::new(dir.path(), ScanOptions::default()).unwrap();
            let root = session.root();
            let names = [
                "",
                "a",
                "a/b",
                "a/b/deep.txt",
                "a/one.txt",
                ".env",
                "top.txt",
                "no",
            ];
            for _ in 0..60 {
                let path = root.join(random.pick(&names));
                if random.up_to(5) == 0 && path.extension().is_some() {
                    match path.exists() {
                        true => std::fs::remove_file(&path).unwrap(),
                        false => std::fs::write(&path, "x").unwrap(),
                    }
                }
                let before = session.snapshot();
                session.apply(match random.up_to(13) {
                    0 => Command::Toggle { path },
                    1 => Command::Expand { path },
                    2 => Command::Collapse { path },
                    3 => Command::Select { path },
                    4 => Command::View {
                        path: random.coin().then_some(path),
                    },
                    5 => Command::SelectRow {
                        row: random.up_to(9),
                    },
                    6 => Command::ScrollView {
                        line: random.up_to(9),
                    },
                    7 => Command::MoveSelection {
                        delta: random.up_to(8) as i64 - 4,
                    },
                    8 => Command::ExpandDepth {
                        depth: random.up_to(3),
                    },
                    9 => Command::CollapseAll,
                    10 => Command::SetHidden {
                        show: random.coin(),
                    },
                    11 => Command::Refresh,
                    12 => Command::RefreshPath { path },
                    _ => Command::RefreshSubtree { path },
                });
                check(&session, &before, &session.snapshot());
            }
        });
    }

    #[test]
    fn tree_cursor_on_a_row() {
        wander(|_, _, after| {
            let cursor = after.selected.expect("the cursor is on no row");
            assert!(cursor < after.rows.len());
        });
    }

    #[test]
    fn tree_only_files_shown() {
        wander(|session, _, after| {
            let shown = session.with_tree(|tree| {
                let path = tree.viewing.clone()?;
                let id = tree.id_for_path(&path).expect("shown, but gone");
                assert!(!tree.node(id).is_dir());
                Some(path)
            });
            let row = after.viewing.map(|i| after.rows[i].path.clone());
            assert!(row.is_none() || row == shown);
        });
    }

    #[test]
    fn tree_shape() {
        let drawn = |snapshot: &Snapshot| -> Vec<_> {
            let rows = snapshot.rows.iter();
            rows.map(|r| (r.path.clone(), r.kind, r.expanded, r.ignored, r.omitted))
                .collect()
        };
        wander(|_, before, after| {
            if drawn(before) != drawn(after) {
                assert_ne!(
                    before.shape, after.shape,
                    "browsers would keep the old rows"
                );
            }
        });
    }

    #[test]
    fn views_observe_each_others_commands() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("sub")).unwrap();
        let session = Session::new(dir.path(), ScanOptions::default()).unwrap();

        let mut rx = session.subscribe();
        let sub = session.root().join("sub");
        session.apply(Command::Toggle { path: sub.clone() });

        assert!(rx.try_recv().is_ok(), "a toggle should notify subscribers");
        let snap = session.snapshot();
        let row = snap.rows.iter().find(|r| *r.path == *sub).unwrap();
        assert!(row.expanded);
        assert_eq!(snap.selected, Some(1));
    }

    #[test]
    fn tree_no_news() {
        let dir = tempfile::tempdir().unwrap();
        let session = Session::new(dir.path(), ScanOptions::default()).unwrap();
        let mut rx = session.subscribe();
        session.apply(Command::Toggle {
            path: "/nonexistent/path".into(),
        });
        assert!(rx.try_recv().is_err());
    }
}
