//! The Help menu (WP-97): the "Getting Started" and "Keyboard Shortcuts" tabs, the links to the
//! user guide and the issue tracker, and the "About refdesk" dialog.
//!
//! The shortcut list is built from the command table ([`crate::commands::COMMANDS`]), so it is
//! always the list the app actually uses; the same function writes the table of
//! `docs/guide/*/shortcuts.md`, and a test keeps the two equal. Web addresses open through the
//! same injectable launcher as the explorer's "Show in File Manager" (`xdg-open`); a failure is
//! reported in the status bar with the address, so it can still be copied by hand.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Key, RichText, Ui, WidgetInfo};

pub use crate::commands::shortcut_label;

use crate::action::Action;
use crate::commands::{self, COMMANDS, MenuGroup};
use crate::i18n::{Lang, current_lang, lookup, tr};
use crate::panels::explorer::{FolderOpener, SystemOpener};
use crate::state::{AppState, Tab, TabId};

/// The project's home page.
pub const REPO_URL: &str = "https://github.com/desafin/refdesk";
/// Where problems are reported.
pub const ISSUES_URL: &str = "https://github.com/desafin/refdesk/issues";
/// The licence the program is distributed under.
pub const LICENSE: &str = "AGPL-3.0-or-later";
/// The version of this build.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The online user guide in the language of the interface.
pub fn user_guide_url(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "https://github.com/desafin/refdesk/blob/main/docs/guide/en/index.md",
        Lang::Ko => "https://github.com/desafin/refdesk/blob/main/docs/guide/ko/index.md",
    }
}

// ---------------------------------------------------------------------------------------------
// Tabs and actions
// ---------------------------------------------------------------------------------------------

/// Which help page a help tab shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpPage {
    /// The first steps, each with a button that does it.
    GettingStarted,
    /// Every command with its shortcut, from the command table.
    Shortcuts,
}

impl HelpPage {
    /// The i18n key of the tab title.
    pub fn title_key(self) -> &'static str {
        match self {
            HelpPage::GettingStarted => "help.tab.getting_started",
            HelpPage::Shortcuts => "help.tab.shortcuts",
        }
    }
}

/// A help tab. Not saved in the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelpTab {
    /// The page shown.
    pub page: HelpPage,
    /// The text the shortcut list is filtered by.
    pub filter: String,
    /// The shortcut list also shows commands that have no shortcut.
    pub show_all: bool,
}

impl HelpTab {
    /// A tab showing `page`, unfiltered.
    pub fn new(page: HelpPage) -> HelpTab {
        HelpTab {
            page,
            filter: String::new(),
            show_all: false,
        }
    }
}

/// What the Help menu asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HelpAction {
    /// Show a help page: its tab when one is open anywhere, else a new tab in the focused pane.
    Show(HelpPage),
    /// Open the online user guide in the language of the interface.
    OpenUserGuide,
    /// Open the issue tracker.
    ReportIssue,
    /// Open the "About refdesk" dialog.
    ShowAbout,
    /// Close the "About refdesk" dialog.
    CloseAbout,
}

/// The state of the help features.
pub struct HelpApp {
    /// What opens web addresses. Tests put a fake here.
    pub opener: Arc<dyn FolderOpener>,
    /// Addresses that could not be opened, reported from the launcher's thread.
    failures: Arc<Mutex<Vec<String>>>,
    /// The "About refdesk" dialog is open.
    pub about_open: bool,
}

impl Default for HelpApp {
    fn default() -> HelpApp {
        HelpApp {
            opener: Arc::new(SystemOpener),
            failures: Arc::default(),
            about_open: false,
        }
    }
}

impl std::fmt::Debug for HelpApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HelpApp")
            .field("about_open", &self.about_open)
            .finish_non_exhaustive()
    }
}

/// Carries out a [`HelpAction`] (called from `dispatch` only).
pub fn dispatch(state: &mut AppState, action: HelpAction, ctx: &egui::Context) {
    match action {
        HelpAction::Show(page) => show_page(state, page, ctx),
        HelpAction::OpenUserGuide => open_url(state, user_guide_url(current_lang()), ctx),
        HelpAction::ReportIssue => open_url(state, ISSUES_URL, ctx),
        HelpAction::ShowAbout => state.help.about_open = true,
        HelpAction::CloseAbout => state.help.about_open = false,
    }
    ctx.request_repaint();
}

/// The tab showing `page`, in any window.
pub fn find_page(state: &AppState, page: HelpPage) -> Option<TabId> {
    state
        .windows
        .iter()
        .flat_map(|w| w.dock.tabs())
        .find(|t| matches!(state.tabs.get(*t), Some(Tab::Help(h)) if h.page == page))
}

/// Focuses the tab of `page`, or opens one in the focused pane.
fn show_page(state: &mut AppState, page: HelpPage, ctx: &egui::Context) {
    if let Some(tab) = find_page(state, page) {
        crate::action::dispatch(state, Action::FocusTab(tab), ctx);
        return;
    }
    let tab = state.tabs.insert(Tab::Help(HelpTab::new(page)));
    let w = state.focused_window_index();
    crate::windows::transfer::put_tab(state, tab, w, None);
    if let Some(w) = state.window_of(tab) {
        state.windows[w].dock.activate(tab);
        state.focus = Some(tab);
    }
}

/// Hands a local file to the launcher (the desktop's default program for it); a failure comes
/// back through [`tick`] like one of an address.
pub fn open_path(state: &AppState, path: &std::path::Path, ctx: &egui::Context) {
    open_url(state, &path.to_string_lossy(), ctx);
}

/// Hands `url` to the launcher; a failure comes back through [`tick`].
fn open_url(state: &AppState, url: &str, ctx: &egui::Context) {
    let (failures, ctx, address) = (
        Arc::clone(&state.help.failures),
        ctx.clone(),
        url.to_owned(),
    );
    state.help.opener.open_url(
        url,
        Box::new(move |result| {
            if let Err(err) = result {
                log::warn!("cannot open {address}: {err}");
                failures
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(address);
                ctx.request_repaint();
            }
        }),
    );
}

/// Turns the addresses that could not be opened into status bar notices that show them.
pub fn tick(state: &mut AppState) {
    let failed = std::mem::take(
        &mut *state
            .help
            .failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    );
    for url in failed {
        state.actions.push(Action::ShowNotice(
            tr("help.open_failed").replace("{url}", &url),
        ));
    }
}

// ---------------------------------------------------------------------------------------------
// The shortcut list
// ---------------------------------------------------------------------------------------------

/// One command in the shortcut list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutRow {
    /// The command's identifier.
    pub id: &'static str,
    /// Its name.
    pub name: &'static str,
    /// Its shortcut ([`shortcut_label`]), if it has one.
    pub keys: Option<String>,
}

impl ShortcutRow {
    /// What a screen reader says for the row: "Open File…: Ctrl+O".
    pub fn accessible_name(&self) -> String {
        match &self.keys {
            Some(keys) => format!("{}: {keys}", self.name),
            None => self.name.to_owned(),
        }
    }
}

/// The commands of one menu in the shortcut list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutGroup {
    /// The menu.
    pub menu: MenuGroup,
    /// Its title.
    pub title: &'static str,
    /// Its commands, in menu order.
    pub rows: Vec<ShortcutRow>,
}

/// Lower case without spaces, so that "ctrl + o" finds "Ctrl+O".
fn fold(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The shortcut list in `lang`: the menus in menu bar order, each with its commands in menu
/// order. Commands without a shortcut are left out unless `show_all`. A non-empty `filter` keeps
/// the commands whose name or shortcut contains it (case and spaces ignored). Menus left empty
/// are dropped.
pub fn shortcut_groups(lang: Lang, filter: &str, show_all: bool) -> Vec<ShortcutGroup> {
    let needle = fold(filter);
    MenuGroup::ALL
        .iter()
        .map(|&menu| ShortcutGroup {
            menu,
            title: lookup(lang, menu.name_key()).unwrap_or("???"),
            rows: COMMANDS
                .iter()
                .filter(|c| c.menu == menu)
                .filter(|c| show_all || c.shortcut.is_some())
                .map(|c| ShortcutRow {
                    id: c.id,
                    name: lookup(lang, c.name_key).unwrap_or("???"),
                    keys: c.shortcut.as_ref().map(shortcut_label),
                })
                .filter(|row| {
                    needle.is_empty()
                        || fold(row.name).contains(&needle)
                        || row
                            .keys
                            .as_deref()
                            .is_some_and(|k| fold(k).contains(&needle))
                })
                .collect(),
        })
        .filter(|g| !g.rows.is_empty())
        .collect()
}

#[cfg(test)]
/// The table of `docs/guide/<lang>/shortcuts.md` between its `shortcuts:begin` and
/// `shortcuts:end` markers: one Markdown table per menu, commands with a shortcut only.
pub fn shortcuts_markdown(lang: Lang) -> String {
    let text = |key| lookup(lang, key).unwrap_or("???");
    let mut out = String::new();
    for group in shortcut_groups(lang, "", false) {
        out.push_str(&format!("\n### {}\n\n", group.title));
        out.push_str(&format!(
            "| {} | {} |\n|---|---|\n",
            text("help.col_command"),
            text("help.col_shortcut")
        ));
        for row in group.rows {
            let keys = row.keys.unwrap_or_default();
            out.push_str(&format!("| {} | `{keys}` |\n", row.name));
        }
    }
    out.push('\n');
    out
}

// ---------------------------------------------------------------------------------------------
// Getting Started
// ---------------------------------------------------------------------------------------------

/// One step of "Getting Started": a title, an explanation and the command that does it.
struct StepDef {
    title_key: &'static str,
    body_key: &'static str,
    command: Option<&'static str>,
}

/// The first five minutes, in order. Each step's command is a button on the page.
const STEPS: &[StepDef] = &[
    StepDef {
        title_key: "help.step.open.title",
        body_key: "help.step.open.body",
        command: Some("file.open_folder"),
    },
    StepDef {
        title_key: "help.step.choose.title",
        body_key: "help.step.choose.body",
        command: Some("view.show_explorer"),
    },
    StepDef {
        title_key: "help.step.links.title",
        body_key: "help.step.links.body",
        command: None,
    },
    StepDef {
        title_key: "help.step.find.title",
        body_key: "help.step.find.body",
        command: Some("edit.find_all"),
    },
    StepDef {
        title_key: "help.step.translate.title",
        body_key: "help.step.translate.body",
        command: Some("view.translate_mode"),
    },
];

/// The shortcuts listed on the "Getting Started" page.
const GETTING_STARTED_SHORTCUTS: &[&str] = &[
    "file.open",
    "palette.quick_open",
    "palette.commands",
    "edit.find",
    "nav.back",
    "nav.forward",
    "view.toggle_toc",
    "help.shortcuts",
];

/// A button that runs a command of the table.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandButton {
    /// The command's name.
    pub label: &'static str,
    /// Its shortcut, if any.
    pub keys: Option<String>,
    /// What clicking does; `None` while the command is not possible.
    pub action: Option<Action>,
}

impl CommandButton {
    /// The button for command `id`, possible or not in `state`.
    fn of(state: &AppState, id: &str) -> Option<CommandButton> {
        let command = commands::command(id)?;
        Some(CommandButton {
            label: tr(command.name_key),
            keys: command.shortcut.as_ref().map(shortcut_label),
            action: command.run(state),
        })
    }
}

/// One step as the page shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct StepView {
    /// "1. Open a folder".
    pub title: String,
    /// What to do and what appears.
    pub body: &'static str,
    /// The button that does it.
    pub button: Option<CommandButton>,
}

/// Everything the "Getting Started" page shows, worked out before the window is drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GettingStarted {
    /// The steps, numbered.
    pub steps: Vec<StepView>,
    /// A few common shortcuts: command name and keys.
    pub shortcuts: Vec<(&'static str, String)>,
}

/// The "Getting Started" page for `state`.
pub fn getting_started(state: &AppState) -> GettingStarted {
    GettingStarted {
        steps: STEPS
            .iter()
            .enumerate()
            .map(|(i, step)| StepView {
                title: format!("{}. {}", i + 1, tr(step.title_key)),
                body: tr(step.body_key),
                button: step.command.and_then(|id| CommandButton::of(state, id)),
            })
            .collect(),
        shortcuts: GETTING_STARTED_SHORTCUTS
            .iter()
            .filter_map(|id| commands::command(id))
            .filter_map(|c| Some((tr(c.name_key), shortcut_label(&c.shortcut?))))
            .collect(),
    }
}

/// Width of the column the help pages are laid out in, in points.
const COLUMN_WIDTH: f32 = 620.0;

/// Lays `add` out in a centred column inside a scroll area.
fn column(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.add_space(24.0);
            let width = ui.available_width();
            let column = width.min(COLUMN_WIDTH);
            ui.horizontal(|ui| {
                ui.add_space(((width - column) / 2.0).max(0.0));
                ui.vertical(|ui| {
                    ui.set_width(column);
                    add(ui);
                });
            });
            ui.add_space(24.0);
        });
}

/// A button for a command: its name, with its shortcut beside it; disabled while not possible.
fn command_button(ui: &mut Ui, button: &CommandButton, queue: &mut Vec<Action>) {
    let mut widget = egui::Button::new(button.label);
    if let Some(keys) = &button.keys {
        widget = widget.shortcut_text(keys.as_str());
    }
    let enabled = button.action.is_some();
    let response = ui.add_enabled(enabled, widget);
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, enabled, button.label));
    if response.clicked()
        && let Some(action) = &button.action
    {
        queue.push(action.clone());
    }
}

/// Draws the "Getting Started" page.
pub fn show_getting_started(ui: &mut Ui, page: &GettingStarted, queue: &mut Vec<Action>) {
    column(ui, "help-getting-started", |ui| {
        ui.heading(tr("help.getting_started.heading"));
        ui.add(egui::Label::new(tr("help.getting_started.intro")).wrap());
        ui.add_space(16.0);
        for step in &page.steps {
            ui.label(RichText::new(&step.title).strong());
            ui.add(egui::Label::new(step.body).wrap());
            if let Some(button) = &step.button {
                ui.add_space(4.0);
                command_button(ui, button, queue);
            }
            ui.add_space(14.0);
        }
        if !page.shortcuts.is_empty() {
            ui.add_space(8.0);
            ui.strong(tr("help.getting_started.shortcuts"));
            egui::Grid::new("help-getting-started-shortcuts")
                .num_columns(2)
                .spacing([24.0, 4.0])
                .show(ui, |ui| {
                    for (name, keys) in &page.shortcuts {
                        ui.label(*name);
                        ui.weak(keys);
                        ui.end_row();
                    }
                });
        }
        ui.add_space(16.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr("help.open_guide")).clicked() {
                queue.push(Action::Help(HelpAction::OpenUserGuide));
            }
            if ui.button(tr("help.show_shortcuts")).clicked() {
                queue.push(Action::Help(HelpAction::Show(HelpPage::Shortcuts)));
            }
        });
    });
}

/// Draws the "Keyboard Shortcuts" page of a help tab: the filter, the "show all" switch and the
/// list. The filter and the switch belong to the tab.
pub fn show_shortcuts(ui: &mut Ui, tab: &mut HelpTab) {
    column(ui, "help-shortcuts", |ui| {
        ui.heading(tr("help.shortcuts.heading"));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut tab.filter)
                    .hint_text(tr("help.shortcuts.filter_hint"))
                    .desired_width(280.0),
            );
            field.widget_info(|| {
                let mut info = WidgetInfo::text_edit(
                    true,
                    tab.filter.as_str(),
                    tab.filter.as_str(),
                    tr("help.shortcuts.filter_hint"),
                );
                info.label = Some(tr("help.shortcuts.filter_label").to_owned());
                info
            });
            ui.checkbox(&mut tab.show_all, tr("help.shortcuts.show_all"));
        });
        ui.add_space(12.0);
        let groups = shortcut_groups(current_lang(), &tab.filter, tab.show_all);
        if groups.is_empty() {
            ui.weak(tr("help.shortcuts.none"));
            return;
        }
        // One grid for every menu, so the key column lines up from top to bottom.
        egui::Grid::new("help-shortcuts")
            .num_columns(2)
            .spacing([32.0, 4.0])
            .show(ui, |ui| {
                for (i, group) in groups.iter().enumerate() {
                    if i > 0 {
                        // An empty row between menus (`add_space` does not work in a grid).
                        ui.label("");
                        ui.end_row();
                    }
                    ui.label(RichText::new(group.title).strong());
                    ui.end_row();
                    for row in &group.rows {
                        let name = ui.label(row.name);
                        let label = row.accessible_name();
                        name.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &label));
                        match &row.keys {
                            Some(keys) => ui.monospace(keys),
                            None => ui.weak("—"),
                        };
                        ui.end_row();
                    }
                }
            });
    });
}

/// Draws the "About refdesk" dialog while it is open.
pub fn show_about(ctx: &egui::Context, state: &AppState, queue: &mut Vec<Action>) {
    if !state.help.about_open {
        return;
    }
    let response = egui::Modal::new(egui::Id::unique("help_about")).show(ctx, |ui| {
        ui.set_max_width(380.0);
        ui.heading("refdesk");
        ui.label(tr("help.about.version").replace("{version}", VERSION));
        ui.add_space(6.0);
        ui.add(egui::Label::new(tr("help.about.description")).wrap());
        ui.add_space(6.0);
        ui.label(tr("help.about.license").replace("{license}", LICENSE));
        // Shown, not linked: the Help menu opens web pages through the launcher (`open_url`).
        ui.add(egui::Label::new(REPO_URL).selectable(true));
        ui.add_space(10.0);
        ui.button(tr("help.about.close")).clicked()
    });
    let escape = ctx.input(|i| i.key_pressed(Key::Escape));
    if response.inner || escape || response.backdrop_response.clicked() {
        queue.push(Action::Help(HelpAction::CloseAbout));
    }
}

#[cfg(test)]
mod tests;
