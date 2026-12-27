//! The terminal view.

pub mod hit;
mod picture;
pub mod render;
pub mod viewer;

use std::io::{self, Stdout};
use std::path::Path;
use std::sync::Arc;

use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use futures_util::StreamExt;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Position, Rect};
use ratatui::Terminal;

use crate::highlight::Run;
use crate::preview::{Preview, PreviewOptions};
use crate::state::{Command, Session, Snapshot};
use hit::Hit;
use render::{Theme, View};
use viewer::Viewer;

#[derive(Debug, Clone)]
pub struct TuiOptions {
    pub mouse: bool,
    /// Single-clicking a directory name toggles it, the way VS Code's explorer
    /// behaves. With this off, only the twistie toggles.
    pub click_toggles_dirs: bool,
    /// Shown on the right of the status bar; the web view puts its URL here.
    pub status_note: Option<String>,
    /// `None` leaves the terminal with no file pane at all, which is what
    /// `--no-preview` means here.
    pub preview: Option<PreviewOptions>,
    /// Color file contents by asking `bat`, when there is one.
    pub highlight: bool,
}

impl Default for TuiOptions {
    fn default() -> Self {
        Self {
            mouse: true,
            click_toggles_dirs: true,
            status_note: None,
            preview: Some(PreviewOptions::default()),
            highlight: true,
        }
    }
}

struct Terminals {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl Terminals {
    fn enter(mouse: bool) -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen)?;
        // Without this a paste arrives as ordinary keystrokes, so pasted text
        // runs whatever it happens to spell — `2` and `E` expand, `q` quits.
        execute!(stdout, EnableBracketedPaste)?;
        if mouse {
            execute!(stdout, EnableMouseCapture)?;
        }
        Ok(Self {
            terminal: Terminal::new(CrosstermBackend::new(stdout))?,
        })
    }
}

impl Drop for Terminals {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        // Unconditionally: `m` can turn capture on in a run that started with
        // `--no-mouse`, and a terminal left capturing has no selection of its
        // own until something resets it. Sending this when it was never on
        // costs nothing.
        let _ = execute!(stdout, DisableMouseCapture);
        let _ = execute!(stdout, DisableBracketedPaste, LeaveAlternateScreen);
        let _ = self.terminal.show_cursor();
    }
}

pub async fn run(session: Arc<Session>, opts: TuiOptions) -> anyhow::Result<()> {
    // Without this, a panic leaves the user staring at a raw-mode terminal.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(
            io::stdout(),
            DisableMouseCapture,
            DisableBracketedPaste,
            LeaveAlternateScreen
        );
        default_hook(info);
    }));

    let mut term = Terminals::enter(opts.mouse)?;
    let result = event_loop(&mut term.terminal, session, &opts).await;
    drop(term);
    result
}

async fn event_loop(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    session: Arc<Session>,
    opts: &TuiOptions,
) -> anyhow::Result<()> {
    let mut events = EventStream::new();
    let mut changed = session.subscribe();
    // Reading a file is blocking, so the pane is filled by a message rather
    // than by the draw: the loop keeps redrawing while the read is in flight.
    let (reads, mut read) = tokio::sync::mpsc::channel::<Read>(4);
    let (drawings, mut drawing) = tokio::sync::mpsc::channel::<Drawing>(4);
    let mut app = App::new(session, opts, reads, drawings);

    loop {
        let snapshot = app.session.snapshot();
        app.follow(&snapshot);
        let size = terminal.size()?;
        let layout = app.arrange(Rect::new(0, 0, size.width, size.height), &snapshot);
        app.draw(terminal, &snapshot, &layout)?;

        tokio::select! {
            event = events.next() => {
                let Some(event) = event else { return Ok(()) };
                match app.interpret(event?, &snapshot, &layout) {
                    Action::Quit => return Ok(()),
                    action => app.perform(action, &snapshot, &layout).await?,
                }
            }
            // A revision bump from the browser or the file watcher; redraw.
            res = changed.recv() => {
                if let Err(tokio::sync::broadcast::error::RecvError::Closed) = res {
                    return Ok(());
                }
            }
            Some(done) = read.recv() => app.finish_read(done),
            Some(done) = drawing.recv() => app.finish_drawing(done),
        }
    }
}

/// What the terminal view keeps from one frame to the next.
struct App<'a> {
    session: Arc<Session>,
    opts: &'a TuiOptions,
    theme: Theme,
    offset: usize,
    /// What the offset was last pulled to. The cursor is brought into view when
    /// it *moves*, not on every frame — otherwise the wheel scrolls the tree
    /// and the next draw yanks it straight back to the cursor.
    revealed: Option<usize>,
    viewer: Option<Viewer>,
    /// Whether git ignores the open file.
    ignored: bool,
    focus: Focus,
    /// Where the divider was dragged to, and — while a drag is under way — how
    /// far the grab was from the edge, so the panes do not jump on the press.
    split: Option<u16>,
    grab: Option<u16>,
    /// Where a drag across a picture last was, while one is under way.
    pan: Option<(u16, u16)>,
    drawn: std::time::Instant,
    display: Display,
    reads: tokio::sync::mpsc::Sender<Read>,
    drawings: tokio::sync::mpsc::Sender<Drawing>,
}

/// Where one frame puts everything.
struct Layout {
    area: Rect,
    panes: render::Panes,
    targets: Panes,
    picture: Rect,
    status: ratatui::text::Line<'static>,
}

impl<'a> App<'a> {
    fn new(
        session: Arc<Session>,
        opts: &'a TuiOptions,
        reads: tokio::sync::mpsc::Sender<Read>,
        drawings: tokio::sync::mpsc::Sender<Drawing>,
    ) -> Self {
        Self {
            session,
            opts,
            theme: Theme::default(),
            offset: 0,
            revealed: None,
            viewer: None,
            ignored: false,
            focus: Focus::Tree,
            split: None,
            grab: None,
            pan: None,
            drawn: std::time::Instant::now(),
            display: Display::new(opts.mouse),
            reads,
            drawings,
        }
    }

    /// `viewing` lives in the session, so the browser opening a file opens it
    /// here too. Only a change of path or an edit starts a read — or moves the
    /// focus, so that a deliberate Tab back to the tree survives a redraw.
    fn follow(&mut self, snapshot: &Snapshot) {
        let open = self.session.open_file();
        self.ignored = open.as_ref().is_some_and(|file| file.ignored);
        match (open.map(|file| file.path), &mut self.viewer) {
            (Some(path), Some(showing)) if showing.path == path => {
                // The old contents stay up until the new ones arrive.
                if showing.edited != snapshot.edited {
                    showing.edited = snapshot.edited;
                    spawn_read(path, snapshot.edited, self.opts, self.reads.clone());
                }
            }
            (Some(path), _) if self.opts.preview.is_some() => {
                self.viewer = Some(Viewer::loading(path.clone(), snapshot.edited));
                spawn_read(path, snapshot.edited, self.opts, self.reads.clone());
            }
            (None, Some(_)) => {
                self.viewer = None;
                self.focus = Focus::Tree;
            }
            _ => {}
        }
    }

    fn arrange(&mut self, area: Rect, snapshot: &Snapshot) -> Layout {
        let panes = render::panes(
            area,
            self.viewer.is_some(),
            self.split,
            self.display.folded,
            self.focus == Focus::Viewer,
        );
        let beside = panes.tree.is_some();
        let shown = panes.viewer.zip(self.viewer.as_ref());
        let mut targets = Panes {
            rows: panes.tree.map(render::inner).unwrap_or_default(),
            file: panes.viewer.map(render::inner).unwrap_or_default(),
            modes: ModeZones::default(),
            divider: panes.divider(),
            fold: panes
                .viewer
                .map(|area| viewer::fold_zone(area, beside))
                .unwrap_or_default(),
            zoom: shown.and_then(|(area, file)| viewer::zoom_zones(area, beside, file)),
            scrollers: shown.and_then(|(area, file)| viewer::scroll_zones(area, beside, file)),
            single: !render::fits_both(area.width),
        };
        let picture = panes
            .viewer
            .map(|area| viewer::body(area, beside))
            .unwrap_or_default();

        // Off screen, either pane has no size to be measured against: the tree
        // would come back scrolled, and a file wrapped to nothing.
        if beside {
            let moved = snapshot.selected != self.revealed;
            self.revealed = snapshot.selected;
            self.offset = clamp_offset(
                self.offset,
                snapshot.selected.filter(|_| moved),
                targets.rows.height as usize,
                snapshot.rows.len(),
            );
        }
        if let (Some(showing), Some(_)) = (&mut self.viewer, panes.viewer) {
            let width = viewer::text_width(showing, picture.width, self.display.numbers);
            showing.wrap_to(
                self.display.wrap.then_some(width),
                self.display.marks,
                &self.theme,
            );
            showing.scroll_to(snapshot.view_line, targets.file.height as usize);
            if let Some(fit) = showing.refit(picture) {
                spawn_drawing(showing.path.clone(), fit, self.drawings.clone());
            }
        }

        let (status, modes) = status_line(
            self.opts,
            &self.theme,
            self.viewer.as_ref(),
            self.focus,
            &self.display,
            snapshot.show_hidden,
            &panes,
        );
        targets.modes = modes;
        Layout {
            area,
            panes,
            targets,
            picture,
            status,
        }
    }

    /// A frame of a zoomed picture is tens of kilobytes of color, and a drag is
    /// dozens of events a second: drawing each one buries the next click behind
    /// megabytes the terminal has yet to show. Input that is already waiting is
    /// handled first, and only the last state of it drawn.
    ///
    /// `poll` rather than polling the stream early: `EventStream` keeps the
    /// first waker it is polled with, and a throwaway one loses the wakeup. It
    /// only looks, and says no while the stream's own thread is waiting.
    fn draw(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<Stdout>>,
        snapshot: &Snapshot,
        layout: &Layout,
    ) -> io::Result<()> {
        let behind = self.drawn.elapsed() < FRAME_DEBT
            && crossterm::event::poll(std::time::Duration::ZERO).unwrap_or(false);
        if behind {
            return Ok(());
        }
        self.drawn = std::time::Instant::now();
        let view = View {
            snapshot,
            offset: self.offset,
            theme: &self.theme,
            status: layout.status.clone(),
            viewer: self.viewer.as_ref(),
            ignored: self.ignored,
            split: self.split,
            folded: self.display.folded,
            numbers: self.display.numbers,
            marks: self.display.marks,
            wrap: self.display.wrap,
            reading: self.focus == Focus::Viewer,
        };
        terminal.draw(|frame| render::draw(frame, &view))?;
        Ok(())
    }

    fn interpret(&mut self, event: Event, snapshot: &Snapshot, layout: &Layout) -> Action {
        match event {
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                handle_key(key, snapshot, self.focus, self.viewer.is_some())
            }
            Event::Mouse(mouse) => {
                if let MouseEventKind::Down(_) = mouse.kind {
                    self.press(mouse, layout);
                }
                let held = if self.grab.is_some() {
                    Held::Divider
                } else if self.pan.is_some() {
                    Held::Picture
                } else {
                    Held::Nothing
                };
                handle_mouse(
                    mouse,
                    snapshot,
                    layout.targets,
                    self.offset,
                    self.opts,
                    held,
                )
            }
            _ => Action::Nothing,
        }
    }

    /// Which pane the pointer is over decides where the keyboard goes next, the
    /// way clicking a pane does everywhere else.
    fn press(&mut self, mouse: MouseEvent, layout: &Layout) {
        let Panes { rows, file, .. } = layout.targets;
        if let Some(pane) = pane_at(rows, file, mouse.column, mouse.row) {
            self.focus = pane;
        }
        let at = Position::new(mouse.column, mouse.row);
        if self.picture().is_some() && layout.picture.contains(at) {
            self.pan = Some((mouse.column, mouse.row));
        }
    }

    async fn perform(
        &mut self,
        action: Action,
        snapshot: &Snapshot,
        layout: &Layout,
    ) -> io::Result<()> {
        match action {
            Action::Quit | Action::Nothing => {}
            Action::Scroll(by) => {
                let max = snapshot.rows.len().saturating_sub(1) as i64;
                self.offset = (self.offset as i64 + by as i64).clamp(0, max) as usize;
            }
            Action::ScrollFile(motion) => self.scroll_file(motion, layout),
            Action::MoveCursor(motion) => {
                let (row, rows) = (snapshot.selected.unwrap_or(0), snapshot.rows.len());
                let page = layout.targets.rows.height as usize;
                let row = motion.wanted(row, rows.saturating_sub(1), page);
                self.command(Command::SelectRow { row }).await;
            }
            Action::Focus(pane) => self.focus_on(pane),
            Action::GrabDivider(column) => {
                let tree = layout.panes.tree.map(|pane| pane.width).unwrap_or_default();
                self.grab = Some(tree.saturating_sub(column));
            }
            Action::Split(column) => {
                // Clamped as it is stored rather than only as it is drawn: a
                // width kept past the limit would have to be dragged back
                // through the slack before anything moved.
                let wanted = column.saturating_add(self.grab.unwrap_or(0));
                self.split = Some(wanted.clamp(
                    render::TREE_MIN_WIDTH,
                    layout.area.width.saturating_sub(render::VIEWER_MIN_WIDTH),
                ));
            }
            Action::Release => {
                self.grab = None;
                self.pan = None;
            }
            // The key works from the tree too, where a single pane leaves the
            // picture no size to zoom in.
            Action::Zoom(_) if layout.panes.viewer.is_none() => {}
            Action::Zoom(step) => {
                if let Some(picture) = self.picture() {
                    picture.zoom(step, layout.picture);
                }
            }
            Action::Pan(right, down) => {
                if let Some(picture) = self.picture() {
                    picture.pan(right, down, layout.picture);
                }
            }
            // Dragging moves the picture with the pointer, so the view goes the
            // other way.
            Action::PanTo(column, row) => {
                if let (Some((from_column, from_row)), Some(picture)) = (self.pan, self.picture()) {
                    picture.pan(
                        from_column as i64 - column as i64,
                        from_row as i64 - row as i64,
                        layout.picture,
                    );
                    self.pan = Some((column, row));
                }
            }
            // With one pane there is nothing to fold beside it: the same
            // control goes to the other one.
            Action::Fold if layout.targets.single => self.focus_on(match self.focus {
                Focus::Tree => Focus::Viewer,
                Focus::Viewer => Focus::Tree,
            }),
            Action::Fold => {
                self.display.folded = !self.display.folded;
                // Nothing to move the keyboard to while it is away.
                if self.display.folded {
                    self.focus_on(Focus::Viewer);
                }
            }
            Action::LineNumbers => self.display.numbers = !self.display.numbers,
            Action::Marks => self.display.marks = !self.display.marks,
            Action::Wrap => self.display.wrap = !self.display.wrap,
            Action::Mouse => {
                self.display.mouse = !self.display.mouse;
                capture_mouse(self.display.mouse)?;
            }
            // One key for the whole arrangement, since wanting to copy
            // something is one thought rather than three.
            Action::Copy => {
                if self.display.copy_mode() {
                    self.focus_on(Focus::Viewer);
                }
                capture_mouse(self.display.mouse)?;
            }
            Action::Run(command) => self.command(command).await,
        }
        Ok(())
    }

    async fn command(&mut self, command: Command) {
        // Reading a directory is blocking and unbounded — a hung network mount
        // can hold it for a minute — so it must not run on a runtime worker.
        if command.may_block() {
            let session = self.session.clone();
            let _ = tokio::task::spawn_blocking(move || session.apply(command)).await;
            return;
        }
        // Enter and `→` are a deliberate "open this", so the keyboard goes with
        // it. The cursor merely landing on a file shows it without taking the
        // keyboard away.
        let deliberate = matches!(command, Command::View { path: Some(_) });
        self.session.apply(command);
        if deliberate {
            self.focus = Focus::Viewer;
        }
    }

    fn picture(&mut self) -> Option<&mut viewer::Picture> {
        self.viewer.as_mut().and_then(Viewer::picture_mut)
    }

    /// Going to the file says it is what is being worked on, which puts the
    /// cursor back on it when it had been left on a directory.
    fn focus_on(&mut self, pane: Focus) {
        self.focus = pane;
        if pane == Focus::Viewer {
            self.use_file();
        }
    }

    fn use_file(&self) {
        if let Some(showing) = &self.viewer {
            self.session.apply(Command::View {
                path: Some(showing.path.to_path_buf()),
            });
        }
    }

    fn scroll_file(&mut self, motion: Motion, layout: &Layout) {
        // A picture scrolls on its own: its rows are not the lines the browser
        // shares a position in.
        if let Some(picture) = self.picture() {
            let (top, rows) = picture.rows(layout.picture);
            let to = motion.applied_to(top, rows, layout.picture.height as usize);
            picture.pan(0, to as i64 - top as i64, layout.picture);
            self.use_file();
        } else if let Some(showing) = &mut self.viewer {
            let page = layout.targets.file.height as usize;
            // Wrapped, it moves by screen rows and tells the session only when
            // that crosses into another line.
            let line = match showing.wrapped() {
                Some((at, total)) => showing.scroll_rows(motion.applied_to(at, total, page)),
                None => motion.to_share(showing.offset, showing.line_count(), page),
            };
            if let Some(line) = line {
                self.session.apply(Command::ScrollView { line });
            }
        }
    }

    /// A slow read of something the cursor has since left is dropped on the
    /// floor rather than drawn.
    fn finish_read(&mut self, done: Read) {
        if let Some(showing) = &mut self.viewer {
            if showing.path == done.path && showing.edited == done.edited {
                showing.fill(done.preview, done.runs);
            }
        }
    }

    fn finish_drawing(&mut self, done: Drawing) {
        if let Some(showing) = &mut self.viewer {
            if showing.path == done.path {
                showing.show(done.fit, done.pixels, done.drawn);
            }
        }
    }
}

/// How long waiting input may hold a frame back. Past this it is drawn anyway,
/// so a steady stream of events still shows something moving.
const FRAME_DEBT: std::time::Duration = std::time::Duration::from_millis(50);

/// One file, read off the runtime and colored on the way.
struct Read {
    path: Arc<Path>,
    edited: u64,
    preview: Preview,
    runs: Vec<Run>,
}

fn spawn_read(
    path: Arc<Path>,
    edited: u64,
    opts: &TuiOptions,
    done: tokio::sync::mpsc::Sender<Read>,
) {
    let Some(limits) = opts.preview else { return };
    let highlight = opts.highlight;

    tokio::task::spawn_blocking(move || {
        let preview = crate::preview::read(&path, &limits, None);
        // `bat` is another process and a megabyte of Rust keeps it busy for
        // the best part of a second, which is the other reason this is not on
        // a runtime worker.
        let runs = match (&preview, highlight) {
            (Preview::Ok { content, .. }, true) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                crate::highlight::paint(&name, content).unwrap_or_default()
            }
            _ => Vec::new(),
        };
        let _ = done.blocking_send(Read {
            path,
            edited,
            preview,
            runs,
        });
    });
}

struct Drawing {
    path: Arc<Path>,
    fit: (u16, u16),
    pixels: Option<(u32, u32)>,
    drawn: Option<(String, Vec<Run>)>,
}

/// Every resize asks again, and a drag of the divider is many resizes; what
/// comes back for a size already left is dropped by `Viewer::show`.
fn spawn_drawing(path: Arc<Path>, fit: (u16, u16), done: tokio::sync::mpsc::Sender<Drawing>) {
    tokio::task::spawn_blocking(move || {
        let drawn = picture::draw(&path, fit.0, fit.1);
        let pixels = picture::dimensions(&path);
        let _ = done.blocking_send(Drawing {
            path,
            fit,
            pixels,
            drawn,
        });
    });
}

/// Which pane has the keyboard. The tree's cursor and the file's scroll are
/// two different positions, and `↑↓` has to mean one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Tree,
    Viewer,
}

/// The inner rects of the two panes, i.e. where their contents are drawn, and
/// the columns the divider between them occupies.
#[derive(Debug, Clone, Copy, Default)]
struct Panes {
    rows: Rect,
    file: Rect,
    modes: ModeZones,
    divider: Option<(u16, u16)>,
    /// The file header's fold control, which is a click target like any
    /// button — the `b` key is the same thing without a mouse.
    fold: Rect,
    /// A picture's zoom buttons, as `viewer::zoom_zones` lays them out.
    zoom: Option<[Rect; 4]>,
    /// Top, page up, page down and bottom, as `viewer::scroll_zones` lays
    /// them out.
    scrollers: Option<[Rect; 4]>,
    /// The terminal is too narrow for both panes.
    single: bool,
}

/// What a press that has not come back up yet took hold of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Nothing,
    Divider,
    Picture,
}

impl Panes {
    fn on_divider(&self, column: u16) -> bool {
        matches!(self.divider, Some((left, right)) if column == left || column == right)
    }
}

/// The pane a point is in, if any. An empty rect contains nothing, which is
/// what a missing pane is.
fn pane_at(rows: Rect, file: Rect, column: u16, row: u16) -> Option<Focus> {
    let at = Position::new(column, row);
    if file.contains(at) {
        Some(Focus::Viewer)
    } else if rows.contains(at) {
        Some(Focus::Tree)
    } else {
        None
    }
}

/// The footer. Every mode indicator says what the state *is*, not what the key
/// would do: the glyph or the word is the answer, and dim means off.
fn status_line(
    opts: &TuiOptions,
    theme: &Theme,
    viewer: Option<&Viewer>,
    focus: Focus,
    display: &Display,
    dotfiles: bool,
    panes: &render::Panes,
) -> (ratatui::text::Line<'static>, ModeZones) {
    use ratatui::text::Span;

    let footer = panes.footer;
    let tree_shown = panes.tree.is_some();
    let mut zones = ModeZones::default();
    let mut spans = vec![Span::styled(" ", theme.status)];
    // The URL and whatever is open go first: a narrow terminal truncates the
    // tail, and the indicators are a smaller loss than knowing what is open.
    if let Some(note) = &opts.status_note {
        spans.push(Span::styled(format!("{note} · "), theme.status));
    }

    // Nothing has been opened yet. The indicators about a file are left out;
    // the rest behave exactly as they do with one, rather than this being a
    // second footer that drifts from the first.
    let has_file = viewer.is_some();

    // The key, what the state currently is, and whether that state is one
    // doing something — lit says "this is in effect right now", so the whole
    // footer can be read at a glance rather than word by word.
    let lit = |on| if on { theme.status_on } else { theme.status };
    // Measured as they are written, because an indicator is also a button and
    // the two must not disagree about where it is. Widths are display columns,
    // not characters: a CJK path in the note ahead of them is twice as wide as
    // it is long.
    let mut x = footer.x + spans.iter().map(|s| s.width() as u16).sum::<u16>();
    // Ordered by what each thing acts on, widest first: the program itself,
    // then the cursor, then the tree, then the file. Not by how often they are
    // used, and not by what looks balanced.
    let mut items: Vec<(String, bool, Option<&mut Rect>)> = vec![
        ("m mouse".into(), display.mouse, Some(&mut zones.mouse)),
        ("q quit".into(), false, None),
        (
            match focus {
                // What `↑↓` does is the whole difference between the panes, so
                // it is said either way.
                Focus::Viewer => "↑↓ scroll",
                // `→` on a file is the deliberate open, and a deliberate open
                // is what hands the keyboard over.
                Focus::Tree => "↑↓ move · → file",
            }
            .into(),
            false,
            None,
        ),
        (
            match focus {
                Focus::Viewer => "← tree",
                Focus::Tree => "← up",
            }
            .into(),
            false,
            None,
        ),
        // The tree's own switch, next to the tree's own key.
        (". dotfiles".into(), dotfiles, Some(&mut zones.dotfiles)),
    ];
    if has_file {
        items.push(("c copy".into(), display.copying(), Some(&mut zones.copy)));
        items.push(("# Line#".into(), display.numbers, Some(&mut zones.numbers)));
        items.push((", ·→".into(), display.marks, Some(&mut zones.marks)));
        items.push(("w wrap".into(), display.wrap, Some(&mut zones.wrap)));
        // Lit for the same reason `# Line#` is: the tree is on screen. Which
        // makes the copy arrangement three dim indicators and one lit `c`.
        items.push((
            format!("b {}", if tree_shown { "«" } else { "»" }),
            tree_shown,
            Some(&mut zones.fold),
        ));
    }

    for (i, (label, on, zone)) in items.into_iter().enumerate() {
        // Nothing to separate from, at the front.
        let lead = Span::styled(if i == 0 { "" } else { " · " }, theme.status);
        let label = Span::styled(label, lit(on));
        x += lead.width() as u16;
        if let Some(zone) = zone {
            *zone = Rect {
                x,
                y: footer.y,
                width: label.width() as u16,
                height: 1,
            }
            .intersection(footer);
        }
        x += label.width() as u16;
        spans.push(lead);
        spans.push(label);
    }

    (ratatui::text::Line::from(spans), zones)
}

/// Where each indicator was drawn. They are buttons as much as readouts: the
/// keys are for hands already on the keyboard, and a pointer should not have
/// to learn them.
#[derive(Debug, Clone, Copy, Default)]
struct ModeZones {
    fold: Rect,
    numbers: Rect,
    marks: Rect,
    wrap: Rect,
    dotfiles: Rect,
    mouse: Rect,
    copy: Rect,
}

impl ModeZones {
    /// `show_hidden` because the dotfile switch is a command about the tree
    /// rather than a mode of this view, and it is phrased as where to go next.
    fn at(&self, column: u16, row: u16, show_hidden: bool) -> Option<Action> {
        let at = Position::new(column, row);
        for (zone, action) in [
            (self.fold, Action::Fold),
            (self.numbers, Action::LineNumbers),
            (self.marks, Action::Marks),
            (self.wrap, Action::Wrap),
            (self.mouse, Action::Mouse),
            (self.copy, Action::Copy),
            (
                self.dotfiles,
                Action::Run(Command::SetHidden { show: !show_hidden }),
            ),
        ] {
            if zone.contains(at) {
                return Some(action);
            }
        }
        None
    }
}

/// What the footer reports, and what `c` sets in one go.
#[derive(Debug, Clone, Copy)]
/// What the file pane is currently showing of itself, and who has the mouse.
///
/// Together these are what `c` sets in one go, which is why they are one thing
/// rather than four flags and a tuple to stash them in.
struct Display {
    folded: bool,
    numbers: bool,
    marks: bool,
    wrap: bool,
    /// treex has the mouse; the terminal cannot select while it does.
    mouse: bool,
    /// What `c` displaced, and therefore whether `c` is engaged.
    restore: Option<[bool; 4]>,
}

impl Display {
    fn new(mouse: bool) -> Self {
        Self {
            folded: false,
            numbers: true,
            // On by default: a stray `\r` or a tab where spaces were meant is
            // exactly the kind of thing a file viewer should not hide.
            marks: true,
            wrap: true,
            mouse,
            restore: None,
        }
    }

    fn copying(&self) -> bool {
        self.restore.is_some()
    }

    /// Everything out of the way of a selection, or back as it was.
    ///
    /// It remembers rather than toggling blindly, so a reader who had already
    /// folded the tree does not get it back on the way out. Returns whether it
    /// is now engaged, since that is also when the file wants the keyboard.
    fn copy_mode(&mut self) -> bool {
        match self.restore.take() {
            Some([folded, numbers, marks, mouse]) => {
                self.folded = folded;
                self.numbers = numbers;
                self.marks = marks;
                self.mouse = mouse;
                false
            }
            None => {
                self.restore = Some([self.folded, self.numbers, self.marks, self.mouse]);
                self.folded = true;
                self.numbers = false;
                // A `·` for every space would be copied as a `·`, which is the
                // whole thing this is getting out of the way of.
                self.marks = false;
                self.mouse = false;
                true
            }
        }
    }
}

/// Whether treex is holding the mouse or the terminal is. The terminal cannot
/// select while treex has it.
fn capture_mouse(on: bool) -> io::Result<()> {
    let mut out = io::stdout();
    if on {
        execute!(out, EnableMouseCapture)
    } else {
        execute!(out, DisableMouseCapture)
    }
}

fn clamp_offset(offset: usize, selected: Option<usize>, viewport: usize, total: usize) -> usize {
    let viewport = viewport.max(1);
    let max_offset = total.saturating_sub(viewport);
    let mut offset = offset.min(max_offset);
    if let Some(sel) = selected {
        if sel < offset {
            offset = sel;
        } else if sel >= offset + viewport {
            offset = sel + 1 - viewport;
        }
    }
    offset
}

/// What a key or a click means. Returning the intent rather than applying it
/// keeps these functions pure — testable without a `Session`, and leaving the
/// event loop to decide what has to run off the runtime.
#[derive(Debug, Clone, PartialEq)]
enum Action {
    Nothing,
    Quit,
    Run(Command),
    /// Scroll the tree, which moves no cursor and so leaves the open file
    /// alone.
    Scroll(i32),
    ScrollFile(Motion),
    /// Move the cursor by screenfuls of the tree.
    MoveCursor(Motion),
    Focus(Focus),
    /// The pointer took hold of the divider at this column.
    GrabDivider(u16),
    /// Drag it to this column.
    Split(u16),
    /// The button came up, wherever it was.
    Release,
    /// Fold the tree away, or bring it back.
    Fold,
    /// Show or hide the file's line numbers.
    LineNumbers,
    /// Show or hide space, tab and line-ending marks.
    Marks,
    /// Wrap long lines, or cut them off at the edge.
    Wrap,
    /// Take the mouse, or give it back to the terminal.
    Mouse,
    /// All three at once: out of the way for a selection, or back as they were.
    Copy,
    /// Zoom a picture this many steps in or out, or back to fitted at zero.
    Zoom(i32),
    /// Move a zoomed picture by this many columns right and rows down.
    Pan(i64, i64),
    /// A drag across a picture reached this column and row.
    PanTo(u16, u16),
}

/// How far the file pane moves. Pages are in screenfuls, which only the event
/// loop knows the size of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Motion {
    By(i64),
    Page(i64),
    Half(i64),
    Top,
    Bottom,
}

impl Motion {
    /// The line to tell the session about, or `None` when this pane cannot
    /// make the move at all.
    ///
    /// That distinction is the whole of how two views of different heights
    /// share one scroll position: a pane already showing the last line has
    /// nothing to say, so pressing `↓` against the end of a short terminal
    /// does not drag a taller browser back up to meet it.
    fn to_share(self, from: usize, lines: usize, page: usize) -> Option<usize> {
        let line = self.applied_to(from, lines, page);
        (line != from).then_some(line)
    }

    /// The first visible line this motion asks for, clamped to a pane `page`
    /// lines tall showing a file of `lines`.
    fn applied_to(self, from: usize, lines: usize, page: usize) -> usize {
        self.wanted(from, lines.saturating_sub(page.max(1)), page)
    }

    /// From `from`, no further than `last`.
    fn wanted(self, from: usize, last: usize, page: usize) -> usize {
        let last = last as i64;
        let wanted = match self {
            Motion::By(by) => from as i64 + by,
            Motion::Page(pages) => from as i64 + pages * page.max(1) as i64,
            Motion::Half(halves) => from as i64 + halves * (page / 2).max(1) as i64,
            Motion::Top => 0,
            Motion::Bottom => last,
        };
        wanted.clamp(0, last) as usize
    }
}

fn handle_key(key: KeyEvent, snapshot: &Snapshot, focus: Focus, has_file: bool) -> Action {
    // Getting out of the way, so that the terminal's own selection lands on
    // nothing but the file.
    //
    // Held down, a modifier makes a different key entirely: `Ctrl-C` is quit,
    // not copy mode, and matching the character alone swallowed it. Shift is
    // not one of them — `#` is Shift-3 on most layouts, and some terminals say
    // so while others do not.
    const CHORD: KeyModifiers = KeyModifiers::CONTROL
        .union(KeyModifiers::ALT)
        .union(KeyModifiers::SUPER);
    if !key.modifiers.intersects(CHORD) {
        match key.code {
            KeyCode::Char('b') if has_file => return Action::Fold,
            KeyCode::Char('#') if has_file => return Action::LineNumbers,
            // Not `/`: that is search everywhere else, and treex will want it.
            KeyCode::Char(',') if has_file => return Action::Marks,
            KeyCode::Char('w') if has_file => return Action::Wrap,
            KeyCode::Char('m') => return Action::Mouse,
            KeyCode::Char('c') if has_file => return Action::Copy,
            KeyCode::Char('+') | KeyCode::Char('=') if has_file => return Action::Zoom(1),
            KeyCode::Char('-') if has_file => return Action::Zoom(-1),
            KeyCode::Char('0') if has_file => return Action::Zoom(0),
            _ => {}
        }
    }
    if key.code == KeyCode::Tab && has_file {
        return Action::Focus(match focus {
            Focus::Tree => Focus::Viewer,
            Focus::Viewer => Focus::Tree,
        });
    }
    // The file pane claims the keys that move through a file and nothing else,
    // so `.`, `r` and the rest still reach the tree while reading.
    if focus == Focus::Viewer {
        if let Some(action) = file_key(key) {
            return action;
        }
    }
    tree_key(key, snapshot)
}

fn file_key(key: KeyEvent) -> Option<Action> {
    let scroll = |motion| Some(Action::ScrollFile(motion));
    match (key.code, key.modifiers) {
        (KeyCode::Down, _) | (KeyCode::Char('j'), _) => scroll(Motion::By(1)),
        (KeyCode::Up, _) | (KeyCode::Char('k'), _) => scroll(Motion::By(-1)),
        (KeyCode::PageDown, _) => scroll(Motion::Page(1)),
        (KeyCode::Char('d'), KeyModifiers::CONTROL) => scroll(Motion::Half(1)),
        (KeyCode::PageUp, _) => scroll(Motion::Page(-1)),
        (KeyCode::Char('u'), KeyModifiers::CONTROL) => scroll(Motion::Half(-1)),
        (KeyCode::Home, _) | (KeyCode::Char('g'), _) => scroll(Motion::Top),
        (KeyCode::End, _) | (KeyCode::Char('G'), _) => scroll(Motion::Bottom),
        // Back to the tree, not out of the file. Something is always on
        // display now, so there is nothing here to leave — only a keyboard to
        // put back where it came from.
        (KeyCode::Left, KeyModifiers::SHIFT) => Some(Action::Pan(-4, 0)),
        (KeyCode::Right, KeyModifiers::SHIFT) => Some(Action::Pan(4, 0)),
        (KeyCode::Left, _) | (KeyCode::Char('h'), _) => Some(Action::Focus(Focus::Tree)),
        _ => None,
    }
}

fn tree_key(key: KeyEvent, snapshot: &Snapshot) -> Action {
    let current = snapshot.selected.and_then(|i| snapshot.rows.get(i));
    let run = |cmd| Action::Run(cmd);

    match (key.code, key.modifiers) {
        (KeyCode::Char('c'), KeyModifiers::CONTROL)
        | (KeyCode::Char('q'), _)
        | (KeyCode::Esc, _) => Action::Quit,

        (KeyCode::Down, _) | (KeyCode::Char('j'), _) => run(Command::MoveSelection { delta: 1 }),
        (KeyCode::Up, _) | (KeyCode::Char('k'), _) => run(Command::MoveSelection { delta: -1 }),
        (KeyCode::PageDown, _) => Action::MoveCursor(Motion::Page(1)),
        (KeyCode::Char('d'), KeyModifiers::CONTROL) => Action::MoveCursor(Motion::Half(1)),

        (KeyCode::PageUp, _) => Action::MoveCursor(Motion::Page(-1)),
        (KeyCode::Char('u'), KeyModifiers::CONTROL) => Action::MoveCursor(Motion::Half(-1)),

        (KeyCode::Home, _) | (KeyCode::Char('g'), _) => run(Command::SelectRow { row: 0 }),
        (KeyCode::End, _) | (KeyCode::Char('G'), _) => run(Command::SelectRow {
            row: snapshot.rows.len().saturating_sub(1),
        }),

        // W3C tree semantics: right descends, left ascends.
        (KeyCode::Right, _) | (KeyCode::Char('l'), _) => match current {
            Some(row) if row.is_dir() && !row.expanded => run(Command::Expand {
                path: row.path.to_path_buf(),
            }),
            Some(row) if row.is_dir() => run(Command::MoveSelection { delta: 1 }),
            Some(row) => run(Command::View {
                path: Some(row.path.to_path_buf()),
            }),
            None => Action::Nothing,
        },
        (KeyCode::Left, _) | (KeyCode::Char('h'), _) => match current {
            Some(row) if row.is_dir() && row.expanded => run(Command::Collapse {
                path: row.path.to_path_buf(),
            }),
            Some(row) => match row.path.parent() {
                Some(parent) => run(Command::Select {
                    path: parent.to_path_buf(),
                }),
                None => Action::Nothing,
            },
            None => Action::Nothing,
        },
        (KeyCode::Enter, _) | (KeyCode::Char(' '), _) => match current {
            Some(row) if row.is_dir() => run(Command::Toggle {
                path: row.path.to_path_buf(),
            }),
            Some(row) => run(Command::View {
                path: Some(row.path.to_path_buf()),
            }),
            None => Action::Nothing,
        },

        (KeyCode::Char('z'), _) => run(Command::CollapseAll),
        (KeyCode::Char('E'), _) => run(Command::ExpandDepth { depth: 99 }),
        (KeyCode::Char('2'), _) => run(Command::ExpandDepth { depth: 2 }),
        (KeyCode::Char('3'), _) => run(Command::ExpandDepth { depth: 3 }),
        (KeyCode::Char('r'), _) => run(Command::Refresh),
        (KeyCode::Char('.'), _) => run(Command::SetHidden {
            show: !snapshot.show_hidden,
        }),
        _ => Action::Nothing,
    }
}

fn handle_mouse(
    mouse: MouseEvent,
    snapshot: &Snapshot,
    panes: Panes,
    offset: usize,
    opts: &TuiOptions,
    held: Held,
) -> Action {
    let at = || hit::hit(panes.rows, offset, &snapshot.rows, mouse.column, mouse.row);
    let over_file = panes.file.contains(Position::new(mouse.column, mouse.row));

    // The footer's indicators are buttons too, and they belong to no pane.
    if let MouseEventKind::Down(MouseButton::Left) = mouse.kind {
        if let Some(action) = panes
            .modes
            .at(mouse.column, mouse.row, snapshot.show_hidden)
        {
            return action;
        }
    }

    if let (MouseEventKind::Down(MouseButton::Left), Some([minus, fit, plus, _])) =
        (mouse.kind, panes.zoom)
    {
        let at = Position::new(mouse.column, mouse.row);
        for (zone, step) in [(minus, -1), (fit, 0), (plus, 1)] {
            if zone.contains(at) {
                return Action::Zoom(step);
            }
        }
    }

    if let (MouseEventKind::Down(MouseButton::Left), Some(zones)) = (mouse.kind, panes.scrollers) {
        let at = Position::new(mouse.column, mouse.row);
        let motions = [
            Motion::Top,
            Motion::Page(-1),
            Motion::Page(1),
            Motion::Bottom,
        ];
        for (zone, motion) in zones.into_iter().zip(motions) {
            if zone.contains(at) {
                return Action::ScrollFile(motion);
            }
        }
    }

    match mouse.kind {
        // The header's control before the pane it sits in.
        MouseEventKind::Down(MouseButton::Left)
            if panes.fold.contains(Position::new(mouse.column, mouse.row)) =>
        {
            Action::Fold
        }
        // The divider belongs to neither pane, so it is asked about first.
        MouseEventKind::Down(MouseButton::Left) if panes.on_divider(mouse.column) => {
            Action::GrabDivider(mouse.column)
        }
        MouseEventKind::Drag(MouseButton::Left) if held == Held::Divider => {
            Action::Split(mouse.column)
        }
        MouseEventKind::Drag(MouseButton::Left) if held == Held::Picture => {
            Action::PanTo(mouse.column, mouse.row)
        }
        MouseEventKind::Up(_) => Action::Release,
        // The wheel scrolls whatever it is pointing at.
        MouseEventKind::ScrollDown if over_file => Action::ScrollFile(Motion::By(3)),
        MouseEventKind::ScrollUp if over_file => Action::ScrollFile(Motion::By(-3)),
        MouseEventKind::ScrollLeft if over_file => Action::Pan(-3, 0),
        MouseEventKind::ScrollRight if over_file => Action::Pan(3, 0),
        MouseEventKind::ScrollDown => Action::Scroll(3),
        MouseEventKind::ScrollUp => Action::Scroll(-3),
        // Working the pane is what says the file is the subject rather than
        // whatever directory the cursor was left on.
        MouseEventKind::Down(_) if over_file => Action::Focus(Focus::Viewer),

        MouseEventKind::Down(MouseButton::Left) => match at() {
            Hit::Twistie(i) => match snapshot.rows.get(i) {
                Some(row) => Action::Run(Command::Toggle {
                    path: row.path.to_path_buf(),
                }),
                None => Action::Nothing,
            },
            Hit::Name(i) => match snapshot.rows.get(i) {
                Some(row) if row.is_dir() && opts.click_toggles_dirs => {
                    Action::Run(Command::Toggle {
                        path: row.path.to_path_buf(),
                    })
                }
                // Selecting would leave a single pane on the tree, and a
                // pointer has no second gesture to go in with.
                Some(row) if panes.single && !row.is_dir() => Action::Run(Command::View {
                    path: Some(row.path.to_path_buf()),
                }),
                // One click is all it takes: selecting a file is what shows
                // it, so there is no second gesture left to invent.
                Some(row) => Action::Run(Command::Select {
                    path: row.path.to_path_buf(),
                }),
                None => Action::Nothing,
            },
            Hit::Nothing => Action::Nothing,
        },
        _ => Action::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use crate::state::Snapshot;
    use crate::tree::{Kind, Row};

    fn row(name: &str, is_dir: bool, expanded: bool) -> Row {
        Row {
            id: 0,
            depth: 1,
            name: name.into(),
            path: std::sync::Arc::from(PathBuf::from("/root").join(name)),
            kind: if is_dir { Kind::Dir } else { Kind::File },
            symlink: false,
            expanded,
            ignored: false,
            size: 0,
            last: false,
            omitted: 0,
        }
    }

    fn snapshot(rows: Vec<Row>, selected: usize, viewing: Option<usize>) -> Snapshot {
        Snapshot {
            revision: 1,
            shape: 1,
            root: PathBuf::from("/root"),
            rows,
            selected: Some(selected),
            viewing,
            show_hidden: true,
            view_line: 0,
            edited: 0,
        }
    }

    /// A keypress with the tree focused, which is where every existing key
    /// rule applies.
    fn press(code: KeyCode, snap: &Snapshot) -> Action {
        handle_key(
            KeyEvent::new(code, KeyModifiers::NONE),
            snap,
            Focus::Tree,
            false,
        )
    }

    /// The same press with a file open and the file pane focused.
    fn press_in_file(code: KeyCode, snap: &Snapshot) -> Action {
        handle_key(
            KeyEvent::new(code, KeyModifiers::NONE),
            snap,
            Focus::Viewer,
            true,
        )
    }

    #[test]
    fn terminal_no_waiting() {
        let snap = snapshot(vec![row("dir", true, false)], 0, None);
        for (code, waits) in [
            (KeyCode::Up, false),
            (KeyCode::Down, false),
            (KeyCode::Home, false),
            (KeyCode::End, false),
            (KeyCode::Char('2'), true),
            (KeyCode::Char('3'), true),
            (KeyCode::Char('E'), true),
            (KeyCode::Char('r'), true),
            (KeyCode::Char('.'), true),
        ] {
            match press(code, &snap) {
                Action::Run(command) => assert_eq!(command.may_block(), waits, "{code:?}"),
                other => panic!("{code:?} did nothing: {other:?}"),
            }
        }
    }

    /// The chord is a different key from the character in it. `c` is copy
    /// mode, `Ctrl-C` is the way out — and matching the character alone took
    /// the way out away.
    #[test]
    fn a_modifier_makes_it_a_different_key() {
        let snap = snapshot(vec![row("a.txt", false, false)], 0, Some(0));
        let chord = |c| {
            handle_key(
                KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL),
                &snap,
                Focus::Tree,
                true,
            )
        };
        assert_eq!(chord('c'), Action::Quit, "Ctrl-C must still leave");
        assert_eq!(chord('b'), Action::Nothing, "Ctrl-B is not the fold key");
        assert_eq!(chord('m'), Action::Nothing);

        // Shift is not a chord: `#` is Shift-3 wherever it is not its own key.
        assert_eq!(
            handle_key(
                KeyEvent::new(KeyCode::Char('#'), KeyModifiers::SHIFT),
                &snap,
                Focus::Tree,
                true,
            ),
            Action::LineNumbers
        );
    }

    fn click(column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn pressing_inside_the_file_pane_makes_it_the_subject() {
        let snap = snapshot(vec![row("a.txt", false, false)], 0, Some(0));
        let action = handle_mouse(
            click(25, 2),
            &snap,
            Panes {
                rows: Rect::new(0, 0, 20, 10),
                file: Rect::new(20, 0, 20, 10),
                modes: ModeZones::default(),
                divider: None,
                fold: Rect::default(),
                zoom: None,
                scrollers: None,
                single: false,
            },
            0,
            &TuiOptions::default(),
            Held::Nothing,
        );
        assert_eq!(
            action,
            Action::Focus(Focus::Viewer),
            "which also puts the cursor back on the file being read"
        );
    }

    #[test]
    fn terminal_follow_cursor() {
        for row in crate::spec::table("terminal.follow-cursor") {
            let (from, cursor) = (row.number("first row"), row.maybe("cursor"));
            let first = clamp_offset(from, cursor, row.number("height"), row.number("rows"));
            assert_eq!(
                first,
                row.number::<usize>("=> first row"),
                "{from} {cursor:?}"
            );
        }
    }

    #[test]
    fn terminal_cursor_visible() {
        crate::spec::random(5000, |random| {
            let (rows, height) = (1 + random.up_to(60), 1 + random.up_to(30));
            let cursor = random.up_to(rows - 1);
            let first = clamp_offset(random.up_to(80), Some(cursor), height, rows);
            assert!(first <= cursor && cursor < first + height);
        });
    }

    fn motion(name: &str) -> Motion {
        let by = |rest: &str| rest.parse().unwrap();
        match name.split_once(' ') {
            Some((lines, "line")) => Motion::By(by(lines)),
            Some((pages, "page")) => Motion::Page(by(pages)),
            Some((halves, "half")) => Motion::Half(by(halves)),
            _ if name == "top" => Motion::Top,
            _ if name == "end" => Motion::Bottom,
            _ => panic!("no such move: {name}"),
        }
    }

    #[test]
    fn terminal_scroll() {
        for row in crate::spec::table("terminal.scroll") {
            let (from, name) = (row.number("from"), row.get("move"));
            let line = motion(name).to_share(from, row.number("lines"), row.number("height"));
            assert_eq!(line, row.maybe("=> line"), "{name} from {from}");
        }
    }

    #[test]
    fn terminal_scroll_range() {
        crate::spec::random(5000, |random| {
            let (lines, height) = (random.up_to(60), random.up_to(30));
            let by = random.up_to(200) as i64 - 100;
            let motions = [
                Motion::By(by),
                Motion::Page(by),
                Motion::Half(by),
                Motion::Top,
                Motion::Bottom,
            ];
            let line = random
                .pick(&motions)
                .applied_to(random.up_to(80), lines, height);
            assert!(
                line <= lines.saturating_sub(height),
                "{line} of {lines} in {height}"
            );
        });
    }

    #[test]
    fn the_file_pane_scrolls_without_moving_the_tree_cursor() {
        let snap = snapshot(vec![row("a.txt", false, false)], 0, Some(0));

        // Moving the cursor is what closes a file, so while the file has the
        // keyboard these must not be cursor commands.
        for (code, want) in [
            (KeyCode::Down, Action::ScrollFile(Motion::By(1))),
            (KeyCode::Up, Action::ScrollFile(Motion::By(-1))),
            (KeyCode::Char('j'), Action::ScrollFile(Motion::By(1))),
            (KeyCode::Char('k'), Action::ScrollFile(Motion::By(-1))),
            (KeyCode::PageDown, Action::ScrollFile(Motion::Page(1))),
            (KeyCode::Home, Action::ScrollFile(Motion::Top)),
            (KeyCode::End, Action::ScrollFile(Motion::Bottom)),
            (KeyCode::Char('G'), Action::ScrollFile(Motion::Bottom)),
        ] {
            assert_eq!(press_in_file(code, &snap), want, "{code:?}");
        }
    }

    #[test]
    fn the_same_keys_still_move_the_cursor_when_the_tree_has_the_keyboard() {
        let snap = snapshot(vec![row("a.txt", false, false)], 0, Some(0));
        assert_eq!(
            press(KeyCode::Down, &snap),
            Action::Run(Command::MoveSelection { delta: 1 }),
            "a file being open must not change what the tree's own keys do"
        );
    }

    #[test]
    fn left_puts_the_keyboard_back_in_the_tree_without_closing_the_file() {
        let snap = snapshot(vec![row("a.txt", false, false)], 0, Some(0));
        assert_eq!(
            press_in_file(KeyCode::Left, &snap),
            Action::Focus(Focus::Tree),
            "a file is always on display now, so there is nothing to leave"
        );
        // From the tree it is a tree key again: up to the parent directory.
        assert_eq!(
            press(KeyCode::Left, &snap),
            Action::Run(Command::Select {
                path: "/root".into()
            })
        );
    }

    #[test]
    fn terminal_tab() {
        let snap = snapshot(vec![row("a.txt", false, false)], 0, Some(0));
        let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);

        assert_eq!(
            handle_key(tab, &snap, Focus::Tree, true),
            Action::Focus(Focus::Viewer)
        );
        assert_eq!(
            handle_key(tab, &snap, Focus::Viewer, true),
            Action::Focus(Focus::Tree)
        );
        assert_eq!(handle_key(tab, &snap, Focus::Tree, false), Action::Nothing);
    }

    /// The footer's indicators are buttons, and they are measured where they
    /// are written — including past something as wide as a CJK path.
    #[test]
    fn the_mode_indicators_can_be_clicked() {
        let panes = render::panes(Rect::new(0, 0, 120, 10), true, None, false, false);
        let footer = panes.footer;
        let display = Display::new(true);
        let opts = TuiOptions {
            status_note: Some("中文路徑".into()),
            ..TuiOptions::default()
        };
        let (line, zones) = status_line(
            &opts,
            &Theme::default(),
            Some(&Viewer::loading(
                std::sync::Arc::from(Path::new("/root/a.txt")),
                0,
            )),
            Focus::Tree,
            &display,
            true,
            &panes,
        );

        for (zone, want) in [
            (zones.fold, Action::Fold),
            (zones.numbers, Action::LineNumbers),
            (zones.marks, Action::Marks),
            (zones.wrap, Action::Wrap),
            (zones.mouse, Action::Mouse),
            (zones.copy, Action::Copy),
            (
                zones.dotfiles,
                Action::Run(Command::SetHidden { show: false }),
            ),
        ] {
            assert!(zone.width > 0, "{want:?} was never given a place");
            assert_eq!(zones.at(zone.x, footer.y, true), Some(want.clone()));
            assert_eq!(
                zones.at(zone.right() - 1, footer.y, true),
                Some(want),
                "the far end of the label counts too"
            );
        }
        assert_eq!(
            zones.at(0, footer.y, true),
            None,
            "the note is not a button"
        );
        assert_eq!(
            zones.at(zones.fold.x, footer.y - 1, true),
            None,
            "nor is the row above"
        );

        // With nothing open, the indicators about a file are absent and the
        // rest are in the same places and still work — one footer, not two.
        let (_, bare) = status_line(
            &opts,
            &Theme::default(),
            None,
            Focus::Tree,
            &display,
            true,
            &panes,
        );
        assert_eq!(bare.fold.width, 0, "no file, so nothing to fold away from");
        assert_eq!(bare.numbers.width, 0);
        assert_eq!(bare.marks.width, 0);
        assert_eq!(bare.wrap.width, 0);
        assert_eq!(bare.copy.width, 0);
        assert!(bare.mouse.width > 0, "the mouse is not about a file");
        assert!(bare.dotfiles.width > 0, "nor is the dotfile switch");
        assert_eq!(
            bare.at(bare.dotfiles.x, footer.y, true),
            Some(Action::Run(Command::SetHidden { show: false })),
            "and it is still a button"
        );

        // Written where they were measured. Measured in display columns, not
        // bytes and not characters: the note in front of these is four CJK
        // characters, which is twelve bytes and eight columns.
        let drawn = line.to_string();
        let upto = drawn.find("b «").expect("the indicator was never drawn");
        assert_eq!(
            ratatui::text::Span::from(&drawn[..upto]).width() as u16,
            zones.fold.x,
            "the button is beside the word rather than on it"
        );
    }

    #[test]
    fn the_fold_control_is_a_click_target_and_a_key() {
        let snap = snapshot(vec![row("a.txt", false, false)], 0, Some(0));
        // The file pane starts at column 20; framed, its header sits one in.
        let fold = viewer::fold_zone(Rect::new(20, 0, 20, 10), true);
        assert_eq!((fold.x, fold.y, fold.width), (21, 0, 3));

        let press = |column| {
            handle_mouse(
                click(column, 0),
                &snap,
                Panes {
                    rows: Rect::new(0, 0, 20, 10),
                    file: Rect::new(20, 1, 20, 9),
                    modes: ModeZones::default(),
                    divider: None,
                    fold,
                    zoom: None,
                    scrollers: None,
                    single: false,
                },
                0,
                &TuiOptions::default(),
                Held::Nothing,
            )
        };
        assert_eq!(press(21), Action::Fold);
        assert_eq!(press(23), Action::Fold, "three columns wide, not one");
        assert_eq!(press(24), Action::Nothing, "and no wider than it looks");

        // Folded, the header is the pane's own first line.
        let folded = viewer::fold_zone(Rect::new(0, 0, 40, 10), false);
        assert_eq!((folded.x, folded.y), (0, 0));
    }

    /// An action in the words of the spec.
    fn said(action: Action) -> String {
        let cursor_to = |path: &std::path::Path| match path.file_name() {
            Some(name) if name == "root" => "cursor to the parent",
            _ => "cursor to the file",
        };
        let fixed = match action {
            Action::Nothing => "nothing",
            Action::Quit => "quit",
            Action::Focus(Focus::Tree) => "keyboard to the tree",
            Action::Focus(Focus::Viewer) => "keyboard to the file",
            Action::Fold => "fold the tree",
            Action::LineNumbers => "line numbers",
            Action::Marks => "whitespace marks",
            Action::Wrap => "wrap",
            Action::Mouse => "mouse",
            Action::Copy => "copy mode",
            Action::Zoom(1) => "zoom in",
            Action::Zoom(-1) => "zoom out",
            Action::Zoom(0) => "zoom to fit",
            Action::Pan(4, 0) => "picture 4 right",
            Action::Pan(-4, 0) => "picture 4 left",
            Action::ScrollFile(Motion::Top) => "file to the top",
            Action::ScrollFile(Motion::Bottom) => "file to the end",
            Action::ScrollFile(Motion::By(by)) => return format!("file {by:+} line"),
            Action::ScrollFile(Motion::Page(by)) => return format!("file {by:+} page"),
            Action::ScrollFile(Motion::Half(by)) => return format!("file {by:+} half"),
            Action::MoveCursor(Motion::Page(by)) => return format!("cursor {by:+} page"),
            Action::MoveCursor(Motion::Half(by)) => return format!("cursor {by:+} half"),
            Action::Run(Command::MoveSelection { delta }) => return format!("cursor {delta:+}"),
            Action::Run(Command::SelectRow { row }) => return format!("cursor to row {row}"),
            Action::Run(Command::ExpandDepth { depth }) => return format!("open {depth} levels"),
            Action::Run(Command::Expand { .. }) => "open the folder",
            Action::Run(Command::Collapse { .. }) => "close the folder",
            Action::Run(Command::Toggle { .. }) => "open or close the folder",
            Action::Run(Command::View { path: Some(_) }) => "go into the file",
            Action::Run(Command::Select { path }) => cursor_to(&path),
            Action::Run(Command::CollapseAll) => "close everything",
            Action::Run(Command::Refresh) => "read again",
            Action::Run(Command::SetHidden { show: false }) => "hide dotfiles",
            other => return format!("{other:?}"),
        };
        fixed.into()
    }

    /// What each of `keys` does with the cursor on row `on`, as `(key, words)`.
    fn typed(keys: &str, on: usize, focus: Focus, has_file: bool) -> Vec<(String, String)> {
        let snap = snapshot(
            vec![
                row("", true, true),
                row("open", true, true),
                row("closed", true, false),
                row("a.txt", false, false),
            ],
            on,
            None,
        );
        keys.split(' ')
            .map(|key| {
                let (modifiers, name) = if let Some(name) = key.strip_prefix("Ctrl-") {
                    (KeyModifiers::CONTROL, name)
                } else if let Some(name) = key.strip_prefix("Shift-") {
                    (KeyModifiers::SHIFT, name)
                } else {
                    (KeyModifiers::NONE, key)
                };
                let code = match name {
                    "↓" => KeyCode::Down,
                    "↑" => KeyCode::Up,
                    "←" => KeyCode::Left,
                    "→" => KeyCode::Right,
                    "PgDn" => KeyCode::PageDown,
                    "PgUp" => KeyCode::PageUp,
                    "Home" => KeyCode::Home,
                    "End" => KeyCode::End,
                    "Enter" => KeyCode::Enter,
                    "Space" => KeyCode::Char(' '),
                    "Tab" => KeyCode::Tab,
                    "Esc" => KeyCode::Esc,
                    _ => KeyCode::Char(name.parse().unwrap()),
                };
                let action = handle_key(KeyEvent::new(code, modifiers), &snap, focus, has_file);
                (key.to_string(), said(action))
            })
            .collect()
    }

    const ON_FILE: usize = 3;

    #[test]
    fn terminal_tree_keys() {
        for row in crate::spec::table("terminal.tree-keys") {
            let on = match row.get("on") {
                "open folder" => 1,
                "closed folder" => 2,
                "file" => ON_FILE,
                other => panic!("no row for {other}"),
            };
            for (key, does) in typed(row.get("keys"), on, Focus::Tree, false) {
                assert_eq!(does, row.get("=> does"), "{key} on {}", row.get("on"));
            }
        }
    }

    #[test]
    fn terminal_file_keys() {
        for row in crate::spec::table("terminal.file-keys") {
            for (key, does) in typed(row.get("keys"), ON_FILE, Focus::Viewer, true) {
                assert_eq!(does, row.get("=> does"), "{key}");
            }
        }
    }

    #[test]
    fn terminal_view_keys() {
        for row in crate::spec::table("terminal.view-keys") {
            for focus in [Focus::Tree, Focus::Viewer] {
                let open = row.yes("file open");
                if !open && focus == Focus::Viewer {
                    continue;
                }
                for (key, does) in typed(row.get("keys"), ON_FILE, focus, open) {
                    assert_eq!(does, row.get("=> does"), "{key}, keyboard in {focus:?}");
                }
            }
        }
    }

    #[test]
    fn terminal_copy_mode() {
        let mut display = Display::new(true);
        for row in crate::spec::table("terminal.copy-mode") {
            let expected = ["tree folded", "numbers", "marks", "mouse"].map(|c| row.yes(c));
            match row.get("when") {
                "before" => {
                    [
                        display.folded,
                        display.numbers,
                        display.marks,
                        display.mouse,
                    ] = expected;
                }
                "after `c`" => assert!(display.copy_mode()),
                "after `c` `c`" => assert!(!display.copy_mode()),
                other => panic!("{other}"),
            }
            let now = [
                display.folded,
                display.numbers,
                display.marks,
                display.mouse,
            ];
            assert_eq!(now, expected, "{}", row.get("when"));
        }
    }

    #[test]
    fn terminal_click() {
        for spec in crate::spec::table("terminal.click") {
            let rows = vec![row("dir", true, false), row("a.txt", false, false)];
            let index = u16::from(spec.get("on") == "file");
            let mut event = click(6, index);
            if spec.get("button") == "right" {
                event.kind = MouseEventKind::Down(MouseButton::Right);
            }
            let panes = Panes {
                rows: Rect::new(0, 0, 40, 10),
                single: !spec.yes("room for both panes"),
                ..Panes::default()
            };
            let options = TuiOptions::default();
            let snap = snapshot(rows, 0, None);
            let action = handle_mouse(event, &snap, panes, 0, &options, Held::Nothing);
            assert_eq!(said(action), spec.get("=> does"), "{}", spec.get("on"));
        }
    }

    fn widths(width: u16, open: bool, split: Option<u16>, folded: bool, file: bool) -> [u16; 2] {
        let panes = render::panes(Rect::new(0, 0, width, 30), open, split, folded, file);
        [panes.tree, panes.viewer].map(|pane| pane.map_or(0, |pane| pane.width))
    }

    #[test]
    fn terminal_panes() {
        for row in crate::spec::table("terminal.panes") {
            let (width, split) = (row.number("width"), row.maybe("divider at"));
            let (open, folded) = (row.yes("file open"), row.yes("folded"));
            let shared = widths(width, open, split, folded, row.get("keyboard") == "file");
            let expected: [u16; 2] = [row.number("=> tree"), row.number("=> file")];
            assert_eq!(shared, expected, "{width} {open} {split:?} {folded}");
        }
    }

    #[test]
    fn terminal_panes_fill() {
        crate::spec::random(5000, |random| {
            let width = 1 + random.up_to(300) as u16;
            let split = random.coin().then_some(random.up_to(320) as u16);
            let [tree, file] = widths(width, random.coin(), split, random.coin(), random.coin());
            assert_eq!(tree + file, width);
            assert!(
                tree == 0 || file == 0 || (tree >= 26 && file >= 46),
                "{tree} {file}"
            );
        });
    }

    #[test]
    fn keys_the_file_pane_does_not_claim_still_reach_the_tree() {
        let snap = snapshot(vec![row("a.txt", false, false)], 0, Some(0));
        assert_eq!(
            press_in_file(KeyCode::Char('.'), &snap),
            Action::Run(Command::SetHidden { show: false })
        );
        assert_eq!(press_in_file(KeyCode::Char('q'), &snap), Action::Quit);
    }

    #[test]
    fn the_zoom_buttons_come_before_the_pane_under_them() {
        let snap = snapshot(vec![row("a.png", false, false)], 0, Some(0));
        let [minus, fit, plus] = [
            Rect::new(21, 9, 3, 1),
            Rect::new(24, 9, 4, 1),
            Rect::new(28, 9, 3, 1),
        ];
        let panes = Panes {
            rows: Rect::new(0, 0, 20, 10),
            file: Rect::new(20, 0, 40, 10),
            modes: ModeZones::default(),
            divider: None,
            fold: Rect::default(),
            zoom: Some([minus, fit, plus, Rect::new(21, 9, 10, 1)]),
            scrollers: Some([1, 3, 5, 7].map(|y| Rect::new(59, y, 1, 1))),
            single: false,
        };
        let run = |column| {
            handle_mouse(
                click(column, 9),
                &snap,
                panes,
                0,
                &TuiOptions::default(),
                Held::Nothing,
            )
        };
        assert_eq!(run(22), Action::Zoom(-1));
        assert_eq!(run(30), Action::Zoom(1));
        assert_eq!(
            run(25),
            Action::Zoom(0),
            "the percentage goes back to fitted"
        );
        assert_eq!(run(35), Action::Focus(Focus::Viewer));
        let on_border = |row| {
            handle_mouse(
                click(59, row),
                &snap,
                panes,
                0,
                &TuiOptions::default(),
                Held::Nothing,
            )
        };
        let motions = [
            Motion::Top,
            Motion::Page(-1),
            Motion::Page(1),
            Motion::Bottom,
        ];
        for (row, motion) in [1, 3, 5, 7].into_iter().zip(motions) {
            assert_eq!(on_border(row), Action::ScrollFile(motion));
            assert!(
                !matches!(on_border(row + 1), Action::ScrollFile(_)),
                "the row after each is no button"
            );
        }
    }

    #[test]
    fn terminal_wheel() {
        let snap = snapshot(vec![row("a.txt", false, false)], 0, Some(0));
        let panes = Panes {
            rows: Rect::new(0, 0, 20, 10),
            file: Rect::new(20, 0, 20, 10),
            modes: ModeZones::default(),
            divider: None,
            fold: Rect::default(),
            zoom: None,
            scrollers: None,
            single: false,
        };
        let wheel = |column| MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column,
            row: 2,
            modifiers: KeyModifiers::NONE,
        };
        let run = |event| {
            handle_mouse(
                event,
                &snap,
                panes,
                0,
                &TuiOptions::default(),
                Held::Nothing,
            )
        };
        assert_eq!(run(wheel(5)), Action::Scroll(3));
        assert_eq!(run(wheel(25)), Action::ScrollFile(Motion::By(3)));
    }

    #[test]
    fn a_press_names_the_pane_it_landed_in() {
        let rows = Rect::new(0, 0, 20, 10);
        let file = Rect::new(20, 0, 20, 10);
        assert_eq!(pane_at(rows, file, 5, 2), Some(Focus::Tree));
        assert_eq!(pane_at(rows, file, 25, 2), Some(Focus::Viewer));
        assert_eq!(pane_at(rows, file, 5, 20), None);
        // With no file open there is no pane to land in.
        assert_eq!(pane_at(rows, Rect::default(), 25, 2), None);
    }

    /// A press on the divider, a drag, and the release that ends it.
    fn divider_drag(dragging: bool, event: MouseEvent) -> Action {
        let snap = snapshot(vec![row("a.txt", false, false)], 0, Some(0));
        handle_mouse(
            event,
            &snap,
            Panes {
                rows: Rect::new(1, 1, 18, 10),
                file: Rect::new(21, 1, 18, 10),
                modes: ModeZones::default(),
                divider: Some((19, 20)),
                fold: Rect::default(),
                zoom: None,
                scrollers: None,
                single: false,
            },
            0,
            &TuiOptions::default(),
            if dragging {
                Held::Divider
            } else {
                Held::Nothing
            },
        )
    }

    fn at(kind: MouseEventKind, column: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            // The panes above start at y = 1, so this is their first row.
            row: 1,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn terminal_divider() {
        let press = MouseEventKind::Down(MouseButton::Left);
        assert_eq!(divider_drag(false, at(press, 19)), Action::GrabDivider(19));
        assert_eq!(divider_drag(false, at(press, 20)), Action::GrabDivider(20));
        // One column further in is the tree again, not the divider.
        assert!(matches!(
            divider_drag(false, at(press, 18)),
            Action::Run(Command::Select { .. })
        ));

        let drag = MouseEventKind::Drag(MouseButton::Left);
        assert_eq!(divider_drag(true, at(drag, 40)), Action::Split(40));
        assert_eq!(
            divider_drag(false, at(drag, 40)),
            Action::Nothing,
            "a drag that did not start on the divider moves nothing"
        );
        assert_eq!(
            divider_drag(true, at(MouseEventKind::Up(MouseButton::Left), 40)),
            Action::Release
        );
    }

    #[test]
    fn the_divider_sits_between_the_panes_and_is_gone_with_the_file() {
        let area = Rect::new(0, 0, 120, 30);
        let panes = render::panes(area, true, Some(40), false, false);
        assert_eq!(panes.divider(), Some((39, 40)));
        assert!(panes.on_divider(39) && panes.on_divider(40));
        assert!(!panes.on_divider(38) && !panes.on_divider(41));

        assert_eq!(
            render::panes(area, false, None, false, false).divider(),
            None,
            "nothing to drag when the tree has the screen"
        );
        assert_eq!(
            render::panes(Rect::new(0, 0, 60, 30), true, None, false, true).divider(),
            None,
            "nor when the file has taken it"
        );

        let folded = render::panes(area, true, None, true, false);
        assert!(
            folded.tree.is_none(),
            "folded away, however wide the window"
        );
        assert_eq!(folded.viewer.unwrap().width, 120);
        assert_eq!(folded.divider(), None, "and nothing left to drag");
    }
}
