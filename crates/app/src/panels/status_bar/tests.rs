use super::*;
use crate::i18n::{Lang, lookup};

fn labels(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

/// The expected text in the current language for a template.
fn template(key: &str) -> &'static str {
    lookup(crate::i18n::current_lang(), key).expect("key exists")
}

#[test]
fn page_text_shows_current_and_count() {
    let expected = template("status.page")
        .replace("{page}", "3")
        .replace("{count}", "10");
    assert_eq!(page_text(Some(2), 10, &[]), expected);
    // Out of range current page is limited to the last one.
    let last = template("status.page")
        .replace("{page}", "10")
        .replace("{count}", "10");
    assert_eq!(page_text(Some(20), 10, &[]), last);
    // Unknown current page: the count alone.
    assert_eq!(
        page_text(None, 10, &[]),
        template("doc.pages").replace("{}", "10")
    );
}

#[test]
fn page_text_adds_a_label_that_differs_from_the_number() {
    let l = labels(&["i", "ii", "3", "4"]);
    assert!(page_text(Some(1), 4, &l).ends_with(" (ii)"));
    assert!(!page_text(Some(2), 4, &l).contains('('));
}

#[test]
fn zoom_button_shows_the_actual_percent() {
    assert_eq!(zoom_button_text(None, ZoomMode::Custom(1.5)), "150% ⏷");
    assert_eq!(zoom_button_text(Some(2.0), ZoomMode::Custom(2.0)), "200% ⏷");
    // A fit mode shows what it amounts to.
    assert_eq!(zoom_button_text(Some(1.374), ZoomMode::FitWidth), "137% ⏷");
    // Before its first layout, its name.
    let fit = lookup(crate::i18n::current_lang(), "cmd.view.fit_page").expect("key");
    assert_eq!(
        zoom_button_text(None, ZoomMode::FitPage),
        format!("{fit} ⏷")
    );
    assert_eq!(zoom_percent(Some(f32::NAN), ZoomMode::FitWidth), None);
}

#[test]
fn zoom_percent_matches_the_laid_out_scale_in_fit_modes() {
    use crate::views::pdf_view::PdfViewUiState;
    use refdesk_core::layout::PIXELS_PER_POINT_AT_100;
    use refdesk_core::{Size, ViewState};
    let sizes = vec![Size::new(595.0, 842.0); 5];
    for mode in [
        ZoomMode::FitWidth,
        ZoomMode::FitPage,
        ZoomMode::Custom(1.25),
    ] {
        let mut view = ViewState::new(std::path::PathBuf::from(test_path!("/a.pdf")));
        view.zoom = mode;
        let mut ui = PdfViewUiState::default();
        ui.sync(
            &view,
            &sizes,
            refdesk_core::DocKind::Pdf,
            0,
            Size::new(1000.0, 700.0),
        );
        ui.commit(&mut view);
        let scale = ui.layout().expect("layout").scale();
        let expected = (scale / PIXELS_PER_POINT_AT_100 * 100.0).round() as u32;
        assert_eq!(
            zoom_percent(ui.effective_zoom, mode),
            Some(expected),
            "{mode:?}"
        );
        assert_eq!(
            zoom_button_text(ui.effective_zoom, mode),
            format!("{expected}% ⏷")
        );
    }
}

#[test]
fn zoom_menu_lists_fit_modes_then_presets() {
    let menu = zoom_menu();
    assert_eq!(
        menu,
        vec![
            Some(ZoomChoice::FitWidth),
            Some(ZoomChoice::FitPage),
            None,
            Some(ZoomChoice::Percent(50)),
            Some(ZoomChoice::Percent(75)),
            Some(ZoomChoice::Percent(100)),
            Some(ZoomChoice::Percent(125)),
            Some(ZoomChoice::Percent(150)),
            Some(ZoomChoice::Percent(200)),
            Some(ZoomChoice::Percent(400)),
        ]
    );
    // Names and shortcuts come from the command table.
    let lang = crate::i18n::current_lang();
    assert_eq!(
        ZoomChoice::FitWidth.label(),
        lookup(lang, "cmd.view.fit_width").expect("key")
    );
    assert_eq!(
        ZoomChoice::FitPage.label(),
        lookup(lang, "cmd.view.fit_page").expect("key")
    );
    assert_eq!(ZoomChoice::Percent(75).label(), "75%");
    assert_eq!(
        ZoomChoice::Percent(100).shortcut(),
        commands::shortcut_text("view.zoom_reset")
    );
    assert!(ZoomChoice::Percent(100).shortcut().is_some());
    assert_eq!(ZoomChoice::Percent(50).shortcut(), None);
    assert_eq!(ZoomChoice::FitWidth.shortcut(), None);
}

#[test]
fn every_zoom_menu_entry_sets_its_zoom() {
    use crate::action::{OpenTarget, dispatch};
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    // Nothing to zoom on the start page.
    assert!(
        zoom_menu()
            .into_iter()
            .flatten()
            .all(|c| c.action(&state).is_none())
    );
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(test_path!("/a.pdf"))]),
        &ctx,
    );
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    let set = |zoom| Some(Action::SetZoom { tab, zoom });
    assert_eq!(ZoomChoice::FitWidth.action(&state), set(ZoomMode::FitWidth));
    assert_eq!(ZoomChoice::FitPage.action(&state), set(ZoomMode::FitPage));
    for p in ZOOM_PRESETS {
        assert_eq!(
            ZoomChoice::Percent(*p).action(&state),
            set(ZoomMode::Custom(*p as f32 / 100.0)),
            "{p}%"
        );
    }
}

#[test]
fn the_current_mode_and_zoom_are_marked() {
    let marked = |effective, mode| -> Vec<ZoomChoice> {
        zoom_menu()
            .into_iter()
            .flatten()
            .filter(|c| c.is_current(effective, mode))
            .collect()
    };
    assert_eq!(
        marked(Some(1.37), ZoomMode::FitWidth),
        vec![ZoomChoice::FitWidth]
    );
    assert_eq!(
        marked(Some(1.0), ZoomMode::FitPage),
        vec![ZoomChoice::FitPage, ZoomChoice::Percent(100)]
    );
    assert_eq!(
        marked(Some(1.5), ZoomMode::Custom(1.5)),
        vec![ZoomChoice::Percent(150)]
    );
    assert_eq!(
        marked(None, ZoomMode::Custom(0.75)),
        vec![ZoomChoice::Percent(75)]
    );
    assert!(marked(Some(1.1), ZoomMode::Custom(1.1)).is_empty());
}

#[test]
fn preload_text_shows_done_and_total() {
    let expected = template("status.preloading")
        .replace("{done}", "123")
        .replace("{total}", "660");
    assert_eq!(
        preload_text(Progress {
            done: 123,
            total: 660
        }),
        expected
    );
}

#[test]
fn the_zoom_buttons_and_menu_draw_without_a_window() {
    use crate::action::{OpenTarget, dispatch};
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(test_path!("/a.pdf"))]),
        &ctx,
    );
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    for _ in 0..2 {
        let mut queue = Vec::new();
        ctx.run_ui(egui::RawInput::default(), |ui| {
            zoom_controls(ui, &state, tab, &mut queue);
        })
        .drop_without_applying_deltas();
        assert!(queue.is_empty(), "nothing was clicked");
    }
}

#[test]
fn status_text_only_for_states_other_than_ready() {
    assert_eq!(status_text(&DocStatus::Ready), None);
    assert!(status_text(&DocStatus::Loading).is_some());
    let failed = status_text(&DocStatus::Failed("broken xref".into())).expect("text");
    assert!(failed.contains("broken xref"));
}

#[test]
fn page_input_is_one_based_and_limited_to_the_document() {
    assert_eq!(parse_page_input("1", 10, &[]), Some(0));
    assert_eq!(parse_page_input(" 7 ", 10, &[]), Some(6));
    assert_eq!(parse_page_input("99", 10, &[]), Some(9));
    assert_eq!(parse_page_input("0", 10, &[]), Some(0));
    assert_eq!(parse_page_input("-4", 10, &[]), Some(0));
    assert_eq!(parse_page_input("", 10, &[]), None);
    assert_eq!(parse_page_input("abc", 10, &[]), None);
    assert_eq!(parse_page_input("3", 0, &[]), None);
}

#[test]
fn page_input_accepts_page_labels() {
    let l = labels(&["i", "ii", "A-1"]);
    assert_eq!(parse_page_input("A-1", 3, &l), Some(2));
    assert_eq!(parse_page_input("ii", 3, &l), Some(1));
    assert_eq!(parse_page_input("B-1", 3, &l), None);
}

#[test]
fn all_status_texts_exist_in_both_languages() {
    for key in [
        "status.page",
        "doc.pages",
        "status.goto",
        "cmd.view.goto_page",
        "doc.password_submit",
        "doc.password_wrong",
        "status.preloading",
        "status.zoom_choose",
        "status.zoom_hint",
    ] {
        for lang in [Lang::Ko, Lang::En] {
            assert!(lookup(lang, key).is_some(), "{key} {lang:?}");
        }
    }
}
