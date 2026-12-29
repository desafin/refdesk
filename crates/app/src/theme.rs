//! Look and feel: the interface theme, page colours (VIEW-7) and fonts.
//!
//! The theme (follow the system, light, dark) and the page colours (original, dark, follow the
//! theme) are picked in the View menu and kept in `prefs.json`; a theme there wins over the
//! `theme` of `config.toml`. The page colours in effect depend on whether the interface is dark
//! right now (the system may switch), so they are worked out every frame
//! ([`sync_page_colors`]) and handed to the texture cache, which hands them to the documents.
//!
//! The decisions (menus, cycling, which colours, highlight colours on dark pages) are plain
//! functions tested without a window (R-10).

use egui::{Color32, Ui};
use refdesk_core::recolor::DARK_BACKGROUND;
use refdesk_core::store::prefs::effective_theme;
use refdesk_core::{PageColors, PageColorsPref, Theme, effective_page_colors};

use crate::action::Action;
use crate::i18n::tr;
use crate::state::{AppState, StatusNotice};

/// Applies the application theme once at start-up.
pub fn install(ctx: &egui::Context) {
    configure_fonts(ctx);
}

/// Font setup. Intentionally empty: eframe's default behavior is used for now. Korean glyph
/// coverage is being verified separately; adjust here when the result is in.
pub fn configure_fonts(_ctx: &egui::Context) {}

/// The theme in effect: the menu's choice, else `config.toml`'s.
pub fn theme(state: &AppState) -> Theme {
    effective_theme(&state.prefs, &state.config)
}

/// The page colours setting in effect.
pub fn page_colors_pref(state: &AppState) -> PageColorsPref {
    state.prefs.page_colors.unwrap_or_default()
}

/// Whether the interface is dark now (for "follow the system", what the system says).
pub fn ui_is_dark(ctx: &egui::Context) -> bool {
    ctx.theme() == egui::Theme::Dark
}

/// egui's preference for a theme setting.
pub fn theme_preference(theme: Theme) -> egui::ThemePreference {
    match theme {
        Theme::System => egui::ThemePreference::System,
        Theme::Light => egui::ThemePreference::Light,
        Theme::Dark => egui::ThemePreference::Dark,
    }
}

/// Gives egui the theme in effect.
pub fn apply_theme_setting(state: &AppState, ctx: &egui::Context) {
    ctx.set_theme(theme_preference(theme(state)));
}

/// Works out the page colours in effect and hands them to the texture cache. Called every frame
/// from `logic()` (the system theme may change at any time) and after a change in `dispatch`.
pub fn sync_page_colors(state: &mut AppState, ctx: &egui::Context) {
    let colors = effective_page_colors(page_colors_pref(state), ui_is_dark(ctx));
    state.textures.set_page_colors(colors);
}

/// The themes in menu order.
pub const THEMES: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

/// The theme after "cycle theme": system → light → dark → system.
pub fn cycle_theme(theme: Theme) -> Theme {
    match theme {
        Theme::System => Theme::Light,
        Theme::Light => Theme::Dark,
        Theme::Dark => Theme::System,
    }
}

/// The i18n key of a theme's name.
pub fn theme_name_key(theme: Theme) -> &'static str {
    match theme {
        Theme::System => "theme.system",
        Theme::Light => "theme.light",
        Theme::Dark => "theme.dark",
    }
}

/// The i18n key of a page colours setting's name.
pub fn page_colors_name_key(pref: PageColorsPref) -> &'static str {
    match pref {
        PageColorsPref::Original => "page_colors.original",
        PageColorsPref::Dark => "page_colors.dark",
        PageColorsPref::FollowTheme => "page_colors.follow_theme",
    }
}

/// One row of a choice menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuRow<T> {
    /// The value the row sets.
    pub value: T,
    /// The row is the current value (shown with a check mark).
    pub checked: bool,
}

/// The rows of "View ▸ Theme".
pub fn theme_menu(current: Theme) -> Vec<MenuRow<Theme>> {
    THEMES
        .iter()
        .map(|t| MenuRow {
            value: *t,
            checked: *t == current,
        })
        .collect()
}

/// The rows of "View ▸ Page Colors".
pub fn page_colors_menu(current: PageColorsPref) -> Vec<MenuRow<PageColorsPref>> {
    PageColorsPref::ALL
        .iter()
        .map(|p| MenuRow {
            value: *p,
            checked: *p == current,
        })
        .collect()
}

/// The text of a choice row: a check mark before the current one.
pub fn row_text(label: &str, checked: bool) -> String {
    if checked {
        format!("✓ {label}")
    } else {
        // An em space keeps the names aligned with the checked row.
        format!("\u{2003} {label}")
    }
}

/// "Theme ▸" and "Page Colors ▸" of the View menu (VIEW-7). The rows are buttons named by their
/// text, so they are found in the accessibility tree.
pub fn theme_menus(ui: &mut Ui, state: &AppState, queue: &mut Vec<Action>) {
    ui.menu_button(tr("menu.theme"), |ui| {
        for row in theme_menu(theme(state)) {
            let text = row_text(tr(theme_name_key(row.value)), row.checked);
            if ui
                .add(egui::Button::new(text).selected(row.checked))
                .clicked()
            {
                queue.push(Action::SetTheme(row.value));
                ui.close();
            }
        }
    });
    ui.menu_button(tr("menu.page_colors"), |ui| {
        for row in page_colors_menu(page_colors_pref(state)) {
            let text = row_text(tr(page_colors_name_key(row.value)), row.checked);
            if ui
                .add(egui::Button::new(text).selected(row.checked))
                .clicked()
            {
                queue.push(Action::SetPageColors(row.value));
                ui.close();
            }
        }
    });
}

/// Seconds the "theme" and "page colours" notices stay in the status bar.
const NOTICE_SECS: f64 = 2.0;

/// Saves `prefs.json` when there is a place for it. A failed save is only logged: the change
/// still applies until exit.
fn save_prefs(state: &AppState) {
    if let Some(paths) = &state.paths
        && let Err(err) = state.prefs.save(&paths.prefs_file())
    {
        log::warn!("could not save {}: {err}", paths.prefs_file().display());
    }
}

fn notice(state: &mut AppState, text: String, ctx: &egui::Context) {
    state.status_notice = Some(StatusNotice {
        text,
        until: ctx.input(|i| i.time) + NOTICE_SECS,
    });
    ctx.request_repaint();
}

/// `Action::SetTheme`: applies the theme, keeps it in `prefs.json` and tells the user.
pub(crate) fn set_theme(state: &mut AppState, theme: Theme, ctx: &egui::Context) {
    state.prefs.theme = Some(theme);
    apply_theme_setting(state, ctx);
    sync_page_colors(state, ctx);
    save_prefs(state);
    let text = tr("status.theme").replace("{}", tr(theme_name_key(theme)));
    notice(state, text, ctx);
}

/// `Action::SetPageColors`: applies the page colours, keeps them in `prefs.json` and tells the
/// user. The views draw the old pictures until the new ones arrive.
pub(crate) fn set_page_colors(state: &mut AppState, pref: PageColorsPref, ctx: &egui::Context) {
    state.prefs.page_colors = Some(pref);
    sync_page_colors(state, ctx);
    save_prefs(state);
    let text = tr("status.page_colors").replace("{}", tr(page_colors_name_key(pref)));
    notice(state, text, ctx);
}

/// The colour behind the pages of a view (the gaps between them). On dark pages it is dark
/// whatever the theme, so no light band flashes between them.
pub fn page_backdrop(colors: PageColors, ui_dark: bool) -> Color32 {
    match colors {
        PageColors::Dark => Color32::from_gray(52),
        PageColors::Original if ui_dark => Color32::from_gray(52),
        PageColors::Original => Color32::from_gray(140),
    }
}

/// The colour of a page that has no picture yet.
pub fn blank_page(colors: PageColors) -> Color32 {
    match colors {
        PageColors::Original => Color32::WHITE,
        PageColors::Dark => Color32::from_gray(DARK_BACKGROUND),
    }
}

/// Alpha of the selection tint.
const SELECTION_ALPHA: u8 = 110;

/// The selection tint over the pages. `base` is the theme's selection colour. On dark pages the
/// dark theme's deep blue nearly vanishes, so a lighter blue is used there (see the tests).
pub fn selection_tint(base: Color32, colors: PageColors) -> Color32 {
    let base = match colors {
        PageColors::Original => base,
        PageColors::Dark => Color32::from_rgb(70, 150, 255),
    };
    Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), SELECTION_ALPHA)
}

#[cfg(test)]
mod tests;

/// Changing the theme and the page colours through `dispatch`, without a window.
#[cfg(test)]
mod dispatch_tests;

/// Captures stay in their own colours while the views are dark (VIEW-7).
#[cfg(test)]
mod capture_tests;
