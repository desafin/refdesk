//! Session and per-document memory (`docs/ARCHITECTURE.md` §5.8, `docs/SPEC.md` §7.6).
//!
//! * [`to_session`] / [`restore`]: `AppState` ↔ [`Session`] (SES-1, SES-2, SES-6).
//! * [`Saver`] with the pure [`SaveTimer`]: save two seconds after the last change, and at once
//!   on exit (SES-5).
//! * [`remembered_view`], [`document_opened`], [`poll_fingerprints`], [`record_tab`]: where each
//!   document was left, found by path or by content fingerprint (SES-3, SES-4).
//! * [`recent_entries`], [`recent_document_paths`]: the recent documents (SES-7).
//!
//! Tab keys in the session file are `t0`, `t1`, … numbered by how recently the tab had the focus:
//! `t0` is the focused tab. The session format has no focus field, so this is how the focus (and
//! the focus order) survives a restart.
//!
//! Nothing here touches the disk unless `AppState::paths` is set; tests set it to a temporary
//! directory. Times come from [`Memory`]'s clock, which tests replace.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use refdesk_core::{
    Config, DocRecord, DocStateDb, DocStatus, DocumentHandle, FileStamp, History, Outline, Paths,
    Place, Session, SessionTab, SessionWindow, SessionWorkspace, ViewState, fingerprint_file,
};

use crate::action::notifier;
use crate::i18n::tr;
use crate::panels::toc::{TOC_WIDTH_RANGE, TocState};
use crate::state::{AppState, DocId, PdfTab, Tab, TabId, WindowId, WindowState, normalize_path};
use crate::views::pdf_view::PdfViewUiState;
use crate::views::start_page::{RecentEntry, RecentProject, StartPage};
use crate::windows::dock::DockLayout;
use refdesk_core::platform::same_path;

/// How long the state must stay unchanged before it is saved (SES-5).
pub const SAVE_DELAY: Duration = Duration::from_secs(2);

/// How many recent documents the start page and quick open list.
pub const RECENT_COUNT: usize = 20;

/// How many recent workspace folders the start page lists.
pub const RECENT_FOLDER_COUNT: usize = 5;

/// A view counts as untouched while it stays on its first page within this many points of where
/// it started (the first frame moves the anchor a little when it lays the page out).
const UNTOUCHED_TOLERANCE_PT: f32 = 24.0;

/// Smallest and largest window size accepted from the session file, in points.
const MIN_WINDOW_SIZE: (f32, f32) = (320.0, 240.0);
const MAX_WINDOW_SIZE: f32 = 16384.0;

/// The commands whose shortcuts the start page shows, if the command table has them.
const START_PAGE_COMMANDS: &[&str] = &[
    "file.open",
    "file.open_folder",
    "palette.quick_open",
    "palette.commands",
    "view.toggle_toc",
];

/// Unix seconds now. Replaced in tests.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// The system clock in Unix seconds.
pub fn system_clock() -> Clock {
    Arc::new(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64)
    })
}

/// Size and maximized state of a window. The position is not kept (SPEC §7.6).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowGeom {
    /// Inner size in points.
    pub size: (f32, f32),
    /// Whether the window is maximized.
    pub maximized: bool,
}

impl Default for WindowGeom {
    fn default() -> WindowGeom {
        let w = SessionWindow::default();
        WindowGeom {
            size: w.size,
            maximized: w.maximized,
        }
    }
}

/// A size from a file made usable: not NaN, not tiny, not absurd.
pub fn sane_size(size: (f32, f32)) -> [f32; 2] {
    let fix = |v: f32, min: f32, default: f32| {
        if v.is_finite() {
            v.clamp(min, MAX_WINDOW_SIZE)
        } else {
            default
        }
    };
    let default = WindowGeom::default().size;
    [
        fix(size.0, MIN_WINDOW_SIZE.0, default.0),
        fix(size.1, MIN_WINDOW_SIZE.1, default.1),
    ]
}

/// What Windows draws around the inside of a window, in points: the resize borders on the left
/// and right (and below) and the title bar, on Windows 10 and 11 at any scale.
const WINDOW_FRAME: [f32; 2] = [16.0, 39.0];

/// The size of a new window and, when it had to shrink, its position, so that the window fits
/// `area`, the part of the screen windows may cover ([`platform::screen_work_area`]). A window
/// that fits keeps its size and the place the system gives it; one that does not shrinks to the
/// area, with its frame, and is centred in it. Without an area (Linux) the size stays.
///
/// [`platform::screen_work_area`]: crate::platform::screen_work_area
pub fn fit_on_screen(size: [f32; 2], area: Option<egui::Rect>) -> ([f32; 2], Option<egui::Pos2>) {
    let Some(area) = area else {
        return (size, None);
    };
    let room = [
        area.width() - WINDOW_FRAME[0],
        area.height() - WINDOW_FRAME[1],
    ];
    if size[0] <= room[0] && size[1] <= room[1] {
        return (size, None);
    }
    let fitted = [
        size[0].min(room[0]).max(MIN_WINDOW_SIZE.0),
        size[1].min(room[1]).max(MIN_WINDOW_SIZE.1),
    ];
    let outer = egui::vec2(fitted[0] + WINDOW_FRAME[0], fitted[1] + WINDOW_FRAME[1]);
    let position = area.min + ((area.size() - outer) / 2.0).max(egui::Vec2::ZERO);
    (fitted, Some(position))
}

/// Gives a new window `size`, fitted to the screen ([`fit_on_screen`]).
pub fn with_fitting_size(builder: egui::ViewportBuilder, size: [f32; 2]) -> egui::ViewportBuilder {
    let (size, position) = fit_on_screen(size, crate::platform::screen_work_area());
    let builder = builder.with_inner_size(size);
    match position {
        Some(position) => builder.with_position(position),
        None => builder,
    }
}

/// A computed fingerprint and the file stamp it belongs to.
#[derive(Clone, Debug, PartialEq)]
struct Hashed {
    stamp: FileStamp,
    fingerprint: String,
}

/// What a fingerprint thread reports.
struct HashResult {
    path: PathBuf,
    result: Result<Hashed, String>,
}

/// A tab opened without a remembered place, waiting for its document's fingerprint to look the
/// document up by content.
struct Waiting {
    path: PathBuf,
    /// The view the tab started with; the remembered one is applied only if it is unchanged.
    initial: ViewState,
}

/// Session bookkeeping kept in `AppState`.
pub struct Memory {
    clock: Clock,
    /// Increases every time the focus moves; `focus_seen` holds the value per tab.
    focus_counter: u64,
    focus_seen: HashMap<TabId, u64>,
    last_focus: Option<TabId>,
    /// When each document was opened or last had the focus (Unix seconds).
    last_used: HashMap<PathBuf, i64>,
    /// Fingerprints computed this run, by normalized path.
    fingerprints: HashMap<PathBuf, Hashed>,
    /// Paths with a fingerprint thread running.
    hashing: HashSet<PathBuf>,
    /// Paths whose fingerprint thread starts at the next poll.
    to_hash: Vec<PathBuf>,
    waiting: HashMap<TabId, Waiting>,
    hash_tx: Sender<HashResult>,
    hash_rx: Receiver<HashResult>,
    /// The size each window is created with (restored windows; the main window from main.rs).
    initial_geom: HashMap<WindowId, WindowGeom>,
    /// The size each window had in the last frame that drew it as a real window.
    seen_geom: HashMap<WindowId, WindowGeom>,
    /// `doc_db` changed since it was last written.
    db_dirty: bool,
    /// The start page's list, built once and dropped when `doc_db` changes.
    recent: Option<Arc<Vec<RecentEntry>>>,
    /// The start page's recent projects, built once and dropped when a folder is opened.
    recent_projects: Option<Arc<Vec<RecentProject>>>,
}

impl Default for Memory {
    fn default() -> Memory {
        let (hash_tx, hash_rx) = mpsc::channel();
        Memory {
            clock: system_clock(),
            focus_counter: 0,
            focus_seen: HashMap::new(),
            last_focus: None,
            last_used: HashMap::new(),
            fingerprints: HashMap::new(),
            hashing: HashSet::new(),
            to_hash: Vec::new(),
            waiting: HashMap::new(),
            hash_tx,
            hash_rx,
            initial_geom: HashMap::new(),
            seen_geom: HashMap::new(),
            db_dirty: false,
            recent: None,
            recent_projects: None,
        }
    }
}

impl Memory {
    /// Replaces the clock (tests use a fixed one).
    #[cfg(test)]
    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
    }

    /// Unix seconds now, from the clock.
    pub fn now(&self) -> i64 {
        (self.clock)()
    }

    /// Sets the size window `id` is created with.
    pub fn set_initial_geometry(&mut self, id: WindowId, geom: WindowGeom) {
        self.initial_geom.insert(id, geom);
    }

    /// The size window `id` is created with, if it came from the session.
    pub fn initial_geometry(&self, id: WindowId) -> Option<WindowGeom> {
        self.initial_geom.get(&id).copied()
    }

    /// The size window `id` has now, as far as known.
    fn geometry(&self, id: WindowId) -> WindowGeom {
        self.seen_geom
            .get(&id)
            .or_else(|| self.initial_geom.get(&id))
            .copied()
            .unwrap_or_default()
    }

    /// The fingerprint computed for `path` this run.
    pub fn fingerprint_of(&self, path: &Path) -> Option<&str> {
        self.fingerprints
            .get(&normalize_path(path))
            .map(|h| h.fingerprint.as_str())
    }

    /// Whether `tab` still waits for its document's fingerprint.
    #[cfg(test)]
    pub fn is_waiting(&self, tab: TabId) -> bool {
        self.waiting.contains_key(&tab)
    }
}

// ---------------------------------------------------------------------------------------------
// Focus and window size
// ---------------------------------------------------------------------------------------------

/// Notes a change of the focused tab: it becomes the most recently focused one, and its document
/// the most recently used.
pub fn note_focus(state: &mut AppState) {
    let Some(tab) = state.focus else {
        return;
    };
    if state.memory.last_focus == Some(tab) {
        return;
    }
    state.memory.last_focus = Some(tab);
    state.memory.focus_counter += 1;
    let counter = state.memory.focus_counter;
    state.memory.focus_seen.insert(tab, counter);
    if let Some(path) = doc_path_of(state, tab) {
        let now = state.memory.now();
        state.memory.last_used.insert(path, now);
    }
}

/// Reads the size of window `id` from this frame's viewport input. Call it while drawing that
/// window as a real window. A maximized window keeps its last normal size; a minimized one is
/// ignored.
pub fn note_window(ctx: &egui::Context, state: &mut AppState, id: WindowId) {
    let (rect, maximized, minimized) = ctx.input(|i| {
        let v = i.viewport();
        (v.inner_rect, v.maximized, v.minimized)
    });
    if minimized == Some(true) {
        return;
    }
    let previous = state.memory.geometry(id);
    let maximized = maximized.unwrap_or(false);
    let size = match rect {
        Some(r) if !maximized && r.is_positive() => (r.width(), r.height()),
        _ => previous.size,
    };
    state
        .memory
        .seen_geom
        .insert(id, WindowGeom { size, maximized });
}

fn doc_path_of(state: &AppState, tab: TabId) -> Option<PathBuf> {
    let pdf = state.tabs.pdf(tab)?;
    Some(state.docs.get(pdf.doc)?.path().to_path_buf())
}

// ---------------------------------------------------------------------------------------------
// AppState -> Session
// ---------------------------------------------------------------------------------------------

/// The tab keys of the session: `t0` for the focused tab, then by how recently each tab had the
/// focus, tabs never focused last in window order.
fn tab_keys(state: &AppState) -> HashMap<TabId, String> {
    let mut order: Vec<TabId> = state.windows.iter().flat_map(|w| w.dock.tabs()).collect();
    // Stable: ties keep window order.
    order.sort_by_key(|t| {
        (
            std::cmp::Reverse(state.focus == Some(*t)),
            std::cmp::Reverse(state.memory.focus_seen.get(t).copied().unwrap_or(0)),
        )
    });
    order
        .into_iter()
        .enumerate()
        .map(|(i, t)| (t, format!("t{i}")))
        .collect()
}

/// The rank encoded in a tab key (`t3` → 3); unknown forms rank last.
fn key_rank(key: &str) -> u64 {
    key.strip_prefix('t')
        .and_then(|n| n.parse().ok())
        .unwrap_or(u64::MAX)
}

/// What is saved of one tab; `None` for tabs that are not saved (the start page, help pages).
fn session_tab(state: &AppState, tab: TabId) -> Option<SessionTab> {
    match state.tabs.get(tab)? {
        Tab::Pdf(pdf) => pdf_session_tab(state, pdf),
        Tab::Diff(diff) => diff.to_session(&state.docs),
        Tab::Start | Tab::Help(_) => None,
    }
}

fn pdf_session_tab(state: &AppState, pdf: &PdfTab) -> Option<SessionTab> {
    let doc = state.docs.get(pdf.doc)?;
    Some(SessionTab::Pdf {
        path: doc.path().to_path_buf(),
        view: pdf.view.clone(),
        preview: pdf.preview,
    })
}

/// The session for the current state: windows (main first) with their size, layout and table
/// of contents panel, and every saved tab.
pub fn to_session(state: &AppState) -> Session {
    let keys = tab_keys(state);
    let mut session = Session::default();
    for (i, window) in state.windows.iter().enumerate() {
        for tab in window.dock.tabs() {
            if let (Some(key), Some(saved)) = (keys.get(&tab), session_tab(state, tab)) {
                session.tabs.insert(key.clone(), saved);
            }
        }
        let geom = state.memory.geometry(window.id);
        session.windows.push(SessionWindow {
            main: i == 0,
            size: geom.size,
            maximized: geom.maximized,
            layout: window
                .dock
                .to_layout(|t| keys.get(&t).cloned().unwrap_or_default()),
            toc_open: window.toc_open,
            toc_width: window.toc_width,
            explorer_open: window.explorer_open,
            outline_open: window.outline_open,
            sidebar_split: window.sidebar_split,
        });
    }
    // The expanded folders of the main window stand for every window (WS-8).
    session.workspace = state.workspace.as_ref().map(|ws| SessionWorkspace {
        root: ws.root.clone(),
        expanded: state.main_window().explorer.expanded_paths(),
    });
    // Drops the start pages from the layouts.
    session.normalized()
}

// ---------------------------------------------------------------------------------------------
// Session -> AppState
// ---------------------------------------------------------------------------------------------

/// Whether to restore the last session: the command line did not say `--no-restore` and the
/// configuration allows it.
pub fn should_restore(cli_restore: bool, config: &Config) -> bool {
    cli_restore && config.restore_session
}

/// The main window's size from a session (its first window marked main).
pub fn main_geometry(session: &Session) -> WindowGeom {
    session
        .windows
        .iter()
        .find(|w| w.main)
        .or_else(|| session.windows.first())
        .map(|w| WindowGeom {
            size: w.size,
            maximized: w.maximized,
        })
        .unwrap_or_default()
}

/// Rebuilds the windows, layouts, tabs and focus of `session` in a fresh `state` (one main
/// window with the start page). Documents are opened as usual; a file that is missing gives a
/// tab in the failed state, which stays in the session (SES-6). Windows left without tabs are
/// not created. Nothing here fails.
pub fn restore(state: &mut AppState, session: &Session, ctx: &egui::Context) {
    let session = session.clone().normalized();
    let mut restored: HashMap<String, TabId> = HashMap::new();
    let main = session.windows.iter().position(|w| w.main).unwrap_or(0);
    let order = std::iter::once(main).chain((0..session.windows.len()).filter(|i| *i != main));
    for index in order {
        let Some(saved) = session.windows.get(index) else {
            continue;
        };
        for key in saved.layout.tab_keys() {
            if restored.contains_key(key) {
                continue;
            }
            if let Some(tab) = session
                .tabs
                .get(key)
                .and_then(|t| restore_tab(state, t, ctx))
            {
                restored.insert(key.to_owned(), tab);
            }
        }
        let dock = DockLayout::from_layout(&saved.layout, |k| restored.get(k).copied());
        let geom = WindowGeom {
            size: saved.size,
            maximized: saved.maximized,
        };
        let toc_width = if saved.toc_width.is_finite() {
            saved.toc_width.clamp(TOC_WIDTH_RANGE.0, TOC_WIDTH_RANGE.1)
        } else {
            crate::panels::toc::DEFAULT_TOC_WIDTH
        };
        if index == main {
            let id = state.main_window().id;
            state.memory.set_initial_geometry(id, geom);
            state.windows[0].toc_open = saved.toc_open;
            state.windows[0].toc_width = toc_width;
            restore_sidebar(&mut state.windows[0], saved);
            if !dock.is_empty() {
                for old in state.windows[0].dock.tabs() {
                    state.tabs.remove(old);
                }
                state.windows[0].dock = dock;
            }
        } else if !dock.is_empty() {
            let id = state.new_window_id();
            let mut window = WindowState::new(id);
            window.dock = dock;
            window.toc_open = saved.toc_open;
            window.toc_width = toc_width;
            restore_sidebar(&mut window, saved);
            state.windows.push(window);
            state.memory.set_initial_geometry(id, geom);
        }
    }

    restore_workspace(state, session.workspace.as_ref(), ctx);

    // Focus order: the lowest rank is the focused tab, so it is noted last.
    let mut ranked: Vec<(u64, TabId)> = restored
        .iter()
        .map(|(key, tab)| (key_rank(key), *tab))
        .collect();
    ranked.sort_by_key(|(rank, tab)| (std::cmp::Reverse(*rank), std::cmp::Reverse(*tab)));
    for (_, tab) in &ranked {
        state.memory.focus_counter += 1;
        let counter = state.memory.focus_counter;
        state.memory.focus_seen.insert(*tab, counter);
    }
    if let Some((_, focus)) = ranked.last()
        && let Some(w) = state.window_of(*focus)
    {
        // The focused tab was the active tab of its pane; this gives that pane the focus.
        state.windows[w].dock.activate(*focus);
        state.focus = Some(*focus);
        state.memory.last_focus = Some(*focus);
    }
}

/// The sections of a window's sidebar (WS-8). The split is already within range
/// (`Session::normalized`).
fn restore_sidebar(window: &mut WindowState, saved: &SessionWindow) {
    window.explorer_open = saved.explorer_open;
    window.outline_open = saved.outline_open;
    window.sidebar_split = crate::panels::sidebar::clamp_split(saved.sidebar_split);
}

/// Opens the saved workspace folder again (the scan runs in the background) and gives every
/// window its expanded folders. A folder that is gone is skipped without a word (WS-8).
fn restore_workspace(state: &mut AppState, saved: Option<&SessionWorkspace>, ctx: &egui::Context) {
    let Some(saved) = saved else {
        return;
    };
    // One look at the disk, like the check of a command-line argument.
    if !saved.root.is_dir() {
        log::info!(
            "the workspace folder {} is gone; starting without it",
            saved.root.display()
        );
        return;
    }
    crate::panels::explorer::start_workspace(state, normalize_path(&saved.root), ctx);
    for window in &mut state.windows {
        window.explorer.set_expanded_paths(saved.expanded.clone());
    }
}

/// Remembers that `root` was opened as the workspace, for the start page's recent folders.
pub fn record_folder(state: &mut AppState, root: &Path) {
    let now = state.memory.now();
    // A project is listed with its name (WP-91).
    let project = state
        .workspace
        .as_ref()
        .filter(|w| w.root == root)
        .and_then(|w| w.project.as_ref())
        .map(|p| p.name.clone());
    state
        .doc_db
        .record_project_folder(root, project.as_deref(), now);
    state.memory.db_dirty = true;
    state.memory.recent_projects = None;
}

/// Creates the tab for one saved tab; `None` for kinds that are not restored.
fn restore_tab(state: &mut AppState, saved: &SessionTab, ctx: &egui::Context) -> Option<TabId> {
    match saved {
        SessionTab::Pdf {
            path,
            view,
            preview,
        } => Some(restore_pdf_tab(state, path, view, *preview, ctx)),
        // The comparison is computed again; only the two documents are remembered.
        SessionTab::Diff { left, right } => {
            Some(crate::action::insert_diff_tab(state, left, right, ctx))
        }
    }
}

fn restore_pdf_tab(
    state: &mut AppState,
    path: &Path,
    view: &ViewState,
    preview: bool,
    ctx: &egui::Context,
) -> TabId {
    let path = normalize_path(path);
    let doc = ensure_doc(state, &path, ctx);
    let mut toc = Box::<TocState>::default();
    if let Some(rec) = state.doc_db.lookup(&path, None)
        && same_path(&rec.path, &path)
        && !rec.toc_collapsed.is_empty()
    {
        toc.set_collapsed_paths(rec.toc_collapsed.clone());
    }
    let tab = state.tabs.insert(Tab::Pdf(PdfTab {
        doc,
        view: rebased(view, &path),
        ui: PdfViewUiState::default(),
        toc,
        preview,
    }));
    document_opened(state, None, &path);
    tab
}

/// The open document for `path`, opening it when no tab shows it yet.
fn ensure_doc(state: &mut AppState, path: &Path, ctx: &egui::Context) -> DocId {
    match state.docs.find(path) {
        Some(doc) => doc,
        None => state.docs.insert(DocumentHandle::open(path, notifier(ctx))),
    }
}

// ---------------------------------------------------------------------------------------------
// Per-document memory
// ---------------------------------------------------------------------------------------------

/// How a newly opened document starts.
pub struct Remembered {
    /// The view to start with.
    pub view: ViewState,
    /// Folded table of contents entries to restore, if remembered.
    pub toc_collapsed: Option<Vec<Vec<String>>>,
    /// Whether a record was found (by path).
    pub found: bool,
}

/// The view a document opened from `path` (normalized) starts with: the remembered one if a
/// record has this path, else the top of the document at the configured zoom. Records found
/// only by content are applied later, when the fingerprint is known ([`poll_fingerprints`]).
pub fn remembered_view(state: &AppState, path: &Path) -> Remembered {
    match state.doc_db.lookup(path, None) {
        Some(rec) => Remembered {
            view: rebased(&rec.view, path),
            toc_collapsed: (!rec.toc_collapsed.is_empty()).then(|| rec.toc_collapsed.clone()),
            found: true,
        },
        None => {
            let mut view = ViewState::new(path.to_path_buf());
            view.zoom = state.config.default_zoom.to_zoom_mode();
            Remembered {
                view,
                toc_collapsed: None,
                found: false,
            }
        }
    }
}

/// Bookkeeping for a document that was just opened from `path` (normalized): it counts as used
/// now and its fingerprint is computed in the background, starting at the next
/// [`poll_fingerprints`]. `waiting_tab` is a tab that started without a remembered place; when
/// the fingerprint finds a record of the same content under another path, that place is
/// applied, unless the tab was moved by then.
pub fn document_opened(state: &mut AppState, waiting_tab: Option<TabId>, path: &Path) {
    let now = state.memory.now();
    state.memory.last_used.insert(path.to_path_buf(), now);
    if let Some(tab) = waiting_tab
        && let Some(pdf) = state.tabs.pdf(tab)
    {
        let initial = pdf.view.clone();
        state.memory.waiting.insert(
            tab,
            Waiting {
                path: path.to_path_buf(),
                initial,
            },
        );
    }
    if !state.memory.to_hash.iter().any(|p| p == path) {
        state.memory.to_hash.push(path.to_path_buf());
    }
}

/// Starts computing the fingerprint of `path` on a thread of its own (R-1), unless it is known
/// or already being computed. When the file's size and modification time equal those of its
/// record, the recorded fingerprint is taken without reading the file.
fn start_hashing(state: &mut AppState, path: &Path, ctx: &egui::Context) {
    let memory = &mut state.memory;
    if memory.fingerprints.contains_key(path) || !memory.hashing.insert(path.to_path_buf()) {
        return;
    }
    let known = state
        .doc_db
        .lookup(path, None)
        .filter(|rec| same_path(&rec.path, path))
        .and_then(|rec| {
            rec.fingerprint.clone().map(|fingerprint| Hashed {
                stamp: FileStamp {
                    size: rec.size,
                    mtime: rec.mtime,
                },
                fingerprint,
            })
        });
    let tx = memory.hash_tx.clone();
    let ctx = ctx.clone();
    let owned = path.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("fingerprint".into())
        .spawn(move || {
            let result = hash_file(&owned, known);
            // The receiver is gone only when the app is shutting down.
            let _ = tx.send(HashResult {
                path: owned,
                result,
            });
            ctx.request_repaint();
        });
    if let Err(err) = spawned {
        log::warn!("could not start a fingerprint thread: {err}");
        memory.hashing.remove(path);
    }
}

/// Runs on the fingerprint thread.
fn hash_file(path: &Path, known: Option<Hashed>) -> Result<Hashed, String> {
    let stamp = refdesk_core::stamp(path).map_err(|e| e.to_string())?;
    if let Some(known) = known
        && known.stamp == stamp
    {
        return Ok(known);
    }
    let started = std::time::Instant::now();
    let fingerprint = fingerprint_file(path).map_err(|e| e.to_string())?;
    log::debug!("fingerprint {}: {:?}", path.display(), started.elapsed());
    Ok(Hashed { stamp, fingerprint })
}

/// Starts the fingerprints of newly opened documents and takes the finished ones. For a tab
/// waiting on one, a record of the same content (a moved or renamed file) is applied if the tab
/// is still where it started. Returns whether a remembered place was applied. Call once per
/// frame; a finished fingerprint asks `ctx` for a frame.
pub fn poll_fingerprints(state: &mut AppState, ctx: &egui::Context) -> bool {
    for path in std::mem::take(&mut state.memory.to_hash) {
        // A document closed before its fingerprint started does not need one.
        if state.docs.find(&path).is_some() {
            start_hashing(state, &path, ctx);
        }
    }
    let mut applied = false;
    while let Ok(done) = state.memory.hash_rx.try_recv() {
        state.memory.hashing.remove(&done.path);
        let waiting: Vec<TabId> = state
            .memory
            .waiting
            .iter()
            .filter(|(_, w)| w.path == done.path)
            .map(|(t, _)| *t)
            .collect();
        let hashed = match done.result {
            Ok(hashed) => hashed,
            Err(err) => {
                log::debug!("no fingerprint for {}: {err}", done.path.display());
                for tab in waiting {
                    state.memory.waiting.remove(&tab);
                }
                continue;
            }
        };
        let record = state
            .doc_db
            .lookup(&done.path, Some(&hashed.fingerprint))
            .cloned();
        if state.docs.find(&done.path).is_some() {
            // The record gets the fingerprint at the next save.
            state.memory.db_dirty = true;
        }
        state.memory.fingerprints.insert(done.path.clone(), hashed);
        for tab in waiting {
            let Some(w) = state.memory.waiting.remove(&tab) else {
                continue;
            };
            let (Some(rec), Some(Tab::Pdf(pdf))) = (&record, state.tabs.get_mut(tab)) else {
                continue;
            };
            if untouched(&w.initial, &pdf.view) {
                pdf.view = rebased(&rec.view, &done.path);
                if !rec.toc_collapsed.is_empty() {
                    pdf.toc.set_collapsed_paths(rec.toc_collapsed.clone());
                }
                applied = true;
            }
        }
    }
    applied
}

/// Whether a view is still where it started: same zoom, no jump, and within a few points of the
/// start on the same page.
pub fn untouched(initial: &ViewState, now: &ViewState) -> bool {
    now.zoom == initial.zoom
        && now.history.len() == initial.history.len()
        && now.anchor.page == initial.anchor.page
        && (now.anchor.y - initial.anchor.y).abs() <= UNTOUCHED_TOLERANCE_PT
}

/// Keeps a remembered place inside a document with `page_count` pages (a new version at the
/// same path may be shorter): a place past the end moves to the top of the last page.
pub fn fit_view_to_document(view: &mut ViewState, page_count: usize) {
    if page_count > 0 && view.anchor.page as usize >= page_count {
        view.anchor = refdesk_core::Location::new(page_count as u32 - 1, 0.0, 0.0);
    }
}

/// `view` with every history entry pointing at `doc` (the file may have moved since).
fn rebased(view: &ViewState, doc: &Path) -> ViewState {
    ViewState {
        anchor: view.anchor,
        zoom: view.zoom,
        history: rebase_history(&view.history, doc),
    }
}

/// The same history with every place in document `doc`. `History` does not expose its entries,
/// so they are read by stepping back and forward on a copy.
fn rebase_history(history: &History, doc: &Path) -> History {
    let mut walk = history.clone();
    let mut index = 0;
    while walk.can_back() {
        let here = walk.current().clone();
        let _ = walk.back(here);
        index += 1;
    }
    let mut places = vec![walk.current().clone()];
    while walk.can_forward() {
        let here = walk.current().clone();
        match walk.forward(here) {
            Some(place) => places.push(place),
            None => break,
        }
    }
    if places.iter().all(|p| p.doc == doc) {
        return history.clone();
    }
    let moved = |p: &Place| Place {
        doc: doc.to_path_buf(),
        loc: p.loc,
    };
    let mut out = History::new(moved(&places[0]));
    for place in &places[1..] {
        let from = out.current().clone();
        out.jump(from, moved(place));
    }
    for _ in index..out.len().saturating_sub(1) {
        let here = out.current().clone();
        let _ = out.back(here);
    }
    out
}

/// Records where `tab` is in its document (SES-3). Nothing for other kinds of tab and for a
/// document that could not be opened (its old record stays as it was).
pub fn record_tab(state: &mut AppState, tab: TabId) {
    let Some(pdf) = state.tabs.pdf(tab) else {
        return;
    };
    let Some(doc) = state.docs.get(pdf.doc) else {
        return;
    };
    if matches!(doc.status(), DocStatus::Failed(_)) {
        return;
    }
    let path = doc.path().to_path_buf();
    let previous = state
        .doc_db
        .lookup(&path, None)
        .filter(|r| same_path(&r.path, &path))
        .cloned();
    let toc_collapsed = match doc.info() {
        Some(info) => pdf.toc.collapsed_paths(&info.outline),
        None => {
            let pending = pdf.toc.collapsed_paths(&Outline::default());
            if pending.is_empty() {
                previous
                    .as_ref()
                    .map(|r| r.toc_collapsed.clone())
                    .unwrap_or_default()
            } else {
                pending
            }
        }
    };
    let (fingerprint, size, mtime) = match state.memory.fingerprints.get(&path) {
        Some(h) => (Some(h.fingerprint.clone()), h.stamp.size, h.stamp.mtime),
        None => previous
            .as_ref()
            .map_or((None, 0, 0), |r| (r.fingerprint.clone(), r.size, r.mtime)),
    };
    let now = state.memory.now();
    let record = DocRecord {
        last_opened: state.memory.last_used.get(&path).copied().unwrap_or(now),
        path,
        fingerprint,
        size,
        mtime,
        view: pdf.view.clone(),
        toc_collapsed,
    };
    state.doc_db.record(record);
    state.memory.db_dirty = true;
    state.memory.recent = None;
}

/// Records every open document from the tab that most recently had the focus among those that
/// show it.
pub fn record_open_documents(state: &mut AppState) {
    note_focus(state);
    let order: Vec<TabId> = state.windows.iter().flat_map(|w| w.dock.tabs()).collect();
    let mut best: HashMap<DocId, (u64, TabId)> = HashMap::new();
    for tab in order {
        let Some(pdf) = state.tabs.pdf(tab) else {
            continue;
        };
        let seen = state.memory.focus_seen.get(&tab).copied().unwrap_or(0);
        let entry = best.entry(pdf.doc).or_insert((seen, tab));
        if seen > entry.0 {
            *entry = (seen, tab);
        }
    }
    for (_, tab) in best.into_values() {
        record_tab(state, tab);
    }
}

/// Records the documents of window `id` before it closes.
pub fn record_window(state: &mut AppState, id: WindowId) {
    let Some(w) = state.window_index(id) else {
        return;
    };
    for tab in state.windows[w].dock.tabs() {
        record_tab(state, tab);
    }
}

// ---------------------------------------------------------------------------------------------
// Recent documents
// ---------------------------------------------------------------------------------------------

/// The paths of the most recently opened documents, newest first. Quick open takes its recent
/// documents from here.
#[allow(dead_code)] // for quick open (WP-43), which takes a `fn(&AppState) -> Vec<PathBuf>`
pub fn recent_document_paths(state: &AppState) -> Vec<PathBuf> {
    state
        .doc_db
        .recent(RECENT_COUNT)
        .into_iter()
        .map(|r| r.path.clone())
        .collect()
}

/// The start page's list of recent documents. Whether each file exists is checked when the list
/// is built, not every frame; the list is rebuilt after `doc_db` changes.
pub fn recent_entries(state: &mut AppState) -> Arc<Vec<RecentEntry>> {
    if let Some(list) = &state.memory.recent {
        return Arc::clone(list);
    }
    let list: Arc<Vec<RecentEntry>> = Arc::new(
        state
            .doc_db
            .recent(RECENT_COUNT)
            .into_iter()
            .map(|r| RecentEntry::new(&r.path, r.last_opened, r.path.is_file()))
            .collect(),
    );
    state.memory.recent = Some(Arc::clone(&list));
    list
}

/// The recent folders that were projects, newest first, with whether each still exists (looked
/// at once, when the list is built).
pub fn recent_projects(state: &mut AppState) -> Arc<Vec<RecentProject>> {
    if let Some(list) = &state.memory.recent_projects {
        return Arc::clone(list);
    }
    let list: Arc<Vec<RecentProject>> = Arc::new(
        state
            .doc_db
            .recent_folders(usize::MAX)
            .into_iter()
            .filter_map(|f| {
                let name = f.project.clone()?;
                Some(RecentProject {
                    exists: refdesk_core::project::is_project(&f.path),
                    path: f.path.clone(),
                    name,
                })
            })
            .take(RECENT_FOLDER_COUNT)
            .collect(),
    );
    state.memory.recent_projects = Some(Arc::clone(&list));
    list
}

/// Everything the start page shows.
pub fn start_page(state: &mut AppState) -> StartPage {
    let shortcuts = START_PAGE_COMMANDS
        .iter()
        .filter_map(|id| crate::commands::command(id))
        .filter_map(|c| {
            c.shortcut.map(|s| {
                (
                    tr(c.name_key).to_owned(),
                    crate::commands::shortcut_label(&s),
                )
            })
        })
        .collect();
    let recent = recent_entries(state);
    let recent_folders: Vec<PathBuf> = state
        .doc_db
        .recent_folders(RECENT_FOLDER_COUNT)
        .into_iter()
        .filter(|f| f.project.is_none())
        .map(|f| f.path.clone())
        .collect();
    let recent_projects = recent_projects(state);
    // Once something was opened, the lists take the invitation's place.
    let first_run = state.first_run
        && recent.is_empty()
        && recent_folders.is_empty()
        && recent_projects.is_empty();
    StartPage {
        recent,
        recent_folders,
        recent_projects,
        shortcuts,
        now: state.memory.now(),
        first_run,
    }
}

// ---------------------------------------------------------------------------------------------
// Saving
// ---------------------------------------------------------------------------------------------

/// What the save timer decided for this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decision {
    /// Nothing to save.
    Idle,
    /// Something changed; save after this long unless it changes again.
    Wait(Duration),
    /// Save now.
    Save,
}

/// Decides when to save: [`SAVE_DELAY`] after the last change, once for a run of changes. Times
/// are seconds on any monotonic scale.
#[derive(Clone, Debug, Default)]
pub struct SaveTimer {
    since: Option<f64>,
}

impl SaveTimer {
    /// `dirty`: the state differs from what was saved. `changed`: it differs from the last call.
    pub fn update(&mut self, dirty: bool, changed: bool, now: f64) -> Decision {
        if !dirty {
            self.since = None;
            return Decision::Idle;
        }
        if changed || self.since.is_none() {
            self.since = Some(now);
        }
        let elapsed = now - self.since.unwrap_or(now);
        let delay = SAVE_DELAY.as_secs_f64();
        if elapsed >= delay {
            Decision::Save
        } else {
            Decision::Wait(Duration::from_secs_f64(delay - elapsed))
        }
    }

    /// The state was saved.
    pub fn saved(&mut self) {
        self.since = None;
    }

    /// Saving failed: try again after another delay.
    pub fn failed(&mut self, now: f64) {
        self.since = Some(now);
    }
}

/// Saves the session and the document records when they change (SES-5).
pub struct Saver {
    timer: SaveTimer,
    /// What is on disk.
    saved: Option<Session>,
    /// The session of the last tick.
    seen: Option<Session>,
}

impl Saver {
    /// A saver that knows `saved` is what the session file holds.
    pub fn new(saved: Option<Session>) -> Saver {
        Saver {
            timer: SaveTimer::default(),
            saved,
            seen: None,
        }
    }

    /// Runs once per frame at time `now` (seconds). Saves when the timer says so. Returns when
    /// the next frame is needed for a pending save; the caller schedules a repaint so the save
    /// is not held back by a quiet screen.
    pub fn tick(&mut self, state: &mut AppState, now: f64) -> Option<Duration> {
        state.paths.as_ref()?;
        note_focus(state);
        let current = to_session(state);
        let dirty = self.saved.as_ref() != Some(&current) || state.memory.db_dirty;
        let changed = self.seen.as_ref() != Some(&current);
        self.seen = Some(current);
        match self.timer.update(dirty, changed, now) {
            Decision::Idle => None,
            Decision::Wait(left) => Some(left),
            Decision::Save => {
                if self.save_now(state) {
                    None
                } else {
                    self.timer.failed(now);
                    Some(SAVE_DELAY)
                }
            }
        }
    }

    /// Records the open documents and writes `session.json` and `documents.json` now. Returns
    /// whether both were written (false when there is nowhere to save).
    pub fn save_now(&mut self, state: &mut AppState) -> bool {
        let Some(paths) = state.paths.clone() else {
            return false;
        };
        record_open_documents(state);
        let session = to_session(state);
        let ok = save_files(&paths, &session, &state.doc_db);
        if ok {
            self.saved = Some(session.clone());
            self.seen = Some(session);
            state.memory.db_dirty = false;
            self.timer.saved();
        }
        ok
    }
}

/// Writes both files; logs what failed.
fn save_files(paths: &Paths, session: &Session, db: &DocStateDb) -> bool {
    let mut ok = true;
    if let Err(err) = session.save(&paths.session_file()) {
        log::warn!(
            "could not save the session to {}: {err}",
            paths.session_file().display()
        );
        ok = false;
    }
    if let Err(err) = db.save(&paths.documents_file()) {
        log::warn!(
            "could not save the document records to {}: {err}",
            paths.documents_file().display()
        );
        ok = false;
    }
    ok
}

// ---------------------------------------------------------------------------------------------
// Start-up
// ---------------------------------------------------------------------------------------------

/// What the app starts with, read before the first window exists.
pub struct Startup {
    /// Where to save; `None` saves nothing.
    pub paths: Option<Paths>,
    /// The settings.
    pub config: Config,
    /// The document records.
    pub doc_db: DocStateDb,
    /// The last session.
    pub session: Session,
    /// `false` with `--no-restore`.
    pub restore: bool,
}

impl Startup {
    /// Reads the session and the document records under `paths`. Damaged files give empty
    /// values (the store keeps a `.bad` copy).
    pub fn load(paths: Paths, config: Config, restore: bool) -> Startup {
        Startup {
            session: Session::load(&paths.session_file()),
            doc_db: DocStateDb::load(&paths.documents_file()),
            paths: Some(paths),
            config,
            restore,
        }
    }

    /// Nothing remembered, nothing saved.
    #[cfg(test)]
    pub fn empty() -> Startup {
        Startup {
            paths: None,
            config: Config::default(),
            doc_db: DocStateDb::default(),
            session: Session::default(),
            restore: true,
        }
    }
}

/// Puts the start-up values into a fresh `state` and restores the session if allowed. Returns
/// the saver, which knows what the session file holds.
pub fn start(state: &mut AppState, startup: Startup, ctx: &egui::Context) -> Saver {
    let restore = should_restore(startup.restore, &startup.config);
    state.first_run = is_first_run(&startup.doc_db, &startup.session);
    state.textures =
        crate::views::textures::TextureCache::new((startup.config.texture_cache_mb as usize) << 20);
    let main = state.main_window().id;
    state
        .memory
        .set_initial_geometry(main, main_geometry(&startup.session));
    state.paths = startup.paths;
    state.config = startup.config;
    state.doc_db = startup.doc_db;
    // Restored comparisons start with the margins the last one used (DIFF-11).
    if let Some(paths) = &state.paths {
        state.prefs = refdesk_core::Prefs::load(&paths.prefs_file());
    }
    // Before any document opens: Markdown is laid out with the line length in effect (MD-8).
    crate::action::apply_markdown_line_length(state);
    if restore {
        restore_session_logged(state, &startup.session, ctx);
    }
    Saver::new(Some(startup.session))
}

/// Nothing is remembered yet: no document was ever opened, no folder, and there is no session to
/// restore. The start page then invites to "Getting Started" (WP-97).
pub fn is_first_run(doc_db: &DocStateDb, session: &Session) -> bool {
    doc_db.is_empty()
        && doc_db.recent_folders(1).is_empty()
        && session.tabs.is_empty()
        && session.workspace.is_none()
}

fn restore_session_logged(state: &mut AppState, session: &Session, ctx: &egui::Context) {
    let started = std::time::Instant::now();
    restore(state, session, ctx);
    log::debug!(
        "restored {} windows and {} tabs in {:?}",
        session.windows.len(),
        session.tabs.len(),
        started.elapsed()
    );
}

#[cfg(test)]
mod tests;
