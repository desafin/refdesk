use super::*;
use crate::windows::tab_label;
use refdesk_core::testutil::PdfBuilder;

fn explorer_open(state: &mut AppState, ctx: &egui::Context, path: &str, how: ExplorerOpen) {
    let window = state.focused_window().id;
    explorer_open_in(state, ctx, path, how, window);
}

fn explorer_open_in(
    state: &mut AppState,
    ctx: &egui::Context,
    path: &str,
    how: ExplorerOpen,
    window: WindowId,
) {
    dispatch(
        state,
        Action::OpenFromExplorer {
            path: PathBuf::from(path),
            window,
            how,
        },
        ctx,
    );
}

fn open(state: &mut AppState, ctx: &egui::Context, path: &str) -> TabId {
    dispatch(state, Action::OpenFiles(vec![OpenTarget::parse(path)]), ctx);
    state.focus.expect("focused")
}

fn is_preview(state: &AppState, tab: TabId) -> bool {
    state.tabs.pdf(tab).expect("pdf tab").preview
}

fn path_of(state: &AppState, tab: TabId) -> PathBuf {
    let doc = state.tabs.pdf(tab).expect("pdf tab").doc;
    state.docs.get(doc).expect("document").path().to_path_buf()
}

/// The tabs of the main window with their documents and whether they are previews.
fn main_tabs(state: &AppState) -> Vec<(String, bool)> {
    state
        .main_window()
        .dock
        .tabs()
        .into_iter()
        .map(|t| {
            let name = path_of(state, t)
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            (name, is_preview(state, t))
        })
        .collect()
}

#[test]
fn the_kind_of_click_decides_the_kind_of_tab() {
    assert_eq!(explorer_click(false, false, false), ExplorerOpen::Preview);
    assert_eq!(explorer_click(true, false, false), ExplorerOpen::Pinned);
    assert_eq!(explorer_click(false, true, false), ExplorerOpen::Background);
    assert_eq!(explorer_click(false, false, true), ExplorerOpen::Background);
    assert_eq!(explorer_click(true, false, true), ExplorerOpen::Background);
}

#[test]
fn the_preview_tab_of_a_pane_is_found_among_its_tabs() {
    let (a, b, c) = (TabId::for_test(1), TabId::for_test(2), TabId::for_test(3));
    assert_eq!(preview_tab_in(&[a, b, c], |t| t == b), Some(b));
    assert_eq!(preview_tab_in(&[a, c], |t| t == b), None);
    assert_eq!(preview_tab_in(&[], |_| true), None);
}

#[test]
fn a_single_click_opens_a_preview_tab_and_the_next_one_replaces_it_in_place() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/wp72/left.pdf"));
    open(&mut state, &ctx, test_path!("/wp72/right.pdf"));
    let left = state.main_window().dock.tabs()[0];
    dispatch(&mut state, Action::FocusTab(left), &ctx);
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Preview,
    );
    let first = state.focus.expect("focus");
    assert!(is_preview(&state, first));
    assert_eq!(
        main_tabs(&state),
        [
            ("left.pdf".into(), false),
            ("right.pdf".into(), false),
            ("a.pdf".into(), true)
        ]
    );
    // Move the preview tab between the two others: its spot is kept when it is replaced.
    let tabs = state.main_window().dock.tabs();
    state.windows[0].dock.remove_tab(tabs[2]);
    state.windows[0].dock.add_tab(tabs[2], Some(tabs[0]));

    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/b.pdf"),
        ExplorerOpen::Preview,
    );
    assert_eq!(
        main_tabs(&state),
        [
            ("left.pdf".into(), false),
            ("b.pdf".into(), true),
            ("right.pdf".into(), false)
        ],
        "same number of tabs, same spot, the new document"
    );
    let second = state.focus.expect("focus");
    assert_eq!(
        path_of(&state, second),
        Path::new(test_path!("/wp72/b.pdf"))
    );
    assert!(
        state
            .docs
            .find(Path::new(test_path!("/wp72/a.pdf")))
            .is_none(),
        "the replaced document is closed"
    );
    assert_eq!(state.docs.len(), 3);
}

#[test]
fn a_replaced_document_that_another_tab_shows_stays_open() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Preview,
    );
    let preview = state.focus.expect("focus");
    // Another view of `a` in a second pane. Splitting pins the source, so the source is
    // made a preview again by hand.
    let other = split_tab(&mut state, preview, SplitDir::Right).expect("split");
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(preview) {
        pdf.preview = true;
    }
    dispatch(&mut state, Action::FocusTab(preview), &ctx);
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/b.pdf"),
        ExplorerOpen::Preview,
    );
    assert!(
        state
            .docs
            .find(Path::new(test_path!("/wp72/a.pdf")))
            .is_some()
    );
    assert_eq!(path_of(&state, other), Path::new(test_path!("/wp72/a.pdf")));
}

#[test]
fn a_single_click_on_an_open_document_goes_to_its_tab_and_keeps_the_preview() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let pinned = open(&mut state, &ctx, test_path!("/wp72/pinned.pdf"));
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Preview,
    );
    let preview = state.focus.expect("focus");
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/pinned.pdf"),
        ExplorerOpen::Preview,
    );
    assert_eq!(state.focus, Some(pinned));
    assert!(!is_preview(&state, pinned));
    assert!(is_preview(&state, preview), "the preview tab is left alone");
    assert_eq!(state.main_window().dock.tab_count(), 2);
    // The preview's own document: back to it, nothing replaced.
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Preview,
    );
    assert_eq!(state.focus, Some(preview));
    assert!(is_preview(&state, preview));
}

#[test]
fn a_double_click_pins_the_preview_and_the_next_single_click_makes_a_new_preview() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    // The two clicks of a double click: the first opens the preview, the second pins it.
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Preview,
    );
    let a = state.focus.expect("focus");
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Pinned,
    );
    assert_eq!(state.focus, Some(a));
    assert!(
        !is_preview(&state, a),
        "the same tab became an ordinary tab"
    );
    assert_eq!(state.main_window().dock.tab_count(), 1);

    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/b.pdf"),
        ExplorerOpen::Preview,
    );
    assert_eq!(
        main_tabs(&state),
        [("a.pdf".into(), false), ("b.pdf".into(), true)],
        "the pinned tab is not replaced"
    );
    // A double click on a file that is not open opens an ordinary tab directly.
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/c.pdf"),
        ExplorerOpen::Pinned,
    );
    assert_eq!(main_tabs(&state)[2], ("c.pdf".into(), false));
    assert_eq!(main_tabs(&state)[1], ("b.pdf".into(), true));
}

#[test]
fn using_a_preview_tab_pins_it() {
    let ctx = egui::Context::default();
    type Use = fn(&mut AppState, &egui::Context, TabId);
    let uses: [(&str, Use); 7] = [
        ("PinTab (title double click, tab menu)", |s, c, t| {
            dispatch(s, Action::PinTab(t), c)
        }),
        ("the Keep Tab Open command", |s, c, _| {
            let action = crate::commands::command("tab.pin")
                .and_then(|cmd| cmd.run(s))
                .expect("the command runs for a preview tab");
            dispatch(s, action, c);
        }),
        ("duplicate", |s, c, t| {
            dispatch(s, Action::DuplicateTab(t), c)
        }),
        ("split", |s, c, t| {
            dispatch(
                s,
                Action::SplitTab {
                    tab: t,
                    dir: SplitDir::Right,
                },
                c,
            )
        }),
        ("detach", |s, c, t| dispatch(s, Action::DetachTab(t), c)),
        ("move to another window", |s, c, t| {
            let to = transfer::new_window(s);
            dispatch(s, Action::MoveTab { tab: t, to }, c);
        }),
        ("compare", |s, c, t| {
            let left = path_of(s, t);
            dispatch(
                s,
                Action::StartDiff {
                    left,
                    right: PathBuf::from(test_path!("/wp72/other.pdf")),
                },
                c,
            );
        }),
    ];
    for (what, use_it) in uses {
        let mut state = AppState::new();
        open(&mut state, &ctx, test_path!("/wp72/keep.pdf"));
        explorer_open(
            &mut state,
            &ctx,
            test_path!("/wp72/a.pdf"),
            ExplorerOpen::Preview,
        );
        let tab = state.focus.expect("focus");
        assert!(is_preview(&state, tab));
        use_it(&mut state, &ctx, tab);
        assert!(!is_preview(&state, tab), "{what} pins the tab");
        // No copy is a preview either.
        assert!(
            state
                .tabs
                .iter()
                .all(|(_, t)| !matches!(t, Tab::Pdf(p) if p.preview)),
            "{what}"
        );
    }
}

#[test]
fn the_keep_open_command_is_only_possible_on_a_preview_tab() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let pin = crate::commands::command("tab.pin").expect("command");
    assert!(!(pin.enabled)(&state));
    open(&mut state, &ctx, test_path!("/wp72/keep.pdf"));
    assert!(!(pin.enabled)(&state));
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Preview,
    );
    let tab = state.focus.expect("focus");
    assert_eq!(pin.run(&state), Some(Action::PinTab(tab)));
}

#[test]
fn each_pane_has_its_own_preview_tab() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let x = open(&mut state, &ctx, test_path!("/wp72/x.pdf"));
    let copy = split_tab(&mut state, x, SplitDir::Right).expect("split");
    // The right pane has the focus.
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Preview,
    );
    let right_preview = state.focus.expect("focus");
    assert_eq!(
        state.main_window().dock.pane_tabs(copy),
        [copy, right_preview]
    );
    // The left pane gets a preview of its own instead of taking the right one.
    dispatch(&mut state, Action::FocusTab(x), &ctx);
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/b.pdf"),
        ExplorerOpen::Preview,
    );
    let left_preview = state.focus.expect("focus");
    assert_ne!(left_preview, right_preview);
    assert_eq!(state.main_window().dock.pane_tabs(x), [x, left_preview]);
    // The next click in the left pane replaces only the left preview.
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/c.pdf"),
        ExplorerOpen::Preview,
    );
    let left_now = state.focus.expect("focus");
    assert_eq!(
        path_of(&state, left_now),
        Path::new(test_path!("/wp72/c.pdf"))
    );
    assert_eq!(state.main_window().dock.pane_tabs(x), [x, left_now]);
    assert_eq!(
        path_of(&state, right_preview),
        Path::new(test_path!("/wp72/a.pdf"))
    );
    assert!(is_preview(&state, right_preview));
}

#[test]
fn a_click_in_the_explorer_of_the_second_window_opens_there() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let first = open(&mut state, &ctx, test_path!("/wp72/main.pdf"));
    let second = transfer::new_window(&mut state);
    // The keyboard is back in the main window; the click is in the second window.
    dispatch(&mut state, Action::FocusTab(first), &ctx);
    explorer_open_in(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Preview,
        second,
    );
    let tab = state.focus.expect("focus");
    assert_eq!(state.window_of(tab), state.window_index(second));
    assert!(is_preview(&state, tab));
    assert_eq!(
        state.windows[1].dock.tabs(),
        [tab],
        "the start page made room"
    );
    assert_eq!(state.main_window().dock.tabs(), [first]);
}

#[test]
fn a_middle_click_opens_an_ordinary_tab_behind_the_current_one() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let x = open(&mut state, &ctx, test_path!("/wp72/x.pdf"));
    let y = open(&mut state, &ctx, test_path!("/wp72/y.pdf"));
    dispatch(&mut state, Action::FocusTab(x), &ctx);
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Background,
    );
    assert_eq!(state.focus, Some(x), "the focus stays");
    assert_eq!(state.main_window().dock.focused_tab(), Some(x));
    let tabs = state.main_window().dock.tabs();
    assert_eq!(tabs.len(), 3);
    assert_eq!((tabs[0], tabs[2]), (x, y), "right after the current tab");
    assert_eq!(
        path_of(&state, tabs[1]),
        Path::new(test_path!("/wp72/a.pdf"))
    );
    assert!(!is_preview(&state, tabs[1]));
    // On an open document nothing new opens.
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/y.pdf"),
        ExplorerOpen::Background,
    );
    assert_eq!(state.main_window().dock.tab_count(), 3);
    assert_eq!(state.focus, Some(x));
    // A window that shows only the start page shows the new tab.
    let mut fresh = AppState::new();
    explorer_open(
        &mut fresh,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Background,
    );
    let only = fresh.main_window().dock.tabs();
    assert_eq!(only.len(), 1);
    assert_eq!(fresh.focus, Some(only[0]));
}

#[test]
fn opening_beside_and_in_a_new_window_make_ordinary_views() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let x = open(&mut state, &ctx, test_path!("/wp72/x.pdf"));
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::SplitSide,
    );
    let beside = state.focus.expect("focus");
    assert_eq!(state.main_window().dock.pane_count(), 2);
    assert_eq!(state.main_window().dock.pane_tabs(x), [x]);
    assert!(!is_preview(&state, beside));

    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::NewWindow,
    );
    let in_window = state.focus.expect("focus");
    assert_ne!(in_window, beside, "a second view of the open document");
    assert_eq!(state.windows.len(), 2);
    assert_eq!(state.windows[1].dock.tabs(), [in_window]);
    assert_eq!(state.docs.len(), 2);
}

#[test]
fn the_preview_title_is_italic_until_the_tab_is_pinned() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Preview,
    );
    let tab = state.focus.expect("focus");
    let label = tab_label(&state, tab);
    assert_eq!(label.text, "a.pdf");
    assert!(label.italic);
    dispatch(&mut state, Action::PinTab(tab), &ctx);
    assert!(!tab_label(&state, tab).italic);
    let start = AppState::new();
    assert!(!tab_label(&start, start.main_window().dock.tabs()[0]).italic);
}

#[test]
fn a_closed_preview_tab_comes_back_as_an_ordinary_tab() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Preview,
    );
    let tab = state.focus.expect("focus");
    dispatch(&mut state, Action::CloseTab(tab), &ctx);
    dispatch(&mut state, Action::ReopenClosedTab, &ctx);
    let back = state.focus.expect("focus");
    assert_eq!(path_of(&state, back), Path::new(test_path!("/wp72/a.pdf")));
    assert!(!is_preview(&state, back));
}

#[test]
fn the_preview_flag_survives_a_session_round_trip() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    open(&mut state, &ctx, test_path!("/wp72/kept.pdf"));
    explorer_open(
        &mut state,
        &ctx,
        test_path!("/wp72/a.pdf"),
        ExplorerOpen::Preview,
    );
    let saved = session::to_session(&state);
    let mut restored = AppState::new();
    session::restore(&mut restored, &saved, &ctx);
    assert_eq!(
        main_tabs(&restored),
        [("kept.pdf".into(), false), ("a.pdf".into(), true)]
    );
}

#[test]
fn the_place_in_a_replaced_document_is_remembered_and_found_again() {
    let pdf = |label: &str| {
        let mut builder = PdfBuilder::new();
        for page in 0..5 {
            builder = builder.page(400.0, 600.0, |p| {
                p.text(72.0, 100.0, 12.0, &format!("{label} page {page}"));
            });
        }
        builder.write_temp(&format!("wp72-{label}"))
    };
    let (a, b) = (pdf("a"), pdf("b"));
    let (a_path, b_path) = (
        a.path().to_str().expect("utf-8").to_owned(),
        b.path().to_str().expect("utf-8").to_owned(),
    );
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    explorer_open(&mut state, &ctx, &a_path, ExplorerOpen::Preview);
    let tab = state.focus.expect("focus");
    let place = Location::new(3, 0.0, 120.0);
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) {
        pdf.view.anchor = place;
    }
    explorer_open(&mut state, &ctx, &b_path, ExplorerOpen::Preview);
    assert!(state.docs.find(a.path()).is_none(), "a was closed");
    explorer_open(&mut state, &ctx, &a_path, ExplorerOpen::Preview);
    let again = state.focus.expect("focus");
    assert_eq!(state.tabs.pdf(again).expect("pdf").view.anchor, place);
    assert_eq!(state.main_window().dock.tab_count(), 1);
}
