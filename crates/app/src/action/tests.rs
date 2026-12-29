use super::*;
use crate::state::MAX_CLOSED_TABS;
use refdesk_core::ViewState;
use std::path::Path;

fn open(state: &mut AppState, ctx: &egui::Context, path: &str) {
    dispatch(
        state,
        Action::OpenFiles(vec![OpenTarget {
            path: PathBuf::from(path),
            page: None,
        }]),
        ctx,
    );
}

fn active(state: &AppState) -> Option<TabId> {
    state.main_window().dock.focused_tab()
}

#[test]
fn open_files_creates_a_document_and_a_focused_tab() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));

    assert_eq!(state.docs.len(), 1);
    // The start page made room for the document.
    assert_eq!(state.tabs.len(), 1);
    let tab = active(&state).expect("a tab is active");
    assert_eq!(state.focus, Some(tab));
    let pdf = state.tabs.pdf(tab).expect("a pdf tab");
    let doc = state.docs.get(pdf.doc).expect("the document exists");
    assert_eq!(doc.path(), Path::new(test_path!("/a.pdf")));
}

#[test]
fn opening_several_files_focuses_the_last() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(
        &mut state,
        Action::OpenFiles(vec![
            OpenTarget::parse(test_path!("/a.pdf")),
            OpenTarget::parse(test_path!("/b.pdf#page=3")),
        ]),
        &ctx,
    );
    assert_eq!(state.main_window().dock.tabs().len(), 2);
    let last = *state.main_window().dock.tabs().last().expect("two tabs");
    assert_eq!(state.focus, Some(last));
    let pdf = state.tabs.pdf(last).expect("a pdf tab");
    assert_eq!(pdf.view.anchor.page, 2);
    assert_eq!(pdf.view.history.current().loc.page, 2);
}

#[test]
fn opening_a_missing_file_still_creates_a_tab() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/does/not/exist.pdf"));
    assert_eq!(state.docs.len(), 1);
    assert!(state.focused_pdf().is_some());
}

#[test]
fn opening_the_same_path_twice_focuses_the_existing_tab() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    open(&mut state, &ctx, test_path!("/b.pdf"));
    let first = state.main_window().dock.tabs()[0];
    assert_ne!(state.focus, Some(first));

    open(&mut state, &ctx, test_path!("/a.pdf"));
    assert_eq!(state.docs.len(), 2);
    assert_eq!(state.main_window().dock.tabs().len(), 2);
    assert_eq!(state.focus, Some(first));
    assert_eq!(active(&state), Some(first));
}

#[test]
fn differently_spelled_paths_of_one_file_are_one_document() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let cwd = std::env::current_dir().expect("cwd");
    let absolute = cwd.join("refdesk-test-missing.pdf");

    open(&mut state, &ctx, "./refdesk-test-missing.pdf");
    open(&mut state, &ctx, absolute.to_str().expect("utf-8 cwd"));
    open(&mut state, &ctx, "sub/../refdesk-test-missing.pdf");

    assert_eq!(state.docs.len(), 1);
    assert_eq!(state.main_window().dock.tabs().len(), 1);
}

#[test]
fn reopening_with_a_page_jumps_the_existing_tab() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(test_path!("/a.pdf#page=5"))]),
        &ctx,
    );
    assert_eq!(state.main_window().dock.tabs().len(), 1);
    let (_, pdf) = state.focused_pdf().expect("pdf tab");
    assert_eq!(pdf.view.anchor.page, 4);
    assert!(pdf.view.history.can_back());
}

#[test]
fn duplicate_tab_makes_a_second_tab_on_the_same_document() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    dispatch(
        &mut state,
        Action::SetZoom {
            tab,
            zoom: ZoomMode::Custom(2.0),
        },
        &ctx,
    );
    dispatch(&mut state, Action::DuplicateTab(tab), &ctx);

    assert_eq!(state.docs.len(), 1);
    assert_eq!(state.main_window().dock.tabs().len(), 2);
    let (copy, copy_tab) = state.focused_pdf().expect("the copy is focused");
    assert_ne!(copy, tab);
    let original = state.tabs.pdf(tab).expect("original");
    assert_eq!(copy_tab.doc, original.doc);
    assert_eq!(copy_tab.view, original.view);
    assert_eq!(copy_tab.view.zoom, ZoomMode::Custom(2.0));
    // The copy sits next to its source.
    assert_eq!(state.main_window().dock.tabs(), vec![tab, copy]);
}

#[test]
fn duplicating_the_start_page_does_nothing() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let start = state.main_window().dock.tabs()[0];
    dispatch(&mut state, Action::DuplicateTab(start), &ctx);
    assert_eq!(state.main_window().dock.tabs().len(), 1);
}

#[test]
fn closing_the_last_tab_of_a_document_drops_the_document() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    dispatch(&mut state, Action::DuplicateTab(tab), &ctx);
    assert_eq!(state.docs.len(), 1);

    // One tab left on the document: it stays.
    dispatch(&mut state, Action::CloseTab(tab), &ctx);
    assert_eq!(state.docs.len(), 1);
    let (rest, _) = state.focused_pdf().expect("the copy remains");

    // The last one goes: the document goes too.
    dispatch(&mut state, Action::CloseTab(rest), &ctx);
    assert_eq!(state.docs.len(), 0);
    assert!(state.docs.find(Path::new(test_path!("/a.pdf"))).is_none());
}

#[test]
fn closing_the_active_tab_activates_a_neighbor() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    for name in ["a", "b", "c"] {
        open(&mut state, &ctx, &format!(test_path!("/{}.pdf"), name));
    }
    let tabs = state.main_window().dock.tabs();
    dispatch(&mut state, Action::FocusTab(tabs[1]), &ctx);

    dispatch(&mut state, Action::CloseTab(tabs[1]), &ctx);
    assert_eq!(active(&state), Some(tabs[2]));
    assert_eq!(state.focus, Some(tabs[2]));

    dispatch(&mut state, Action::CloseTab(tabs[2]), &ctx);
    assert_eq!(active(&state), Some(tabs[0]));
    assert_eq!(state.focus, Some(tabs[0]));
}

#[test]
fn closing_an_inactive_tab_keeps_the_active_one() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    open(&mut state, &ctx, test_path!("/b.pdf"));
    let tabs = state.main_window().dock.tabs();
    dispatch(&mut state, Action::CloseTab(tabs[0]), &ctx);
    assert_eq!(active(&state), Some(tabs[1]));
    assert_eq!(state.docs.len(), 1);
}

#[test]
fn closing_the_last_tab_shows_the_start_page() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    dispatch(&mut state, Action::CloseTab(tab), &ctx);

    assert_eq!(state.main_window().dock.tabs().len(), 1);
    let shown = active(&state).expect("a tab is active");
    assert!(matches!(state.tabs.get(shown), Some(Tab::Start)));
    assert_eq!(state.focus, Some(shown));
    assert_eq!(state.tabs.len(), 1);
    assert_eq!(state.docs.len(), 0);

    // Closing the start page itself changes nothing.
    dispatch(&mut state, Action::CloseTab(shown), &ctx);
    assert_eq!(active(&state), Some(shown));
    assert_eq!(state.tabs.len(), 1);
}

#[test]
fn next_and_prev_tab_wrap_around() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    for name in ["a", "b", "c"] {
        open(&mut state, &ctx, &format!(test_path!("/{}.pdf"), name));
    }
    let tabs = state.main_window().dock.tabs();
    assert_eq!(active(&state), Some(tabs[2]));

    dispatch(&mut state, Action::NextTab, &ctx);
    assert_eq!(active(&state), Some(tabs[0]));
    assert_eq!(state.focus, Some(tabs[0]));
    dispatch(&mut state, Action::PrevTab, &ctx);
    assert_eq!(active(&state), Some(tabs[2]));
    dispatch(&mut state, Action::PrevTab, &ctx);
    assert_eq!(active(&state), Some(tabs[1]));
}

#[test]
fn set_zoom_changes_only_pdf_tabs() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let start = state.main_window().dock.tabs()[0];
    dispatch(
        &mut state,
        Action::SetZoom {
            tab: start,
            zoom: ZoomMode::FitPage,
        },
        &ctx,
    );
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    dispatch(
        &mut state,
        Action::SetZoom {
            tab,
            zoom: ZoomMode::FitPage,
        },
        &ctx,
    );
    assert_eq!(
        state.tabs.pdf(tab).expect("tab").view.zoom,
        ZoomMode::FitPage
    );
}

#[test]
fn go_to_page_moves_to_the_top_of_the_page_and_records_history() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    dispatch(&mut state, Action::ShowGoToPage(tab), &ctx);
    assert!(state.tabs.pdf(tab).expect("tab").ui.goto.is_some());

    dispatch(&mut state, Action::GoToPage { tab, page: 6 }, &ctx);
    let pdf = state.tabs.pdf(tab).expect("tab");
    assert_eq!(pdf.view.anchor, Location::new(6, 0.0, 0.0));
    assert!(pdf.view.history.can_back());
    assert!(pdf.ui.goto.is_none(), "the field closes");
}

#[test]
fn go_to_page_is_limited_to_the_document() {
    use refdesk_core::testutil::PdfBuilder;
    let pdf = PdfBuilder::new()
        .page(200.0, 200.0, |_| {})
        .page(200.0, 200.0, |_| {})
        .write_temp("goto-limit");
    let ctx = egui::Context::default();
    let repaints = crate::views::test_support::watch_repaints(&ctx);
    let mut state = AppState::new();
    open(
        &mut state,
        &ctx,
        pdf.path().to_str().expect("utf-8 temp path"),
    );
    let (tab, p) = state.focused_pdf().expect("pdf tab");
    let doc = state.docs.get(p.doc).expect("doc").clone();
    repaints.wait_until("the document info", || doc.info().is_some());
    dispatch(&mut state, Action::GoToPage { tab, page: 99 }, &ctx);
    assert_eq!(state.tabs.pdf(tab).expect("tab").view.anchor.page, 1);
}

#[test]
fn duplicated_tabs_start_with_a_fresh_view_state() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    dispatch(&mut state, Action::ShowGoToPage(tab), &ctx);
    dispatch(&mut state, Action::DuplicateTab(tab), &ctx);
    let (_, copy) = state.focused_pdf().expect("copy");
    assert!(copy.ui.goto.is_none());
}

#[test]
fn file_dialog_action_only_sets_a_request_flag() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(&mut state, Action::OpenFileDialog, &ctx);
    assert!(state.file_dialog_requested);
}

#[test]
fn start_diff_opens_both_documents_in_one_comparison_tab() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(
        &mut state,
        Action::StartDiff {
            left: PathBuf::from(test_path!("/old.pdf")),
            right: PathBuf::from(test_path!("/new.pdf")),
        },
        &ctx,
    );
    assert_eq!(state.docs.len(), 2);
    let tabs = state.main_window().dock.tabs();
    assert_eq!(tabs.len(), 1);
    let diff = state.tabs.diff(tabs[0]).expect("a comparison tab");
    let path_of = |doc: DocId| state.docs.get(doc).expect("document").path().to_path_buf();
    assert_eq!(
        path_of(diff.left.doc),
        PathBuf::from(test_path!("/old.pdf"))
    );
    assert_eq!(
        path_of(diff.right.doc),
        PathBuf::from(test_path!("/new.pdf"))
    );
    assert_eq!(state.focus, Some(tabs[0]));
}

#[test]
fn closing_a_comparison_tab_drops_documents_no_other_tab_shows() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    for _ in 0..2 {
        dispatch(
            &mut state,
            Action::StartDiff {
                left: PathBuf::from(test_path!("/same.pdf")),
                right: PathBuf::from(test_path!("/same.pdf")),
            },
            &ctx,
        );
    }
    assert_eq!(state.docs.len(), 1, "one file, opened once");
    let tabs = state.main_window().dock.tabs();
    dispatch(&mut state, Action::CloseTab(tabs[0]), &ctx);
    assert_eq!(state.docs.len(), 1, "the other comparison still shows it");
    dispatch(&mut state, Action::CloseTab(tabs[1]), &ctx);
    assert_eq!(state.docs.len(), 0);
    assert!(
        state.closed_tabs.is_empty(),
        "comparisons are not reopened as pdf tabs"
    );
}

#[test]
fn zooming_a_comparison_tab_zooms_both_sides_while_synchronized() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(
        &mut state,
        Action::StartDiff {
            left: PathBuf::from(test_path!("/old.pdf")),
            right: PathBuf::from(test_path!("/new.pdf")),
        },
        &ctx,
    );
    let tab = state.focus.expect("comparison");
    let zoom = ZoomMode::Custom(1.5);
    dispatch(&mut state, Action::SetZoom { tab, zoom }, &ctx);
    let diff = state.tabs.diff(tab).expect("comparison");
    assert_eq!((diff.left.view.zoom, diff.right.view.zoom), (zoom, zoom));
    if let Some(Tab::Diff(diff)) = state.tabs.get_mut(tab) {
        diff.sync_scroll = false;
        diff.active = refdesk_core::Side::Right;
    }
    dispatch(
        &mut state,
        Action::SetZoom {
            tab,
            zoom: ZoomMode::FitPage,
        },
        &ctx,
    );
    let diff = state.tabs.diff(tab).expect("comparison");
    assert_eq!(
        (diff.left.view.zoom, diff.right.view.zoom),
        (zoom, ZoomMode::FitPage)
    );
}

#[test]
fn dispatch_queued_runs_actions_in_order_and_empties_the_queue() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    state
        .actions
        .push(Action::OpenFiles(vec![OpenTarget::parse(test_path!(
            "/a.pdf"
        ))]));
    state.actions.push(Action::OpenFileDialog);
    dispatch_queued(&mut state, &ctx);
    assert!(state.actions.is_empty());
    assert_eq!(state.docs.len(), 1);
    assert!(state.file_dialog_requested);
}

// --- panes (WP-20) -----------------------------------------------------------------------

fn split(state: &mut AppState, ctx: &egui::Context, tab: TabId, dir: SplitDir) -> TabId {
    dispatch(state, Action::SplitTab { tab, dir }, ctx);
    state.focus.expect("the new view is focused")
}

fn panes(state: &AppState) -> Vec<Vec<TabId>> {
    state
        .main_window()
        .dock
        .pane_rects()
        .into_iter()
        .map(|(_, tabs)| tabs)
        .collect()
}

#[test]
fn opening_a_file_adds_its_tab_to_the_focused_pane() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (a, _) = state.focused_pdf().expect("pdf tab");
    let a2 = split(&mut state, &ctx, a, SplitDir::Right);
    open(&mut state, &ctx, test_path!("/b.pdf"));
    let (b, _) = state.focused_pdf().expect("pdf tab");
    assert_eq!(panes(&state), vec![vec![a], vec![a2, b]]);

    dispatch(&mut state, Action::FocusTab(a), &ctx);
    open(&mut state, &ctx, test_path!("/c.pdf"));
    let (c, _) = state.focused_pdf().expect("pdf tab");
    assert_eq!(panes(&state), vec![vec![a, c], vec![a2, b]]);
    assert_eq!(state.main_window().dock.focused_tab(), Some(c));
}

#[test]
fn splitting_shows_two_independent_views_of_one_document() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (a, _) = state.focused_pdf().expect("pdf tab");
    let b = split(&mut state, &ctx, a, SplitDir::Down);

    assert_ne!(a, b);
    assert_eq!(state.docs.len(), 1);
    assert_eq!(state.main_window().dock.pane_count(), 2);
    assert_eq!(state.main_window().dock.focused_tab(), Some(b));
    let doc_of = |t: TabId| state.tabs.pdf(t).expect("pdf").doc;
    assert_eq!(doc_of(a), doc_of(b));

    // Moving one view leaves the other where it was.
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(b) {
        pdf.view.anchor = Location::new(7, 10.0, 300.0);
    }
    dispatch(
        &mut state,
        Action::SetZoom {
            tab: b,
            zoom: ZoomMode::Custom(2.0),
        },
        &ctx,
    );
    let va = &state.tabs.pdf(a).expect("a").view;
    let vb = &state.tabs.pdf(b).expect("b").view;
    assert_eq!(va.anchor, Location::new(0, 0.0, 0.0));
    assert_eq!(va.zoom, ZoomMode::FitWidth);
    assert_eq!(vb.anchor.page, 7);
    assert_ne!(va, vb);
}

#[test]
fn the_start_page_cannot_be_split() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let start = state.main_window().dock.tabs()[0];
    dispatch(
        &mut state,
        Action::SplitTab {
            tab: start,
            dir: SplitDir::Right,
        },
        &ctx,
    );
    assert_eq!(state.main_window().dock.pane_count(), 1);
    assert_eq!(state.tabs.len(), 1);
}

#[test]
fn closing_a_tab_focuses_its_neighbor_in_the_same_pane() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    for name in ["a", "b", "c"] {
        open(&mut state, &ctx, &format!(test_path!("/{}.pdf"), name));
    }
    let tabs = state.main_window().dock.tabs();
    let other = split(&mut state, &ctx, tabs[0], SplitDir::Right);
    dispatch(&mut state, Action::FocusTab(tabs[1]), &ctx);

    dispatch(&mut state, Action::CloseTab(tabs[1]), &ctx);
    assert_eq!(state.focus, Some(tabs[2]));
    assert_eq!(panes(&state), vec![vec![tabs[0], tabs[2]], vec![other]]);
}

#[test]
fn closing_the_last_tab_of_a_pane_removes_the_pane_and_focuses_another() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    open(&mut state, &ctx, test_path!("/b.pdf"));
    let (b, _) = state.focused_pdf().expect("pdf tab");
    let b2 = split(&mut state, &ctx, b, SplitDir::Right);

    dispatch(&mut state, Action::CloseTab(b2), &ctx);
    assert_eq!(state.main_window().dock.pane_count(), 1);
    assert_eq!(state.focus, Some(b));
    assert_eq!(state.main_window().dock.focused_tab(), Some(b));
}

#[test]
fn closing_a_tab_in_another_pane_keeps_the_focus() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (a, _) = state.focused_pdf().expect("pdf tab");
    let a2 = split(&mut state, &ctx, a, SplitDir::Right);
    dispatch(&mut state, Action::CloseTab(a), &ctx);
    assert_eq!(state.focus, Some(a2));
    assert_eq!(state.main_window().dock.pane_count(), 1);
}

#[test]
fn closing_every_tab_of_a_split_window_shows_the_start_page() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (a, _) = state.focused_pdf().expect("pdf tab");
    let a2 = split(&mut state, &ctx, a, SplitDir::Down);
    dispatch(&mut state, Action::CloseTab(a), &ctx);
    dispatch(&mut state, Action::CloseTab(a2), &ctx);
    let tabs = state.main_window().dock.tabs();
    assert_eq!(tabs.len(), 1);
    assert!(matches!(state.tabs.get(tabs[0]), Some(Tab::Start)));
    assert_eq!(state.focus, Some(tabs[0]));
    assert_eq!(state.docs.len(), 0);
}

#[test]
fn reopening_a_closed_tab_restores_its_place() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (a, _) = state.focused_pdf().expect("pdf tab");
    dispatch(&mut state, Action::GoToPage { tab: a, page: 12 }, &ctx);
    dispatch(
        &mut state,
        Action::SetZoom {
            tab: a,
            zoom: ZoomMode::Custom(1.5),
        },
        &ctx,
    );
    let before = state.tabs.pdf(a).expect("a").view.clone();

    dispatch(&mut state, Action::CloseTab(a), &ctx);
    // The closed tab does not keep the document open.
    assert_eq!(state.docs.len(), 0);
    assert_eq!(state.closed_tabs.len(), 1);

    dispatch(&mut state, Action::ReopenClosedTab, &ctx);
    let (back, pdf) = state.focused_pdf().expect("reopened");
    assert_ne!(back, a);
    assert_eq!(pdf.view, before);
    assert!(pdf.view.history.can_back(), "the history came back too");
    assert_eq!(state.docs.len(), 1);
    assert!(state.closed_tabs.is_empty());
    // The reopened tab replaced the start page.
    assert_eq!(state.main_window().dock.tabs(), vec![back]);

    // Nothing left to reopen: nothing happens.
    dispatch(&mut state, Action::ReopenClosedTab, &ctx);
    assert_eq!(state.tabs.len(), 1);
}

#[test]
fn reopening_a_view_of_a_still_open_document_adds_a_view() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (a, _) = state.focused_pdf().expect("pdf tab");
    dispatch(&mut state, Action::DuplicateTab(a), &ctx);
    let (copy, _) = state.focused_pdf().expect("copy");
    dispatch(&mut state, Action::GoToPage { tab: copy, page: 3 }, &ctx);
    dispatch(&mut state, Action::CloseTab(copy), &ctx);
    assert_eq!(state.docs.len(), 1);

    dispatch(&mut state, Action::ReopenClosedTab, &ctx);
    let (back, pdf) = state.focused_pdf().expect("reopened");
    assert_eq!(pdf.view.anchor.page, 3);
    assert_eq!(pdf.doc, state.tabs.pdf(a).expect("a").doc);
    assert_eq!(state.main_window().dock.tabs(), vec![a, back]);
}

#[test]
fn the_start_page_is_not_remembered_and_only_twenty_tabs_are() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    for i in 0..25 {
        open(&mut state, &ctx, &format!(test_path!("/{}.pdf"), i));
        let (tab, _) = state.focused_pdf().expect("pdf tab");
        dispatch(&mut state, Action::CloseTab(tab), &ctx);
    }
    assert_eq!(state.closed_tabs.len(), MAX_CLOSED_TABS);
    assert_eq!(
        state.closed_tabs.first().map(|c| c.path.clone()),
        Some(PathBuf::from(test_path!("/5.pdf")))
    );
    assert_eq!(
        state.closed_tabs.last().map(|c| c.path.clone()),
        Some(PathBuf::from(test_path!("/24.pdf")))
    );
}

#[test]
fn close_other_tabs_only_touches_the_pane() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    for name in ["a", "b", "c"] {
        open(&mut state, &ctx, &format!(test_path!("/{}.pdf"), name));
    }
    let tabs = state.main_window().dock.tabs();
    let other = split(&mut state, &ctx, tabs[2], SplitDir::Right);
    dispatch(&mut state, Action::CloseOtherTabs(tabs[1]), &ctx);
    assert_eq!(panes(&state), vec![vec![tabs[1]], vec![other]]);
    assert_eq!(state.focus, Some(tabs[1]));
    assert_eq!(state.closed_tabs.len(), 2);
    // `c` is still shown by the split view.
    assert_eq!(state.docs.len(), 2);
}

#[test]
fn next_tab_and_focus_next_pane_stay_inside_their_scope() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    open(&mut state, &ctx, test_path!("/b.pdf"));
    let tabs = state.main_window().dock.tabs();
    let right = split(&mut state, &ctx, tabs[1], SplitDir::Right);

    // The new pane has one tab: next tab stays on it.
    dispatch(&mut state, Action::NextTab, &ctx);
    assert_eq!(state.focus, Some(right));

    dispatch(&mut state, Action::FocusNextPane, &ctx);
    assert_eq!(state.focus, Some(tabs[1]));
    dispatch(&mut state, Action::NextTab, &ctx);
    assert_eq!(state.focus, Some(tabs[0]));
    dispatch(&mut state, Action::PrevTab, &ctx);
    assert_eq!(state.focus, Some(tabs[1]));
    dispatch(&mut state, Action::FocusNextPane, &ctx);
    assert_eq!(state.focus, Some(right));
    assert_eq!(state.main_window().dock.focused_tab(), Some(right));
}

#[test]
fn reopening_an_open_document_focuses_its_tab_in_another_pane() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (a, _) = state.focused_pdf().expect("pdf tab");
    open(&mut state, &ctx, test_path!("/b.pdf"));
    let (b, _) = state.focused_pdf().expect("pdf tab");
    split(&mut state, &ctx, b, SplitDir::Right);
    open(&mut state, &ctx, test_path!("/a.pdf"));
    assert_eq!(state.focus, Some(a));
    assert_eq!(state.main_window().dock.focused_tab(), Some(a));
    assert_eq!(state.tabs.len(), 3);
}

fn at(page: u32, x: f32, y: f32) -> Location {
    Location::new(page, x, y)
}

fn view(state: &AppState, tab: TabId) -> &ViewState {
    &state.tabs.pdf(tab).expect("pdf tab").view
}

#[test]
fn navigate_here_moves_the_view_and_back_returns_to_the_exact_spot() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    // The reader has scrolled into the middle of page 2.
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) {
        pdf.view.anchor = at(1, 12.0, 250.0);
    }
    let to = at(5, 0.0, 120.0);
    dispatch(
        &mut state,
        Action::Navigate {
            tab,
            to,
            how: OpenHow::Here,
        },
        &ctx,
    );
    assert_eq!(view(&state, tab).anchor, to);
    assert!(view(&state, tab).history.can_back());
    assert_eq!(view(&state, tab).history.len(), 2);

    // Going back leads to where the reader was, including the position inside the page.
    let current = Place {
        doc: PathBuf::from(test_path!("/a.pdf")),
        loc: to,
    };
    let mut history = view(&state, tab).history.clone();
    let back = history
        .back(current)
        .expect("there is a place to go back to");
    assert_eq!(back.loc, at(1, 12.0, 250.0));
    let forward = history.forward(back).expect("and forward again");
    assert_eq!(forward.loc, to);
}

#[test]
fn back_and_forward_return_to_the_place_that_was_left_without_new_entries() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    let start = at(1, 12.0, 250.0);
    let to = at(5, 0.0, 120.0);
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) {
        pdf.view.anchor = start;
    }
    dispatch(
        &mut state,
        Action::Navigate {
            tab,
            to,
            how: OpenHow::Here,
        },
        &ctx,
    );
    // The reader scrolls a little before going back: that place is the one to return to.
    let read_on = at(5, 0.0, 400.0);
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) {
        pdf.view.anchor = read_on;
    }
    dispatch(&mut state, Action::Back(tab), &ctx);
    assert_eq!(view(&state, tab).anchor, start);
    assert!(!view(&state, tab).history.can_back());
    assert!(view(&state, tab).history.can_forward());
    dispatch(&mut state, Action::Forward(tab), &ctx);
    assert_eq!(view(&state, tab).anchor, read_on);
    assert_eq!(view(&state, tab).history.len(), 2);
}

#[test]
fn back_and_forward_with_nowhere_to_go_change_nothing() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    let before = view(&state, tab).clone();
    dispatch(&mut state, Action::Back(tab), &ctx);
    dispatch(&mut state, Action::Forward(tab), &ctx);
    assert_eq!(view(&state, tab), &before);
    let Some(Tab::Pdf(pdf)) = state.tabs.get(tab) else {
        panic!("pdf tab");
    };
    assert!(pdf.ui.links.arrival.is_none(), "no move, no mark");
    // A tab that is not a PDF view: no panic.
    dispatch(&mut state, Action::Back(TabId::for_test(999)), &ctx);
    dispatch(&mut state, Action::Forward(TabId::for_test(999)), &ctx);
}

#[test]
fn jumps_back_and_forward_mark_the_place_they_arrive_at() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    let arrival = |state: &AppState| match state.tabs.get(tab) {
        Some(Tab::Pdf(pdf)) => pdf.ui.links.arrival,
        _ => None,
    };
    let to = at(5, 0.0, 120.0);
    dispatch(
        &mut state,
        Action::Navigate {
            tab,
            to,
            how: OpenHow::Here,
        },
        &ctx,
    );
    assert_eq!(arrival(&state), Some(crate::views::links::Arrival::new(to)));
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) {
        pdf.ui.links.arrival = None;
    }
    dispatch(&mut state, Action::Back(tab), &ctx);
    let start = view(&state, tab).anchor;
    assert_eq!(
        arrival(&state),
        Some(crate::views::links::Arrival::new(start))
    );
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) {
        pdf.ui.links.arrival = None;
    }
    dispatch(&mut state, Action::Forward(tab), &ctx);
    assert!(arrival(&state).is_some_and(|a| a.loc == to));
}

#[test]
fn navigating_to_the_same_spot_does_not_grow_the_history() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (tab, _) = state.focused_pdf().expect("pdf tab");
    let to = at(3, 0.0, 80.0);
    for _ in 0..3 {
        dispatch(
            &mut state,
            Action::Navigate {
                tab,
                to,
                how: OpenHow::Here,
            },
            &ctx,
        );
    }
    assert_eq!(view(&state, tab).history.len(), 2);
    assert_eq!(view(&state, tab).anchor, to);
    // A spot a few points away on the same page is the same spot too (LINK-3).
    dispatch(
        &mut state,
        Action::Navigate {
            tab,
            to: at(3, 0.0, 81.0),
            how: OpenHow::Here,
        },
        &ctx,
    );
    assert_eq!(view(&state, tab).history.len(), 2);
}

#[test]
fn go_to_page_uses_the_same_path_as_navigate() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (a, _) = state.focused_pdf().expect("pdf tab");
    dispatch(&mut state, Action::DuplicateTab(a), &ctx);
    let (b, _) = state.focused_pdf().expect("pdf tab");
    dispatch(&mut state, Action::GoToPage { tab: a, page: 4 }, &ctx);
    dispatch(
        &mut state,
        Action::Navigate {
            tab: b,
            to: at(4, 0.0, 0.0),
            how: OpenHow::Here,
        },
        &ctx,
    );
    assert_eq!(view(&state, a).anchor, view(&state, b).anchor);
    assert_eq!(view(&state, a).history, view(&state, b).history);
}

#[test]
fn navigate_in_a_new_tab_leaves_the_original_where_it_was() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (a, _) = state.focused_pdf().expect("pdf tab");
    let before = view(&state, a).clone();
    let to = at(7, 0.0, 33.0);
    dispatch(
        &mut state,
        Action::Navigate {
            tab: a,
            to,
            how: OpenHow::NewTab,
        },
        &ctx,
    );
    assert_eq!(view(&state, a), &before, "the asking view did not move");
    let (new, _) = state.focused_pdf().expect("the new tab is focused");
    assert_ne!(new, a);
    assert_eq!(view(&state, new).anchor, to);
    assert!(
        view(&state, new).history.can_back(),
        "back in the new tab leads to where it came from"
    );
    // Same pane, right after the original; same document.
    assert_eq!(state.main_window().dock.pane_tabs(a), vec![a, new]);
    assert_eq!(state.docs.len(), 1);
    assert_eq!(
        state.tabs.pdf(a).map(|t| t.doc),
        state.tabs.pdf(new).map(|t| t.doc)
    );
}

#[test]
fn navigate_to_a_split_adds_a_pane() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/a.pdf"));
    let (a, _) = state.focused_pdf().expect("pdf tab");
    let before = view(&state, a).clone();
    assert_eq!(state.main_window().dock.pane_count(), 1);
    let to = at(2, 0.0, 10.0);
    dispatch(
        &mut state,
        Action::Navigate {
            tab: a,
            to,
            how: OpenHow::SplitSide,
        },
        &ctx,
    );
    assert_eq!(state.main_window().dock.pane_count(), 2);
    assert_eq!(view(&state, a), &before);
    let (new, _) = state.focused_pdf().expect("the new view is focused");
    assert_eq!(view(&state, new).anchor, to);
    let panes: Vec<Vec<TabId>> = state
        .main_window()
        .dock
        .pane_rects()
        .into_iter()
        .map(|(_, tabs)| tabs)
        .collect();
    assert_eq!(panes, vec![vec![a], vec![new]]);
}

#[test]
fn navigate_ignores_tabs_that_are_not_pdf_tabs() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let start = state.main_window().dock.tabs()[0];
    for how in [OpenHow::Here, OpenHow::NewTab, OpenHow::SplitSide] {
        dispatch(
            &mut state,
            Action::Navigate {
                tab: start,
                to: at(1, 0.0, 0.0),
                how,
            },
            &ctx,
        );
    }
    assert_eq!(state.tabs.len(), 1);
    assert_eq!(state.main_window().dock.pane_count(), 1);
}

#[test]
fn navigate_limits_the_page_to_the_document() {
    use refdesk_core::testutil::PdfBuilder;
    let pdf = PdfBuilder::new()
        .page(200.0, 200.0, |_| {})
        .page(200.0, 200.0, |_| {})
        .write_temp("navigate-limit");
    let ctx = egui::Context::default();
    let repaints = crate::views::test_support::watch_repaints(&ctx);
    let mut state = AppState::new();
    open(
        &mut state,
        &ctx,
        pdf.path().to_str().expect("utf-8 temp path"),
    );
    let (tab, p) = state.focused_pdf().expect("pdf tab");
    let doc = state.docs.get(p.doc).expect("doc").clone();
    repaints.wait_until("the document info", || doc.info().is_some());
    dispatch(
        &mut state,
        Action::Navigate {
            tab,
            to: at(99, 0.0, 40.0),
            how: OpenHow::Here,
        },
        &ctx,
    );
    assert_eq!(view(&state, tab).anchor, at(1, 0.0, 40.0));
}

#[test]
fn toggle_toc_changes_only_the_focused_window() {
    use crate::panels::toc::DEFAULT_TOC_WIDTH;
    use crate::state::WindowState;
    use crate::windows::dock::DockLayout;
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let id = state.new_window_id();
    let second_tab = state.tabs.insert(Tab::Start);
    let mut dock = DockLayout::new();
    dock.add_tab(second_tab, None);
    state.windows.push(WindowState {
        dock,
        toc_open: false,
        toc_width: DEFAULT_TOC_WIDTH,
        ..WindowState::new(id)
    });
    let open_flags =
        |state: &AppState| -> Vec<bool> { state.windows.iter().map(|w| w.toc_open).collect() };
    assert_eq!(open_flags(&state), vec![false, false]);

    state.focus = Some(second_tab);
    dispatch(&mut state, Action::ToggleToc, &ctx);
    assert_eq!(open_flags(&state), vec![false, true]);
    dispatch(&mut state, Action::ToggleToc, &ctx);
    assert_eq!(open_flags(&state), vec![false, false]);

    let first_tab = state.main_window().dock.tabs()[0];
    state.focus = Some(first_tab);
    dispatch(&mut state, Action::ToggleToc, &ctx);
    assert_eq!(open_flags(&state), vec![true, false]);
    assert_eq!(state.windows[1].toc_width, DEFAULT_TOC_WIDTH);
}
