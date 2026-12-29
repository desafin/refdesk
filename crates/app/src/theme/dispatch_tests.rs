use super::*;
use crate::action::dispatch;
use crate::action::scroll_tests::ScratchDir;
use refdesk_core::Prefs;

fn state_with_paths(dir: &ScratchDir) -> AppState {
    let mut state = AppState::new();
    state.paths = Some(dir.paths());
    state
}

#[test]
fn setting_the_theme_changes_the_state_egui_and_the_saved_file() {
    let dir = ScratchDir::new("theme");
    let ctx = egui::Context::default();
    let mut state = state_with_paths(&dir);
    dispatch(&mut state, Action::SetTheme(Theme::Light), &ctx);
    assert_eq!(theme(&state), Theme::Light);
    assert_eq!(
        ctx.options(|o| o.theme_preference),
        egui::ThemePreference::Light
    );
    assert!(!ui_is_dark(&ctx));
    assert_eq!(
        Prefs::load(&dir.paths().prefs_file()).theme,
        Some(Theme::Light)
    );
    let notice = state.status_notice.clone().expect("a notice");
    assert!(notice.text.contains(tr("theme.light")), "{}", notice.text);

    dispatch(&mut state, Action::SetTheme(Theme::Dark), &ctx);
    assert!(ui_is_dark(&ctx));
    assert_eq!(
        Prefs::load(&dir.paths().prefs_file()).theme,
        Some(Theme::Dark)
    );
}

#[test]
fn the_theme_preference_wins_over_the_config_file() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    state.config.theme = Theme::Dark;
    assert_eq!(theme(&state), Theme::Dark);
    dispatch(&mut state, Action::SetTheme(Theme::System), &ctx);
    assert_eq!(theme(&state), Theme::System);
    assert_eq!(
        ctx.options(|o| o.theme_preference),
        egui::ThemePreference::System
    );
}

#[test]
fn setting_page_colours_changes_the_cache_and_the_saved_file() {
    let dir = ScratchDir::new("page-colors");
    let ctx = egui::Context::default();
    let mut state = state_with_paths(&dir);
    dispatch(
        &mut state,
        Action::SetPageColors(PageColorsPref::Dark),
        &ctx,
    );
    assert_eq!(state.textures.page_colors(), PageColors::Dark);
    assert_eq!(
        Prefs::load(&dir.paths().prefs_file()).page_colors,
        Some(PageColorsPref::Dark)
    );
    let notice = state.status_notice.clone().expect("a notice");
    assert!(
        notice.text.contains(tr("page_colors.dark")),
        "{}",
        notice.text
    );

    // Follow the theme: with a light theme the pages are original again, with a dark one dark.
    dispatch(
        &mut state,
        Action::SetPageColors(PageColorsPref::FollowTheme),
        &ctx,
    );
    dispatch(&mut state, Action::SetTheme(Theme::Light), &ctx);
    assert_eq!(state.textures.page_colors(), PageColors::Original);
    dispatch(&mut state, Action::SetTheme(Theme::Dark), &ctx);
    assert_eq!(state.textures.page_colors(), PageColors::Dark);
}

#[test]
fn without_a_save_path_the_changes_still_apply() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    assert!(state.paths.is_none());
    dispatch(&mut state, Action::SetTheme(Theme::Light), &ctx);
    dispatch(
        &mut state,
        Action::SetPageColors(PageColorsPref::Dark),
        &ctx,
    );
    assert_eq!(theme(&state), Theme::Light);
    assert!(!ui_is_dark(&ctx));
    assert_eq!(state.textures.page_colors(), PageColors::Dark);
}

#[test]
fn the_commands_toggle_page_colours_and_cycle_the_theme() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let toggle = crate::commands::command("view.toggle_page_colors").expect("command");
    let cycle = crate::commands::command("view.cycle_theme").expect("command");
    assert_eq!(
        toggle.run(&state),
        Some(Action::SetPageColors(PageColorsPref::Dark))
    );
    // Following a dark theme: the pages are dark, so the toggle fixes them to original.
    dispatch(&mut state, Action::SetTheme(Theme::Dark), &ctx);
    dispatch(
        &mut state,
        Action::SetPageColors(PageColorsPref::FollowTheme),
        &ctx,
    );
    assert_eq!(
        toggle.run(&state),
        Some(Action::SetPageColors(PageColorsPref::Original))
    );
    assert_eq!(cycle.run(&state), Some(Action::SetTheme(Theme::System)));
    dispatch(&mut state, Action::SetTheme(Theme::System), &ctx);
    assert_eq!(cycle.run(&state), Some(Action::SetTheme(Theme::Light)));
}
