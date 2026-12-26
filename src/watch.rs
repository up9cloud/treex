//! Filesystem watching. Turns debounced notify events into refresh commands so
//! that every view — terminal and browser alike — sees files appear and vanish
//! without anyone pressing a key.
//!
//! Only the directories currently drawn on screen are watched, and only one
//! level deep each. Watching the root recursively would cost thousands of
//! inotify descriptors on a checkout with a `target/` in it, to deliver events
//! that every view then discards.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use notify::RecursiveMode;
use notify_debouncer_full::new_debouncer;

use crate::state::{Command, Session};

type Debouncer = notify_debouncer_full::Debouncer<
    notify::RecommendedWatcher,
    notify_debouncer_full::RecommendedCache,
>;

/// Watching stops when this is dropped.
pub struct Watcher {
    _inner: Arc<Mutex<Debouncer>>,
}

pub fn watch(session: Arc<Session>, debounce: Duration) -> notify::Result<Watcher> {
    let (tx, rx) = std::sync::mpsc::channel();
    let debouncer = Arc::new(Mutex::new(new_debouncer(debounce, None, tx)?));

    spawn_event_pump(session.clone(), rx);
    spawn_watch_sync(session, debouncer.clone());

    Ok(Watcher { _inner: debouncer })
}

/// Whether an event only says that something was looked at.
///
/// inotify reports every open, including treex's own: refreshing a directory
/// opens it, and so does the `git` that refresh runs. Reacting to those makes
/// each refresh cause the next one, forever.
fn is_read(kind: &notify::EventKind) -> bool {
    use notify::event::{AccessKind, AccessMode};
    matches!(kind, notify::EventKind::Access(access)
        if *access != AccessKind::Close(AccessMode::Write))
}

/// Whether an event only says that a file's contents changed.
fn is_rewrite(kind: &notify::EventKind) -> bool {
    use notify::event::{AccessKind, AccessMode, ModifyKind};
    matches!(
        kind,
        notify::EventKind::Modify(ModifyKind::Data(_))
            | notify::EventKind::Access(AccessKind::Close(AccessMode::Write))
    )
}

fn spawn_event_pump(
    session: Arc<Session>,
    rx: std::sync::mpsc::Receiver<notify_debouncer_full::DebounceEventResult>,
) {
    std::thread::spawn(move || {
        for batch in rx {
            let Ok(events) = batch else { continue };

            // One refresh per affected directory, not per event: a `cargo build`
            // can produce thousands of events touching a handful of directories.
            let mut dirs: Vec<&Path> = Vec::new();
            let mut ignore_files: Vec<&Path> = Vec::new();
            let mut written: Vec<&Path> = Vec::new();
            for event in events.iter().filter(|event| !is_read(&event.kind)) {
                let writes = matches!(
                    event.kind,
                    notify::EventKind::Create(_)
                        | notify::EventKind::Modify(
                            notify::event::ModifyKind::Data(_)
                                | notify::event::ModifyKind::Name(_)
                                | notify::event::ModifyKind::Any
                        )
                        | notify::EventKind::Access(notify::event::AccessKind::Close(
                            notify::event::AccessMode::Write
                        ))
                );
                for path in &event.paths {
                    if writes && !written.contains(&path.as_path()) {
                        written.push(path);
                    }
                    // New contents for a file already listed change no listing,
                    // and a re-read costs a `git` each time. A log being
                    // written would otherwise cost four a second.
                    let listed = is_rewrite(&event.kind)
                        && path.file_name() != Some(std::ffi::OsStr::new(".gitignore"))
                        // FSEvents can report a removal as a rewrite.
                        && path.is_file()
                        && session.with_tree(|tree| tree.id_for_path(path).is_some());
                    if listed {
                        continue;
                    }
                    let dir = if path.is_dir() {
                        path.as_path()
                    } else {
                        path.parent().unwrap_or(path)
                    };
                    if !dirs.contains(&dir) {
                        dirs.push(dir);
                    }
                    // A rule file rewrites what git says about everything below
                    // it while changing no listing at all, so the ordinary
                    // refresh would find nothing to redraw.
                    if path.file_name() == Some(std::ffi::OsStr::new(".gitignore"))
                        && !ignore_files.contains(&dir)
                    {
                        ignore_files.push(dir);
                    }
                }
            }
            for dir in dirs {
                session.apply(Command::RefreshPath {
                    path: dir.to_path_buf(),
                });
            }
            for dir in ignore_files {
                session.apply(Command::RefreshSubtree {
                    path: dir.to_path_buf(),
                });
            }
            // After the refreshes, so a file that is gone has already been
            // closed rather than re-read.
            session.with_tree(|tree| written.iter().for_each(|path| tree.edit(path)));
        }
    });
}

/// Brings the watched set in line with the drawn set, returning the new set.
fn sync_watches(
    session: &Session,
    debouncer: &Mutex<Debouncer>,
    watched: HashSet<Arc<Path>>,
) -> HashSet<Arc<Path>> {
    let wanted: HashSet<Arc<Path>> = session
        .with_tree(|tree| tree.live_dirs())
        .into_iter()
        .collect();

    let mut added = Vec::new();
    {
        let mut debouncer = debouncer.lock().unwrap();
        for dir in wanted.difference(&watched) {
            // A directory can vanish between the snapshot and here; its
            // parent's refresh will drop it from the tree anyway.
            if debouncer.watch(dir, RecursiveMode::NonRecursive).is_ok() {
                added.push(dir.clone());
            }
        }
        for dir in watched.difference(&wanted) {
            let _ = debouncer.unwatch(dir);
        }
    }

    // A directory is drawn before it is watched, and on macOS registering a
    // watch restarts the FSEvents stream. Anything that happened in between
    // would be missed for good, so re-read what was just picked up.
    for dir in added {
        session.apply(Command::RefreshPath {
            path: dir.to_path_buf(),
        });
    }
    wanted
}

/// Keeps the watched set equal to the drawn set, re-syncing whenever the tree
/// changes shape.
///
/// The first sync runs on the caller's thread, before this returns: a watch
/// registered a moment later would silently miss everything that happened in
/// between, and at startup that is exactly when things happen.
fn spawn_watch_sync(session: Arc<Session>, debouncer: Arc<Mutex<Debouncer>>) {
    let mut changed = session.subscribe();
    let mut watched = sync_watches(&session, &debouncer, HashSet::new());
    let mut synced_shape = session.with_tree(|tree| tree.shape);

    std::thread::spawn(move || loop {
        match changed.blocking_recv() {
            Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        }

        // The watched set can only differ when the tree reshaped. Cursor moves
        // bump the revision too, and on a large tree there are a lot of them.
        let shape = session.with_tree(|tree| tree.shape);
        if shape == synced_shape {
            continue;
        }
        synced_shape = shape;
        watched = sync_watches(&session, &debouncer, watched);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, AccessMode, CreateKind, DataChange, ModifyKind, RenameMode};
    use notify::EventKind;

    #[test]
    fn looking_is_not_a_change() {
        for access in [
            AccessKind::Any,
            AccessKind::Read,
            AccessKind::Open(AccessMode::Any),
            AccessKind::Close(AccessMode::Read),
        ] {
            assert!(is_read(&EventKind::Access(access)), "{access:?}");
        }
        for kind in [
            EventKind::Any,
            EventKind::Access(AccessKind::Close(AccessMode::Write)),
            EventKind::Create(CreateKind::File),
            EventKind::Modify(ModifyKind::Data(DataChange::Any)),
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
        ] {
            assert!(!is_read(&kind), "{kind:?}");
        }
    }

    /// FSEvents merges what happened to a path into one event, and a file
    /// created and removed in quick succession can come out as a rewrite.
    #[test]
    fn a_rewrite_of_a_file_that_is_gone_still_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("gone.txt"), "x").unwrap();
        let session = Session::new(dir.path(), crate::ScanOptions::default()).unwrap();
        let gone = session.root().join("gone.txt");
        let listed = || session.with_tree(|tree| tree.id_for_path(&gone).is_some());
        assert!(listed());
        std::fs::remove_file(&gone).unwrap();

        let (tx, rx) = std::sync::mpsc::channel();
        spawn_event_pump(session.clone(), rx);
        let event = notify::Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)))
            .add_path(gone.clone());
        tx.send(Ok(vec![notify_debouncer_full::DebouncedEvent::new(
            event,
            std::time::Instant::now(),
        )]))
        .unwrap();

        for _ in 0..100 {
            if !listed() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the removed file is still listed");
    }
}
