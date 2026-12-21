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
mod tests {
    use super::*;
    use crate::action::{OpenTarget, dispatch, dispatch_queued};
    use crate::i18n::{current_lang, lookup};
    use crate::windows::dock::SplitDir;
    use egui::{Pos2, Rect, vec2};

    /// Files dropped on the window from the file manager (OPEN-8, PORT-11), through a real frame.
    #[test]
    fn dropped_files_open_and_dropped_folders_become_the_workspace() {
        let dir = std::env::temp_dir().join(format!("refdesk-test-drop-{}", std::process::id()));
        let folder = dir.join("specs");
        std::fs::create_dir_all(&folder).expect("create folder");
        let (pdf, md) = (dir.join("a.pdf"), dir.join("notes.md"));
        #[derive(Debug)]
        struct Dropped(PathBuf);
        impl egui::DroppedFile for Dropped {
            fn path(&self) -> &std::path::Path {
                &self.0
            }
            fn bytes(&self) -> Result<Vec<u8>, String> {
                std::fs::read(&self.0).map_err(|e| e.to_string())
            }
        }
        let dropped = |path: Option<PathBuf>| -> egui::DroppedFileHandle {
            std::sync::Arc::new(Dropped(path.unwrap_or_default()))
        };
        let mut harness = egui_kittest::Harness::new_ui_state(
            |ui, (state, queue): &mut (AppState, Vec<Action>)| show_all(ui, state, queue),
            (AppState::new(), Vec::new()),
        );
        harness.run_steps(1);
        harness.state_mut().1.clear();
        harness.input_mut().dropped_files = vec![
            dropped(Some(pdf.clone())),
            dropped(Some(folder.clone())),
            dropped(None),
            dropped(Some(md.clone())),
        ];
        harness.step();
        let queue = &harness.state().1;
        assert_eq!(
            queue,
            &vec![
                Action::OpenFolder(folder.clone()),
                Action::OpenFiles(vec![
                    OpenTarget {
                        path: pdf,
                        page: None
                    },
                    OpenTarget {
                        path: md,
                        page: None
                    },
                ]),
            ]
        );
        // The next frame has nothing dropped.
        harness.state_mut().1.clear();
        harness.step();
        assert!(harness.state().1.is_empty(), "{:?}", harness.state().1);
        assert!(dropped_actions(&[]).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// How a test path shows once the app has normalized it (`C:\\…` on Windows).
    fn shown(path: &str) -> String {
        crate::state::normalize_path(std::path::Path::new(path))
            .display()
            .to_string()
    }

    /// One frame of the menu bar of window 0 with `events`: the texts painted and the buttons of
    /// the accessibility tree with their rectangles. The actions the menus ask for go to `queued`.
    fn menu_frame(
        ctx: &egui::Context,
        state: &AppState,
        time: f64,
        events: Vec<egui::Event>,
        queued: &mut Vec<Action>,
    ) -> (Vec<String>, Vec<(String, Rect)>) {
        fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
                _ => {}
            }
        }
        ctx.enable_accesskit();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 900.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            Panel::top(Id::unique("menu_bar_test")).show(ui, |ui| menu_bar(ui, state, 0, queued));
        });
        let mut painted = Vec::new();
        for clipped in &output.shapes {
            texts(&clipped.shape, &mut painted);
        }
        let buttons = output
            .platform_output
            .accesskit_update
            .clone()
            .map(|u| u.nodes)
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, n)| n.role() == egui::accesskit::Role::Button)
            .filter_map(|(_, n)| {
                let b = n.bounds()?;
                Some((
                    n.label()?.to_owned(),
                    Rect::from_min_max(
                        Pos2::new(b.x0 as f32, b.y0 as f32),
                        Pos2::new(b.x1 as f32, b.y1 as f32),
                    ),
                ))
            })
            .collect();
        output.drop_without_applying_deltas();
        (painted, buttons)
    }

    #[test]
    fn the_edit_menu_has_the_capture_commands_and_the_capture_settings_submenu() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        state.prefs.capture_format = Some(refdesk_core::CaptureFormat::Jpeg);
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>| {
            time += 0.1;
            menu_frame(&ctx, &state, time, events, &mut Vec::new())
        };
        let click = |at: Pos2| {
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            vec![
                vec![egui::Event::PointerMoved(at)],
                vec![press(true)],
                vec![press(false)],
            ]
        };
        let find = |buttons: &[(String, Rect)], label: &str| {
            buttons
                .iter()
                .find(|(l, _)| l == label)
                .unwrap_or_else(|| panic!("no {label} in {buttons:?}"))
                .1
                .center()
        };
        let (_, buttons) = frame(Vec::new());
        for events in click(find(&buttons, tr("menu.edit"))) {
            frame(events);
        }
        let (painted, buttons) = frame(Vec::new());
        let shows = |painted: &[String], key: &str| painted.iter().any(|t| t == tr(key));
        for key in [
            "cmd.edit.capture_region",
            "cmd.edit.capture_page",
            "cmd.edit.capture_series",
            "menu.capture_settings",
        ] {
            assert!(shows(&painted, key), "{key}: {painted:?}");
        }
        // The format and the folder commands are in the submenu only, so that the Edit menu
        // fits a window on a 768-pixel-high screen.
        for key in [
            "menu.capture_format",
            "cmd.edit.capture_folder_pick",
            "cmd.edit.capture_folder_open",
        ] {
            assert!(!shows(&painted, key), "{key}: {painted:?}");
        }
        // The submenu opens on hover, checks the format in effect and has the folder commands.
        let at = find(&buttons, tr("menu.capture_settings"));
        frame(vec![egui::Event::PointerMoved(at)]);
        frame(Vec::new());
        let (painted, _) = frame(Vec::new());
        assert!(
            painted.contains(&crate::theme::row_text("JPEG", true))
                && painted.contains(&crate::theme::row_text("PNG", false)),
            "{painted:?}"
        );
        for key in [
            "menu.capture_format",
            "cmd.edit.capture_folder_pick",
            "cmd.edit.capture_folder_open",
        ] {
            assert!(shows(&painted, key), "{key}: {painted:?}");
        }
    }

    #[test]
    fn the_capture_settings_submenu_runs_its_folder_commands() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        // A place to save captures enables the folder commands; nothing is written there.
        state.paths = Some(refdesk_core::Paths::under(
            &std::env::temp_dir().join("refdesk-menu-test-unused"),
        ));
        let mut queued = Vec::new();
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>, queued: &mut Vec<Action>| {
            time += 0.1;
            menu_frame(&ctx, &state, time, events, queued)
        };
        let press = |at: Pos2, pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let find = |buttons: &[(String, Rect)], label: &str| {
            buttons
                .iter()
                .find(|(l, _)| l == label)
                .unwrap_or_else(|| panic!("no {label} in {buttons:?}"))
                .1
                .center()
        };
        let (_, buttons) = frame(Vec::new(), &mut queued);
        let edit = find(&buttons, tr("menu.edit"));
        frame(vec![egui::Event::PointerMoved(edit)], &mut queued);
        frame(vec![press(edit, true)], &mut queued);
        frame(vec![press(edit, false)], &mut queued);
        let (_, buttons) = frame(Vec::new(), &mut queued);
        let settings = find(&buttons, tr("menu.capture_settings"));
        frame(vec![egui::Event::PointerMoved(settings)], &mut queued);
        frame(Vec::new(), &mut queued);
        let (_, buttons) = frame(Vec::new(), &mut queued);
        let open = find(&buttons, tr("cmd.edit.capture_folder_open"));
        frame(vec![egui::Event::PointerMoved(open)], &mut queued);
        frame(Vec::new(), &mut queued);
        assert!(queued.is_empty(), "{queued:?}");
        frame(vec![press(open, true)], &mut queued);
        frame(vec![press(open, false)], &mut queued);
        assert!(
            matches!(queued.as_slice(), [Action::OpenCaptureFolder]),
            "{queued:?}"
        );
        // The click closed the menus.
        let (painted, _) = frame(Vec::new(), &mut queued);
        assert!(
            !painted
                .iter()
                .any(|t| t == tr("cmd.edit.capture_folder_open")),
            "{painted:?}"
        );
    }

    #[test]
    fn menus_show_shortcuts_as_the_shortcut_list_writes_them() {
        let ctx = egui::Context::default();
        let state = AppState::new();
        let mut time = 0.0;
        let mut frame = |events| {
            time += 0.1;
            menu_frame(&ctx, &state, time, events, &mut Vec::new())
        };
        for group in MenuGroup::ALL {
            let (_, buttons) = frame(Vec::new());
            let title = tr(group.name_key());
            let at = buttons
                .iter()
                .find(|(label, _)| label == title)
                .unwrap_or_else(|| panic!("no menu {title} in {buttons:?}"))
                .1
                .center();
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![egui::Event::PointerMoved(at)]);
            frame(vec![press(true)]);
            frame(vec![press(false)]);
            let (painted, _) = frame(Vec::new());
            for command in commands::in_menu(group) {
                let Some(shortcut) = command.shortcut else {
                    continue;
                };
                let shown = commands::shortcut_label(&shortcut);
                assert!(
                    painted.contains(&shown),
                    "{} shows no {shown:?} in {painted:?}",
                    command.id
                );
                // Not egui's own spelling where it differs (`Alt+Left`, `Ctrl+Equals`).
                let egui_text = ctx.format_shortcut(&shortcut);
                if egui_text != shown {
                    assert!(
                        !painted.contains(&egui_text),
                        "{} shows {egui_text:?}",
                        command.id
                    );
                }
            }
            // Close the menu again.
            frame(vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            frame(Vec::new());
        }
        // The keys that egui spells differently are among those checked.
        let go: Vec<String> = commands::in_menu(MenuGroup::Go)
            .filter_map(|c| c.shortcut.as_ref().map(commands::shortcut_label))
            .collect();
        assert!(go.contains(&"Alt+←".to_owned()), "{go:?}");
    }

    fn open(state: &mut AppState, ctx: &egui::Context, path: &str) -> TabId {
        dispatch(state, Action::OpenFiles(vec![OpenTarget::parse(path)]), ctx);
        state.focus.expect("focused")
    }

    fn frame(ctx: &egui::Context, state: &mut AppState) -> Vec<Action> {
        let mut queue = Vec::new();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| show_window(ui, state, 0, &mut queue))
            .drop_without_applying_deltas();
        queue
    }

    #[test]
    fn second_and_later_tabs_of_a_document_are_numbered() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        let a = open(&mut state, &ctx, test_path!("/dir/spec.pdf"));
        let b = open(&mut state, &ctx, test_path!("/other.pdf"));
        dispatch(&mut state, Action::DuplicateTab(a), &ctx);
        let a2 = state.focus.expect("copy");
        dispatch(
            &mut state,
            Action::SplitTab {
                tab: a,
                dir: SplitDir::Right,
            },
            &ctx,
        );
        let a3 = state.focus.expect("split view");

        let nth = lookup(current_lang(), "tab.nth").expect("key");
        assert_eq!(tab_title(&state, a), "spec.pdf");
        assert_eq!(tab_title(&state, b), "other.pdf");
        assert_eq!(
            tab_title(&state, a2),
            nth.replace("{name}", "spec.pdf").replace("{n}", "2")
        );
        assert_eq!(
            tab_title(&state, a3),
            nth.replace("{name}", "spec.pdf").replace("{n}", "3")
        );
        assert_eq!(
            tab_tooltip(&state, a2).as_deref(),
            Some(shown(test_path!("/dir/spec.pdf")).as_str())
        );

        // Closing the first view renumbers the others.
        dispatch(&mut state, Action::CloseTab(a), &ctx);
        assert_eq!(tab_title(&state, a2), "spec.pdf");
    }

    #[test]
    fn a_pdf_view_in_a_pane_is_laid_out_to_the_pane_width() {
        use crate::views::test_support::watch_repaints;
        use refdesk_core::testutil::PdfBuilder;

        let pdf = PdfBuilder::new()
            .page(595.0, 842.0, |p| {
                p.text(72.0, 100.0, 24.0, "Page 1");
            })
            .write_temp("wp20-pane-width");
        let ctx = egui::Context::default();
        let repaints = watch_repaints(&ctx);
        let mut state = AppState::new();
        let tab = open(
            &mut state,
            &ctx,
            pdf.path().to_str().expect("utf-8 temp path"),
        );
        let doc = state
            .docs
            .get(state.tabs.pdf(tab).expect("pdf").doc)
            .expect("doc")
            .clone();
        repaints.wait_until("the document info", || doc.info().is_some());
        let zoom_of = |state: &AppState, t: TabId| {
            state
                .tabs
                .pdf(t)
                .and_then(|p| p.ui.effective_zoom)
                .expect("laid out")
        };

        frame(&ctx, &mut state);
        frame(&ctx, &mut state);
        let whole = zoom_of(&state, tab);

        dispatch(
            &mut state,
            Action::SplitTab {
                tab,
                dir: SplitDir::Right,
            },
            &ctx,
        );
        let other = state.focus.expect("split view");
        frame(&ctx, &mut state);
        frame(&ctx, &mut state);
        let (left, right) = (zoom_of(&state, tab), zoom_of(&state, other));
        // Fit width: each half is laid out to about half the width.
        assert!(left < whole * 0.6 && left > whole * 0.4, "{whole} {left}");
        assert!((left - right).abs() < whole * 0.05, "{left} {right}");
    }

    #[test]
    fn the_start_page_title_and_menu() {
        let state = AppState::new();
        let start = state.main_window().dock.tabs()[0];
        assert_eq!(tab_title(&state, start), tr("tab.start"));
        assert_eq!(tab_tooltip(&state, start), None);
        let menu = tab_menu(&state, start);
        assert_eq!(menu.len(), TAB_MENU.len());
        assert!(
            menu.iter()
                .all(|m| matches!(m, MenuItem::Entry(e) if !e.enabled))
        );
    }

    #[test]
    fn drawing_two_tabs_and_a_split_does_not_panic_and_reports_two_panes() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        for _ in 0..2 {
            assert!(frame(&ctx, &mut state).is_empty(), "nothing was clicked");
        }
        let a = open(&mut state, &ctx, test_path!("/missing-a.pdf"));
        open(&mut state, &ctx, test_path!("/missing-b.pdf"));
        for _ in 0..3 {
            assert!(frame(&ctx, &mut state).is_empty(), "nothing was clicked");
        }
        assert_eq!(state.main_window().dock.pane_rects().len(), 1);

        dispatch(
            &mut state,
            Action::SplitTab {
                tab: a,
                dir: SplitDir::Right,
            },
            &ctx,
        );
        for _ in 0..3 {
            let queue = frame(&ctx, &mut state);
            assert!(queue.is_empty(), "nothing was clicked: {queue:?}");
        }
        let rects = state.main_window().dock.pane_rects();
        assert_eq!(rects.len(), 2);
        let (left, right) = (rects[0].0, rects[1].0);
        assert!(left.is_positive() && right.is_positive());
        assert!(left.center().x < right.center().x, "{left:?} {right:?}");
    }

    #[test]
    fn clicking_another_tab_title_focuses_it() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        let a = open(&mut state, &ctx, test_path!("/missing-a.pdf"));
        let b = open(&mut state, &ctx, test_path!("/missing-b.pdf"));
        frame(&ctx, &mut state);
        frame(&ctx, &mut state);
        // The tab bar is at the top of the pane; the first tab starts at its left edge.
        let (pane, _) = state.main_window().dock.pane_rects()[0];
        let at = pane.left_top() + vec2(20.0, 10.0);
        let click = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut queue = Vec::new();
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![click(true)],
            vec![click(false)],
        ] {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| show_window(ui, &mut state, 0, &mut queue))
                .drop_without_applying_deltas();
        }
        assert!(queue.contains(&Action::FocusTab(a)), "{queue:?}");
        state.actions.append(&mut queue);
        dispatch_queued(&mut state, &ctx);
        assert_eq!(state.focus, Some(a));
        assert_ne!(state.focus, Some(b));
        assert_eq!(state.main_window().dock.focused_tab(), Some(a));
    }

    #[test]
    fn double_clicking_the_title_of_a_preview_tab_keeps_it_open() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        dispatch(
            &mut state,
            Action::OpenFromExplorer {
                path: std::path::PathBuf::from(test_path!("/wp72-title.pdf")),
                window: WindowId::MAIN,
                how: crate::action::ExplorerOpen::Preview,
            },
            &ctx,
        );
        let tab = state.focus.expect("focus");
        assert!(tab_label(&state, tab).italic);
        frame(&ctx, &mut state);
        frame(&ctx, &mut state);
        let (pane, _) = state.main_window().dock.pane_rects()[0];
        let at = pane.left_top() + vec2(20.0, 10.0);
        let double_click = |ctx: &egui::Context, state: &mut AppState, start: f64| {
            let click = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let mut queue = Vec::new();
            for (i, events) in [
                vec![egui::Event::PointerMoved(at)],
                vec![click(true)],
                vec![click(false)],
                vec![click(true)],
                vec![click(false)],
            ]
            .into_iter()
            .enumerate()
            {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))),
                    time: Some(start + i as f64 * 0.05),
                    events,
                    ..Default::default()
                };
                ctx.run_ui(input, |ui| show_window(ui, state, 0, &mut queue))
                    .drop_without_applying_deltas();
            }
            queue
        };
        let queue = double_click(&ctx, &mut state, 10.0);
        assert!(queue.contains(&Action::PinTab(tab)), "{queue:?}");
        state.actions.extend(queue);
        dispatch_queued(&mut state, &ctx);
        assert!(!tab_label(&state, tab).italic);
        // An ordinary tab asks for nothing.
        let queue = double_click(&ctx, &mut state, 20.0);
        assert!(
            !queue.iter().any(|a| matches!(a, Action::PinTab(_))),
            "{queue:?}"
        );
    }

    /// Runs one headless frame of every window with these input events. `focused` says whether
    /// the root window has the keyboard. Returns the queued actions and the root's viewport
    /// commands.
    fn frame_all(
        ctx: &egui::Context,
        state: &mut AppState,
        events: Vec<egui::Event>,
        focused: bool,
    ) -> (Vec<Action>, Vec<ViewportCommand>) {
        let mut queue = Vec::new();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 1000.0))),
            focused,
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| show_all(ui, state, &mut queue));
        let commands = output
            .viewport_output
            .get(&ViewportId::ROOT)
            .map(|v| v.commands.clone())
            .unwrap_or_default();
        output.drop_without_applying_deltas();
        (queue, commands)
    }

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// The main window shows a.pdf, a second window b.pdf, which has the focus.
    fn two_windows(ctx: &egui::Context) -> (AppState, TabId, TabId) {
        let mut state = AppState::new();
        let a = open(&mut state, ctx, test_path!("/a.pdf"));
        let b = open(&mut state, ctx, test_path!("/b.pdf"));
        dispatch(&mut state, Action::DetachTab(b), ctx);
        (state, a, b)
    }

    #[test]
    fn window_titles_follow_the_active_tab() {
        let ctx = egui::Context::default();
        assert_eq!(window_title(&AppState::new(), 0), "refdesk");
        let (mut state, _, _) = two_windows(&ctx);
        let template = lookup(current_lang(), "window.title").expect("key");
        assert_eq!(
            window_title(&state, 0),
            template.replace("{title}", "a.pdf")
        );
        assert_eq!(
            window_title(&state, 1),
            template.replace("{title}", "b.pdf")
        );
        dispatch(&mut state, Action::NewWindow, &ctx);
        assert_eq!(window_title(&state, 2), "refdesk");
        // Out of range: no panic.
        assert_eq!(window_title(&state, 9), "refdesk");
    }

    #[test]
    fn window_names_number_the_windows_and_name_their_active_tab() {
        let ctx = egui::Context::default();
        let (state, _, _) = two_windows(&ctx);
        let template = lookup(current_lang(), "window.name").expect("key");
        assert_eq!(
            window_name(&state, 0),
            template.replace("{n}", "1").replace("{title}", "a.pdf")
        );
        assert_eq!(
            window_name(&state, 1),
            template.replace("{n}", "2").replace("{title}", "b.pdf")
        );
    }

    fn submenu(menu: &[MenuItem], key: &str) -> Option<Vec<(String, Action, bool)>> {
        menu.iter().find_map(|item| match item {
            MenuItem::Submenu { label, entries } if *label == tr(key) => Some(
                entries
                    .iter()
                    .map(|e| (e.label.clone(), e.action.clone(), e.enabled))
                    .collect(),
            ),
            _ => None,
        })
    }

    fn move_targets(menu: &[MenuItem]) -> Option<Vec<(String, Action, bool)>> {
        submenu(menu, "window.move_to")
    }

    #[test]
    fn compare_with_lists_the_other_open_documents() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        let a = open(&mut state, &ctx, test_path!("/a.pdf"));
        let alone = submenu(&tab_menu(&state, a), "diff.compare_with").expect("submenu");
        assert_eq!(alone.len(), 1);
        assert!(!alone[0].2, "nothing to compare with yet");
        open(&mut state, &ctx, test_path!("/c.pdf"));
        open(&mut state, &ctx, test_path!("/b.pdf"));
        let entries = submenu(&tab_menu(&state, a), "diff.compare_with").expect("submenu");
        let start = |right: &str| Action::StartDiff {
            left: test_path!("/a.pdf").into(),
            right: right.into(),
        };
        assert_eq!(
            entries,
            vec![
                ("b.pdf".to_owned(), start(test_path!("/b.pdf")), true),
                ("c.pdf".to_owned(), start(test_path!("/c.pdf")), true),
            ]
        );

        // A comparison tab: its own title and tooltip, closeable, no compare submenu.
        dispatch(&mut state, start(test_path!("/b.pdf")), &ctx);
        let diff = state.focus.expect("comparison");
        let title = tab_title(&state, diff);
        assert!(
            title.contains("a.pdf") && title.contains("b.pdf"),
            "{title}"
        );
        assert_eq!(
            tab_tooltip(&state, diff).as_deref(),
            Some(
                format!(
                    "{}\n{}",
                    shown(test_path!("/a.pdf")),
                    shown(test_path!("/b.pdf"))
                )
                .as_str()
            )
        );
        assert_eq!(
            window_title(&state, 0),
            tr("window.title").replace("{title}", &title)
        );
        let menu = tab_menu(&state, diff);
        assert!(submenu(&menu, "diff.compare_with").is_none());
        assert!(
            matches!(&menu[0], MenuItem::Entry(e) if e.enabled && e.action == Action::CloseTab(diff))
        );
        for _ in 0..2 {
            assert!(frame(&ctx, &mut state).is_empty());
        }
    }

    #[test]
    fn the_move_to_window_submenu_lists_the_other_windows() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        let a = open(&mut state, &ctx, test_path!("/a.pdf"));
        // One window: no submenu.
        assert!(move_targets(&tab_menu(&state, a)).is_none());

        let b = open(&mut state, &ctx, test_path!("/b.pdf"));
        dispatch(&mut state, Action::DetachTab(b), &ctx);
        dispatch(&mut state, Action::NewWindow, &ctx);
        let (w2, w3) = (state.windows[1].id, state.windows[2].id);
        let main = state.main_window().id;

        let targets = move_targets(&tab_menu(&state, a)).expect("submenu");
        assert_eq!(
            targets,
            vec![
                (
                    window_name(&state, 1),
                    Action::MoveTab { tab: a, to: w2 },
                    true
                ),
                (
                    window_name(&state, 2),
                    Action::MoveTab { tab: a, to: w3 },
                    true
                ),
            ]
        );
        // The tab's own window is left out.
        let targets = move_targets(&tab_menu(&state, b)).expect("submenu");
        assert_eq!(
            targets
                .iter()
                .map(|(_, action, _)| action.clone())
                .collect::<Vec<_>>(),
            vec![
                Action::MoveTab { tab: b, to: main },
                Action::MoveTab { tab: b, to: w3 }
            ]
        );
        // The detach entry is in the tab menu.
        let menu = tab_menu(&state, a);
        assert!(menu.iter().any(|item| matches!(
            item,
            MenuItem::Entry(e) if e.action == Action::DetachTab(a) && e.enabled
        )));
        // A start page cannot move.
        let start = state.windows[2].dock.tabs()[0];
        let targets = move_targets(&tab_menu(&state, start)).expect("submenu");
        assert!(targets.iter().all(|(_, _, enabled)| !enabled));
    }

    #[test]
    fn drawing_three_windows_draws_the_children_without_panicking() {
        let ctx = egui::Context::default();
        let (mut state, _, _) = two_windows(&ctx);
        dispatch(&mut state, Action::NewWindow, &ctx);
        for _ in 0..3 {
            let (queue, _) = frame_all(&ctx, &mut state, Vec::new(), true);
            assert!(queue.is_empty(), "nothing was clicked: {queue:?}");
        }
        // Headless, the children are egui windows inside the root, but they were laid out.
        for w in 0..3 {
            let rects = state.windows[w].dock.pane_rects();
            assert_eq!(rects.len(), 1);
            assert!(rects[0].0.is_positive(), "window {w}: {rects:?}");
        }
    }

    #[test]
    fn a_shortcut_applies_to_the_focused_tab_of_the_window_that_has_the_keyboard() {
        let ctx = egui::Context::default();
        let (mut state, a, b) = two_windows(&ctx);
        assert_eq!(state.focus, Some(b), "detaching focused the moved tab");

        // The root window has the keyboard: Ctrl+W closes its tab, not the one in window 2.
        let (queue, _) = frame_all(
            &ctx,
            &mut state,
            vec![key(egui::Key::W, egui::Modifiers::CTRL)],
            true,
        );
        assert_eq!(queue, vec![Action::CloseTab(a)]);
        assert_eq!(state.focus, Some(a));
    }

    #[test]
    fn no_window_with_the_keyboard_takes_no_shortcut() {
        let ctx = egui::Context::default();
        let (mut state, _, b) = two_windows(&ctx);
        let (queue, _) = frame_all(
            &ctx,
            &mut state,
            vec![key(egui::Key::W, egui::Modifiers::CTRL)],
            false,
        );
        assert!(queue.is_empty(), "{queue:?}");
        assert_eq!(state.focus, Some(b));
    }

    #[test]
    fn a_shortcut_is_taken_once_per_frame() {
        let ctx = egui::Context::default();
        let (mut state, _, _) = two_windows(&ctx);
        dispatch(&mut state, Action::NewWindow, &ctx);
        // Embedded children share the root's input; still only one action comes out.
        let (queue, _) = frame_all(
            &ctx,
            &mut state,
            vec![key(
                egui::Key::N,
                egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
            )],
            true,
        );
        assert_eq!(queue, vec![Action::NewWindow]);
    }

    #[test]
    fn the_root_title_is_sent_only_when_it_changes() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        let titles = |commands: Vec<ViewportCommand>| -> Vec<String> {
            commands
                .into_iter()
                .filter_map(|c| match c {
                    ViewportCommand::Title(t) => Some(t),
                    _ => None,
                })
                .collect()
        };
        let (_, first) = frame_all(&ctx, &mut state, Vec::new(), true);
        assert_eq!(titles(first), vec!["refdesk".to_owned()]);
        let (_, again) = frame_all(&ctx, &mut state, Vec::new(), true);
        assert!(titles(again).is_empty());
        open(&mut state, &ctx, test_path!("/a.pdf"));
        let (_, changed) = frame_all(&ctx, &mut state, Vec::new(), true);
        assert_eq!(titles(changed), vec![window_title(&state, 0)]);
    }

    #[test]
    fn viewports_are_the_root_for_the_main_window_and_distinct_for_others() {
        let ctx = egui::Context::default();
        let (mut state, _, _) = two_windows(&ctx);
        dispatch(&mut state, Action::NewWindow, &ctx);
        let ids: Vec<ViewportId> = state
            .windows
            .iter()
            .map(|w| viewport_id(&state, w.id))
            .collect();
        assert_eq!(ids[0], ViewportId::ROOT);
        assert!(ids[1] != ViewportId::ROOT && ids[2] != ViewportId::ROOT);
        assert_ne!(ids[1], ids[2]);
    }

    #[test]
    fn moving_a_tab_asks_its_new_window_to_come_forward() {
        // Headless, only the root viewport keeps commands (child viewports are never really
        // opened), so this moves a tab into the main window.
        let ctx = egui::Context::default();
        let (mut state, _, b) = two_windows(&ctx);
        let main = state.main_window().id;
        let output = ctx.run_ui(egui::RawInput::default(), |_ui| {
            dispatch(&mut state, Action::MoveTab { tab: b, to: main }, &ctx);
        });
        let commands = output
            .viewport_output
            .get(&ViewportId::ROOT)
            .map(|v| v.commands.clone())
            .unwrap_or_default();
        output.drop_without_applying_deltas();
        assert!(commands.contains(&ViewportCommand::Focus), "{commands:?}");
        assert_eq!(state.windows.len(), 1, "the emptied window closed");
    }

    #[test]
    fn scroll_speed_rows_show_the_check_mark_only_on_the_current_speed() {
        let rows: Vec<String> = refdesk_core::scroll_speed_menu(2.5)
            .into_iter()
            .map(scroll_speed_row_text)
            .collect();
        assert_eq!(rows.iter().filter(|r| r.starts_with('✓')).count(), 1);
        assert!(rows.contains(&"✓ 2.5×".to_string()));
        assert!(
            rows.iter()
                .any(|r| r.ends_with(" 1×") && !r.starts_with('✓'))
        );
        // A value from the configuration file gets its own checked row.
        let odd: Vec<String> = refdesk_core::scroll_speed_menu(2.2)
            .into_iter()
            .map(scroll_speed_row_text)
            .collect();
        assert_eq!(odd.len(), rows.len() + 1);
        assert!(odd.contains(&"✓ 2.2×".to_string()));
    }

    #[test]
    fn the_status_notice_goes_away_when_its_time_is_up() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        state.status_notice = Some(crate::state::StatusNotice {
            text: "x".into(),
            until: 5.0,
        });
        let frame_at = |time: f64, state: &mut AppState| {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                let rect = ui.max_rect();
                show_status_notice(ui, state, rect);
            })
            .drop_without_applying_deltas();
        };
        frame_at(1.0, &mut state);
        assert!(state.status_notice.is_some());
        frame_at(5.5, &mut state);
        assert!(state.status_notice.is_none());
    }
}
