//! The command palette (Ctrl+Shift+P, CMD-1) and quick open (Ctrl+P, CMD-2).
//!
//! One overlay with two lists. Which list, what is typed and which row is selected live in
//! [`PaletteState`] on the `AppState`. Everything that decides something is a plain function over
//! the state and tested without a window: matching and ranking ([`command_items`],
//! [`quick_items`]), moving the selection ([`move_selection`]), opening and closing
//! ([`toggle`]) and choosing a row ([`choose`]). [`show`] only reads the keys, draws and
//! calls those.
//!
//! The palette runs nothing itself: choosing a command queues what the command table says
//! ([`Command::run`]), choosing a tab queues `FocusTab`, choosing a file of the workspace or a
//! recent document queues `OpenFiles`. Structure changes therefore still happen only in
//! `dispatch` (rule R-6).
//!
//! Quick open lists the open tabs, then the files of the workspace folder (WS-6), then the
//! recent documents. The workspace may hold tens of thousands of files, so its part is not
//! worked out per frame: the files are prepared once per index and matched once per query
//! ([`sync_folder`]), and a query that only grew looks at the files that matched before.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align2, Color32, Context, CornerRadius, Id, Key, KeyboardShortcut, Modifiers, Response,
    ScrollArea, Sense, Stroke, TextEdit, TextStyle, Ui, vec2,
};

use crate::action::{Action, OpenTarget};
use crate::commands::{self, COMMANDS, Command};
use crate::i18n::{Lang, current_lang, lookup, tr};
use crate::overlays::fuzzy::{fuzzy_match, highlight_ranges};
use crate::state::{AppState, TabId, WindowId};
use crate::windows::tab_title;
use refdesk_core::{EntryKind, WorkspaceIndex};

/// Identifier of the command that opens the command palette.
pub const COMMANDS_COMMAND_ID: &str = "palette.commands";
/// Identifier of the command that opens quick open.
pub const QUICK_OPEN_COMMAND_ID: &str = "palette.quick_open";

/// How many executed commands are remembered for the empty-query order.
pub const MAX_RECENT_COMMANDS: usize = 10;
/// How many recent documents quick open lists at most.
pub const MAX_RECENT_DOCS: usize = 100;
/// How many files of the workspace quick open lists for an empty query; typing finds the rest.
pub const FOLDER_FIRST_FILES: usize = 50;
/// How many files of the workspace quick open lists for a query, best first.
pub const FOLDER_MATCHES: usize = 200;
/// How many rows PgUp / PgDn move.
pub const PAGE_ROWS: usize = 8;
/// How many focused tabs are remembered.
const MAX_FOCUS_HISTORY: usize = 200;
/// A match on the id of a command counts for less than one on its name.
const ID_PENALTY: i32 = 10;
/// A match on the file name counts for more than one on the rest of the path.
const NAME_BONUS: i32 = 30;

/// Which list the palette shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteMode {
    /// All commands of the command table.
    Commands,
    /// Open tabs, files of the workspace folder and recent documents.
    QuickOpen,
}

/// The palette while it is shown.
#[derive(Clone, Debug)]
pub struct OpenPalette {
    /// Which list it shows.
    pub mode: PaletteMode,
    /// The window it is drawn in.
    pub window: WindowId,
    /// What the user typed.
    pub query: String,
    /// Index of the selected row in the filtered list.
    pub selected: usize,
    /// Set when the selection moved by key: the list scrolls it into view once.
    scroll_to_selected: bool,
}

/// The palette state kept in `AppState`.
#[derive(Debug, Default)]
pub struct PaletteState {
    /// `Some` while the palette is shown.
    pub open: Option<OpenPalette>,
    /// Identifiers of the commands run from the palette, the latest first. Not saved.
    recent_commands: Vec<&'static str>,
    /// The tabs that had the focus, the latest first. Not saved.
    focus_history: Vec<TabId>,
    /// The files of the workspace and how they match the query (see [`sync_folder`]).
    folder: FolderCache,
}

impl PaletteState {
    /// Notes which tab has the focus now (for the order of quick open).
    pub fn note_focus(&mut self, focus: Option<TabId>) {
        let Some(tab) = focus else {
            return;
        };
        if self.focus_history.first() == Some(&tab) {
            return;
        }
        self.focus_history.retain(|t| *t != tab);
        self.focus_history.insert(0, tab);
        self.focus_history.truncate(MAX_FOCUS_HISTORY);
    }

    /// Notes that a command was run from the palette.
    fn note_command(&mut self, id: &'static str) {
        self.recent_commands.retain(|c| *c != id);
        self.recent_commands.insert(0, id);
        self.recent_commands.truncate(MAX_RECENT_COMMANDS);
    }

    /// Commands run from the palette, the latest first.
    pub fn recent_commands(&self) -> &[&'static str] {
        &self.recent_commands
    }
}

/// Where quick open takes the recent documents from. Called with the state each time the list is
/// built, so it should be cheap (no file access).
pub type RecentDocuments<'a> = &'a dyn Fn(&AppState) -> Vec<PathBuf>;

/// The recent-documents source until the session work provides one: there are none.
///
/// To attach the real list, pass a function that returns the paths of the recently opened
/// documents, most recent first, in `windows::show_window` where this one is passed.
#[cfg(test)]
pub fn no_recent_documents(_: &AppState) -> Vec<PathBuf> {
    Vec::new()
}

// ------------------------------------------------------------------------------------------------
// Opening and closing
// ------------------------------------------------------------------------------------------------

/// What the commands that open the palette do (`Action::ShowPalette`): open it on the focused
/// window, or close it when it already shows this list, or switch it to this list.
pub fn toggle(state: &mut AppState, mode: PaletteMode, ctx: &Context) {
    match &mut state.palette.open {
        Some(open) if open.mode == mode => close(state, ctx),
        Some(open) => {
            open.mode = mode;
            open.query.clear();
            open.selected = 0;
            open.scroll_to_selected = true;
        }
        None => {
            let window = state.focused_window().id;
            state.palette.open = Some(OpenPalette {
                mode,
                window,
                query: String::new(),
                selected: 0,
                scroll_to_selected: true,
            });
        }
    }
}

/// Closes the palette and lets go of the keyboard: the text field of the palette is not drawn any
/// more, but egui would keep it focused for one more frame and the shortcuts would not work.
fn close(state: &mut AppState, ctx: &Context) {
    state.palette.open = None;
    ctx.memory_mut(|m| m.stop_text_input());
}

/// Keeps the palette state in step with the rest of the state; `dispatch` calls it after every
/// action. Remembers the focus, and closes a palette whose window is gone.
pub fn after_dispatch(state: &mut AppState) {
    state.palette.note_focus(state.focus);
    let gone = state
        .palette
        .open
        .as_ref()
        .is_some_and(|open| !state.windows.iter().any(|w| w.id == open.window));
    if gone {
        state.palette.open = None;
    }
}

// ------------------------------------------------------------------------------------------------
// Selection
// ------------------------------------------------------------------------------------------------

/// A movement of the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// One row up.
    Up,
    /// One row down.
    Down,
    /// [`PAGE_ROWS`] rows up.
    PageUp,
    /// [`PAGE_ROWS`] rows down.
    PageDown,
    /// The first row.
    Home,
    /// The last row.
    End,
}

/// The selection after a step in a list of `len` rows. It stops at both ends; it does not wrap.
pub fn move_selection(selected: usize, len: usize, step: Step) -> usize {
    if len == 0 {
        return 0;
    }
    let last = len - 1;
    let current = selected.min(last);
    match step {
        Step::Up => current.saturating_sub(1),
        Step::Down => (current + 1).min(last),
        Step::PageUp => current.saturating_sub(PAGE_ROWS),
        Step::PageDown => (current + PAGE_ROWS).min(last),
        Step::Home => 0,
        Step::End => last,
    }
}

/// The selection brought inside a list of `len` rows (after the list got shorter).
pub fn clamp_selection(selected: usize, len: usize) -> usize {
    selected.min(len.saturating_sub(1))
}

// ------------------------------------------------------------------------------------------------
// The lists
// ------------------------------------------------------------------------------------------------

/// One row of the command list.
pub struct CommandItem {
    /// The row of the command table.
    pub command: &'static Command,
    /// The name in the language of the list.
    pub name: String,
    /// The name of the menu the command is in, in the same language.
    pub menu: String,
    /// Whether the command can run now; disabled ones are shown dimmed.
    pub enabled: bool,
    /// Characters of `name` that matched the query (indices into `name.chars()`).
    pub name_positions: Vec<usize>,
    /// How well the row matches; the list is sorted by it.
    pub score: i32,
}

fn text(lang: Lang, key: &'static str) -> &'static str {
    lookup(lang, key).unwrap_or(key)
}

/// Every command of the table that matches `query`, best first. The query is matched against the
/// name in `lang`, the English name and the identifier, so `zoom` finds "확대" in the Korean UI.
/// With an empty query the commands run most recently (`recent`, latest first) come first and the
/// others follow in table order; otherwise equal scores keep table order.
pub fn command_items(
    state: &AppState,
    lang: Lang,
    query: &str,
    recent: &[&'static str],
) -> Vec<CommandItem> {
    let mut items: Vec<CommandItem> = COMMANDS
        .iter()
        .filter(|command| !commands::hidden(command.id))
        .filter_map(|command| {
            let name = text(lang, command.name_key);
            let english = text(Lang::En, command.name_key);
            let on_name = fuzzy_match(query, name);
            let scores = [
                on_name.as_ref().map(|m| m.score),
                fuzzy_match(query, english).map(|m| m.score),
                fuzzy_match(query, command.id).map(|m| m.score - ID_PENALTY),
            ];
            let score = scores.into_iter().flatten().max()?;
            Some(CommandItem {
                command,
                name: name.to_owned(),
                menu: text(lang, command.menu.name_key()).to_owned(),
                enabled: (command.enabled)(state),
                name_positions: on_name.map(|m| m.positions).unwrap_or_default(),
                score,
            })
        })
        .collect();
    if query.trim().is_empty() {
        // Stable: commands that were not run recently stay in table order.
        items.sort_by_key(|item| {
            recent
                .iter()
                .position(|id| *id == item.command.id)
                .unwrap_or(usize::MAX)
        });
    } else {
        items.sort_by_key(|item| Reverse(item.score));
    }
    items
}

/// What a row of quick open stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickTarget {
    /// A tab that is open.
    Tab(TabId),
    /// A file of the workspace folder that is not open; choosing it opens it (WS-6).
    Folder(PathBuf),
    /// "N more files in the folder": a line that only says typing finds them.
    FolderMore(usize),
    /// A document that is not open; choosing it opens it.
    Recent(PathBuf),
}

/// One row of quick open.
#[derive(Clone, Debug)]
pub struct QuickItem {
    /// What choosing the row does.
    pub target: QuickTarget,
    /// The file name (the tab title for a tab).
    pub name: String,
    /// The full path; the path relative to the workspace folder for a file of the folder.
    pub path: String,
    /// Index in `AppState::windows` of the window holding the tab; `None` for the others.
    pub window: Option<usize>,
    /// Characters of `name` that matched (indices into `name.chars()`).
    pub name_positions: Vec<usize>,
    /// Characters of `path` that matched.
    pub path_positions: Vec<usize>,
    /// How well the row matches; the list is sorted by it.
    pub score: i32,
}

/// The PDF tabs in the order of an empty query: those that had the focus most recently first, then
/// the ones that never had it (window order), and the tab with the focus now last. With the
/// focus on tab B and A before it, the top row is A: Ctrl+P, Enter switches back and forth.
fn tabs_by_recent_focus(state: &AppState) -> Vec<(usize, TabId)> {
    let all: Vec<(usize, TabId)> = state
        .windows
        .iter()
        .enumerate()
        .flat_map(|(w, window)| window.dock.tabs().into_iter().map(move |t| (w, t)))
        .filter(|(_, t)| state.tabs.pdf(*t).is_some())
        .collect();
    let rank = |tab: TabId| state.palette.focus_history.iter().position(|t| *t == tab);
    let mut ordered: Vec<(usize, TabId)> = all
        .iter()
        .copied()
        .filter(|(_, t)| Some(*t) != state.focus)
        .collect();
    // Stable: tabs without a place in the history keep window order, after the others.
    ordered.sort_by_key(|(_, t)| rank(*t).unwrap_or(usize::MAX));
    ordered.extend(all.into_iter().filter(|(_, t)| Some(*t) == state.focus));
    ordered
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// How well `query` matches a row with this file name and path: the file name counts for more
/// than the rest of the path. The score and the matched characters of each.
fn match_name_and_path(
    query: &str,
    name: &str,
    path: &str,
) -> Option<(i32, Vec<usize>, Vec<usize>)> {
    let on_name = fuzzy_match(query, name);
    let on_path = fuzzy_match(query, path);
    let score = [
        on_name.as_ref().map(|m| m.score + NAME_BONUS),
        on_path.as_ref().map(|m| m.score),
    ]
    .into_iter()
    .flatten()
    .max()?;
    Some((
        score,
        on_name.map(|m| m.positions).unwrap_or_default(),
        on_path.map(|m| m.positions).unwrap_or_default(),
    ))
}

/// Scores one row.
fn quick_item(
    target: QuickTarget,
    window: Option<usize>,
    name: String,
    path: String,
    query: &str,
) -> Option<QuickItem> {
    let (score, name_positions, path_positions) = match_name_and_path(query, &name, &path)?;
    Some(QuickItem {
        target,
        name,
        path,
        window,
        name_positions,
        path_positions,
        score,
    })
}

// --- the files of the workspace (WS-6) -------------------------------------------------------

/// One PDF file of the workspace, ready for matching.
#[derive(Debug)]
struct FolderFile {
    /// Its entry in the index.
    entry: u32,
    abs: PathBuf,
    name: String,
    /// The path relative to the workspace folder.
    rel: String,
    /// `rel` folded like [`search_key`], for the quick containment test.
    folded: String,
}

/// The files of one workspace index, in index order (the order of the tree).
#[derive(Debug)]
struct FolderFiles {
    index: Arc<WorkspaceIndex>,
    files: Vec<FolderFile>,
}

impl FolderFiles {
    fn new(index: &Arc<WorkspaceIndex>) -> FolderFiles {
        let files = index
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.kind == EntryKind::Pdf)
            .map(|(i, e)| {
                let rel = e.rel_path.display().to_string();
                FolderFile {
                    entry: i as u32,
                    abs: index.abs_path(i as u32),
                    name: e.name.clone(),
                    folded: rel.chars().map(fold_char).collect(),
                    rel,
                }
            })
            .collect();
        FolderFiles {
            index: Arc::clone(index),
            files,
        }
    }
}

/// A file of the workspace that matched a query.
#[derive(Clone, Debug)]
struct FolderHit {
    /// Position in `FolderFiles::files`.
    file: u32,
    score: i32,
    name_positions: Vec<usize>,
    path_positions: Vec<usize>,
}

/// The files that matched one query, best first.
#[derive(Debug)]
struct FolderSearch {
    /// The query as [`search_key`] gives it.
    key: String,
    hits: Arc<Vec<FolderHit>>,
}

/// The workspace part of quick open, kept between frames.
#[derive(Debug, Default)]
struct FolderCache {
    files: Option<Arc<FolderFiles>>,
    search: Option<FolderSearch>,
}

/// A character compared without regard to case, as the fuzzy matcher compares it.
fn fold_char(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// The query as the matcher reads it: folded, without white space. Two queries with the same
/// key match the same files with the same scores.
fn search_key(query: &str) -> String {
    query
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(fold_char)
        .collect()
}

/// Whether the characters of `needle` occur in `hay` in order.
fn is_subsequence(needle: &str, hay: &str) -> bool {
    let mut rest = hay.chars();
    needle.chars().all(|n| rest.any(|h| h == n))
}

/// Matches `query` (whose [`search_key`] is `key`) against the files at `candidates`, best
/// first; equal scores keep index order. An empty query matches every candidate with score 0.
fn search_files(
    files: &FolderFiles,
    query: &str,
    key: &str,
    candidates: impl Iterator<Item = u32>,
) -> Vec<FolderHit> {
    let mut hits: Vec<FolderHit> = candidates
        .filter_map(|i| {
            let file = files.files.get(i as usize)?;
            if key.is_empty() {
                return Some(FolderHit {
                    file: i,
                    score: 0,
                    name_positions: Vec::new(),
                    path_positions: Vec::new(),
                });
            }
            // The cheap test first: most files do not contain the query at all.
            if !is_subsequence(key, &file.folded) {
                return None;
            }
            let (score, name_positions, path_positions) =
                match_name_and_path(query, &file.name, &file.rel)?;
            Some(FolderHit {
                file: i,
                score,
                name_positions,
                path_positions,
            })
        })
        .collect();
    hits.sort_by_key(|h| (Reverse(h.score), h.file));
    hits
}

/// Brings the workspace part of quick open up to date with the workspace `index` and `query`.
/// The files are prepared again only for another index, and matched again only when the query
/// changed; a query that extends the previous one only looks at the files that matched it.
/// Without a workspace the part is empty.
pub fn sync_folder(palette: &mut PaletteState, index: Option<&Arc<WorkspaceIndex>>, query: &str) {
    let cache = &mut palette.folder;
    let Some(index) = index else {
        *cache = FolderCache::default();
        return;
    };
    let files = match &cache.files {
        Some(files) if Arc::ptr_eq(&files.index, index) => Arc::clone(files),
        _ => {
            let files = Arc::new(FolderFiles::new(index));
            cache.files = Some(Arc::clone(&files));
            cache.search = None;
            files
        }
    };
    let key = search_key(query);
    if cache.search.as_ref().is_some_and(|s| s.key == key) {
        return;
    }
    let hits = match &cache.search {
        // Whatever matches the longer query matched the shorter one.
        Some(prev) if !prev.key.is_empty() && key.starts_with(&prev.key) => {
            let mut before: Vec<u32> = prev.hits.iter().map(|h| h.file).collect();
            before.sort_unstable();
            search_files(&files, query, &key, before.into_iter())
        }
        _ => search_files(&files, query, &key, 0..files.files.len() as u32),
    };
    cache.search = Some(FolderSearch {
        key,
        hits: Arc::new(hits),
    });
}

/// The finished index of the workspace, if a folder is open.
fn workspace_index(state: &AppState) -> Option<Arc<WorkspaceIndex>> {
    state.workspace.as_ref().and_then(|w| w.scan.index())
}

/// The rows of the workspace part for `query`, without the documents `open` in tabs: the first
/// [`FOLDER_FIRST_FILES`] files in tree order and a line for the rest for an empty query, else
/// the best [`FOLDER_MATCHES`]. Uses what [`sync_folder`] prepared.
fn folder_items(state: &AppState, query: &str, open: &[&Path]) -> Vec<QuickItem> {
    let cache = &state.palette.folder;
    let Some(files) = &cache.files else {
        return Vec::new();
    };
    let key = search_key(query);
    let computed;
    let hits: &[FolderHit] = match &cache.search {
        Some(search) if search.key == key => &search.hits,
        // Not prepared for this query (only when called out of turn): match now.
        _ => {
            computed = search_files(files, query, &key, 0..files.files.len() as u32);
            &computed
        }
    };
    let root = &files.index.root;
    let open_entries: HashSet<u32> = open
        .iter()
        .filter_map(|p| files.index.find(p.strip_prefix(root).ok()?))
        .collect();
    let limit = if key.is_empty() {
        FOLDER_FIRST_FILES
    } else {
        FOLDER_MATCHES
    };
    let mut items = Vec::new();
    let mut more = 0;
    for hit in hits {
        let Some(file) = files.files.get(hit.file as usize) else {
            continue;
        };
        if open_entries.contains(&file.entry) {
            continue;
        }
        if items.len() == limit {
            more += 1;
            if !key.is_empty() {
                break;
            }
            continue;
        }
        items.push(QuickItem {
            target: QuickTarget::Folder(file.abs.clone()),
            name: file.name.clone(),
            path: file.rel.clone(),
            window: None,
            name_positions: hit.name_positions.clone(),
            path_positions: hit.path_positions.clone(),
            score: hit.score,
        });
    }
    if key.is_empty() && more > 0 {
        items.push(QuickItem {
            target: QuickTarget::FolderMore(more),
            name: tr("palette.folder_more").replace("{n}", &more.to_string()),
            path: String::new(),
            window: None,
            name_positions: Vec::new(),
            path_positions: Vec::new(),
            score: 0,
        });
    }
    items
}

/// Whether `path` is a file of the workspace that [`sync_folder`] prepared.
fn in_folder(state: &AppState, path: &Path) -> bool {
    state.palette.folder.files.as_ref().is_some_and(|files| {
        path.strip_prefix(&files.index.root)
            .ok()
            .and_then(|rel| files.index.find(rel))
            .is_some()
    })
}

/// The rows of quick open that match `query`, in three parts: the open tabs, the files of the
/// workspace folder that are not open ([`folder_items`]), the recent documents that are neither
/// open nor in the folder. With an empty query the tabs are ordered "latest focus first, current
/// tab last" (see [`tabs_by_recent_focus`]) and `recent` as given; otherwise each part is best
/// score first with equal scores in that same order. At most [`MAX_RECENT_DOCS`] recent
/// documents are listed.
pub fn quick_items(state: &AppState, query: &str, recent: &[PathBuf]) -> Vec<QuickItem> {
    let searching = !query.trim().is_empty();
    let by_score = |items: &mut Vec<QuickItem>| {
        if searching {
            items.sort_by_key(|item| Reverse(item.score));
        }
    };
    let mut items: Vec<QuickItem> = Vec::new();
    for (window, tab) in tabs_by_recent_focus(state) {
        let path = state
            .tabs
            .pdf(tab)
            .and_then(|pdf| state.docs.get(pdf.doc))
            .map(|doc| doc.path().display().to_string())
            .unwrap_or_default();
        items.extend(quick_item(
            QuickTarget::Tab(tab),
            Some(window),
            tab_title(state, tab),
            path,
            query,
        ));
    }
    by_score(&mut items);
    let open_paths: Vec<&Path> = state
        .tabs
        .iter()
        .filter_map(|(_, tab)| match tab {
            crate::state::Tab::Pdf(pdf) => state.docs.get(pdf.doc).map(|d| d.path()),
            // A document that is open only inside a comparison stays in the other parts, so it
            // can still be opened as a tab of its own.
            crate::state::Tab::Diff(_) | crate::state::Tab::Start | crate::state::Tab::Help(_) => {
                None
            }
        })
        .collect();
    items.extend(folder_items(state, query, &open_paths));
    let mut recents: Vec<QuickItem> = recent
        .iter()
        .filter(|p| !open_paths.contains(&p.as_path()) && !in_folder(state, p))
        .take(MAX_RECENT_DOCS)
        .filter_map(|path| {
            quick_item(
                QuickTarget::Recent(path.clone()),
                None,
                file_name_of(path),
                path.display().to_string(),
                query,
            )
        })
        .collect();
    by_score(&mut recents);
    items.extend(recents);
    items
}

/// The rows of whichever list is shown.
enum Items {
    Commands(Vec<CommandItem>),
    Quick(Vec<QuickItem>),
}

impl Items {
    fn len(&self) -> usize {
        match self {
            Items::Commands(items) => items.len(),
            Items::Quick(items) => items.len(),
        }
    }
}

/// The rows of the list in `mode` for `query`. For quick open the workspace part is brought up
/// to date first ([`sync_folder`]).
fn build_items(
    state: &mut AppState,
    lang: Lang,
    mode: PaletteMode,
    query: &str,
    recent: RecentDocuments<'_>,
) -> Items {
    if mode == PaletteMode::QuickOpen {
        let index = workspace_index(state);
        sync_folder(&mut state.palette, index.as_ref(), query);
    }
    match mode {
        PaletteMode::Commands => Items::Commands(command_items(
            state,
            lang,
            query,
            state.palette.recent_commands(),
        )),
        PaletteMode::QuickOpen => Items::Quick(quick_items(state, query, &recent(state))),
    }
}

// ------------------------------------------------------------------------------------------------
// Choosing
// ------------------------------------------------------------------------------------------------

/// Runs row `index` of the list the palette shows: closes the palette and queues the row's action.
/// Returns false, leaving the palette open, when there is no such row or the command cannot run
/// now.
pub fn choose(
    state: &mut AppState,
    ctx: &Context,
    lang: Lang,
    recent: RecentDocuments<'_>,
    index: usize,
    queue: &mut Vec<Action>,
) -> bool {
    let Some((mode, query)) = state
        .palette
        .open
        .as_ref()
        .map(|o| (o.mode, o.query.clone()))
    else {
        return false;
    };
    let items = build_items(state, lang, mode, &query, recent);
    let action = match items {
        Items::Commands(items) => {
            let Some(item) = items.get(index) else {
                return false;
            };
            if !item.enabled {
                return false;
            }
            state.palette.note_command(item.command.id);
            item.command.run(state)
        }
        Items::Quick(items) => match items.get(index).map(|item| &item.target) {
            None | Some(QuickTarget::FolderMore(_)) => return false,
            Some(QuickTarget::Tab(tab)) => Some(Action::FocusTab(*tab)),
            // An ordinary tab, not a preview one: quick open is not the explorer.
            Some(QuickTarget::Folder(path) | QuickTarget::Recent(path)) => {
                Some(Action::OpenFiles(vec![OpenTarget {
                    path: path.clone(),
                    page: None,
                }]))
            }
        },
    };
    close(state, ctx);
    queue.extend(action);
    true
}

// ------------------------------------------------------------------------------------------------
// Keys and drawing
// ------------------------------------------------------------------------------------------------

/// The keys of one frame that the palette reacts to.
#[derive(Default)]
struct Keys {
    /// A shortcut that opens a palette: the same one closes it, the other switches to its list.
    toggle: Option<PaletteMode>,
    close: bool,
    run: bool,
    steps: Vec<Step>,
}

/// Takes the palette's keys out of this frame's input, so the text field and the views behind do
/// not see them. Home and End move the selection here, not the text cursor.
fn read_keys(ctx: &Context) -> Keys {
    let mut bindings: Vec<(KeyboardShortcut, PaletteMode)> = [
        (COMMANDS_COMMAND_ID, PaletteMode::Commands),
        (QUICK_OPEN_COMMAND_ID, PaletteMode::QuickOpen),
    ]
    .into_iter()
    .filter_map(|(id, mode)| commands::command(id).map(|c| (c, mode)))
    .flat_map(|(c, mode)| c.all_shortcuts().map(move |s| (s, mode)))
    .collect();
    // `consume_shortcut` ignores an extra Shift: Ctrl+Shift+P must be asked before Ctrl+P.
    bindings.sort_by_key(|(s, _)| Reverse(u8::from(s.modifiers.shift) + u8::from(s.modifiers.alt)));

    ctx.input_mut(|input| {
        let mut keys = Keys::default();
        for (shortcut, mode) in &bindings {
            if input.consume_shortcut(shortcut) {
                keys.toggle = Some(*mode);
                break;
            }
        }
        keys.close = input.consume_key(Modifiers::NONE, Key::Escape);
        keys.run = input.consume_key(Modifiers::NONE, Key::Enter);
        for (key, step) in [
            (Key::ArrowUp, Step::Up),
            (Key::ArrowDown, Step::Down),
            (Key::PageUp, Step::PageUp),
            (Key::PageDown, Step::PageDown),
            (Key::Home, Step::Home),
            (Key::End, Step::End),
        ] {
            if input.consume_key(Modifiers::NONE, key) {
                keys.steps.push(step);
            }
        }
        keys
    })
}

const ROW_HEIGHT: f32 = 26.0;
const ROW_PADDING: f32 = 8.0;
const PALETTE_WIDTH: f32 = 600.0;
const LIST_MAX_HEIGHT: f32 = 360.0;
const TOP_OFFSET: f32 = 70.0;

/// A row ready to draw.
struct Row {
    name: String,
    name_positions: Vec<usize>,
    /// Dimmed text after the name (the path in quick open) and its matched characters.
    detail: Option<(String, Vec<usize>)>,
    /// Dimmed text at the right edge.
    right: String,
    enabled: bool,
}

fn rows(state: &AppState, items: &Items) -> Vec<Row> {
    match items {
        Items::Commands(items) => items
            .iter()
            .map(|item| {
                let right = match item.command.shortcut {
                    Some(shortcut) => format!(
                        "{}  {}",
                        item.menu,
                        crate::commands::shortcut_label(&shortcut)
                    ),
                    None => item.menu.clone(),
                };
                Row {
                    name: item.name.clone(),
                    name_positions: item.name_positions.clone(),
                    detail: None,
                    right,
                    enabled: item.enabled,
                }
            })
            .collect(),
        Items::Quick(items) => items
            .iter()
            .map(|item| {
                let right = match (&item.target, item.window) {
                    (QuickTarget::Recent(_), _) => tr("palette.recent").to_owned(),
                    (QuickTarget::Folder(_), _) => tr("palette.folder").to_owned(),
                    (QuickTarget::Tab(_), Some(w)) if state.windows.len() > 1 => {
                        tr("palette.window_n").replace("{n}", &(w + 1).to_string())
                    }
                    _ => String::new(),
                };
                let more = matches!(item.target, QuickTarget::FolderMore(_));
                Row {
                    name: item.name.clone(),
                    name_positions: item.name_positions.clone(),
                    detail: (!more).then(|| (item.path.clone(), item.path_positions.clone())),
                    right,
                    enabled: !more,
                }
            })
            .collect(),
    }
}

fn append_highlighted(
    job: &mut LayoutJob,
    text: &str,
    positions: &[usize],
    plain: &TextFormat,
    lit: &TextFormat,
) {
    for (range, highlighted) in highlight_ranges(text, positions) {
        let part = text.get(range).unwrap_or_default();
        job.append(part, 0.0, if highlighted { lit } else { plain }.clone());
    }
}

/// Draws one row and returns its click response.
fn draw_row(ui: &mut Ui, row: &Row, selected: bool, scroll_to_it: bool) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    if scroll_to_it {
        response.scroll_to_me(None);
    }
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let visuals = ui.visuals();
    let weak = visuals.weak_text_color();
    let plain_color = if row.enabled {
        visuals.text_color()
    } else {
        weak
    };
    let lit_color = if row.enabled {
        visuals.strong_text_color()
    } else {
        weak
    };
    let underline = Stroke::new(1.0, visuals.hyperlink_color);
    let background = if selected {
        Some(visuals.selection.bg_fill)
    } else if response.hovered() {
        Some(visuals.widgets.hovered.weak_bg_fill)
    } else {
        None
    };
    let font = TextStyle::Body.resolve(ui.style());

    let painter = ui.painter();
    if let Some(fill) = background {
        painter.rect_filled(rect, CornerRadius::same(4), fill);
    }
    let right = painter.layout_no_wrap(row.right.clone(), font.clone(), weak);
    let name_width = (rect.width() - right.size().x - 3.0 * ROW_PADDING).max(40.0);

    let format = |color: Color32, underline: Stroke| TextFormat {
        font_id: font.clone(),
        color,
        underline,
        ..Default::default()
    };
    let mut job = LayoutJob::default();
    job.wrap.max_width = name_width;
    job.wrap.max_rows = 1;
    append_highlighted(
        &mut job,
        &row.name,
        &row.name_positions,
        &format(plain_color, Stroke::NONE),
        &format(lit_color, underline),
    );
    if let Some((detail, positions)) = &row.detail {
        job.append("  ", 0.0, format(weak, Stroke::NONE));
        append_highlighted(
            &mut job,
            detail,
            positions,
            &format(weak, Stroke::NONE),
            &format(lit_color, underline),
        );
    }
    let galley = painter.layout_job(job);
    let left_top = rect.left_center() + vec2(ROW_PADDING, -galley.size().y / 2.0);
    painter.galley(left_top, galley, plain_color);
    let right_top =
        rect.right_center() + vec2(-ROW_PADDING - right.size().x, -right.size().y / 2.0);
    painter.galley(right_top, right, weak);
    response
}

/// Draws the palette if it is open on window `window_index`, and handles its keys. The window
/// calls this before it draws its own content, so the palette takes its keys first.
pub fn show(
    ctx: &Context,
    state: &mut AppState,
    window_index: usize,
    queue: &mut Vec<Action>,
    recent: RecentDocuments<'_>,
) {
    let Some(window_id) = state.windows.get(window_index).map(|w| w.id) else {
        return;
    };
    let Some(open) = state
        .palette
        .open
        .as_ref()
        .filter(|o| o.window == window_id)
    else {
        return;
    };
    let lang = current_lang();
    let mode = open.mode;
    let mut query = open.query.clone();
    let mut selected = open.selected;
    let mut scroll_to_selected = open.scroll_to_selected;

    let keys = read_keys(ctx);
    if let Some(mode) = keys.toggle
        && let Some(action) = palette_command_action(state, mode)
    {
        queue.push(action);
    }
    if keys.close {
        close(state, ctx);
        return;
    }
    let mut items = build_items(state, lang, mode, &query, recent);
    for step in &keys.steps {
        selected = move_selection(selected, items.len(), *step);
        scroll_to_selected = true;
    }
    if keys.run {
        let index = clamp_selection(selected, items.len());
        if choose(state, ctx, lang, recent, index, queue) {
            return;
        }
    }

    let id = Id::unique(("palette", window_id));
    let width = PALETTE_WIDTH
        .min(ctx.content_rect().width() - 32.0)
        .max(200.0);
    let modal = egui::Modal::new(id)
        .area(egui::Modal::default_area(id).anchor(Align2::CENTER_TOP, vec2(0.0, TOP_OFFSET)));
    let response = modal.show(ctx, |ui| {
        ui.set_width(width);
        let hint = match mode {
            PaletteMode::Commands => tr("palette.hint_commands"),
            PaletteMode::QuickOpen => tr("palette.hint_quick_open"),
        };
        let edit = ui.add(
            TextEdit::singleline(&mut query)
                .hint_text(hint)
                .desired_width(f32::INFINITY),
        );
        // The text field keeps the keyboard for as long as the palette is open.
        edit.request_focus();
        if edit.changed() {
            selected = 0;
            scroll_to_selected = true;
            items = build_items(state, lang, mode, &query, recent);
        }
        let selected_now = clamp_selection(selected, items.len());
        let rows = rows(state, &items);
        ui.add_space(4.0);
        let mut clicked = None;
        if rows.is_empty() {
            ui.weak(tr("palette.no_match"));
        }
        ScrollArea::vertical()
            .max_height(LIST_MAX_HEIGHT)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (index, row) in rows.iter().enumerate() {
                    let is_selected = index == selected_now;
                    let response =
                        draw_row(ui, row, is_selected, is_selected && scroll_to_selected);
                    if response.clicked() {
                        clicked = Some(index);
                    }
                }
            });
        clicked
    });

    let clicked = response.inner;
    let outside = response.backdrop_response.clicked();
    // Write the typed text and the selection back before anything reads them.
    if let Some(open) = &mut state.palette.open {
        open.query = query;
        open.selected = clicked.unwrap_or(selected);
        open.scroll_to_selected = false;
    }
    if outside {
        close(state, ctx);
    } else if let Some(index) = clicked {
        choose(state, ctx, lang, recent, index, queue);
    }
}

/// The action of the command that opens the palette in `mode`.
fn palette_command_action(state: &AppState, mode: PaletteMode) -> Option<Action> {
    let id = match mode {
        PaletteMode::Commands => COMMANDS_COMMAND_ID,
        PaletteMode::QuickOpen => QUICK_OPEN_COMMAND_ID,
    };
    commands::command(id)?.run(state)
}

#[cfg(test)]
mod tests;
