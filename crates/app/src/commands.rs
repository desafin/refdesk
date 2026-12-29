//! The command table (`docs/ARCHITECTURE.md` §5.3).
//!
//! Every user command is one row: identifier, name (an i18n key), default shortcut, a function
//! that says whether it is possible now, and a function that builds its [`Action`]. Menus and
//! shortcut handling read this table and nothing else; there are no shortcuts or menu entries
//! written down elsewhere.

use egui::{Key, KeyboardShortcut, ModifierNames, Modifiers};
use refdesk_core::{ItemKind, ZoomMode};

use crate::action::Action;
use crate::overlays::palette::PaletteMode;
use crate::panels::marks::MarksAction;
use crate::panels::project::{self, ProjectAction};
use crate::panels::sidebar::SidebarSection;
use crate::state::{AppState, PdfTab, Tab, TabId};
use crate::views::help::{HelpAction, HelpPage};
use crate::windows::dock::SplitDir;

/// The menu a command appears in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuGroup {
    /// The "File" menu.
    File,
    /// The "Edit" menu.
    Edit,
    /// The "View" menu.
    View,
    /// The "Go" menu: history and page jumps.
    Go,
    /// The "Tab" menu.
    Tab,
    /// The "Window" menu. It also lists the open windows (see `windows::menu_bar`).
    Window,
    /// The "Help" menu, last in the menu bar (WP-97).
    Help,
}

impl MenuGroup {
    /// The menus in the order they appear in the menu bar.
    pub const ALL: [MenuGroup; 7] = [
        MenuGroup::File,
        MenuGroup::Edit,
        MenuGroup::View,
        MenuGroup::Go,
        MenuGroup::Tab,
        MenuGroup::Window,
        MenuGroup::Help,
    ];

    /// The i18n key of the menu title.
    pub fn name_key(self) -> &'static str {
        match self {
            MenuGroup::File => "menu.file",
            MenuGroup::Edit => "menu.edit",
            MenuGroup::View => "menu.view",
            MenuGroup::Go => "menu.go",
            MenuGroup::Tab => "menu.tab",
            MenuGroup::Window => "menu.window",
            MenuGroup::Help => "menu.help",
        }
    }
}

/// One row of the command table.
pub struct Command {
    /// Stable identifier, for configuration and the command palette.
    pub id: &'static str,
    /// i18n key of the displayed name.
    pub name_key: &'static str,
    /// The menu the command is listed in.
    pub menu: MenuGroup,
    /// The default shortcut, shown in the menu.
    pub shortcut: Option<KeyboardShortcut>,
    /// More key combinations that run the command but are not displayed. Used where keyboard
    /// layouts differ (`Ctrl+Shift+=` produces `+`, not `=`).
    pub aliases: &'static [KeyboardShortcut],
    /// Whether the command can run now.
    pub enabled: fn(&AppState) -> bool,
    /// The action the command produces; `None` when there is nothing to do.
    pub action: fn(&AppState) -> Option<Action>,
}

impl Command {
    /// The action to dispatch if the command is possible now.
    pub fn run(&self, state: &AppState) -> Option<Action> {
        log::debug!("command {}", self.id);
        if (self.enabled)(state) {
            (self.action)(state)
        } else {
            None
        }
    }

    /// Every key combination that triggers this command.
    pub fn all_shortcuts(&self) -> impl Iterator<Item = KeyboardShortcut> {
        self.shortcut
            .into_iter()
            .chain(self.aliases.iter().copied())
    }
}

const CTRL: Modifiers = Modifiers::CTRL;
const CTRL_SHIFT: Modifiers = Modifiers::CTRL.plus(Modifiers::SHIFT);
const CTRL_ALT: Modifiers = Modifiers::CTRL.plus(Modifiers::ALT);

fn always(_: &AppState) -> bool {
    true
}

/// A folder is open as the workspace (WS-1).
fn has_workspace(state: &AppState) -> bool {
    state.workspace.is_some()
}

/// The workspace is a project (background translation, TR-15).
fn has_project(state: &AppState) -> bool {
    state.pretranslate.has_project()
}

/// Folds or unfolds a sidebar section of the focused window (WS-7).
fn toggle_section(state: &AppState, section: SidebarSection) -> Option<Action> {
    Some(Action::ToggleSidebarSection {
        window: state.focused_window().id,
        section,
    })
}

fn has_pdf_focus(state: &AppState) -> bool {
    state.focused_pdf().is_some()
}

/// The focused tab can zoom: a PDF tab or a comparison tab.
fn has_zoom_focus(state: &AppState) -> bool {
    focused_zoom(state).is_some()
}

/// The focused tab that zooms, with its zoom mode and actual factor: a PDF tab, or the side in
/// use of a comparison tab.
fn focused_zoom(state: &AppState) -> Option<(TabId, ZoomMode, Option<f32>)> {
    let id = state.focus?;
    let pdf = match state.tabs.get(id)? {
        Tab::Pdf(pdf) => pdf,
        Tab::Diff(diff) => diff.side(diff.active),
        Tab::Start | Tab::Help(_) => return None,
    };
    Some((id, pdf.view.zoom, pdf.ui.effective_zoom))
}

/// The focused comparison tab has a valid result with changes to move between (DIFF-5).
fn has_diff_changes(state: &AppState) -> bool {
    state.focused_diff().is_some_and(|(_, diff)| {
        diff.fresh_result(&state.docs)
            .is_some_and(|r| !r.changes.is_empty())
    })
}

/// The focused tab is a comparison tab.
fn has_diff_focus(state: &AppState) -> bool {
    state.focused_diff().is_some()
}

/// The focused pane has more than one tab.
fn has_several_tabs(state: &AppState) -> bool {
    let dock = &state.focused_window().dock;
    dock.focused_tab()
        .is_some_and(|tab| dock.pane_tabs(tab).len() > 1)
}

/// The focused window is split.
fn has_several_panes(state: &AppState) -> bool {
    state.focused_window().dock.pane_count() > 1
}

/// Some search is remembered.
fn has_search_history(state: &AppState) -> bool {
    !state.search_history.is_empty()
}

/// The focused PDF view (the side in use of a comparison tab) has selected text.
fn has_selection(state: &AppState) -> bool {
    match state.focus.and_then(|id| state.tabs.get(id)) {
        Some(Tab::Pdf(pdf)) => pdf.ui.has_selection(),
        // A comparison tab copies from the side in use.
        Some(Tab::Diff(diff)) => diff.side(diff.active).ui.has_selection(),
        _ => false,
    }
}

/// The focused tab is a PDF tab with selected text (translation works in PDF tabs only).
fn has_pdf_selection(state: &AppState) -> bool {
    state
        .focused_pdf()
        .is_some_and(|(_, pdf)| pdf.ui.has_selection())
}

/// The focused PDF view has an earlier history entry.
fn can_go_back(state: &AppState) -> bool {
    state
        .focused_pdf()
        .is_some_and(|(_, pdf)| pdf.view.history.can_back())
}

/// The focused PDF view has a later history entry.
fn can_go_forward(state: &AppState) -> bool {
    state
        .focused_pdf()
        .is_some_and(|(_, pdf)| pdf.view.history.can_forward())
}

/// The focused tab is a preview tab (WS-3).
fn has_preview_focus(state: &AppState) -> bool {
    state.focus.is_some_and(|tab| is_preview_tab(state, tab))
}

fn has_closed_tabs(state: &AppState) -> bool {
    !state.closed_tabs.is_empty()
}

fn has_several_windows(state: &AppState) -> bool {
    state.windows.len() > 1
}

fn split_focused(state: &AppState, dir: SplitDir) -> Option<Action> {
    let (tab, _) = state.focused_pdf()?;
    Some(Action::SplitTab { tab, dir })
}

fn can_close_tab(state: &AppState) -> bool {
    state.focus.is_some_and(|tab| is_closable_tab(state, tab))
}

fn has_ready_pdf_focus(state: &AppState) -> bool {
    state
        .focused_pdf()
        .and_then(|(_, pdf)| state.docs.get(pdf.doc))
        .is_some_and(|doc| doc.info().is_some())
}

/// There is a place to save captures (SHOT-10). Without one (tests) saving is off.
fn has_capture_folder(state: &AppState) -> bool {
    state.paths.is_some()
}

/// A capture series can start or stop in the focused view: a ready PDF view and a place to save
/// its captures (SHOT-7).
fn can_capture_series(state: &AppState) -> bool {
    has_ready_pdf_focus(state) && has_capture_folder(state)
}

/// The focused PDF view has a table of contents with places in it (copying the text of a section,
/// searching in a chapter).
fn has_sections_focus(state: &AppState) -> bool {
    state
        .focus
        .is_some_and(|tab| crate::views::copy_text::has_sections(state, tab))
}

fn zoom_action(state: &AppState, change: fn(ZoomMode, Option<f32>) -> ZoomMode) -> Option<Action> {
    let (tab, zoom, effective) = focused_zoom(state)?;
    Some(Action::SetZoom {
        tab,
        zoom: change(zoom, effective),
    })
}

fn set_zoom(state: &AppState, zoom: ZoomMode) -> Option<Action> {
    let (tab, _, _) = focused_zoom(state)?;
    Some(Action::SetZoom { tab, zoom })
}

/// Sets the scroll speed one step up or down the menu's list (VIEW-12).
fn scroll_speed_step(state: &AppState, up: bool) -> Option<Action> {
    let speed = refdesk_core::step_scroll_speed(state.scroll_speed(), up);
    Some(Action::SetScrollSpeed(Some(speed)))
}

/// Swaps original and dark page colours; "follow the theme" becomes the opposite of what is
/// shown now (VIEW-7).
fn toggle_page_colors(state: &AppState) -> Option<Action> {
    let pref = crate::theme::page_colors_pref(state);
    let shown = state.textures.page_colors();
    Some(Action::SetPageColors(refdesk_core::toggled_page_colors(
        pref, shown,
    )))
}

/// "Next/Previous Bookmark" and "Next/Previous Highlight" for the focused PDF tab (ETC-2, ETC-3).
fn marks_step(state: &AppState, kind: ItemKind, forward: bool) -> Option<Action> {
    let (tab, _) = state.focused_pdf()?;
    Some(Action::Marks(match kind {
        ItemKind::Bookmark => MarksAction::StepBookmark { tab, forward },
        ItemKind::Highlight => MarksAction::StepHighlight { tab, forward },
    }))
}

/// The command table. Order is the order within each menu.
pub static COMMANDS: &[Command] = &[
    Command {
        id: "file.open",
        name_key: "cmd.file.open",
        menu: MenuGroup::File,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::O)),
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::OpenFileDialog),
    },
    Command {
        id: "file.open_folder",
        name_key: "cmd.file.open_folder",
        menu: MenuGroup::File,
        shortcut: Some(KeyboardShortcut::new(CTRL_SHIFT, Key::O)),
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::OpenFolderDialog),
    },
    Command {
        id: "file.close_folder",
        name_key: "cmd.file.close_folder",
        menu: MenuGroup::File,
        shortcut: None,
        aliases: &[],
        enabled: has_workspace,
        action: |_| Some(Action::CloseFolder),
    },
    Command {
        id: "file.new_project",
        name_key: "cmd.file.new_project",
        menu: MenuGroup::File,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::Project(ProjectAction::NewDialog)),
    },
    Command {
        id: "file.open_project",
        name_key: "cmd.file.open_project",
        menu: MenuGroup::File,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::Project(ProjectAction::OpenDialog)),
    },
    Command {
        id: "file.import",
        name_key: "cmd.file.import",
        menu: MenuGroup::File,
        shortcut: Some(KeyboardShortcut::new(CTRL_SHIFT, Key::I)),
        aliases: &[],
        enabled: project::has_project,
        action: |s| {
            Some(Action::Project(ProjectAction::ImportDialog {
                into: project::import_target(s),
            }))
        },
    },
    Command {
        id: "file.import_folder",
        name_key: "cmd.file.import_folder",
        menu: MenuGroup::File,
        shortcut: None,
        aliases: &[],
        enabled: project::has_project,
        action: |s| {
            Some(Action::Project(ProjectAction::ImportFolderDialog {
                into: project::import_target(s),
            }))
        },
    },
    Command {
        id: "file.import_paste",
        name_key: "cmd.file.import_paste",
        menu: MenuGroup::File,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::Project(ProjectAction::Paste { text: None })),
    },
    Command {
        id: "file.project_trash",
        name_key: "cmd.file.project_trash",
        menu: MenuGroup::File,
        shortcut: None,
        aliases: &[],
        enabled: project::has_project,
        action: |_| Some(Action::Project(ProjectAction::ShowTrash)),
    },
    Command {
        id: "file.rename_project",
        name_key: "cmd.file.rename_project",
        menu: MenuGroup::File,
        shortcut: None,
        aliases: &[],
        enabled: project::has_project,
        action: |_| Some(Action::Project(ProjectAction::RenameProjectDialog)),
    },
    Command {
        id: "tab.close",
        name_key: "cmd.tab.close",
        menu: MenuGroup::File,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::W)),
        aliases: &[],
        enabled: can_close_tab,
        action: |s| s.focus.map(Action::CloseTab),
    },
    Command {
        id: "app.quit",
        name_key: "cmd.app.quit",
        menu: MenuGroup::File,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::Q)),
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::Quit),
    },
    Command {
        id: "edit.add_bookmark",
        name_key: "cmd.edit.add_bookmark",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::D)),
        aliases: &[],
        enabled: has_ready_pdf_focus,
        action: |s| s.focus.map(|t| Action::Marks(MarksAction::AddBookmark(t))),
    },
    Command {
        id: "edit.next_bookmark",
        name_key: "cmd.edit.next_bookmark",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: |s| crate::panels::marks::focused_has(s, ItemKind::Bookmark),
        action: |s| marks_step(s, ItemKind::Bookmark, true),
    },
    Command {
        id: "edit.prev_bookmark",
        name_key: "cmd.edit.prev_bookmark",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: |s| crate::panels::marks::focused_has(s, ItemKind::Bookmark),
        action: |s| marks_step(s, ItemKind::Bookmark, false),
    },
    Command {
        id: "edit.set_mark",
        name_key: "cmd.edit.set_mark",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(Modifiers::NONE, Key::M)),
        aliases: &[],
        enabled: has_ready_pdf_focus,
        action: |s| {
            s.focus
                .map(|tab| Action::Marks(MarksAction::StartMark { tab, go: false }))
        },
    },
    Command {
        id: "edit.go_to_mark",
        name_key: "cmd.edit.go_to_mark",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(Modifiers::NONE, Key::Quote)),
        aliases: &[],
        enabled: has_ready_pdf_focus,
        action: |s| {
            s.focus
                .map(|tab| Action::Marks(MarksAction::StartMark { tab, go: true }))
        },
    },
    Command {
        id: "edit.highlight",
        name_key: "cmd.edit.highlight",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::H)),
        aliases: &[],
        enabled: has_pdf_selection,
        action: |s| {
            s.focus
                .map(|tab| Action::Marks(MarksAction::Highlight { tab, color: None }))
        },
    },
    Command {
        id: "edit.next_highlight",
        name_key: "cmd.edit.next_highlight",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: |s| crate::panels::marks::focused_has(s, ItemKind::Highlight),
        action: |s| marks_step(s, ItemKind::Highlight, true),
    },
    Command {
        id: "edit.prev_highlight",
        name_key: "cmd.edit.prev_highlight",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: |s| crate::panels::marks::focused_has(s, ItemKind::Highlight),
        action: |s| marks_step(s, ItemKind::Highlight, false),
    },
    Command {
        id: "edit.copy_highlights",
        name_key: "cmd.edit.copy_highlights",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: |s| crate::panels::marks::focused_has(s, ItemKind::Highlight),
        action: |s| {
            s.focus
                .map(|t| Action::Marks(MarksAction::CopyAllHighlights(t)))
        },
    },
    Command {
        id: "view.show_marks",
        name_key: "cmd.view.show_marks",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::Marks(MarksAction::Show)),
    },
    Command {
        id: "edit.copy",
        name_key: "cmd.edit.copy",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::C)),
        aliases: &[],
        enabled: has_selection,
        action: |s| s.focus.map(Action::CopySelection),
    },
    Command {
        id: "edit.translate_selection",
        name_key: "cmd.edit.translate_selection",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(Modifiers::SHIFT, Key::F2)),
        aliases: &[],
        enabled: has_pdf_selection,
        action: |s| s.focus.map(Action::TranslateSelection),
    },
    Command {
        id: "edit.copy_location",
        name_key: "cmd.edit.copy_location",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(CTRL_SHIFT, Key::L)),
        aliases: &[],
        enabled: has_ready_pdf_focus,
        action: |s| s.focus.map(Action::CopyLocation),
    },
    Command {
        id: "edit.copy_citation",
        name_key: "cmd.edit.copy_citation",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: has_ready_pdf_focus,
        action: |s| s.focus.map(Action::CopyCitation),
    },
    Command {
        id: "edit.copy_section_text",
        name_key: "cmd.edit.copy_section_text",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: has_sections_focus,
        action: |s| s.focus.map(Action::CopySectionText),
    },
    Command {
        id: "edit.copy_chapter_text",
        name_key: "cmd.edit.copy_chapter_text",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: has_sections_focus,
        action: |s| s.focus.map(Action::CopyChapterText),
    },
    Command {
        id: "edit.clear_search_history",
        name_key: "cmd.edit.clear_search_history",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: has_search_history,
        action: |_| Some(Action::ClearSearchHistory),
    },
    Command {
        id: "edit.find",
        name_key: "cmd.edit.find",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::F)),
        aliases: &[],
        enabled: has_pdf_focus,
        action: |s| s.focus.map(Action::Find),
    },
    Command {
        id: "edit.find_in_chapter",
        name_key: "cmd.edit.find_in_chapter",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: has_sections_focus,
        action: |s| s.focus.map(Action::FindInChapter),
    },
    Command {
        id: "edit.find_all",
        name_key: "cmd.edit.find_all",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(CTRL_SHIFT, Key::F)),
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::ShowGlobalSearch),
    },
    Command {
        id: "edit.find_next",
        name_key: "cmd.edit.find_next",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(Modifiers::NONE, Key::F3)),
        aliases: &[],
        enabled: has_pdf_focus,
        action: |s| s.focus.map(Action::FindNext),
    },
    Command {
        id: "edit.find_prev",
        name_key: "cmd.edit.find_prev",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(Modifiers::SHIFT, Key::F3)),
        aliases: &[],
        enabled: has_pdf_focus,
        action: |s| s.focus.map(Action::FindPrev),
    },
    Command {
        id: "edit.find_all_next",
        name_key: "cmd.edit.find_all_next",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(Modifiers::NONE, Key::F4)),
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::GlobalSearchStep { forward: true }),
    },
    Command {
        id: "edit.find_all_prev",
        name_key: "cmd.edit.find_all_prev",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(Modifiers::SHIFT, Key::F4)),
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::GlobalSearchStep { forward: false }),
    },
    Command {
        id: "edit.find_all_clear",
        name_key: "cmd.edit.find_all_clear",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: |s| s.global_search.has_query(),
        action: |_| Some(Action::ClearGlobalSearch),
    },
    Command {
        id: "edit.capture_region",
        name_key: "cmd.edit.capture_region",
        menu: MenuGroup::Edit,
        shortcut: Some(KeyboardShortcut::new(CTRL_SHIFT, Key::C)),
        aliases: &[],
        enabled: has_ready_pdf_focus,
        action: |s| s.focus.map(Action::StartCapture),
    },
    Command {
        id: "edit.capture_page",
        name_key: "cmd.edit.capture_page",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: has_ready_pdf_focus,
        action: |s| s.focus.map(Action::CapturePage),
    },
    Command {
        id: "edit.capture_series",
        name_key: "cmd.edit.capture_series",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: can_capture_series,
        action: |s| s.focus.map(Action::StartCaptureSeries),
    },
    Command {
        id: "edit.capture_folder_pick",
        name_key: "cmd.edit.capture_folder_pick",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: has_capture_folder,
        action: |_| Some(Action::PickCaptureFolder),
    },
    Command {
        id: "edit.capture_folder_open",
        name_key: "cmd.edit.capture_folder_open",
        menu: MenuGroup::Edit,
        shortcut: None,
        aliases: &[],
        enabled: has_capture_folder,
        action: |_| Some(Action::OpenCaptureFolder),
    },
    Command {
        id: "view.zoom_in",
        name_key: "cmd.view.zoom_in",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::Equals)),
        aliases: &[KeyboardShortcut::new(CTRL, Key::Plus)],
        enabled: has_zoom_focus,
        action: |s| zoom_action(s, zoom_in),
    },
    Command {
        id: "view.zoom_out",
        name_key: "cmd.view.zoom_out",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::Minus)),
        aliases: &[],
        enabled: has_zoom_focus,
        action: |s| zoom_action(s, zoom_out),
    },
    Command {
        id: "view.zoom_reset",
        name_key: "cmd.view.zoom_reset",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::Num0)),
        aliases: &[],
        enabled: has_zoom_focus,
        action: |s| set_zoom(s, ZoomMode::Custom(1.0)),
    },
    Command {
        id: "view.zoom_region",
        name_key: "cmd.view.zoom_region",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(Modifiers::NONE, Key::Z)),
        aliases: &[],
        enabled: has_ready_pdf_focus,
        action: |s| s.focus.map(Action::StartRegionZoom),
    },
    Command {
        id: "view.zoom_back",
        name_key: "cmd.view.zoom_back",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(Modifiers::SHIFT, Key::Z)),
        aliases: &[],
        enabled: crate::overlays::region_zoom::can_go_back,
        action: |s| s.focus.map(Action::ZoomBack),
    },
    Command {
        id: "view.fit_width",
        name_key: "cmd.view.fit_width",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: has_zoom_focus,
        action: |s| set_zoom(s, ZoomMode::FitWidth),
    },
    Command {
        id: "view.fit_page",
        name_key: "cmd.view.fit_page",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: has_zoom_focus,
        action: |s| set_zoom(s, ZoomMode::FitPage),
    },
    Command {
        id: "view.scroll_faster",
        name_key: "cmd.view.scroll_faster",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |s| scroll_speed_step(s, true),
    },
    Command {
        id: "view.scroll_slower",
        name_key: "cmd.view.scroll_slower",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |s| scroll_speed_step(s, false),
    },
    Command {
        id: "view.toggle_page_colors",
        name_key: "cmd.view.toggle_page_colors",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::I)),
        aliases: &[],
        enabled: always,
        action: toggle_page_colors,
    },
    Command {
        id: "view.cycle_theme",
        name_key: "cmd.view.cycle_theme",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |s| {
            Some(Action::SetTheme(crate::theme::cycle_theme(
                crate::theme::theme(s),
            )))
        },
    },
    Command {
        id: "nav.back",
        name_key: "cmd.nav.back",
        menu: MenuGroup::Go,
        shortcut: Some(KeyboardShortcut::new(Modifiers::ALT, Key::ArrowLeft)),
        aliases: &[],
        enabled: can_go_back,
        action: |s| s.focus.map(Action::Back),
    },
    Command {
        id: "nav.forward",
        name_key: "cmd.nav.forward",
        menu: MenuGroup::Go,
        shortcut: Some(KeyboardShortcut::new(Modifiers::ALT, Key::ArrowRight)),
        aliases: &[],
        enabled: can_go_forward,
        action: |s| s.focus.map(Action::Forward),
    },
    Command {
        id: "nav.link_hints",
        name_key: "cmd.nav.link_hints",
        menu: MenuGroup::Go,
        shortcut: Some(KeyboardShortcut::new(Modifiers::NONE, Key::F)),
        aliases: &[],
        enabled: has_ready_pdf_focus,
        action: |s| {
            s.focus.map(|tab| Action::ShowLinkHints {
                tab,
                new_tab: false,
            })
        },
    },
    Command {
        id: "nav.link_hints_new_tab",
        name_key: "cmd.nav.link_hints_new_tab",
        menu: MenuGroup::Go,
        shortcut: Some(KeyboardShortcut::new(Modifiers::SHIFT, Key::F)),
        aliases: &[],
        enabled: has_ready_pdf_focus,
        action: |s| {
            s.focus
                .map(|tab| Action::ShowLinkHints { tab, new_tab: true })
        },
    },
    Command {
        id: "view.close_pinned",
        name_key: "cmd.view.close_pinned",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: crate::overlays::pinned_preview::has_pinned,
        action: |s| s.focus.map(Action::CloseAllPinned),
    },
    Command {
        id: "view.goto_page",
        name_key: "cmd.view.goto_page",
        menu: MenuGroup::Go,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::G)),
        aliases: &[],
        enabled: has_ready_pdf_focus,
        action: |s| s.focus.map(Action::ShowGoToPage),
    },
    Command {
        id: "view.toggle_toc",
        name_key: "cmd.view.toggle_toc",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(Modifiers::NONE, Key::F9)),
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::ToggleToc),
    },
    Command {
        id: "view.show_explorer",
        name_key: "cmd.view.show_explorer",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(CTRL_SHIFT, Key::E)),
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::ShowExplorer),
    },
    Command {
        id: "view.show_pages",
        name_key: "cmd.view.show_pages",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::ShowPages),
    },
    Command {
        id: "view.toggle_explorer_section",
        name_key: "cmd.view.toggle_explorer_section",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |s| toggle_section(s, SidebarSection::Explorer),
    },
    Command {
        id: "view.toggle_outline_section",
        name_key: "cmd.view.toggle_outline_section",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |s| toggle_section(s, SidebarSection::Outline),
    },
    Command {
        id: "view.refresh_explorer",
        name_key: "cmd.view.refresh_explorer",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: has_workspace,
        action: |_| Some(Action::RefreshWorkspace),
    },
    Command {
        id: "view.translate_mode",
        name_key: "cmd.view.translate_mode",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(Modifiers::NONE, Key::F2)),
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::ToggleTranslateMode),
    },
    Command {
        id: "view.pretranslate",
        name_key: "cmd.view.pretranslate",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: has_project,
        action: |_| Some(Action::TogglePretranslate),
    },
    Command {
        id: "view.pretranslate_clear",
        name_key: "cmd.view.pretranslate_clear",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: has_project,
        action: |_| Some(Action::ClearPretranslations { confirmed: false }),
    },
    Command {
        id: MODEL_DOWNLOAD_COMMAND,
        name_key: "cmd.view.translate_model_download",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |_| {
            Some(Action::ModelDownload(
                crate::overlays::model_download::DownloadAction::Show,
            ))
        },
    },
    Command {
        id: "view.toggle_breadcrumb",
        name_key: "cmd.view.toggle_breadcrumb",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::ToggleBreadcrumb),
    },
    Command {
        id: "palette.commands",
        name_key: "cmd.palette.commands",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(CTRL_SHIFT, Key::P)),
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::ShowPalette(PaletteMode::Commands)),
    },
    Command {
        id: "palette.quick_open",
        name_key: "cmd.palette.quick_open",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::P)),
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::ShowPalette(PaletteMode::QuickOpen)),
    },
    Command {
        id: "diff.start",
        name_key: "cmd.diff.start",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::ShowDiffDialog),
    },
    Command {
        id: "diff.next_change",
        name_key: "cmd.diff.next_change",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(Modifiers::NONE, Key::F7)),
        aliases: &[],
        enabled: has_diff_changes,
        action: |s| s.focus.map(Action::NextChange),
    },
    Command {
        id: "diff.prev_change",
        name_key: "cmd.diff.prev_change",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(Modifiers::SHIFT, Key::F7)),
        aliases: &[],
        enabled: has_diff_changes,
        action: |s| s.focus.map(Action::PrevChange),
    },
    Command {
        id: "diff.toggle_changes",
        name_key: "cmd.diff.toggle_changes",
        menu: MenuGroup::View,
        shortcut: Some(KeyboardShortcut::new(Modifiers::NONE, Key::F8)),
        aliases: &[],
        enabled: has_diff_focus,
        action: |s| s.focus.map(Action::ToggleChangesPanel),
    },
    Command {
        id: "diff.toggle_margin_guides",
        name_key: "cmd.diff.toggle_margin_guides",
        menu: MenuGroup::View,
        shortcut: None,
        aliases: &[],
        enabled: has_diff_focus,
        action: |s| s.focus.map(Action::ToggleDiffMarginGuides),
    },
    Command {
        id: "tab.next",
        name_key: "cmd.tab.next",
        menu: MenuGroup::Tab,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::Tab)),
        aliases: &[],
        enabled: has_several_tabs,
        action: |_| Some(Action::NextTab),
    },
    Command {
        id: "tab.prev",
        name_key: "cmd.tab.prev",
        menu: MenuGroup::Tab,
        shortcut: Some(KeyboardShortcut::new(CTRL_SHIFT, Key::Tab)),
        aliases: &[],
        enabled: has_several_tabs,
        action: |_| Some(Action::PrevTab),
    },
    Command {
        id: "tab.duplicate",
        name_key: "cmd.tab.duplicate",
        menu: MenuGroup::Tab,
        shortcut: None,
        aliases: &[],
        enabled: has_pdf_focus,
        action: |s| s.focus.map(Action::DuplicateTab),
    },
    Command {
        id: "tab.pin",
        name_key: "cmd.tab.pin",
        menu: MenuGroup::Tab,
        shortcut: None,
        aliases: &[],
        enabled: has_preview_focus,
        action: |s| s.focus.map(Action::PinTab),
    },
    Command {
        id: "tab.split_right",
        name_key: "cmd.tab.split_right",
        menu: MenuGroup::Tab,
        shortcut: Some(KeyboardShortcut::new(CTRL, Key::Backslash)),
        aliases: &[],
        enabled: has_pdf_focus,
        action: |s| split_focused(s, SplitDir::Right),
    },
    Command {
        id: "tab.split_down",
        name_key: "cmd.tab.split_down",
        menu: MenuGroup::Tab,
        shortcut: Some(KeyboardShortcut::new(CTRL_SHIFT, Key::Backslash)),
        // With Shift held, most layouts report `\` as `|`.
        aliases: &[KeyboardShortcut::new(CTRL_SHIFT, Key::Pipe)],
        enabled: has_pdf_focus,
        action: |s| split_focused(s, SplitDir::Down),
    },
    Command {
        id: "tab.focus_next_pane",
        name_key: "cmd.tab.focus_next_pane",
        menu: MenuGroup::Tab,
        shortcut: Some(KeyboardShortcut::new(Modifiers::NONE, Key::F6)),
        aliases: &[],
        enabled: has_several_panes,
        action: |_| Some(Action::FocusNextPane),
    },
    Command {
        id: "tab.reopen_closed",
        name_key: "cmd.tab.reopen_closed",
        menu: MenuGroup::Tab,
        shortcut: Some(KeyboardShortcut::new(CTRL_SHIFT, Key::T)),
        aliases: &[],
        enabled: has_closed_tabs,
        action: |_| Some(Action::ReopenClosedTab),
    },
    Command {
        id: "window.new",
        name_key: "cmd.window.new",
        menu: MenuGroup::Window,
        shortcut: Some(KeyboardShortcut::new(CTRL_SHIFT, Key::N)),
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::NewWindow),
    },
    Command {
        id: "window.detach_tab",
        name_key: "cmd.window.detach_tab",
        menu: MenuGroup::Window,
        shortcut: Some(KeyboardShortcut::new(CTRL_ALT, Key::N)),
        aliases: &[],
        enabled: can_close_tab,
        action: |s| s.focus.map(Action::DetachTab),
    },
    Command {
        id: "window.merge_all",
        name_key: "cmd.window.merge_all",
        menu: MenuGroup::Window,
        shortcut: None,
        aliases: &[],
        enabled: has_several_windows,
        action: |_| Some(Action::MergeAllWindows),
    },
    Command {
        id: "window.close",
        name_key: "cmd.window.close",
        menu: MenuGroup::Window,
        shortcut: Some(KeyboardShortcut::new(CTRL_SHIFT, Key::W)),
        aliases: &[],
        enabled: always,
        action: |s| Some(Action::CloseWindow(s.focused_window().id)),
    },
    Command {
        id: "help.getting_started",
        name_key: "cmd.help.getting_started",
        menu: MenuGroup::Help,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::Help(HelpAction::Show(HelpPage::GettingStarted))),
    },
    Command {
        id: "help.shortcuts",
        name_key: "cmd.help.shortcuts",
        menu: MenuGroup::Help,
        shortcut: Some(KeyboardShortcut::new(Modifiers::NONE, Key::F1)),
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::Help(HelpAction::Show(HelpPage::Shortcuts))),
    },
    Command {
        id: "help.user_guide",
        name_key: "cmd.help.user_guide",
        menu: MenuGroup::Help,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::Help(HelpAction::OpenUserGuide)),
    },
    Command {
        id: "help.report_issue",
        name_key: "cmd.help.report_issue",
        menu: MenuGroup::Help,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::Help(HelpAction::ReportIssue)),
    },
    Command {
        id: "help.about",
        name_key: "cmd.help.about",
        menu: MenuGroup::Help,
        shortcut: None,
        aliases: &[],
        enabled: always,
        action: |_| Some(Action::Help(HelpAction::ShowAbout)),
    },
];

/// One entry of the menu shown on a right click on a tab. Unlike [`Command`] it acts on the
/// clicked tab, not on the focused one.
pub struct TabMenuEntry {
    /// i18n key of the displayed name.
    pub name_key: &'static str,
    /// The command whose shortcut is displayed next to the entry, if any.
    pub command_id: Option<&'static str>,
    /// Whether the entry can run for this tab now.
    pub enabled: fn(&AppState, TabId) -> bool,
    /// The action for this tab.
    pub action: fn(TabId) -> Action,
}

fn is_pdf_tab(state: &AppState, tab: TabId) -> bool {
    state.tabs.pdf(tab).is_some()
}

/// A tab that shows documents (a PDF or a comparison), as opposed to the start page.
fn is_document_tab(state: &AppState, tab: TabId) -> bool {
    matches!(state.tabs.get(tab), Some(Tab::Pdf(_) | Tab::Diff(_)))
}

/// A tab that can be closed: a document tab or a help tab, not the start page.
pub fn is_closable_tab(state: &AppState, tab: TabId) -> bool {
    matches!(
        state.tabs.get(tab),
        Some(Tab::Pdf(_) | Tab::Diff(_) | Tab::Help(_))
    )
}

/// A preview tab, which the next file opened from the explorer replaces (WS-3).
fn is_preview_tab(state: &AppState, tab: TabId) -> bool {
    state.tabs.pdf(tab).is_some_and(|p| p.preview)
}

fn has_pane_siblings(state: &AppState, tab: TabId) -> bool {
    state
        .window_of(tab)
        .is_some_and(|w| state.windows[w].dock.pane_tabs(tab).len() > 1)
}

/// The tab menu, in display order. `windows::tab_menu` adds the dynamic "Move to Window" list
/// after these rows.
pub static TAB_MENU: &[TabMenuEntry] = &[
    TabMenuEntry {
        name_key: "cmd.tab.close",
        command_id: Some("tab.close"),
        enabled: is_closable_tab,
        action: Action::CloseTab,
    },
    TabMenuEntry {
        name_key: "cmd.tab.close_others",
        command_id: None,
        enabled: has_pane_siblings,
        action: Action::CloseOtherTabs,
    },
    TabMenuEntry {
        name_key: "cmd.tab.duplicate",
        command_id: Some("tab.duplicate"),
        enabled: is_pdf_tab,
        action: Action::DuplicateTab,
    },
    TabMenuEntry {
        name_key: "cmd.tab.pin",
        command_id: Some("tab.pin"),
        enabled: is_preview_tab,
        action: Action::PinTab,
    },
    TabMenuEntry {
        name_key: "cmd.tab.split_right",
        command_id: Some("tab.split_right"),
        enabled: is_pdf_tab,
        action: |tab| Action::SplitTab {
            tab,
            dir: SplitDir::Right,
        },
    },
    TabMenuEntry {
        name_key: "cmd.tab.split_down",
        command_id: Some("tab.split_down"),
        enabled: is_pdf_tab,
        action: |tab| Action::SplitTab {
            tab,
            dir: SplitDir::Down,
        },
    },
    TabMenuEntry {
        name_key: "cmd.edit.copy_location",
        command_id: Some("edit.copy_location"),
        enabled: is_pdf_tab,
        action: Action::CopyLocation,
    },
    TabMenuEntry {
        name_key: "cmd.window.detach_tab",
        command_id: Some("window.detach_tab"),
        enabled: is_document_tab,
        action: Action::DetachTab,
    },
];

/// One entry of the menu shown on a right click in a PDF view when text is selected (SEL-3).
/// It acts on the clicked view.
pub struct SelectionMenuEntry {
    /// i18n key of the displayed name.
    pub name_key: &'static str,
    /// The command whose shortcut is displayed next to the entry, if any.
    pub command_id: Option<&'static str>,
    /// Whether the entry can run for this view now.
    pub enabled: fn(&PdfTab) -> bool,
    /// The action for this tab.
    pub action: fn(TabId) -> Action,
}

fn tab_has_selection(tab: &PdfTab) -> bool {
    tab.ui.has_selection()
}

/// The view has a selection and translation is set up for it (the window sets it up for PDF
/// tabs only, not for the sides of a comparison).
fn tab_can_translate(tab: &PdfTab) -> bool {
    tab.ui.has_selection() && tab.ui.translate.env.is_some()
}

/// The selection menu, in display order.
pub static SELECTION_MENU: &[SelectionMenuEntry] = &[
    SelectionMenuEntry {
        name_key: "cmd.edit.copy",
        command_id: Some("edit.copy"),
        enabled: tab_has_selection,
        action: Action::CopySelection,
    },
    SelectionMenuEntry {
        name_key: "cmd.edit.search_selection",
        command_id: None,
        enabled: tab_has_selection,
        action: Action::FindSelection,
    },
    SelectionMenuEntry {
        name_key: "cmd.edit.translate",
        command_id: Some("edit.translate_selection"),
        enabled: tab_can_translate,
        action: Action::TranslateSelection,
    },
];

/// The menu entries of a right click in a PDF view that need no selected text. They are shown
/// after [`SELECTION_MENU`] and act on the clicked view.
pub static VIEW_MENU: &[SelectionMenuEntry] = &[SelectionMenuEntry {
    name_key: "cmd.edit.copy_location",
    command_id: Some("edit.copy_location"),
    enabled: |_| true,
    action: Action::CopyLocation,
}];

/// "Download a Model…" (WP-107, TR-20). Its row is drawn in "View ▸ Translation Model ▸", not in
/// the View menu itself, and is hidden without the embedded engine ([`hidden`]).
pub const MODEL_DOWNLOAD_COMMAND: &str = "view.translate_model_download";

/// Whether the command `id` is left out of the menus and the palette in this executable.
pub fn hidden(id: &str) -> bool {
    hidden_in(id, crate::overlays::model_download::offered())
}

/// [`hidden`] for an executable with (`embedded`) or without the embedded translation engine.
pub fn hidden_in(id: &str, embedded: bool) -> bool {
    id == MODEL_DOWNLOAD_COMMAND && !embedded
}

/// The command with this identifier.
pub fn command(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// The zoom factors, in percent, offered by the zoom menu of the status bar (VIEW-11).
pub const ZOOM_PRESETS: &[u32] = &[50, 75, 100, 125, 150, 200, 400];

/// The command of the table that sets exactly this zoom preset, if there is one; the zoom menu
/// runs it and shows its shortcut.
pub fn preset_command(percent: u32) -> Option<&'static Command> {
    match percent {
        100 => command("view.zoom_reset"),
        _ => None,
    }
}

/// Choosing a zoom preset (in percent) for the focused view.
pub fn zoom_preset(state: &AppState, percent: u32) -> Option<Action> {
    if !has_zoom_focus(state) {
        return None;
    }
    set_zoom(state, ZoomMode::Custom(percent as f32 / 100.0))
}

/// The commands listed in a menu, in table order.
pub fn in_menu(group: MenuGroup) -> impl Iterator<Item = &'static Command> {
    COMMANDS.iter().filter(move |c| c.menu == group)
}

/// The zoom factors the zoom commands step through.
const ZOOM_STEPS: &[f32] = &[
    0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0,
];

/// The factor a zoom mode stands for when stepping. The fit modes depend on the viewport: they
/// step from `actual`, the factor the view last laid out with, or from 100% before that.
fn base_zoom(zoom: ZoomMode, actual: Option<f32>) -> f32 {
    match zoom {
        ZoomMode::Custom(z) => z,
        ZoomMode::FitWidth | ZoomMode::FitPage => actual.unwrap_or(1.0),
    }
}

/// The next larger step. `actual` is the view's actual zoom factor, if known.
pub fn zoom_in(zoom: ZoomMode, actual: Option<f32>) -> ZoomMode {
    let base = base_zoom(zoom, actual);
    let next = ZOOM_STEPS
        .iter()
        .copied()
        .find(|s| *s > base + 0.001)
        .or_else(|| ZOOM_STEPS.last().copied())
        .unwrap_or(base);
    ZoomMode::Custom(next)
}

/// The next smaller step. `actual` is the view's actual zoom factor, if known.
pub fn zoom_out(zoom: ZoomMode, actual: Option<f32>) -> ZoomMode {
    let base = base_zoom(zoom, actual);
    let next = ZOOM_STEPS
        .iter()
        .rev()
        .copied()
        .find(|s| *s < base - 0.001)
        .or_else(|| ZOOM_STEPS.first().copied())
        .unwrap_or(base);
    ZoomMode::Custom(next)
}

/// How a key is written wherever a shortcut is shown (menus, palette, tooltips, the shortcut
/// list, the guide). Punctuation and arrows are shown as the character on the key, everything
/// else with egui's name for it.
pub fn key_label(key: Key) -> &'static str {
    match key {
        Key::ArrowLeft => "←",
        Key::ArrowRight => "→",
        Key::ArrowUp => "↑",
        Key::ArrowDown => "↓",
        Key::Equals => "=",
        Key::Minus => "-",
        Key::Plus => "+",
        Key::Backslash => "\\",
        Key::Slash => "/",
        Key::Quote => "'",
        Key::Comma => ",",
        Key::Period => ".",
        Key::Semicolon => ";",
        Key::OpenBracket => "[",
        Key::CloseBracket => "]",
        Key::Backtick => "`",
        other => other.name(),
    }
}

/// A shortcut as every part of the app shows it: `Ctrl+Shift+O`, `Alt+←`, `F1`. The one
/// formatter for shortcuts; egui's `Context::format_shortcut` (`Alt+Left`) is not used.
pub fn shortcut_label(shortcut: &KeyboardShortcut) -> String {
    let modifiers = ModifierNames::NAMES.format(&shortcut.modifiers, false);
    let key = key_label(shortcut.logical_key);
    if modifiers.is_empty() {
        key.to_owned()
    } else {
        format!("{modifiers}+{key}")
    }
}

/// The displayed shortcut of a command ([`shortcut_label`]).
pub fn shortcut_text(id: &str) -> Option<String> {
    COMMANDS
        .iter()
        .find(|c| c.id == id)
        .and_then(|c| c.shortcut)
        .map(|s| shortcut_label(&s))
}

/// How many modifier keys a combination needs beyond the primary one. Shortcuts are matched most
/// specific first because egui ignores extra Shift/Alt when matching (`Ctrl+Tab` would otherwise
/// swallow `Ctrl+Shift+Tab`).
fn specificity(shortcut: &KeyboardShortcut) -> u8 {
    u8::from(shortcut.modifiers.shift) + u8::from(shortcut.modifiers.alt)
}

/// Consumes at most one shortcut from this frame's input and returns its action.
///
/// Call it once per frame. Nothing is consumed while a text field has the keyboard, so typing
/// goes to the field.
pub fn handle_shortcuts(ctx: &egui::Context, state: &AppState) -> Option<Action> {
    // While the palette is open it owns the keyboard, including the shortcuts that open it.
    // So does a mode that waits for the next keys (`AppState::key_grab`).
    if ctx.text_edit_focused() || state.palette.open.is_some() || state.key_grab.is_some() {
        return None;
    }
    let mut bindings: Vec<(KeyboardShortcut, &Command)> = COMMANDS
        .iter()
        .flat_map(|c| c.all_shortcuts().map(move |s| (s, c)))
        .collect();
    bindings.sort_by_key(|(s, _)| std::cmp::Reverse(specificity(s)));

    ctx.input_mut(|input| {
        // Ctrl+C does not arrive as a key press: egui-winit turns it into `Event::Copy`. Take that
        // event only when the copy command can run, so other widgets still see it otherwise.
        if let Some(copy) = command("edit.copy").filter(|c| (c.enabled)(state))
            && let Some(at) = input
                .events
                .iter()
                .position(|e| matches!(e, egui::Event::Copy))
        {
            input.events.remove(at);
            return copy.run(state);
        }
        for (shortcut, command) in bindings {
            if input.consume_shortcut(&shortcut) {
                // The key is consumed even when the command is not possible right now, so it
                // does not leak into a widget.
                return command.run(state);
            }
        }
        None
    })
}

#[cfg(test)]
mod tests;
