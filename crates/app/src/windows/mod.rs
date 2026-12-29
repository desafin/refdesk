//! Windows: drawing every application window and the content of each.
//!
//! `windows[0]` is the main window, drawn into eframe's root viewport. Every other window is an
//! immediate child viewport, drawn from inside the root's frame (`docs/ARCHITECTURE.md` §5.2,
//! §6). Each window has its own menu bar (GNOME has no global menu), dock area and status bar.
//! Moving tabs between windows lives in [`transfer`]; the tab layout itself in [`dock`].
//!
//! Window-specific assumptions that M0 may still change (who quits when the main window
//! closes, whether textures are shared, the order of `logic` and child windows) are kept inside
//! this module.

pub mod dock;
pub mod transfer;

use std::collections::HashMap;
use std::path::PathBuf;

use egui::{
    CentralPanel, Id, Panel, Ui, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId,
};
use refdesk_core::{DocStatus, DocumentHandle};

use crate::action::{Action, OpenTarget};
use crate::commands::{self, MenuGroup, TAB_MENU};
use crate::i18n::tr;
use crate::panels::breadcrumb;
use crate::panels::global_search::{self, DocMarks, GlobalSearch};
use crate::panels::search;
use crate::panels::sidebar;
use crate::panels::status_bar;
use crate::panels::toc;
use crate::session;
use crate::state::{AppState, DocStore, PdfTab, Tab, TabId, TabStore, WindowId};
use crate::views::diff_view;
use crate::views::help::{self, GettingStarted, HelpPage};
use crate::views::pdf_view::{self, ViewContext};
use crate::views::start_page::{self, StartPage};
use crate::views::textures::TextureCache;
use dock::DockHost;

/// The application's name: the title of a window that shows no document.
const APP_ID: &str = "refdesk";

/// The size a new window opens with. Its position is up to the compositor (Wayland).
const NEW_WINDOW_SIZE: [f32; 2] = [1100.0, 800.0];

/// The viewport that shows window `id`: the root viewport for the main window.
pub fn viewport_id(state: &AppState, id: WindowId) -> ViewportId {
    if id == state.main_window().id {
        ViewportId::ROOT
    } else {
        ViewportId::from_hash_of(("refdesk-window", id))
    }
}

/// Asks for window `id` to come to the front. Wayland compositors may refuse; then the window
/// stays where it is.
pub fn raise(ctx: &egui::Context, state: &AppState, id: WindowId) {
    if state.window_index(id).is_some() {
        ctx.send_viewport_cmd_to(viewport_id(state, id), ViewportCommand::Focus);
    }
}

/// Draws every window: the main window into `ui` (the root viewport), the others as child
/// viewports. Call it once per frame from the root's `ui()`. Widgets only queue actions.
///
/// Shortcuts are handled once per frame, by the window that has the keyboard, with that
/// window's input. When the backend cannot open more windows (headless tests), the child
/// windows are drawn as egui windows inside the root; they then share the root's input, so
/// they neither take shortcuts nor follow the keyboard focus.
pub fn show_all(ui: &mut Ui, state: &mut AppState, queue: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    let mut keys_taken = false;
    draw_window(ui, state, 0, queue, true, &mut keys_taken);
    set_root_title(&ctx, window_title(state, 0));

    // `dispatch` runs after every window is drawn, so the window list is fixed here.
    for index in 1..state.windows.len() {
        let id = state.windows[index].id;
        // A window restored from the session opens at its saved size (WP-41).
        let geom = state.memory.initial_geometry(id);
        // The app id (GNOME groups the windows under one application) or the icon (Windows).
        let mut builder = session::with_fitting_size(
            crate::platform::with_app_identity(ViewportBuilder::default())
                .with_title(window_title(state, index)),
            geom.map_or(NEW_WINDOW_SIZE, |g| session::sane_size(g.size)),
        );
        if geom.is_some_and(|g| g.maximized) {
            builder = builder.with_maximized(true);
        }
        ctx.show_viewport_immediate(viewport_id(state, id), builder, |ui, class| {
            let own_window = class != ViewportClass::EmbeddedWindow;
            if own_window && ui.ctx().input(|i| i.viewport().close_requested()) {
                // Not drawing the viewport next frame is what closes it.
                queue.push(Action::CloseWindow(id));
            }
            draw_window(ui, state, index, queue, own_window, &mut keys_taken);
        });
    }
}

/// Draws one whole window: menu bar, then [`show_window`]. `own_window` is false for a child
/// window drawn inside the root (see [`show_all`]). `keys_taken` is set once a window has
/// handled this frame's shortcuts.
fn draw_window(
    ui: &mut Ui,
    state: &mut AppState,
    index: usize,
    queue: &mut Vec<Action>,
    own_window: bool,
    keys_taken: &mut bool,
) {
    let Some(id) = state.windows.get(index).map(|w| w.id) else {
        return;
    };
    let ctx = ui.ctx().clone();
    if own_window {
        // The window size is saved in the session.
        session::note_window(&ctx, state, id);
    }
    // In a child viewport's callback, `ctx.input` is that window's input.
    if own_window && ctx.input(|i| i.focused) {
        state.follow_window_focus(index);
        if !*keys_taken {
            *keys_taken = true;
            queue.extend(commands::handle_shortcuts(&ctx, state));
            // Ctrl+V outside a text field imports the clipboard's files (WP-91).
            queue.extend(crate::panels::project::take_paste(&ctx, state));
        }
    }
    if own_window {
        let dropped = dropped_actions(&ctx.input(|i| i.raw.dropped_files.clone()));
        if !dropped.is_empty() {
            // What is dropped on a window opens in that window.
            state.follow_window_focus(index);
            queue.extend(dropped);
        }
    }
    Panel::top(Id::unique(("menu_bar", id))).show(ui, |ui| menu_bar(ui, state, index, queue));
    show_window(ui, state, index, queue);
}

/// What files dropped on a window from the file manager ask for (OPEN-8, PORT-11): folders
/// open as the workspace, then the files open, as when they are named on the command line.
/// A drop without a path is ignored. Telling a folder from a file is one look at the disk per
/// item.
pub fn dropped_actions(dropped: &[egui::DroppedFileHandle]) -> Vec<Action> {
    let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) = dropped
        .iter()
        .map(|f| f.path().to_path_buf())
        .filter(|p| !p.as_os_str().is_empty())
        .partition(|p| p.is_dir());
    let mut actions: Vec<Action> = folders.into_iter().map(Action::OpenFolder).collect();
    if !files.is_empty() {
        actions.push(Action::OpenFiles(
            files
                .into_iter()
                .map(|path| OpenTarget { path, page: None })
                .collect(),
        ));
    }
    actions
}

/// Sets the title of the root viewport, only when it changed (child viewports get theirs from
/// their builder, which egui compares itself).
fn set_root_title(ctx: &egui::Context, title: String) {
    let key = Id::unique("refdesk-root-title");
    let changed = ctx.data_mut(|d| {
        let last = d.get_temp_mut_or_default::<String>(key);
        if *last == title {
            false
        } else {
            last.clone_from(&title);
            true
        }
    });
    if changed {
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Title(title));
    }
}

/// The title of window `index`: "active tab — refdesk", or "refdesk" while it shows no
/// document.
pub fn window_title(state: &AppState, index: usize) -> String {
    let active = state
        .windows
        .get(index)
        .and_then(|w| w.dock.focused_tab())
        .filter(|t| !matches!(state.tabs.get(*t), Some(Tab::Start) | None));
    // The main window names the open project (WP-91).
    let project = (index == 0)
        .then(|| crate::panels::project::open_project(state))
        .flatten()
        .map(|(_, p)| p.name.clone());
    match (active, project) {
        (Some(tab), Some(project)) => tr("window.title_project")
            .replace("{title}", &tab_title(state, tab))
            .replace("{project}", &project),
        (None, Some(project)) => tr("window.title").replace("{title}", &project),
        (Some(tab), None) => tr("window.title").replace("{title}", &tab_title(state, tab)),
        (None, None) => APP_ID.to_owned(),
    }
}

/// How window `index` is named in window lists: "Window 2 — active tab".
pub fn window_name(state: &AppState, index: usize) -> String {
    let active = state
        .windows
        .get(index)
        .and_then(|w| w.dock.focused_tab())
        .map(|t| tab_title(state, t))
        .unwrap_or_default();
    tr("window.name")
        .replace("{n}", &(index + 1).to_string())
        .replace("{title}", &active)
}

/// The menu bar of window `index`. Its entries are the rows of the command table; the Window
/// menu also lists the open windows.
fn menu_bar(ui: &mut Ui, state: &AppState, index: usize, queue: &mut Vec<Action>) {
    egui::MenuBar::new().ui(ui, |ui| {
        for group in MenuGroup::ALL {
            ui.menu_button(tr(group.name_key()), |ui| {
                for command in commands::in_menu(group) {
                    // Drawn in "Capture Settings ▸" below; "Download a Model…" in "Translation
                    // Model ▸" (or nowhere without the embedded engine).
                    if CAPTURE_SETTINGS.contains(&command.id)
                        || command.id == commands::MODEL_DOWNLOAD_COMMAND
                        || commands::hidden(command.id)
                    {
                        continue;
                    }
                    let mut button = egui::Button::new(tr(command.name_key));
                    if let Some(shortcut) = command.shortcut {
                        button = button.shortcut_text(commands::shortcut_label(&shortcut));
                    }
                    let enabled = (command.enabled)(state);
                    if command.id == "view.pretranslate" {
                        button = button.selected(state.pretranslate.keeps_model());
                    }
                    if command.id == "edit.capture_series" {
                        button = button.selected(crate::overlays::capture::series_on(state));
                    }
                    let response = ui.add_enabled(enabled, button);
                    if command.id.starts_with("view.pretranslate") {
                        response
                            .clone()
                            .on_disabled_hover_text(tr("pretranslate.project_only"));
                    }
                    if response.clicked() {
                        queue.extend(command.run(state));
                    }
                    // The speed list sits with the two commands that step through it.
                    if command.id == "view.scroll_slower" {
                        scroll_speed_menu(ui, state, queue);
                        crate::theme::theme_menus(ui, state, queue);
                        markdown_line_length_menu(ui, state, queue);
                    }
                    // The capture format and folder sit after the capture commands (SHOT-8, 10).
                    if command.id == "edit.capture_series" {
                        capture_settings_menu(ui, state, queue);
                    }
                    // The model list sits under translation mode (TR-12).
                    if command.id == "view.translate_mode" {
                        crate::overlays::translate::model_menu(ui, state, queue);
                    }
                }
                if group == MenuGroup::Window {
                    ui.separator();
                    for (i, window) in state.windows.iter().enumerate() {
                        let button = egui::Button::selectable(i == index, window_name(state, i));
                        if ui.add(button).clicked() {
                            raise(ui.ctx(), state, window.id);
                        }
                    }
                }
            });
        }
    });
}

/// The row text of the scroll speed menu: the multiplier, with a check mark for the current one.
fn scroll_speed_row_text(item: refdesk_core::ScrollSpeedItem) -> String {
    let label = refdesk_core::scroll_speed_label(item.speed);
    if item.checked {
        format!("✓ {label}")
    } else {
        // An em space keeps the numbers aligned with the checked row.
        format!("\u{2003} {label}")
    }
}

/// "Scroll Speed ▸": the multipliers, then "Reset to Default" (VIEW-12).
fn scroll_speed_menu(ui: &mut Ui, state: &AppState, queue: &mut Vec<Action>) {
    ui.menu_button(tr("menu.scroll_speed"), |ui| {
        for item in refdesk_core::scroll_speed_menu(state.scroll_speed()) {
            let button = egui::Button::new(scroll_speed_row_text(item)).selected(item.checked);
            if ui.add(button).clicked() {
                queue.push(Action::SetScrollSpeed(Some(item.speed)));
                ui.close();
            }
        }
        ui.separator();
        if ui.button(tr("menu.scroll_speed_default")).clicked() {
            queue.push(Action::SetScrollSpeed(None));
            ui.close();
        }
    });
}

/// "Markdown Line Length ▸": narrow, normal, wide, and the note that marks may move (MD-8).
fn markdown_line_length_menu(ui: &mut Ui, state: &AppState, queue: &mut Vec<Action>) {
    ui.menu_button(tr("menu.markdown_line_length"), |ui| {
        // The note below wraps instead of widening the menu.
        ui.set_max_width(260.0);
        let current = state.markdown_line_length();
        for line in refdesk_core::MdLineLength::ALL {
            let checked = line == current;
            let text =
                crate::theme::row_text(tr(crate::action::markdown_line_length_key(line)), checked);
            if ui.add(egui::Button::new(text).selected(checked)).clicked() {
                if !checked {
                    queue.push(Action::SetMarkdownLineLength(line));
                }
                ui.close();
            }
        }
        ui.separator();
        // A menu's layout is justified, which would spread the words of a wrapped line apart.
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.add(egui::Label::new(egui::RichText::new(tr("md.line.note")).weak().small()).wrap());
        });
    });
}

/// The rows of the command table that the Edit menu draws in "Capture Settings ▸" instead of in
/// itself: with all its rows the Edit menu was taller than a window on a 768-pixel-high screen,
/// and its last row was cut off.
const CAPTURE_SETTINGS: &[&str] = &["edit.capture_folder_pick", "edit.capture_folder_open"];

/// "Capture Settings ▸": the file format, PNG or JPEG with the one in effect checked (SHOT-8), then
/// choosing and opening the capture folder (SHOT-10).
fn capture_settings_menu(ui: &mut Ui, state: &AppState, queue: &mut Vec<Action>) {
    ui.menu_button(tr("menu.capture_settings"), |ui| {
        ui.label(
            egui::RichText::new(tr("menu.capture_format"))
                .weak()
                .small(),
        );
        let current = refdesk_core::effective_capture_format(&state.prefs, &state.config);
        for format in refdesk_core::CaptureFormat::ALL {
            let checked = format == current;
            let name = crate::overlays::capture::format_name(format);
            let text = crate::theme::row_text(name, checked);
            if ui.add(egui::Button::new(text).selected(checked)).clicked() {
                if !checked {
                    queue.push(Action::SetCaptureFormat(format));
                }
                ui.close();
            }
        }
        ui.separator();
        for command in CAPTURE_SETTINGS
            .iter()
            .filter_map(|id| commands::command(id))
        {
            let button = egui::Button::new(tr(command.name_key));
            if ui.add_enabled((command.enabled)(state), button).clicked() {
                queue.extend(command.run(state));
                ui.close();
            }
        }
    });
}

/// Draws the notice of the status bar (if one is up) at the right end of the bar, and asks for
/// the frame in which it ends.
fn show_status_notice(ui: &Ui, state: &mut AppState, bar: egui::Rect) {
    let now = ui.input(|i| i.time);
    let Some(notice) = &state.status_notice else {
        return;
    };
    if now >= notice.until {
        state.status_notice = None;
        return;
    }
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs_f64(notice.until - now));
    ui.painter().text(
        egui::pos2(bar.right() - 8.0, bar.center().y),
        egui::Align2::RIGHT_CENTER,
        &notice.text,
        egui::TextStyle::Body.resolve(ui.style()),
        ui.visuals().text_color(),
    );
}

/// Draws the content of window `window_index`: its status bar and its panes. Widgets only queue
/// actions; nothing structural changes here (rule R-6), except tab drags inside the dock area
/// (see [`dock::DockLayout::show`]).
pub fn show_window(
    ui: &mut Ui,
    state: &mut AppState,
    window_index: usize,
    queue: &mut Vec<Action>,
) {
    // The palette is drawn first so it takes its keys before the views behind it.
    crate::overlays::palette::show(
        ui.ctx(),
        state,
        window_index,
        queue,
        &crate::session::recent_document_paths,
    );
    if window_index == 0 {
        crate::overlays::pretranslate::show_confirm(ui.ctx(), state, queue);
        crate::views::links::show_open_confirm(ui.ctx(), state, queue);
        help::show_about(ui.ctx(), state, queue);
        crate::overlays::model_download::show_dialog(ui.ctx(), state, queue);
    }
    let Some(window) = state.windows.get(window_index) else {
        return;
    };
    let window_id = window.id;
    let shown = window.dock.tabs();
    let window_focus = window.dock.focused_tab();
    let (toc_open, toc_width) = (window.toc_open, window.toc_width);

    // The dialog of "Compare Documents…" shows in the window that has the focus.
    if window_index == state.focused_window_index()
        && let Some(dialog) = state.diff_dialog.as_mut()
    {
        let mut open: Vec<std::path::PathBuf> = state
            .docs
            .iter()
            .map(|(_, doc)| doc.path().to_path_buf())
            .collect();
        open.sort();
        if !diff_view::show_dialog(ui.ctx(), dialog, &open, queue) {
            state.diff_dialog = None;
        }
    }
    // The project dialogs show in the window that has the focus too (WP-91).
    if window_index == state.focused_window_index() {
        crate::panels::project::show_dialogs(ui.ctx(), state, queue);
    }

    // Everything the tab bars and menus show is worked out before the window's layout is
    // borrowed for drawing.
    let titles: HashMap<TabId, (TabLabel, Option<String>)> = shown
        .iter()
        .map(|t| (*t, (tab_label(state, *t), tab_tooltip(state, *t))))
        .collect();
    let menus: HashMap<TabId, Vec<MenuItem>> =
        shown.iter().map(|t| (*t, tab_menu(state, *t))).collect();
    let start = shown
        .iter()
        .any(|t| matches!(state.tabs.get(*t), Some(Tab::Start)))
        .then(|| session::start_page(state));
    let getting_started = shown
        .iter()
        .any(|t| {
            matches!(state.tabs.get(*t), Some(Tab::Help(h)) if h.page == HelpPage::GettingStarted)
        })
        .then(|| help::getting_started(state));

    let bar = Panel::bottom(Id::unique(("status_bar", window_id))).show(ui, |ui| {
        // The status bar describes the focused tab of this window.
        status_bar::show(ui, state, window_focus, queue);
    });
    show_status_notice(ui, state, bar.response.rect);
    crate::panels::project::show_status(ui, state, bar.response.rect, queue);
    crate::overlays::model_download::show_status(ui, state, bar.response.rect, queue);

    if toc_open {
        // The sidebar: the explorer above, the contents of this window's focused tab below
        // (WS-7); the width the user dragged it to is remembered per window.
        let shown = Panel::left(Id::unique(("toc", window_id)))
            .default_size(toc_width)
            .size_range(toc::TOC_WIDTH_RANGE.0..=toc::TOC_WIDTH_RANGE.1)
            .show(ui, |ui| {
                sidebar::show(ui, state, window_index, window_focus, queue);
            });
        if let Some(window) = state.windows.get_mut(window_index) {
            window.toc_width = shown.response.rect.width();
        }
    }

    // The matches of the search of this window's focused tab (FIND-4).
    search::show_results_panel(ui, &mut state.tabs, &state.docs, window_id, window_focus);

    let show_breadcrumb = state.show_breadcrumb;
    let overlay_open = state.palette.open.is_some();
    let translate = state
        .translate
        .view_env(overlay_open)
        .with_pretranslate(state.pretranslate.lookup());
    let AppState {
        windows,
        tabs,
        docs,
        textures,
        focus,
        search_history,
        global_search,
        ..
    } = state;
    let Some(window) = windows.get_mut(window_index) else {
        return;
    };
    let mut host = WindowHost {
        tabs,
        docs,
        global: global_search,
        textures,
        focus: *focus,
        titles,
        menus,
        start,
        getting_started,
        show_breadcrumb,
        overlay_open,
        search_history,
        translate,
        queue,
    };
    CentralPanel::default().show(ui, |ui| {
        window
            .dock
            .show(ui, Id::unique(("dock", window_id)), &mut host);
    });
}

/// One clickable entry of a tab's right-click menu, ready to draw.
struct MenuEntry {
    label: String,
    shortcut: Option<String>,
    enabled: bool,
    action: Action,
}

/// One row of a tab's right-click menu.
enum MenuItem {
    /// A plain entry.
    Entry(MenuEntry),
    /// A submenu ("Move to Window ▸").
    Submenu {
        label: &'static str,
        entries: Vec<MenuEntry>,
    },
}

/// The right-click menu of a tab: the rows of [`TAB_MENU`], then "Move to Window" with the
/// other windows (hidden when there is no other window).
fn tab_menu(state: &AppState, tab: TabId) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = TAB_MENU
        .iter()
        .map(|entry| {
            MenuItem::Entry(MenuEntry {
                label: tr(entry.name_key).to_owned(),
                shortcut: entry.command_id.and_then(commands::shortcut_text),
                enabled: (entry.enabled)(state, tab),
                action: (entry.action)(tab),
            })
        })
        .collect();
    if let Some(compare) = compare_menu(state, tab) {
        items.push(compare);
    }
    let own = state.window_of(tab);
    let movable = matches!(state.tabs.get(tab), Some(Tab::Pdf(_) | Tab::Diff(_)));
    let targets: Vec<MenuEntry> = state
        .windows
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != own)
        .map(|(i, w)| MenuEntry {
            label: window_name(state, i),
            shortcut: None,
            enabled: movable,
            action: Action::MoveTab { tab, to: w.id },
        })
        .collect();
    if !targets.is_empty() {
        items.push(MenuItem::Submenu {
            label: tr("window.move_to"),
            entries: targets,
        });
    }
    items
}

/// "Compare With ▸" for a PDF tab: the other open documents; choosing one compares this tab's
/// document (older, left) with it (newer, right).
fn compare_menu(state: &AppState, tab: TabId) -> Option<MenuItem> {
    let own = state.docs.get(state.tabs.pdf(tab)?.doc)?.path();
    let mut others: Vec<std::path::PathBuf> = state
        .docs
        .iter()
        .map(|(_, doc)| doc.path().to_path_buf())
        .filter(|path| path != own)
        .collect();
    others.sort();
    let mut entries: Vec<MenuEntry> = others
        .into_iter()
        .map(|path| MenuEntry {
            label: diff_view::file_name(&path),
            shortcut: None,
            enabled: true,
            action: Action::StartDiff {
                left: own.to_path_buf(),
                right: path,
            },
        })
        .collect();
    if entries.is_empty() {
        entries.push(MenuEntry {
            label: tr("diff.no_other_docs").to_owned(),
            shortcut: None,
            enabled: false,
            action: Action::ShowDiffDialog,
        });
    }
    Some(MenuItem::Submenu {
        label: tr("diff.compare_with"),
        entries,
    })
}

/// Draws one menu entry; a click queues its action and closes the menu.
fn menu_entry(ui: &mut Ui, entry: &MenuEntry, queue: &mut Vec<Action>) {
    let mut button = egui::Button::new(entry.label.as_str());
    if let Some(keys) = &entry.shortcut {
        button = button.shortcut_text(keys.as_str());
    }
    if ui.add_enabled(entry.enabled, button).clicked() {
        queue.push(entry.action.clone());
        ui.close();
    }
}

/// The file name of the document a tab shows. When several tabs show the same document, the
/// second and later (in the order they were opened) get " (2)", " (3)", ….
pub fn tab_title(state: &AppState, tab: TabId) -> String {
    match state.tabs.get(tab) {
        Some(Tab::Pdf(pdf)) => {
            let name = state
                .docs
                .get(pdf.doc)
                .and_then(|doc| doc.path().file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| tr("tab.unknown").to_owned());
            let earlier = state
                .windows
                .iter()
                .flat_map(|w| w.dock.tabs())
                .filter(|t| *t < tab && state.tabs.pdf(*t).is_some_and(|p| p.doc == pdf.doc))
                .count();
            if earlier == 0 {
                name
            } else {
                tr("tab.nth")
                    .replace("{name}", &name)
                    .replace("{n}", &(earlier + 1).to_string())
            }
        }
        Some(Tab::Diff(diff)) => diff_view::tab_title(diff, &state.docs),
        Some(Tab::Start) => tr("tab.start").to_owned(),
        Some(Tab::Help(help)) => tr(help.page.title_key()).to_owned(),
        None => tr("tab.unknown").to_owned(),
    }
}

/// What a tab's title shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabLabel {
    /// The text ([`tab_title`]).
    pub text: String,
    /// Drawn in italics: the tab is a preview tab (WS-3).
    pub italic: bool,
}

impl TabLabel {
    /// The title as the tab bar draws it.
    pub fn widget_text(&self) -> egui::WidgetText {
        let text = egui::RichText::new(&self.text);
        if self.italic {
            text.italics().into()
        } else {
            text.into()
        }
    }
}

/// The title of a tab in the tab bar: [`tab_title`], in italics for a preview tab.
pub fn tab_label(state: &AppState, tab: TabId) -> TabLabel {
    TabLabel {
        text: tab_title(state, tab),
        italic: state.tabs.pdf(tab).is_some_and(|p| p.preview),
    }
}

/// The full path of a PDF tab's document (both paths for a comparison tab).
fn tab_tooltip(state: &AppState, tab: TabId) -> Option<String> {
    if let Some(diff) = state.tabs.diff(tab) {
        return diff_view::tab_tooltip(diff, &state.docs);
    }
    let pdf = state.tabs.pdf(tab)?;
    let doc = state.docs.get(pdf.doc)?;
    Some(doc.path().display().to_string())
}

/// The application side of the dock area of one window.
struct WindowHost<'a> {
    tabs: &'a mut TabStore,
    docs: &'a DocStore,
    /// The search in all documents, whose matches the PDF views tint (WP-55).
    global: &'a GlobalSearch,
    textures: &'a mut TextureCache,
    focus: Option<TabId>,
    titles: HashMap<TabId, (TabLabel, Option<String>)>,
    menus: HashMap<TabId, Vec<MenuItem>>,
    /// What the start page shows; `None` when this window has no start page.
    start: Option<StartPage>,
    /// What the "Getting Started" page shows; `None` when this window does not show it.
    getting_started: Option<GettingStarted>,
    /// The section path line above PDF views is shown (TOC-6).
    show_breadcrumb: bool,
    /// The command palette is open: link previews stay closed (LINK-8).
    overlay_open: bool,
    /// The searches made, for the search bars (FIND-13).
    search_history: &'a refdesk_core::SearchHistory,
    /// What the PDF views need for translation (WP-81).
    translate: crate::overlays::translate::ViewEnv,
    queue: &'a mut Vec<Action>,
}

impl DockHost for WindowHost<'_> {
    fn title(&mut self, tab: TabId) -> egui::WidgetText {
        self.titles
            .get(&tab)
            .map(|(label, _)| label.widget_text())
            .unwrap_or_else(|| tr("tab.unknown").into())
    }

    fn tooltip(&mut self, tab: TabId) -> Option<String> {
        self.titles.get(&tab).and_then(|(_, tip)| tip.clone())
    }

    fn ui(&mut self, ui: &mut Ui, tab: TabId) {
        // The matches of the search in all documents, for a PDF tab (FIND-9).
        let marks = self
            .tabs
            .get(tab)
            .and_then(|t| global_search::marks_for_tab(self.global, t));
        match self.tabs.get_mut(tab) {
            Some(Tab::Pdf(pdf)) => match self.docs.get(pdf.doc) {
                Some(doc) => {
                    if let DocStatus::Failed(message) = doc.status() {
                        // Retry and close buttons; a missing file stays a tab (SES-6).
                        start_page::show_failed_document(ui, tab, doc.path(), &message, self.queue);
                        return;
                    }
                    if let Some(info) = doc.info() {
                        // A remembered place may lie past the end of a shorter new version.
                        session::fit_view_to_document(&mut pdf.view, info.page_sizes.len());
                    }
                    let cx = ViewContext {
                        tab_id: tab,
                        focused: self.focus == Some(tab),
                        textures: self.textures,
                        queue: self.queue,
                    };
                    let (breadcrumb, overlay) = (self.show_breadcrumb, self.overlay_open);
                    let history = self.search_history;
                    pdf.ui.translate.env = Some(self.translate.for_doc(doc.path()));
                    draw_pdf_tab_marked(ui, pdf, doc, cx, breadcrumb, overlay, history, marks);
                }
                None => {
                    ui.label(tr("tab.unknown"));
                }
            },
            Some(Tab::Diff(diff)) => {
                let cx = ViewContext {
                    tab_id: tab,
                    focused: self.focus == Some(tab),
                    textures: self.textures,
                    queue: self.queue,
                };
                diff_view::show(ui, diff, self.docs, cx);
            }
            Some(Tab::Start) => draw_start_page(ui, self.start.as_ref(), self.queue),
            Some(Tab::Help(help)) => match help.page {
                HelpPage::GettingStarted => help::show_getting_started(
                    ui,
                    self.getting_started
                        .as_ref()
                        .unwrap_or(&GettingStarted::default()),
                    self.queue,
                ),
                HelpPage::Shortcuts => help::show_shortcuts(ui, help),
            },
            None => {}
        }
    }

    fn context_menu(&mut self, ui: &mut Ui, tab: TabId) {
        let Some(items) = self.menus.get(&tab) else {
            return;
        };
        let queue = &mut *self.queue;
        for item in items {
            match item {
                MenuItem::Entry(entry) => menu_entry(ui, entry, queue),
                MenuItem::Submenu { label, entries } => {
                    ui.menu_button(*label, |ui| {
                        for entry in entries {
                            menu_entry(ui, entry, queue);
                        }
                    });
                }
            }
        }
    }

    fn is_closeable(&self, tab: TabId) -> bool {
        // The start page has no close button; it goes away by itself when a document opens.
        matches!(
            self.tabs.get(tab),
            Some(Tab::Pdf(_) | Tab::Diff(_) | Tab::Help(_))
        )
    }

    fn close_requested(&mut self, tab: TabId) {
        self.queue.push(Action::CloseTab(tab));
    }

    fn activated(&mut self, tab: TabId) {
        if self.focus != Some(tab) {
            self.queue.push(Action::FocusTab(tab));
        }
    }

    fn title_double_clicked(&mut self, tab: TabId) {
        if matches!(self.tabs.get(tab), Some(Tab::Pdf(p)) if p.preview) {
            self.queue.push(Action::PinTab(tab));
        }
    }
}

/// Draws the content of a PDF tab: the PDF view (WP-15). It gets the tab (whose view state it
/// may change), the document handle, the shared textures and the action queue.
// Drawing without the search in all documents is left to the link preview's tests.
#[cfg_attr(not(test), allow(dead_code))]
pub fn draw_pdf_tab(
    ui: &mut Ui,
    tab: &mut PdfTab,
    doc: &DocumentHandle,
    cx: ViewContext<'_>,
    show_breadcrumb: bool,
    overlay_open: bool,
    search_history: &refdesk_core::SearchHistory,
) {
    let history = search_history;
    draw_pdf_tab_marked(
        ui,
        tab,
        doc,
        cx,
        show_breadcrumb,
        overlay_open,
        history,
        None,
    );
}

/// [`draw_pdf_tab`] with the matches of the search in all documents to tint (FIND-9).
#[allow(clippy::too_many_arguments)]
pub fn draw_pdf_tab_marked(
    ui: &mut Ui,
    tab: &mut PdfTab,
    doc: &DocumentHandle,
    cx: ViewContext<'_>,
    show_breadcrumb: bool,
    overlay_open: bool,
    search_history: &refdesk_core::SearchHistory,
    marks: Option<DocMarks<'_>>,
) {
    search::show_bar(
        ui,
        tab,
        doc,
        cx.tab_id,
        cx.focused,
        search_history,
        &mut *cx.queue,
    );
    tab.ui.links.preview.overlay_open = overlay_open;
    // The section path line (TOC-6) is drawn above the view, from where the view was in the
    // previous frame; when the view moved to another section in this one, one more frame
    // brings the line up to date.
    let line = if show_breadcrumb { doc.info() } else { None };
    let viewport_h = breadcrumb::view_height_without_line(ui);
    let drawn = line
        .as_ref()
        .and_then(|info| breadcrumb::show(ui, tab, info, cx.tab_id, viewport_h, cx.queue));
    pdf_view::show_marked(ui, tab, doc, cx, marks);
    if let Some(info) = &line
        && breadcrumb::section_of(tab, info, viewport_h) != drawn
    {
        ui.ctx().request_repaint();
    }
}

/// Draws the start page: the application name, a button to open files, the recent documents
/// and a few shortcuts (`views/start_page.rs`).
fn draw_start_page(ui: &mut Ui, page: Option<&StartPage>, queue: &mut Vec<Action>) {
    start_page::show(ui, page.unwrap_or(&StartPage::default()), queue);
}

#[cfg(test)]
mod tests;
