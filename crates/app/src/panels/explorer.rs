//! The file explorer (WS-2 – WS-5, WS-9 – WS-11): the folder tree of the workspace in the upper
//! section of the sidebar.
//!
//! The workspace (`AppState::workspace`) is one for the whole application and its index is
//! shared by every window; folding, filter and scroll are per window ([`ExplorerState`]).
//! Everything that decides something is a plain function or a method of [`ExplorerState`] that
//! does not touch egui, so it is tested without a window (rule R-10): which rows are visible,
//! what the filter matches, which folders open to show the current document, where to scroll,
//! how the folding is saved and restored. The drawing functions only show those results and turn
//! clicks into [`Action`]s.
//!
//! Opening a file goes through one place: [`open_action`] makes the [`Action::OpenFromExplorer`]
//! for a click (whose kind [`crate::action::explorer_click`] decides), a key ([`tree_key`]) or
//! an entry of the right-click menu ([`EXPLORER_MENU`]). Copying a path and showing a folder in
//! the file manager go through [`ExplorerServices`], which tests replace.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use egui::{
    EventFilter, FocusDirection, Id, Key, Modifiers, Pos2, Rect, RichText, ScrollArea, Sense,
    StrokeKind, TextEdit, TextStyle, Ui, WidgetInfo,
};
use refdesk_core::{
    EntryKind, ScanLimits, ScanOptions, WorkspaceIndex, WorkspaceScan, WorkspaceWatcher,
};

use crate::action::{Action, ExplorerOpen, explorer_click, notifier};
use crate::i18n::tr;
use crate::panels::project::{self, ProjectAction};
use crate::panels::toc::{Fold, match_ranges, scroll_target, title_job, triangle};
use crate::session;
use crate::state::{AppState, WatchState, WindowId, Workspace, normalize_path};

/// Each level of nesting moves a row this far to the right.
const INDENT: f32 = 12.0;
/// Rows nested deeper than this are not indented any further, so they stay readable.
const MAX_INDENT_DEPTH: u16 = 16;
/// Height of the explorer section's body when it shows one line instead of a tree.
pub const ONE_LINE_BODY_H: f32 = 28.0;
/// Height of the body when it shows an error and a button.
const TWO_LINE_BODY_H: f32 = 52.0;
/// The height of the body of a project without documents: a line, a button and a hint.
const EMPTY_PROJECT_BODY_H: f32 = 96.0;

// ---------------------------------------------------------------------------------------------
// Pure logic
// ---------------------------------------------------------------------------------------------

/// One visible line of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Index into `WorkspaceIndex::entries`.
    pub idx: u32,
    /// Nesting depth, top level 0.
    pub depth: u16,
    /// The fold triangle: folders are `Open` or `Closed`, files `Leaf`.
    pub fold: Fold,
    /// Byte ranges of the name the filter matched, for highlighting. Empty without a filter.
    pub matches: Vec<Range<usize>>,
}

/// The lines to show for a set of expanded folders, in the order of the index (folders before
/// files, natural name order). The contents of a folded folder are left out. Only visible rows
/// are visited, so a large folded tree costs little.
pub fn visible_rows(index: &WorkspaceIndex, expanded: &HashSet<u32>) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut stack: Vec<std::slice::Iter<'_, u32>> = vec![index.children_of(None).iter()];
    while let Some(level) = stack.last_mut() {
        let Some(&idx) = level.next() else {
            stack.pop();
            continue;
        };
        let Some(entry) = index.entry(idx) else {
            continue;
        };
        let fold = match entry.kind {
            EntryKind::Pdf => Fold::Leaf,
            EntryKind::Dir if expanded.contains(&idx) => Fold::Open,
            EntryKind::Dir => Fold::Closed,
        };
        rows.push(Row {
            idx,
            depth: entry.depth,
            fold,
            matches: Vec::new(),
        });
        // A parent always comes before its children in an index made by the scan; the bound
        // keeps a damaged hand-made one from looping.
        if fold == Fold::Open && stack.len() <= index.entries.len() {
            stack.push(index.children_of(Some(idx)).iter());
        }
    }
    rows
}

/// A character compared without regard to case (the same folding as the table of contents
/// filter uses, so [`match_ranges`] agrees with [`folded_names`]).
fn fold_char(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Every entry's name with each character folded by [`fold_char`], for a quick containment test
/// before the match ranges are worked out.
pub fn folded_names(index: &WorkspaceIndex) -> Vec<String> {
    index.entries.iter().map(|e| fold_name(&e.name)).collect()
}

/// `name` with every character folded by [`fold_char`]. For ASCII (most file names) that is
/// plain ASCII lowercasing, and the byte offsets stay those of `name`.
fn fold_name(name: &str) -> String {
    if name.is_ascii() {
        name.to_ascii_lowercase()
    } else {
        name.chars().map(fold_char).collect()
    }
}

/// What the filter box shows: the files whose name contains `filter` (ignoring case and
/// surrounding blanks) and every folder above them, all open, in index order, with the matched
/// parts of the file names. `folded` is [`folded_names`] of the index. A blank filter matches
/// nothing here; callers use [`visible_rows`] then.
pub fn filtered_rows(index: &WorkspaceIndex, folded: &[String], filter: &str) -> Vec<Row> {
    let needle: String = filter.trim().chars().map(fold_char).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let needle_chars: Vec<char> = needle.chars().collect();
    let n = index.entries.len();
    let mut keep = vec![false; n];
    let mut ranges: Vec<Vec<Range<usize>>> = vec![Vec::new(); n];
    for (i, entry) in index.entries.iter().enumerate() {
        let Some(name) = folded
            .get(i)
            .filter(|f| entry.kind == EntryKind::Pdf && f.contains(&needle))
        else {
            continue;
        };
        ranges[i] = if entry.name.is_ascii() {
            // Same bytes as the name, so the offsets carry over.
            name.match_indices(&needle)
                .map(|(at, m)| at..at + m.len())
                .collect()
        } else {
            match_ranges(&entry.name, &needle_chars)
        };
        // Keep the whole chain above. Once an ancestor is kept, everything above it is too.
        let mut cur = i;
        loop {
            if keep[cur] {
                break;
            }
            keep[cur] = true;
            match index.entries[cur].parent {
                // A parent always comes before its child; anything else is damaged data.
                Some(p) if (p as usize) < cur => cur = p as usize,
                _ => break,
            }
        }
    }
    index
        .entries
        .iter()
        .enumerate()
        .filter(|(i, _)| keep[*i])
        .map(|(i, entry)| Row {
            idx: i as u32,
            depth: entry.depth,
            fold: match entry.kind {
                EntryKind::Dir => Fold::Open,
                EntryKind::Pdf => Fold::Leaf,
            },
            matches: std::mem::take(&mut ranges[i]),
        })
        .collect()
}

/// Opens every folder above `idx`. Returns whether anything changed.
pub fn reveal(index: &WorkspaceIndex, expanded: &mut HashSet<u32>, idx: u32) -> bool {
    let mut changed = false;
    for ancestor in index.ancestors(idx) {
        changed |= expanded.insert(ancestor);
    }
    changed
}

/// The expanded folders as paths relative to the root, in index order, for saving
/// (`SessionWorkspace::expanded`). Paths, not indices, so a rescanned folder still finds them.
pub fn export_expanded(index: &WorkspaceIndex, expanded: &HashSet<u32>) -> Vec<PathBuf> {
    let mut list: Vec<u32> = expanded
        .iter()
        .copied()
        .filter(|i| index.entry(*i).is_some_and(|e| e.kind == EntryKind::Dir))
        .collect();
    list.sort_unstable();
    list.into_iter()
        .filter_map(|i| index.entry(i).map(|e| e.rel_path.clone()))
        .collect()
}

/// The folders of `index` named by saved relative paths. Paths that are not in the index (any
/// more), files and paths outside the root are ignored.
pub fn import_expanded(index: &WorkspaceIndex, saved: &[PathBuf]) -> HashSet<u32> {
    saved
        .iter()
        .filter_map(|p| index.find(p))
        .filter(|i| index.entry(*i).is_some_and(|e| e.kind == EntryKind::Dir))
        .collect()
}

/// The folders inside folder `idx` at any depth, in index order. The index lists a folder's
/// contents right after it (pre-order), so they are the entries that follow it while deeper.
pub fn descendant_dirs(index: &WorkspaceIndex, idx: u32) -> Vec<u32> {
    let Some(depth) = index.entry(idx).map(|e| e.depth) else {
        return Vec::new();
    };
    index
        .entries
        .iter()
        .enumerate()
        .skip(idx as usize + 1)
        .take_while(|(_, e)| e.depth > depth)
        .filter(|(_, e)| e.kind == EntryKind::Dir)
        .map(|(i, _)| i as u32)
        .collect()
}

// --- keyboard (WS-10) ------------------------------------------------------------------------

/// A key the tree reacts to while it has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeKey {
    /// ↑
    Up,
    /// ↓
    Down,
    /// ←
    Left,
    /// →
    Right,
    /// Home
    Home,
    /// End
    End,
    /// Page Up
    PageUp,
    /// Page Down
    PageDown,
    /// Enter: open a file in an ordinary tab, fold or unfold a folder.
    Enter,
    /// Space: open a file in the preview tab, fold or unfold a folder.
    Space,
}

impl TreeKey {
    /// The keys and the egui keys they come from. Taking them from the input also keeps them
    /// from the view, which would scroll with them.
    const ALL: [(Key, TreeKey); 10] = [
        (Key::ArrowUp, TreeKey::Up),
        (Key::ArrowDown, TreeKey::Down),
        (Key::ArrowLeft, TreeKey::Left),
        (Key::ArrowRight, TreeKey::Right),
        (Key::Home, TreeKey::Home),
        (Key::End, TreeKey::End),
        (Key::PageUp, TreeKey::PageUp),
        (Key::PageDown, TreeKey::PageDown),
        (Key::Enter, TreeKey::Enter),
        (Key::Space, TreeKey::Space),
    ];
}

/// What a key in the tree does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeMove {
    /// The cursor goes to this entry.
    Cursor(u32),
    /// Folder `idx` opens or folds; the cursor stays on it.
    Fold {
        /// The folder.
        idx: u32,
        /// Open it (else fold it).
        open: bool,
    },
    /// File `idx` opens.
    Open {
        /// The file.
        idx: u32,
        /// In which kind of tab.
        how: ExplorerOpen,
    },
    /// The keyboard goes back to the filter box (↑ on the first row).
    ToFilter,
    /// Nothing happens.
    Nothing,
}

/// What `key` does in the tree showing `rows` with the cursor on entry `cursor` (`None`, or an
/// entry that is not shown, counts as no cursor: the first key puts it on the first row, End on
/// the last). `page` is how many rows Page Up and Page Down move. While `filtering`, every
/// folder is open and does not fold, so → and ← only move.
pub fn tree_key(
    index: &WorkspaceIndex,
    rows: &[Row],
    cursor: Option<u32>,
    key: TreeKey,
    page: usize,
    filtering: bool,
) -> TreeMove {
    let Some(last) = rows.len().checked_sub(1) else {
        return TreeMove::Nothing;
    };
    let at = |pos: usize| TreeMove::Cursor(rows[pos.min(last)].idx);
    let Some(pos) = cursor.and_then(|c| rows.iter().position(|r| r.idx == c)) else {
        return match key {
            TreeKey::End => at(last),
            _ => at(0),
        };
    };
    let row = &rows[pos];
    let foldable = row.fold != Fold::Leaf && !filtering;
    match key {
        TreeKey::Up if pos == 0 => TreeMove::ToFilter,
        TreeKey::Up => at(pos - 1),
        TreeKey::Down => at(pos + 1),
        TreeKey::Home => at(0),
        TreeKey::End => at(last),
        TreeKey::PageUp => at(pos.saturating_sub(page.max(1))),
        TreeKey::PageDown => at(pos + page.max(1)),
        TreeKey::Right => match row.fold {
            Fold::Closed if foldable => TreeMove::Fold {
                idx: row.idx,
                open: true,
            },
            Fold::Leaf => TreeMove::Nothing,
            // Open: to the first child, which is the next row.
            _ => match rows.get(pos + 1) {
                Some(next) if next.depth > row.depth => TreeMove::Cursor(next.idx),
                _ => TreeMove::Nothing,
            },
        },
        TreeKey::Left => {
            if foldable && row.fold == Fold::Open {
                return TreeMove::Fold {
                    idx: row.idx,
                    open: false,
                };
            }
            index
                .entry(row.idx)
                .and_then(|e| e.parent)
                .filter(|p| rows.iter().any(|r| r.idx == *p))
                .map_or(TreeMove::Nothing, TreeMove::Cursor)
        }
        TreeKey::Enter | TreeKey::Space => match row.fold {
            Fold::Leaf => TreeMove::Open {
                idx: row.idx,
                how: if key == TreeKey::Enter {
                    ExplorerOpen::Pinned
                } else {
                    ExplorerOpen::Preview
                },
            },
            fold if foldable => TreeMove::Fold {
                idx: row.idx,
                open: fold == Fold::Closed,
            },
            _ => TreeMove::Nothing,
        },
    }
}

// --- the right-click menu (WS-9) --------------------------------------------------------------

/// What a right click in the explorer was on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuOn {
    /// A file row.
    File,
    /// A folder row.
    Folder,
    /// The empty part of the list.
    Empty,
}

/// Everything the entries of the right-click menu decide from.
#[derive(Clone, Debug)]
pub struct MenuContext<'a> {
    /// What was clicked.
    pub on: MenuOn,
    /// The entry of the index, for a row.
    pub idx: Option<u32>,
    /// The absolute path of the entry; the workspace folder for [`MenuOn::Empty`].
    pub path: PathBuf,
    /// The path relative to the workspace folder (empty for [`MenuOn::Empty`]).
    pub rel: PathBuf,
    /// A folder row is expanded.
    pub expanded: bool,
    /// A filter is active: folders do not fold.
    pub filtering: bool,
    /// The file picked with "Select for Compare", if any.
    pub pick: Option<&'a Path>,
    /// The document of the window's focused tab, if any.
    pub current: Option<&'a Path>,
    /// The window whose explorer this is.
    pub window: WindowId,
}

impl MenuContext<'_> {
    fn open(&self, how: ExplorerOpen) -> Option<MenuEffect> {
        Some(MenuEffect::Queue(Action::OpenFromExplorer {
            path: self.path.clone(),
            window: self.window,
            how,
        }))
    }
}

/// What choosing an entry of the right-click menu does. Opening and comparing are actions for
/// `dispatch`; the rest only touches this window's explorer or the outside world.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuEffect {
    /// Queue an action.
    Queue(Action),
    /// Open or fold a folder.
    Fold {
        /// The folder.
        idx: u32,
        /// Open it (else fold it).
        open: bool,
    },
    /// Open a folder and every folder inside it.
    ExpandAll(u32),
    /// Fold every folder.
    CollapseAll,
    /// Remember a file as the older side of the next comparison.
    Pick(PathBuf),
    /// Put a text on the clipboard.
    Copy(String),
    /// Show a folder in the file manager.
    Reveal(PathBuf),
    /// Show the folder of a file in the file manager, the file selected where the file manager
    /// can (Windows).
    RevealFile(PathBuf),
    /// Start typing a name in the explorer (new folder, rename).
    Edit(InlineEdit),
}

/// One entry of the explorer's right-click menu. Like `commands::TAB_MENU` it is a table that
/// drawing reads; whether an entry is possible and what it does are plain functions.
pub struct ExplorerMenuEntry {
    /// What the click has to be on for the entry to be listed.
    pub on: MenuOn,
    /// A separator line goes above the entry.
    pub separator_before: bool,
    /// The i18n key of the displayed name.
    pub name: fn(&MenuContext<'_>) -> &'static str,
    /// Whether the entry can be chosen now.
    pub enabled: fn(&MenuContext<'_>) -> bool,
    /// What choosing it does.
    pub effect: fn(&MenuContext<'_>) -> Option<MenuEffect>,
}

fn yes(_: &MenuContext<'_>) -> bool {
    true
}

fn not_filtering(m: &MenuContext<'_>) -> bool {
    !m.filtering
}

fn copy_path(m: &MenuContext<'_>) -> Option<MenuEffect> {
    Some(MenuEffect::Copy(m.path.display().to_string()))
}

/// The menu, in display order; each kind of click lists its own rows.
pub static EXPLORER_MENU: &[ExplorerMenuEntry] = &[
    // A file.
    ExplorerMenuEntry {
        on: MenuOn::File,
        separator_before: false,
        name: |_| "explorer.menu.open",
        enabled: yes,
        effect: |m| m.open(ExplorerOpen::Pinned),
    },
    ExplorerMenuEntry {
        on: MenuOn::File,
        separator_before: false,
        name: |_| "explorer.menu.open_background",
        enabled: yes,
        effect: |m| m.open(ExplorerOpen::Background),
    },
    ExplorerMenuEntry {
        on: MenuOn::File,
        separator_before: false,
        name: |_| "explorer.menu.open_split",
        enabled: yes,
        effect: |m| m.open(ExplorerOpen::SplitSide),
    },
    ExplorerMenuEntry {
        on: MenuOn::File,
        separator_before: false,
        name: |_| "explorer.menu.open_window",
        enabled: yes,
        effect: |m| m.open(ExplorerOpen::NewWindow),
    },
    ExplorerMenuEntry {
        on: MenuOn::File,
        separator_before: true,
        name: |_| "explorer.menu.pick_compare",
        enabled: yes,
        effect: |m| Some(MenuEffect::Pick(m.path.clone())),
    },
    // The picked file is the older (left) side, the clicked one the newer.
    ExplorerMenuEntry {
        on: MenuOn::File,
        separator_before: false,
        name: |_| "explorer.menu.compare_picked",
        enabled: |m| m.pick.is_some_and(|p| p != m.path),
        effect: |m| {
            Some(MenuEffect::Queue(Action::StartDiff {
                left: m.pick?.to_path_buf(),
                right: m.path.clone(),
            }))
        },
    },
    // The document being read is the older side.
    ExplorerMenuEntry {
        on: MenuOn::File,
        separator_before: false,
        name: |_| "explorer.menu.compare_current",
        enabled: |m| m.current.is_some_and(|c| c != m.path),
        effect: |m| {
            Some(MenuEffect::Queue(Action::StartDiff {
                left: m.current?.to_path_buf(),
                right: m.path.clone(),
            }))
        },
    },
    ExplorerMenuEntry {
        on: MenuOn::File,
        separator_before: true,
        name: |_| "explorer.menu.copy_path",
        enabled: yes,
        effect: copy_path,
    },
    ExplorerMenuEntry {
        on: MenuOn::File,
        separator_before: false,
        name: |_| "explorer.menu.copy_relative",
        enabled: yes,
        effect: |m| Some(MenuEffect::Copy(m.rel.display().to_string())),
    },
    // The folder that holds the file.
    ExplorerMenuEntry {
        on: MenuOn::File,
        separator_before: false,
        name: |_| "explorer.menu.reveal",
        enabled: yes,
        effect: |m| Some(MenuEffect::RevealFile(m.path.clone())),
    },
    // A folder.
    ExplorerMenuEntry {
        on: MenuOn::Folder,
        separator_before: false,
        name: |m| {
            if m.expanded {
                "explorer.menu.collapse"
            } else {
                "explorer.menu.expand"
            }
        },
        enabled: not_filtering,
        effect: |m| {
            Some(MenuEffect::Fold {
                idx: m.idx?,
                open: !m.expanded,
            })
        },
    },
    ExplorerMenuEntry {
        on: MenuOn::Folder,
        separator_before: false,
        name: |_| "explorer.menu.expand_all",
        enabled: not_filtering,
        effect: |m| Some(MenuEffect::ExpandAll(m.idx?)),
    },
    ExplorerMenuEntry {
        on: MenuOn::Folder,
        separator_before: true,
        name: |_| "explorer.menu.copy_path",
        enabled: yes,
        effect: copy_path,
    },
    // The folder itself.
    ExplorerMenuEntry {
        on: MenuOn::Folder,
        separator_before: false,
        name: |_| "explorer.menu.reveal",
        enabled: yes,
        effect: |m| Some(MenuEffect::Reveal(m.path.clone())),
    },
    // The empty part of the list.
    ExplorerMenuEntry {
        on: MenuOn::Empty,
        separator_before: false,
        name: |_| "explorer.refresh",
        enabled: yes,
        effect: |_| Some(MenuEffect::Queue(Action::RefreshWorkspace)),
    },
    ExplorerMenuEntry {
        on: MenuOn::Empty,
        separator_before: false,
        name: |_| "explorer.collapse_all",
        enabled: yes,
        effect: |_| Some(MenuEffect::CollapseAll),
    },
    ExplorerMenuEntry {
        on: MenuOn::Empty,
        separator_before: false,
        name: |_| "cmd.file.close_folder",
        enabled: yes,
        effect: |_| Some(MenuEffect::Queue(Action::CloseFolder)),
    },
];

/// The rows of the menu for a click on `on`, in display order.
pub fn menu_entries(on: MenuOn) -> impl Iterator<Item = &'static ExplorerMenuEntry> {
    EXPLORER_MENU.iter().filter(move |e| e.on == on)
}

/// The folder a menu entry imports into: the clicked folder, or the root for the empty space.
fn import_folder_of(m: &MenuContext<'_>) -> PathBuf {
    m.rel.clone()
}

/// The entries a project adds to the menu (PROJ-2, PROJ-5), after [`EXPLORER_MENU`]'s. They are
/// listed only while the workspace is a project.
pub static PROJECT_MENU: &[ExplorerMenuEntry] = &[
    ExplorerMenuEntry {
        on: MenuOn::Folder,
        separator_before: true,
        name: |_| "explorer.menu.import_here",
        enabled: yes,
        effect: |m| {
            Some(MenuEffect::Queue(Action::Project(
                ProjectAction::ImportDialog {
                    into: import_folder_of(m),
                },
            )))
        },
    },
    ExplorerMenuEntry {
        on: MenuOn::Folder,
        separator_before: false,
        name: |_| "explorer.menu.import_folder",
        enabled: yes,
        effect: |m| {
            Some(MenuEffect::Queue(Action::Project(
                ProjectAction::ImportFolderDialog {
                    into: import_folder_of(m),
                },
            )))
        },
    },
    ExplorerMenuEntry {
        on: MenuOn::Folder,
        separator_before: false,
        name: |_| "explorer.menu.new_folder",
        enabled: yes,
        effect: |m| Some(MenuEffect::Edit(InlineEdit::new_folder(m.rel.clone()))),
    },
    ExplorerMenuEntry {
        on: MenuOn::Folder,
        separator_before: false,
        name: |_| "explorer.menu.rename",
        enabled: yes,
        effect: |m| Some(MenuEffect::Edit(InlineEdit::rename(m.rel.clone(), true))),
    },
    ExplorerMenuEntry {
        on: MenuOn::Folder,
        separator_before: false,
        name: |_| "explorer.menu.trash",
        enabled: yes,
        effect: |m| {
            Some(MenuEffect::Queue(Action::Project(
                ProjectAction::AskTrash { rel: m.rel.clone() },
            )))
        },
    },
    ExplorerMenuEntry {
        on: MenuOn::File,
        separator_before: true,
        name: |_| "explorer.menu.rename",
        enabled: yes,
        effect: |m| Some(MenuEffect::Edit(InlineEdit::rename(m.rel.clone(), false))),
    },
    ExplorerMenuEntry {
        on: MenuOn::File,
        separator_before: false,
        name: |_| "explorer.menu.trash",
        enabled: yes,
        effect: |m| {
            Some(MenuEffect::Queue(Action::Project(
                ProjectAction::AskTrash { rel: m.rel.clone() },
            )))
        },
    },
    ExplorerMenuEntry {
        on: MenuOn::Empty,
        separator_before: true,
        name: |_| "explorer.menu.import_here",
        enabled: yes,
        effect: |m| {
            Some(MenuEffect::Queue(Action::Project(
                ProjectAction::ImportDialog {
                    into: import_folder_of(m),
                },
            )))
        },
    },
    ExplorerMenuEntry {
        on: MenuOn::Empty,
        separator_before: false,
        name: |_| "explorer.menu.import_folder",
        enabled: yes,
        effect: |m| {
            Some(MenuEffect::Queue(Action::Project(
                ProjectAction::ImportFolderDialog {
                    into: import_folder_of(m),
                },
            )))
        },
    },
    ExplorerMenuEntry {
        on: MenuOn::Empty,
        separator_before: false,
        name: |_| "explorer.menu.new_folder",
        enabled: yes,
        effect: |_| Some(MenuEffect::Edit(InlineEdit::new_folder(PathBuf::new()))),
    },
    ExplorerMenuEntry {
        on: MenuOn::Empty,
        separator_before: false,
        name: |_| "cmd.file.project_trash",
        enabled: yes,
        effect: |_| Some(MenuEffect::Queue(Action::Project(ProjectAction::ShowTrash))),
    },
];

/// The rows of the menu for a click on `on`: [`menu_entries`], then the project's when
/// `in_project`.
pub fn menu_entries_for(
    on: MenuOn,
    in_project: bool,
) -> impl Iterator<Item = &'static ExplorerMenuEntry> {
    let extra: &'static [ExplorerMenuEntry] = if in_project { PROJECT_MENU } else { &[] };
    menu_entries(on).chain(extra.iter().filter(move |e| e.on == on))
}

/// What is being typed in the explorer's field (PROJ-5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// The name of a new folder inside `parent` (below the root).
    NewFolder {
        /// The folder it goes into.
        parent: PathBuf,
    },
    /// A new name for `rel`.
    Rename {
        /// The file or folder below the root.
        rel: PathBuf,
        /// It is a folder (a file keeps its extension).
        is_dir: bool,
    },
}

/// A name being typed in the explorer: a new folder or a rename.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineEdit {
    /// What it is for.
    pub kind: EditKind,
    /// The text of the field.
    pub text: String,
    /// Why the text cannot be used, after Enter.
    pub error: Option<String>,
    /// The field takes the keyboard when it is next drawn.
    pub focus: bool,
}

impl InlineEdit {
    /// Typing the name of a new folder inside `parent`.
    pub fn new_folder(parent: PathBuf) -> InlineEdit {
        InlineEdit {
            kind: EditKind::NewFolder { parent },
            text: String::new(),
            error: None,
            focus: true,
        }
    }

    /// Typing a new name for `rel`, starting from its name (without a file's extension).
    pub fn rename(rel: PathBuf, is_dir: bool) -> InlineEdit {
        InlineEdit {
            text: project::rename_start_text(&rel, is_dir),
            kind: EditKind::Rename { rel, is_dir },
            error: None,
            focus: true,
        }
    }
}

// --- the outside world ---------------------------------------------------------------------

/// Puts text on the clipboard. Tests use a fake that records instead.
pub trait TextClipboard: Send + Sync {
    /// Copies `text`.
    fn copy_text(&self, ctx: &egui::Context, text: String);
}

/// Called with the outcome of [`FolderOpener::open_folder`], possibly on another thread.
pub type OpenDone = Box<dyn FnOnce(Result<(), String>) + Send>;

/// Shows a folder in the file manager, or a web address in the browser (both go to the
/// desktop's default program). Tests use a fake that records instead.
pub trait FolderOpener: Send + Sync {
    /// Opens `dir` without blocking the caller; `done` gets the outcome.
    fn open_folder(&self, dir: &Path, done: OpenDone);

    /// Opens a web address without blocking the caller; `done` gets the outcome. The desktop's
    /// launcher ([`crate::platform::open_with_default`]) takes addresses and folders alike.
    fn open_url(&self, url: &str, done: OpenDone) {
        self.open_folder(Path::new(url), done);
    }

    /// Shows the folder of `file` without blocking the caller, the file selected where the file
    /// manager can; `done` gets the outcome. By default the folder is opened.
    fn show_file(&self, file: &Path, done: OpenDone) {
        match file.parent() {
            Some(dir) => self.open_folder(dir, done),
            None => done(Err(format!("{} has no folder", file.display()))),
        }
    }
}

/// The clipboard of the windowing system, through egui.
struct EguiClipboard;

impl TextClipboard for EguiClipboard {
    fn copy_text(&self, ctx: &egui::Context, text: String) {
        ctx.copy_text(text);
    }
}

/// [`crate::platform::open_with_default`] (`xdg-open DIR` on Linux) and
/// [`crate::platform::show_in_file_manager`] on a thread of their own: they may take a moment to
/// start the file manager.
pub(crate) struct SystemOpener;

impl SystemOpener {
    /// Runs `open` with `path` on a new thread and hands its outcome to `done`.
    fn run(path: &Path, open: fn(&Path) -> Result<(), String>, done: OpenDone) {
        // Shared so that `done` is still there to report a thread that could not start.
        let done = Arc::new(Mutex::new(Some(done)));
        let finish = |slot: &Mutex<Option<OpenDone>>, result| {
            if let Some(done) = slot.lock().unwrap_or_else(PoisonError::into_inner).take() {
                done(result);
            }
        };
        let (path, slot) = (path.to_path_buf(), Arc::clone(&done));
        let spawned = std::thread::Builder::new()
            .name("refdesk-open".into())
            .spawn(move || finish(&slot, open(&path)));
        if let Err(err) = spawned {
            finish(&done, Err(err.to_string()));
        }
    }
}

impl FolderOpener for SystemOpener {
    fn open_folder(&self, dir: &Path, done: OpenDone) {
        Self::run(
            dir,
            |dir| crate::platform::open_with_default(dir.as_os_str()),
            done,
        );
    }

    fn show_file(&self, file: &Path, done: OpenDone) {
        Self::run(file, crate::platform::show_in_file_manager, done);
    }
}

/// How the explorer reaches the clipboard and the file manager.
#[derive(Clone)]
pub struct ExplorerServices {
    /// Where "Copy Path" puts the text.
    pub clipboard: Arc<dyn TextClipboard>,
    /// What "Show in File Manager" runs.
    pub opener: Arc<dyn FolderOpener>,
}

impl Default for ExplorerServices {
    fn default() -> Self {
        ExplorerServices {
            clipboard: Arc::new(EguiClipboard),
            opener: Arc::new(SystemOpener),
        }
    }
}

impl std::fmt::Debug for ExplorerServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ExplorerServices")
    }
}

/// What one frame of the explorer draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    /// The lines.
    pub rows: Arc<Vec<Row>>,
    /// The entry of the current document, when it is in the workspace.
    pub current: Option<u32>,
    /// The current document is not the one of the previous frame (and no filter is active):
    /// its folders were opened and the list should scroll to it.
    pub current_changed: bool,
    /// The position of the current document in `rows`, if it changed and is shown.
    pub current_row: Option<usize>,
    /// A filter is active: folding is ignored and folder rows do not fold.
    pub filtering: bool,
}

/// The rows of the last frame with what they were computed for.
#[derive(Clone, Debug)]
struct RowCache {
    index: Arc<WorkspaceIndex>,
    /// The filter, or empty for the folded tree.
    filter: String,
    /// `ExplorerState::version` of the folded tree; unused while filtering.
    version: u64,
    rows: Arc<Vec<Row>>,
}

/// The current document as of the last frame without a filter.
#[derive(Clone, Debug, PartialEq)]
struct LastCurrent {
    path: PathBuf,
    /// It was found in the index then.
    found: bool,
}

/// The explorer of one window. Not saved as such; the expanded folders are exported as relative
/// paths for the session ([`ExplorerState::expanded_paths`]).
#[derive(Clone, Debug, Default)]
pub struct ExplorerState {
    /// The text of the filter box.
    pub filter: String,
    /// Set by "Show Explorer": the filter box takes the keyboard when it is next drawn.
    pub focus_filter: bool,
    /// The index `expanded` refers to.
    index: Option<Arc<WorkspaceIndex>>,
    /// The expanded folders, as indices into `index`.
    expanded: HashSet<u32>,
    /// Saved expanded folders waiting for the first index.
    pending: Option<Vec<PathBuf>>,
    /// Bumped whenever `expanded` changes, so the rows are worked out again.
    version: u64,
    last_current: Option<LastCurrent>,
    rows: Option<RowCache>,
    /// [`folded_names`] of `index`, made when a filter first needs it.
    folded: Option<Arc<Vec<String>>>,
    /// Scroll offset and height of the list as of the last frame, for [`scroll_target`].
    scroll_offset: f32,
    view_height: f32,
    /// The row chosen with the keyboard (or the last clicked one), as an entry of `index`.
    cursor: Option<u32>,
    /// The cursor moved by key: the list scrolls it into view on the next frame.
    scroll_to_cursor: bool,
    /// The file chosen with "Select for Compare" (absolute path).
    compare_pick: Option<PathBuf>,
    /// The clipboard and the file manager.
    pub services: ExplorerServices,
    /// Errors from the file manager, reported from its thread, shown on the next frame.
    reveal_errors: Arc<Mutex<Vec<String>>>,
    /// A name being typed: a new folder or a rename (PROJ-5).
    pub edit: Option<InlineEdit>,
}

impl ExplorerState {
    /// Starts over for another workspace: no folding, filter, cursor or pick. The services stay.
    pub fn reset(&mut self) {
        *self = ExplorerState {
            services: self.services.clone(),
            ..ExplorerState::default()
        };
    }

    /// The file chosen with "Select for Compare", if any.
    #[cfg(test)]
    pub fn compare_pick(&self) -> Option<&Path> {
        self.compare_pick.as_deref()
    }

    /// Forgets the file chosen with "Select for Compare" (a comparison started).
    pub fn clear_compare_pick(&mut self) {
        self.compare_pick = None;
    }

    /// The folder (below the root) of the row the cursor is on: the folder itself, or the
    /// folder of a file. `None` without a cursor.
    pub fn cursor_folder(&self) -> Option<PathBuf> {
        let entry = self.index.as_ref()?.entry(self.cursor?)?;
        Some(match entry.kind {
            EntryKind::Dir => entry.rel_path.clone(),
            EntryKind::Pdf => entry
                .rel_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default(),
        })
    }

    /// Puts the cursor on the entry at `rel` (below the root) of `index`, opening the folders
    /// above it and scrolling to it. Returns whether the entry was found.
    pub fn select_path(&mut self, index: &Arc<WorkspaceIndex>, rel: &Path) -> bool {
        self.sync(index);
        let Some(idx) = index.find(rel) else {
            return false;
        };
        if reveal(index, &mut self.expanded, idx) {
            self.version += 1;
        }
        self.cursor = Some(idx);
        self.scroll_to_cursor = true;
        true
    }

    /// The entry the keyboard cursor is on.
    #[cfg(test)]
    pub fn cursor(&self) -> Option<u32> {
        self.cursor
    }

    /// Opens or folds folder `idx`. Files are left alone.
    pub fn set_expanded(&mut self, idx: u32, open: bool) {
        if self.is_dir(idx) && self.expanded.contains(&idx) != open {
            self.toggle(idx);
        }
    }

    /// Opens folder `idx` and every folder inside it.
    pub fn expand_all_below(&mut self, idx: u32) {
        let Some(index) = self.index.clone() else {
            return;
        };
        if !self.is_dir(idx) {
            return;
        }
        self.expanded.insert(idx);
        self.expanded.extend(descendant_dirs(&index, idx));
        self.version += 1;
    }

    fn is_dir(&self, idx: u32) -> bool {
        self.index
            .as_ref()
            .and_then(|i| i.entry(idx))
            .is_some_and(|e| e.kind == EntryKind::Dir)
    }

    /// Carries out a menu entry's effect: actions go onto `queue`, copying and the file manager
    /// go through [`ExplorerServices`]; a copy is confirmed and a failure reported in the status
    /// bar.
    pub fn apply(&mut self, effect: MenuEffect, ctx: &egui::Context, queue: &mut Vec<Action>) {
        match effect {
            MenuEffect::Queue(action) => queue.push(action),
            MenuEffect::Fold { idx, open } => self.set_expanded(idx, open),
            MenuEffect::ExpandAll(idx) => self.expand_all_below(idx),
            MenuEffect::CollapseAll => self.collapse_all(),
            MenuEffect::Pick(path) => self.compare_pick = Some(path),
            MenuEffect::Copy(text) => {
                queue.push(Action::ShowNotice(
                    tr("explorer.copied").replace("{}", &text),
                ));
                self.services.clipboard.copy_text(ctx, text);
            }
            MenuEffect::Edit(edit) => self.edit = Some(edit),
            MenuEffect::Reveal(dir) => {
                let done = self.reveal_done(ctx);
                self.services.opener.open_folder(&dir, done);
            }
            MenuEffect::RevealFile(file) => {
                let done = self.reveal_done(ctx);
                self.services.opener.show_file(&file, done);
            }
        }
    }

    /// What the file manager reports to: a failure becomes a status bar notice next frame.
    fn reveal_done(&self, ctx: &egui::Context) -> OpenDone {
        let (errors, ctx) = (Arc::clone(&self.reveal_errors), ctx.clone());
        Box::new(move |result| {
            if let Err(err) = result {
                log::warn!("cannot show the folder in the file manager: {err}");
                errors
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(err);
                ctx.request_repaint();
            }
        })
    }

    /// Turns the file manager's errors reported since the last frame into status bar notices.
    fn report_reveal_errors(&self, queue: &mut Vec<Action>) {
        let errors = std::mem::take(
            &mut *self
                .reveal_errors
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for err in errors {
            queue.push(Action::ShowNotice(
                tr("explorer.reveal_failed").replace("{}", &err),
            ));
        }
    }

    /// Moves the folding over to a new index (a rescan, or the first result): the expanded
    /// folders are carried by path, saved ones are applied to the first index.
    fn sync(&mut self, index: &Arc<WorkspaceIndex>) {
        if self.index.as_ref().is_some_and(|i| Arc::ptr_eq(i, index)) {
            return;
        }
        let paths = match self.pending.take() {
            Some(paths) => paths,
            None => self.expanded_paths(),
        };
        // The cursor follows its entry by path, like the folding.
        let cursor = self
            .cursor
            .and_then(|c| self.index.as_ref()?.entry(c))
            .map(|e| e.rel_path.clone());
        self.expanded = import_expanded(index, &paths);
        self.cursor = cursor.and_then(|p| index.find(&p));
        self.index = Some(Arc::clone(index));
        self.folded = None;
        self.version += 1;
    }

    /// Decides what to draw for `index` when the window shows the document `current` (a
    /// normalized path): see [`Prepared`]. When the current document changes, the folders above
    /// it open (not while a filter is active, so clearing the filter restores the folding from
    /// before).
    pub fn prepare(&mut self, index: &Arc<WorkspaceIndex>, current: Option<&Path>) -> Prepared {
        self.sync(index);
        let filtering = !self.filter.trim().is_empty();
        let current_idx = current
            .and_then(|p| index.find(p))
            .filter(|i| index.entry(*i).is_some_and(|e| e.kind == EntryKind::Pdf));
        let mut current_changed = false;
        if !filtering {
            let now = current.map(|p| LastCurrent {
                path: p.to_path_buf(),
                found: current_idx.is_some(),
            });
            // A document seen before it was in the index counts as new once it is found.
            let changed = match (&self.last_current, &now) {
                (Some(last), Some(now)) => last.path != now.path || (!last.found && now.found),
                (last, now) => last.is_some() != now.is_some(),
            };
            if changed {
                self.last_current = now;
                if let Some(c) = current_idx {
                    current_changed = true;
                    if reveal(index, &mut self.expanded, c) {
                        self.version += 1;
                    }
                }
            }
        }
        let rows = self.rows(index, filtering);
        let current_row = if current_changed {
            current_idx.and_then(|c| rows.iter().position(|r| r.idx == c))
        } else {
            None
        };
        Prepared {
            rows,
            current: current_idx,
            current_changed,
            current_row,
            filtering,
        }
    }

    /// The rows for this frame, worked out again only when the index, the folding or the
    /// filter changed.
    fn rows(&mut self, index: &Arc<WorkspaceIndex>, filtering: bool) -> Arc<Vec<Row>> {
        let filter = if filtering {
            self.filter.clone()
        } else {
            String::new()
        };
        if let Some(cache) = &self.rows
            && Arc::ptr_eq(&cache.index, index)
            && cache.filter == filter
            && (filtering || cache.version == self.version)
        {
            return Arc::clone(&cache.rows);
        }
        let rows = Arc::new(if filtering {
            let folded = Arc::clone(
                self.folded
                    .get_or_insert_with(|| Arc::new(folded_names(index))),
            );
            filtered_rows(index, &folded, &filter)
        } else {
            visible_rows(index, &self.expanded)
        });
        self.rows = Some(RowCache {
            index: Arc::clone(index),
            filter,
            version: self.version,
            rows: Arc::clone(&rows),
        });
        rows
    }

    /// Opens a folded folder or folds an open one. Files are left alone.
    pub fn toggle(&mut self, idx: u32) {
        if !self.is_dir(idx) {
            return;
        }
        if !self.expanded.remove(&idx) {
            self.expanded.insert(idx);
        }
        self.version += 1;
    }

    /// Folds every folder.
    pub fn collapse_all(&mut self) {
        self.expanded.clear();
        self.pending = None;
        self.version += 1;
    }

    /// The expanded folders as paths relative to the root, for saving. Before the first index
    /// is seen, what was handed to [`ExplorerState::set_expanded_paths`].
    pub fn expanded_paths(&self) -> Vec<PathBuf> {
        match (&self.pending, &self.index) {
            (Some(pending), _) => pending.clone(),
            (None, Some(index)) => export_expanded(index, &self.expanded),
            (None, None) => Vec::new(),
        }
    }

    /// Restores expanded folders saved with [`ExplorerState::expanded_paths`]. Paths the
    /// workspace does not have are ignored.
    pub fn set_expanded_paths(&mut self, paths: Vec<PathBuf>) {
        match &self.index {
            Some(index) => {
                self.expanded = import_expanded(index, &paths);
                self.version += 1;
            }
            None => self.pending = Some(paths),
        }
    }

    /// Whether folder `idx` of the current index is expanded.
    #[cfg(test)]
    pub fn is_expanded(&self, idx: u32) -> bool {
        self.expanded.contains(&idx)
    }
}

// ---------------------------------------------------------------------------------------------
// The workspace: opening, closing, refreshing (called from `dispatch`)
// ---------------------------------------------------------------------------------------------

/// What one frame shows of the workspace, read once from the scan.
#[derive(Clone, Debug)]
pub struct WorkspaceView {
    /// The folder.
    pub root: PathBuf,
    /// The latest finished index; while a rescan runs, the one before.
    pub index: Option<Arc<WorkspaceIndex>>,
    /// A scan is running.
    pub scanning: bool,
    /// Why the last scan failed.
    pub error: Option<String>,
    /// Why the folder is not watched, if it is not.
    pub watch_error: Option<String>,
    /// The project's name, when the folder is a project (PROJ-5).
    pub project: Option<String>,
}

impl WorkspaceView {
    /// The view of a workspace now.
    pub fn of(workspace: &Workspace) -> WorkspaceView {
        WorkspaceView {
            root: workspace.root.clone(),
            index: workspace.scan.index(),
            scanning: workspace.scan.scanning(),
            error: workspace.scan.error(),
            watch_error: workspace.watch_error(),
            project: workspace.project.as_ref().map(|p| p.name.clone()),
        }
    }

    /// The index, if it has a file to show.
    fn tree(&self) -> Option<&Arc<WorkspaceIndex>> {
        // Without a project the index only has folders that hold PDFs; a project's may hold
        // empty folders, which are shown too.
        self.index.as_ref().filter(|i| !i.entries.is_empty())
    }

    /// The name shown in the section header: the project's name, else the folder's.
    pub fn name(&self) -> String {
        if let Some(project) = &self.project {
            return project.clone();
        }
        self.root.file_name().map_or_else(
            || self.root.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        )
    }
}

/// Starts working on `root` (already normalized) as the workspace: scans it and sets up the
/// watcher, both on their own threads (R-1). The previous workspace is dropped, which cancels its
/// scan and ends its watcher. Every window's explorer starts over.
pub fn start_workspace(state: &mut AppState, root: PathBuf, ctx: &egui::Context) {
    // A project lists its folders without PDFs too: the user made them (WP-91).
    let project = crate::panels::project::ProjectInfo::read(&root);
    let options = ScanOptions {
        keep_empty_dirs: project.is_some(),
    };
    let scan =
        WorkspaceScan::start_with(root.clone(), ScanLimits::default(), options, notifier(ctx));
    let watch = Arc::new(Mutex::new(WatchState::Starting));
    let changed = Arc::new(AtomicBool::new(false));
    start_watcher(&root, &watch, &changed, ctx);
    state.workspace = Some(Workspace {
        root,
        scan,
        watch,
        changed,
        project,
    });
    for window in &mut state.windows {
        window.explorer.reset();
    }
}

/// Sets the watcher up on a thread of its own: watching a large tree reads every folder in it.
/// The result goes into `slot`; a change sets `changed` and asks for a frame. A watcher that
/// cannot be set up is logged and the explorer is refreshed by hand.
fn start_watcher(
    root: &Path,
    slot: &Arc<Mutex<WatchState>>,
    changed: &Arc<AtomicBool>,
    ctx: &egui::Context,
) {
    let (root, slot_for_thread, changed, ctx) = (
        root.to_path_buf(),
        Arc::clone(slot),
        Arc::clone(changed),
        ctx.clone(),
    );
    let spawned = std::thread::Builder::new()
        .name("refdesk-workspace-watch".into())
        .spawn(move || {
            let repaint = ctx.clone();
            let result = WorkspaceWatcher::start(&root, move || {
                changed.store(true, Ordering::Relaxed);
                repaint.request_repaint();
            });
            let watch = match result {
                Ok(watcher) => WatchState::Watching(watcher),
                Err(err) => {
                    log::warn!(
                        "cannot watch {} for changes; refresh by hand: {err}",
                        root.display()
                    );
                    WatchState::Failed(err.to_string())
                }
            };
            *slot_for_thread
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = watch;
            ctx.request_repaint();
        });
    if let Err(err) = spawned {
        log::warn!("cannot start the folder watcher thread: {err}");
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = WatchState::Failed(err.to_string());
    }
}

/// `Action::OpenFolder`: makes `path` the workspace, remembers it among the recent folders and
/// shows the explorer in the focused window. Open tabs stay. Opening the folder that already is
/// the workspace only scans it again.
pub fn open_folder(state: &mut AppState, path: &Path, ctx: &egui::Context) {
    let root = normalize_path(path);
    // A folder that became a project (or stopped being one) is scanned anew, with the
    // project's options (WP-91).
    let same = state.workspace.as_ref().is_some_and(|ws| {
        refdesk_core::platform::same_path(&ws.root, &root)
            && ws.project.is_some() == crate::panels::project::is_project_folder(&root)
    });
    match &mut state.workspace {
        Some(ws) if same => {
            ws.scan.rescan();
            ws.project = crate::panels::project::ProjectInfo::read(&root);
        }
        _ => start_workspace(state, root.clone(), ctx),
    }
    session::record_folder(state, &root);
    let w = state.focused_window_index();
    if let Some(window) = state.windows.get_mut(w) {
        window.toc_open = true;
        window.explorer_open = true;
    }
    ctx.request_repaint();
}

/// `Action::CloseFolder`: no workspace any more. Tabs stay.
pub fn close_folder(state: &mut AppState) {
    state.workspace = None;
    for window in &mut state.windows {
        window.explorer.reset();
    }
}

/// `Action::RefreshWorkspace`: scans the workspace again.
pub fn refresh(state: &AppState) {
    if let Some(ws) = &state.workspace {
        ws.scan.rescan();
    }
}

/// Scans again when the watcher said the folder changed. Called once per frame by the app.
/// Returns whether a scan was started.
pub fn poll_workspace(state: &AppState) -> bool {
    match &state.workspace {
        Some(ws) if ws.changed.swap(false, Ordering::Relaxed) => {
            ws.scan.rescan();
            true
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------------------------

/// The height the explorer's body needs when it shows a line or two instead of a tree; `None`
/// when it shows a tree and should get its share of the sidebar.
pub fn compact_body_height(view: Option<&WorkspaceView>) -> Option<f32> {
    match view {
        None => Some(ONE_LINE_BODY_H),
        Some(v) if v.tree().is_some() => None,
        Some(v) if v.index.is_none() && v.error.is_some() => Some(TWO_LINE_BODY_H),
        Some(v) if v.project.is_some() && v.index.is_some() => Some(EMPTY_PROJECT_BODY_H),
        Some(_) => Some(ONE_LINE_BODY_H),
    }
}

/// The title of the explorer section and its tooltip: the folder's name and path, or
/// "Explorer" without a workspace.
pub fn header_title(view: Option<&WorkspaceView>) -> (String, Option<String>) {
    match view {
        Some(v) => (v.name(), Some(v.root.display().to_string())),
        None => (tr("explorer.title").to_owned(), None),
    }
}

/// The small buttons on the right of the section header (drawn right to left): collapse all,
/// refresh, and a spinner while a scan runs.
pub fn header_buttons(
    ui: &mut Ui,
    view: Option<&WorkspaceView>,
    explorer: &mut ExplorerState,
    queue: &mut Vec<Action>,
) {
    let Some(view) = view else {
        return;
    };
    if view.project.is_some() {
        let response = ui
            .add(egui::Button::new(RichText::new("+").small()).frame(false))
            .on_hover_text(tr("explorer.import_tip"));
        response.widget_info(|| {
            WidgetInfo::labeled(egui::Role::Button, true, tr("explorer.import_button"))
        });
        if response.clicked() {
            queue.push(Action::Project(ProjectAction::ImportDialog {
                into: explorer.cursor_folder().unwrap_or_default(),
            }));
        }
    }
    if small_button(ui, "⊟", tr("explorer.collapse_all")) {
        explorer.collapse_all();
    }
    let refresh_tip = match &view.watch_error {
        Some(_) => tr("explorer.refresh_manual"),
        None => tr("explorer.refresh"),
    };
    if small_button(ui, "⟳", refresh_tip) {
        queue.push(Action::RefreshWorkspace);
    }
    if view.scanning {
        ui.add(egui::Spinner::new().size(12.0));
    }
}

fn small_button(ui: &mut Ui, text: &str, tip: &str) -> bool {
    ui.add(egui::Button::new(RichText::new(text).small()).frame(false))
        .on_hover_text(tip)
        .clicked()
}

fn hint(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).weak()).truncate());
}

/// What a row asked for, collected while drawing and applied afterwards.
enum RowEvent {
    /// A folder row was clicked.
    Toggle(u32),
    /// A file row was clicked.
    Open(u32, ExplorerOpen),
    /// A row was clicked: the cursor goes there and the tree takes the keyboard.
    Select(u32),
    /// An entry of a right-click menu was chosen.
    Menu(MenuEffect),
}

/// The action that opens file `idx` of the index from the explorer of `window` in the kind of
/// tab `how` asks for. Clicks, keys and the right-click menu all open files through here.
pub fn open_action(
    index: &WorkspaceIndex,
    idx: u32,
    window: WindowId,
    how: ExplorerOpen,
) -> Action {
    Action::OpenFromExplorer {
        path: index.abs_path(idx),
        window,
        how,
    }
}

/// The id of the filter box of a window's explorer.
fn filter_id(window: WindowId) -> Id {
    Id::unique(("explorer_filter", window))
}

/// The id that holds the keyboard focus of a window's tree (its empty background).
fn tree_id(window: WindowId) -> Id {
    Id::unique(("explorer_tree", window))
}

/// Whether the tree of `window`'s explorer has the keyboard (WS-10).
#[cfg(test)]
pub fn tree_has_focus(ctx: &egui::Context, window: WindowId) -> bool {
    ctx.memory(|m| m.has_focus(tree_id(window)))
}

/// Draws the body of the explorer section of `window`: the filter box and the tree, or what to
/// do without them. `current` is the document of the window's focused tab.
pub fn show_body(
    ui: &mut Ui,
    view: Option<&WorkspaceView>,
    explorer: &mut ExplorerState,
    current: Option<&Path>,
    window: WindowId,
    queue: &mut Vec<Action>,
) {
    explorer.report_reveal_errors(queue);
    let Some(view) = view else {
        explorer.focus_filter = false;
        ui.horizontal(|ui| {
            if ui.button(tr("explorer.open_folder")).clicked() {
                queue.push(Action::OpenFolderDialog);
            }
            hint(ui, tr("explorer.no_folder"));
        });
        return;
    };
    let Some(index) = view.index.clone() else {
        match &view.error {
            Some(err) => {
                ui.add(
                    egui::Label::new(
                        RichText::new(tr("explorer.failed").replace("{}", err))
                            .color(ui.visuals().error_fg_color),
                    )
                    .truncate(),
                );
                if ui.button(tr("explorer.retry")).clicked() {
                    queue.push(Action::RefreshWorkspace);
                }
            }
            None => {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(12.0));
                    hint(ui, tr("explorer.scanning"));
                });
            }
        }
        return;
    };
    show_edit(ui, explorer, queue);
    if index.entries.is_empty() {
        match &view.error {
            Some(err) => hint(ui, &tr("explorer.failed").replace("{}", err)),
            None if view.project.is_some() => empty_project(ui, explorer, window, queue),
            None => hint(ui, tr("explorer.empty")),
        }
        return;
    }

    // ↓ in the filter box goes down into the list; it is taken before the box sees it.
    let filter_id = filter_id(window);
    let down = ui.memory(|m| m.has_focus(filter_id))
        && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown));
    let edit = ui.add(
        TextEdit::singleline(&mut explorer.filter)
            .id(filter_id)
            .hint_text(tr("explorer.filter_hint"))
            .desired_width(f32::INFINITY),
    );
    if std::mem::take(&mut explorer.focus_filter) {
        edit.request_focus();
    }
    // The text field gives up the keyboard on Esc by itself, which hands it back to the
    // document view. A filter is cleared first, keeping the keyboard in the box.
    if (edit.has_focus() || edit.lost_focus())
        && ui.input(|i| i.key_pressed(Key::Escape))
        && !explorer.filter.is_empty()
    {
        explorer.filter.clear();
        edit.request_focus();
    }
    if let Some(err) = &view.error {
        hint(ui, &tr("explorer.failed").replace("{}", err));
    }
    if index.truncated {
        hint(ui, tr("explorer.truncated"));
    }
    ui.add_space(2.0);

    let prepared = explorer.prepare(&index, current);
    if prepared.rows.is_empty() {
        hint(ui, tr("explorer.no_match"));
        return;
    }
    if down {
        explorer.cursor = prepared.rows.first().map(|r| r.idx);
        explorer.scroll_to_cursor = true;
        ui.memory_mut(|m| {
            m.request_focus(tree_id(window));
            // egui would move the focus on with the arrow itself.
            m.move_focus(FocusDirection::None);
        });
    }
    let in_project = view.project.is_some();
    show_tree(
        ui,
        &index,
        explorer,
        prepared,
        current,
        (window, in_project),
        queue,
    );
}

/// What the explorer of a project without documents shows: a line, "Import Documents…" and a hint
/// about pasting (PROJ-1). Right-clicking the space offers the folder menu.
fn empty_project(
    ui: &mut Ui,
    explorer: &mut ExplorerState,
    window: WindowId,
    queue: &mut Vec<Action>,
) {
    ui.label(RichText::new(tr("explorer.project_empty")).weak());
    let button = ui.button(tr("explorer.import_first"));
    button
        .widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, tr("explorer.import_first")));
    if button.clicked() {
        queue.push(Action::Project(ProjectAction::ImportDialog {
            into: PathBuf::new(),
        }));
    }
    ui.add(egui::Label::new(RichText::new(tr("explorer.paste_hint")).weak().small()).wrap());
    let rest = ui.interact(
        ui.available_rect_before_wrap(),
        tree_id(window),
        Sense::click(),
    );
    let m = MenuContext {
        on: MenuOn::Empty,
        idx: None,
        path: PathBuf::new(),
        rel: PathBuf::new(),
        expanded: false,
        filtering: false,
        pick: None,
        current: None,
        window,
    };
    let mut events = Vec::new();
    rest.context_menu(|ui| menu_ui(ui, &m, true, &mut events));
    for event in events {
        if let RowEvent::Menu(effect) = event {
            explorer.apply(effect, ui.ctx(), queue);
        }
    }
}

/// The field of a new folder or a rename, above the tree, while one is being typed (PROJ-5).
/// Enter makes it, Esc gives up.
fn show_edit(ui: &mut Ui, explorer: &mut ExplorerState, queue: &mut Vec<Action>) {
    let Some(edit) = &mut explorer.edit else {
        return;
    };
    let label = match &edit.kind {
        EditKind::NewFolder { .. } => tr("explorer.new_folder_label"),
        EditKind::Rename { .. } => tr("explorer.rename_label"),
    };
    let id = Id::unique("explorer_inline_edit");
    let mut done = false;
    let mut cancel = false;
    ui.horizontal(|ui| {
        ui.label(label);
        let field = ui.add(
            TextEdit::singleline(&mut edit.text)
                .id(id)
                .desired_width(f32::INFINITY),
        );
        if std::mem::take(&mut edit.focus) {
            field.request_focus();
        }
        if field.lost_focus() {
            if ui.input(|i| i.key_pressed(Key::Enter)) {
                done = true;
            } else {
                cancel = true;
            }
        }
    });
    if let Some(err) = &edit.error {
        ui.colored_label(ui.visuals().error_fg_color, err);
    }
    if cancel {
        explorer.edit = None;
        return;
    }
    if done {
        let target = match &edit.kind {
            EditKind::NewFolder { parent } => project::new_folder_target(parent, &edit.text),
            EditKind::Rename { rel, is_dir } => project::rename_target(rel, &edit.text, *is_dir),
        };
        match (target, &edit.kind) {
            (Ok(rel), EditKind::NewFolder { .. }) => {
                queue.push(Action::Project(ProjectAction::NewFolder { rel }));
                explorer.edit = None;
            }
            (Ok(to), EditKind::Rename { rel, .. }) => {
                if to != *rel {
                    queue.push(Action::Project(ProjectAction::Rename {
                        from: rel.clone(),
                        to,
                    }));
                }
                explorer.edit = None;
            }
            (Err(err), _) => {
                edit.error = Some(err);
                edit.focus = true;
            }
        }
    }
}

/// What every row of one frame needs besides itself.
struct RowEnv<'a> {
    index: &'a WorkspaceIndex,
    prepared: &'a Prepared,
    cursor: Option<u32>,
    tree_focused: bool,
    /// The entry of the file picked for comparing, if it is in the index.
    pick_idx: Option<u32>,
    pick: Option<&'a Path>,
    current: Option<&'a Path>,
    window: WindowId,
    /// The workspace is a project: its menu entries are listed.
    in_project: bool,
}

impl RowEnv<'_> {
    fn menu_context(&self, on: MenuOn, idx: Option<u32>) -> MenuContext<'_> {
        let entry = idx.and_then(|i| self.index.entry(i));
        MenuContext {
            on,
            idx,
            path: idx.map_or_else(|| self.index.root.clone(), |i| self.index.abs_path(i)),
            rel: entry.map(|e| e.rel_path.clone()).unwrap_or_default(),
            expanded: idx.is_some_and(|i| {
                self.prepared
                    .rows
                    .iter()
                    .any(|r| r.idx == i && r.fold == Fold::Open)
            }),
            filtering: self.prepared.filtering,
            pick: self.pick,
            current: self.current,
            window: self.window,
        }
    }
}

/// Which tree a frame draws: the index, the document of the window's focused tab, the window.
#[derive(Clone, Copy)]
struct TreeOf<'a> {
    index: &'a Arc<WorkspaceIndex>,
    current: Option<&'a Path>,
    window: WindowId,
}

/// Reads the keys of the tree while it has the keyboard and applies them (WS-10). Returns the
/// rows to draw, worked out again when a folder opened or folded.
fn handle_tree_keys(
    ui: &mut Ui,
    tree: TreeOf<'_>,
    explorer: &mut ExplorerState,
    mut prepared: Prepared,
    page: usize,
    queue: &mut Vec<Action>,
) -> Prepared {
    let TreeOf {
        index,
        current,
        window,
    } = tree;
    let tree_id = tree_id(window);
    // The tree moves with the arrows itself; egui would move the focus to another widget.
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            tree_id,
            EventFilter {
                tab: false,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: false,
            },
        );
    });
    // Taking the keys out of the input also keeps them from the view behind (drawn later).
    let keys: Vec<TreeKey> = ui.input_mut(|i| {
        TreeKey::ALL
            .iter()
            .filter(|(key, _)| i.consume_key(Modifiers::NONE, *key))
            .map(|(_, tree_key)| *tree_key)
            .collect()
    });
    if keys.is_empty() {
        return prepared;
    }
    for key in keys {
        let step = tree_key(
            index,
            &prepared.rows,
            explorer.cursor,
            key,
            page,
            prepared.filtering,
        );
        match step {
            TreeMove::Cursor(idx) => {
                explorer.cursor = Some(idx);
                explorer.scroll_to_cursor = true;
            }
            TreeMove::Fold { idx, open } => {
                explorer.cursor = Some(idx);
                explorer.set_expanded(idx, open);
                prepared = explorer.prepare(index, current);
            }
            TreeMove::Open { idx, how } => queue.push(open_action(index, idx, window, how)),
            TreeMove::ToFilter => ui.memory_mut(|m| m.request_focus(filter_id(window))),
            TreeMove::Nothing => {}
        }
    }
    ui.memory_mut(|m| m.move_focus(FocusDirection::None));
    prepared
}

/// The rows of the tree, only those in view, with the keyboard and the right-click menus.
fn show_tree(
    ui: &mut Ui,
    index: &Arc<WorkspaceIndex>,
    explorer: &mut ExplorerState,
    prepared: Prepared,
    current: Option<&Path>,
    (window, in_project): (WindowId, bool),
    queue: &mut Vec<Action>,
) {
    let row_h = ui.text_style_height(&TextStyle::Body) + 4.0;
    let stride = row_h + ui.spacing().item_spacing.y;
    let tree_id = tree_id(window);
    let tree_focused = ui.memory(|m| m.has_focus(tree_id));
    let prepared = if tree_focused {
        let page = ((explorer.view_height / stride) as usize).saturating_sub(1);
        let tree = TreeOf {
            index,
            current,
            window,
        };
        handle_tree_keys(ui, tree, explorer, prepared, page, queue)
    } else {
        prepared
    };

    let mut events = Vec::new();
    let pick_idx = explorer
        .compare_pick
        .as_deref()
        .filter(|p| p.is_absolute())
        .and_then(|p| index.find(p));
    let env = RowEnv {
        index,
        prepared: &prepared,
        cursor: explorer.cursor,
        tree_focused,
        pick_idx,
        pick: explorer.compare_pick.as_deref(),
        current,
        window,
        in_project,
    };

    // The background of the list: clicking it gives the tree the keyboard, right-clicking it
    // opens the menu of the folder as a whole. The rows lie on top of it.
    let background = ui.interact(ui.available_rect_before_wrap(), tree_id, Sense::click());
    if background.clicked() {
        background.request_focus();
    }
    background.context_menu(|ui| {
        menu_ui(
            ui,
            &env.menu_context(MenuOn::Empty, None),
            env.in_project,
            &mut events,
        );
    });

    let mut area = ScrollArea::vertical()
        .id_salt("explorer_tree")
        .auto_shrink([false, false]);
    let cursor_row = env
        .cursor
        .and_then(|c| prepared.rows.iter().position(|r| r.idx == c));
    // The list follows the reader only when the pointer is not over it: a row being clicked
    // must not move away. A cursor moved by key is always brought into view.
    let in_panel = ui.rect_contains_pointer(ui.max_rect());
    if std::mem::take(&mut explorer.scroll_to_cursor)
        && let Some(row) = cursor_row
    {
        if let Some(offset) =
            scroll_target(row, stride, explorer.scroll_offset, explorer.view_height)
        {
            area = area.vertical_scroll_offset(offset);
        }
    } else if !in_panel
        && let Some(row) = prepared.current_row
        && let Some(offset) =
            scroll_target(row, stride, explorer.scroll_offset, explorer.view_height)
    {
        area = area.vertical_scroll_offset(offset);
    }

    let output = area.show_rows(ui, row_h, prepared.rows.len(), |ui, range| {
        for row in &prepared.rows[range] {
            show_row(ui, row_h, row, &env, &mut events);
        }
    });
    explorer.scroll_offset = output.state.clamped_offset().y;
    explorer.view_height = output.inner_rect.height();

    for event in events {
        match event {
            RowEvent::Select(idx) => {
                explorer.cursor = Some(idx);
                ui.memory_mut(|m| m.request_focus(tree_id));
            }
            RowEvent::Toggle(idx) => explorer.toggle(idx),
            RowEvent::Open(idx, how) => queue.push(open_action(index, idx, window, how)),
            RowEvent::Menu(effect) => explorer.apply(effect, ui.ctx(), queue),
        }
    }
}

/// The entries of a right-click menu for `m` (with the project's when `in_project`); a chosen
/// one becomes an event.
fn menu_ui(ui: &mut Ui, m: &MenuContext<'_>, in_project: bool, events: &mut Vec<RowEvent>) {
    for entry in menu_entries_for(m.on, in_project) {
        if entry.separator_before {
            ui.separator();
        }
        let button = egui::Button::new(tr((entry.name)(m)));
        if ui.add_enabled((entry.enabled)(m), button).clicked() {
            events.extend((entry.effect)(m).map(RowEvent::Menu));
            ui.close();
        }
    }
}

/// Draws one row: the fold triangle of a folder, the name (one line, shortened with "…" when
/// too long; the relative path in a tooltip), the keyboard cursor and the comparison pick, and
/// turns its clicks into events. A click on a folder folds it; on a file it opens the file in
/// the kind of tab [`explorer_click`] decides. The row is a button with its name (and, for a
/// folder, whether it is open) for the accessibility tree.
fn show_row(ui: &mut Ui, row_h: f32, row: &Row, env: &RowEnv<'_>, events: &mut Vec<RowEvent>) {
    let Some(entry) = env.index.entry(row.idx) else {
        return;
    };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), Sense::hover());
    let indent = f32::from(row.depth.min(MAX_INDENT_DEPTH)) * INDENT;
    let fold_rect =
        Rect::from_min_size(rect.min + egui::vec2(indent, 0.0), egui::vec2(row_h, row_h));
    let picked = env.pick_idx == Some(row.idx);
    let mark_w = if picked { 14.0 } else { 0.0 };
    let name_rect = Rect::from_min_max(
        Pos2::new(fold_rect.right(), rect.top()),
        Pos2::new(rect.right() - mark_w, rect.bottom()),
    );
    // Clicks only: the tree as a whole holds the keyboard, not each row.
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("explorer_row", row.idx)),
        Sense::CLICK,
    );
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, &entry.name));
    if row.fold != Fold::Leaf {
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_expanded(row.fold == Fold::Open);
        });
    }

    let is_current = env.prepared.current == Some(row.idx);
    let visuals = ui.visuals().clone();
    let painter = ui.painter();
    if is_current {
        painter.rect_filled(rect, 2.0, visuals.selection.bg_fill);
    } else if response.hovered() {
        painter.rect_filled(rect, 2.0, visuals.widgets.hovered.weak_bg_fill);
    }
    // The keyboard cursor is an outline, unlike the filled current document.
    if env.tree_focused && env.cursor == Some(row.idx) {
        painter.rect_stroke(
            rect.shrink(0.5),
            2.0,
            egui::Stroke::new(1.0, visuals.strong_text_color()),
            StrokeKind::Inside,
        );
    }
    let text_color = if is_current {
        visuals.selection.stroke.color
    } else {
        visuals.text_color()
    };
    if row.fold != Fold::Leaf {
        let color = if response.hovered() {
            visuals.strong_text_color()
        } else {
            visuals.weak_text_color()
        };
        painter.add(triangle(fold_rect, row.fold == Fold::Open, color));
    }
    if picked {
        let center = Pos2::new(rect.right() - mark_w / 2.0, rect.center().y);
        painter.circle_filled(center, 3.5, visuals.warn_fg_color);
    }
    let job = title_job(
        &entry.name,
        &row.matches,
        ui.style().text_styles[&TextStyle::Body].clone(),
        text_color,
        visuals.warn_fg_color.gamma_multiply(0.45),
        (name_rect.width() - 4.0).max(0.0),
    );
    let galley = ui.painter().layout_job(job);
    let pos = Pos2::new(
        name_rect.left() + 2.0,
        name_rect.center().y - galley.size().y / 2.0,
    );
    ui.painter().galley(pos, galley, text_color);

    let response = response.on_hover_ui(|ui| {
        ui.label(entry.rel_path.display().to_string());
        if picked {
            ui.weak(tr("explorer.picked"));
        }
    });
    let (clicked, middle) = (response.clicked(), response.middle_clicked());
    if clicked || middle || response.secondary_clicked() {
        events.push(RowEvent::Select(row.idx));
    }
    match entry.kind {
        EntryKind::Dir if clicked && !env.prepared.filtering => {
            events.push(RowEvent::Toggle(row.idx));
        }
        EntryKind::Pdf if clicked || middle => {
            let ctrl = ui.input(|i| i.modifiers.ctrl);
            let how = explorer_click(response.double_clicked(), middle, ctrl);
            events.push(RowEvent::Open(row.idx, how));
        }
        _ => {}
    }
    response.context_menu(|ui| {
        let on = match entry.kind {
            EntryKind::Dir => MenuOn::Folder,
            EntryKind::Pdf => MenuOn::File,
        };
        menu_ui(
            ui,
            &env.menu_context(on, Some(row.idx)),
            env.in_project,
            events,
        );
    });
}

#[cfg(test)]
mod tests;
