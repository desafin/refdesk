use super::*;

#[test]
fn the_theme_menu_lists_three_themes_and_checks_the_current_one() {
    let rows = theme_menu(Theme::Light);
    let values: Vec<Theme> = rows.iter().map(|r| r.value).collect();
    assert_eq!(values, vec![Theme::System, Theme::Light, Theme::Dark]);
    let checked: Vec<Theme> = rows.iter().filter(|r| r.checked).map(|r| r.value).collect();
    assert_eq!(checked, vec![Theme::Light]);
}

#[test]
fn the_page_colours_menu_lists_three_values_and_checks_the_current_one() {
    let rows = page_colors_menu(PageColorsPref::FollowTheme);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].value, PageColorsPref::Original);
    let checked: Vec<_> = rows.iter().filter(|r| r.checked).map(|r| r.value).collect();
    assert_eq!(checked, vec![PageColorsPref::FollowTheme]);
}

#[test]
fn row_texts_mark_only_the_current_row() {
    assert_eq!(row_text("Dark", true), "✓ Dark");
    assert_eq!(row_text("Dark", false), "\u{2003} Dark");
}

#[test]
fn cycling_visits_every_theme_and_comes_back() {
    let mut t = Theme::System;
    let mut seen = Vec::new();
    for _ in 0..3 {
        t = cycle_theme(t);
        seen.push(t);
    }
    assert_eq!(seen, vec![Theme::Light, Theme::Dark, Theme::System]);
}

#[test]
fn every_name_has_both_languages() {
    use crate::i18n::{Lang, lookup};
    let keys = THEMES
        .iter()
        .map(|t| theme_name_key(*t))
        .chain(PageColorsPref::ALL.iter().map(|p| page_colors_name_key(*p)))
        .chain([
            "menu.theme",
            "menu.page_colors",
            "status.theme",
            "status.page_colors",
        ]);
    for key in keys {
        for lang in [Lang::Ko, Lang::En] {
            assert!(lookup(lang, key).is_some(), "{key} {lang:?}");
        }
    }
    assert_eq!(
        lookup(Lang::En, "page_colors.follow_theme"),
        Some("Follow Theme")
    );
}

#[test]
fn the_effective_page_colours_follow_the_interface() {
    // Three settings by a light and a dark interface, through egui's theme.
    for (pref, theme, want) in [
        (
            PageColorsPref::Original,
            egui::Theme::Light,
            PageColors::Original,
        ),
        (
            PageColorsPref::Original,
            egui::Theme::Dark,
            PageColors::Original,
        ),
        (PageColorsPref::Dark, egui::Theme::Light, PageColors::Dark),
        (PageColorsPref::Dark, egui::Theme::Dark, PageColors::Dark),
        (
            PageColorsPref::FollowTheme,
            egui::Theme::Light,
            PageColors::Original,
        ),
        (
            PageColorsPref::FollowTheme,
            egui::Theme::Dark,
            PageColors::Dark,
        ),
    ] {
        let ctx = egui::Context::default();
        ctx.set_theme(theme);
        let mut state = AppState::new();
        state.prefs.page_colors = Some(pref);
        sync_page_colors(&mut state, &ctx);
        assert_eq!(state.textures.page_colors(), want, "{pref:?} {theme:?}");
    }
}

#[test]
fn the_backdrop_and_empty_pages_are_dark_on_dark_pages() {
    assert_eq!(blank_page(PageColors::Original), Color32::WHITE);
    assert_eq!(blank_page(PageColors::Dark), Color32::from_gray(0x1e));
    for ui_dark in [false, true] {
        let gap = page_backdrop(PageColors::Dark, ui_dark);
        assert!(gap.r() < 80, "{gap:?}");
    }
    assert_eq!(
        page_backdrop(PageColors::Original, false),
        Color32::from_gray(140)
    );
    assert_eq!(
        page_backdrop(PageColors::Original, true),
        Color32::from_gray(52)
    );
}

// Contrast of highlights. A highlight is a translucent colour over the page; it shows as
// long as the tinted background differs enough from the plain one. The WCAG contrast ratio
// of the two is measured; a highlight is "lost" on dark pages when it falls below both
// 1.5 and what it reaches on a white page.

fn linear(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(rgb: [f64; 3]) -> f64 {
    let l = |v: f64| linear(v.round().clamp(0.0, 255.0) as u8);
    0.2126 * l(rgb[0]) + 0.7152 * l(rgb[1]) + 0.0722 * l(rgb[2])
}

/// Contrast between `tint` painted over a page of grey `page` and the page itself.
fn contrast_on(tint: Color32, page: u8) -> f64 {
    let [r, g, b, a] = tint.to_srgba_unmultiplied();
    let a = f64::from(a) / 255.0;
    let over = |c: u8| f64::from(c) * a + f64::from(page) * (1.0 - a);
    let lt = luminance([over(r), over(g), over(b)]);
    let lp = luminance([f64::from(page); 3]);
    (lt.max(lp) + 0.05) / (lt.min(lp) + 0.05)
}

fn lost_on_dark_pages(tint: Color32) -> bool {
    let dark = contrast_on(tint, DARK_BACKGROUND);
    dark < 1.5 && dark < contrast_on(tint, 255)
}

fn ui_visuals() -> [egui::Visuals; 2] {
    [egui::Visuals::light(), egui::Visuals::dark()]
}

#[test]
fn the_selection_needs_its_own_colour_on_dark_pages_and_has_it() {
    let dark_theme_selection = egui::Visuals::dark().selection.bg_fill;
    // The theme's tint, as used on white pages, is lost on dark ones ...
    assert!(lost_on_dark_pages(selection_tint(
        dark_theme_selection,
        PageColors::Original
    )));
    // ... the dark-page tint is not, under either theme.
    for v in ui_visuals() {
        let tint = selection_tint(v.selection.bg_fill, PageColors::Dark);
        assert!(!lost_on_dark_pages(tint), "{tint:?}");
        assert!(contrast_on(tint, DARK_BACKGROUND) >= 1.5);
    }
}

#[test]
fn the_other_highlights_still_show_on_dark_pages() {
    let (all, current, _) = crate::panels::search::highlight_colors();
    let (g_all, g_current, _) = crate::panels::search::global_highlight_colors();
    let mut tints = vec![all, current, g_all, g_current];
    // The link under the pointer (alpha 48 of the theme's link colour) and the band where a
    // jump lands (at its strongest).
    for v in ui_visuals() {
        let l = v.hyperlink_color;
        tints.push(Color32::from_rgba_unmultiplied(l.r(), l.g(), l.b(), 48));
    }
    tints.push(Color32::from_rgba_unmultiplied(255, 200, 40, 110));
    for tint in tints {
        assert!(!lost_on_dark_pages(tint), "{tint:?}");
    }
}
