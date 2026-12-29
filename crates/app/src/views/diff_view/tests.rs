use super::*;
use crate::action::{Action, dispatch};
use crate::state::{AppState, Tab};
use crate::views::test_support::{Repaints, watch_repaints};
use refdesk_core::testutil::{FlowOptions, TempPdf, flow_document};
use refdesk_core::{ChangeKind, LayoutParams, ZoomMode};

// --------------------------------------------------------------------------------------------
// Pure decisions
// --------------------------------------------------------------------------------------------

fn layout(sizes: &[Size], zoom: f32, viewport: Size) -> PageLayout {
    PageLayout::new(
        sizes,
        LayoutParams {
            viewport,
            zoom: ZoomMode::Custom(zoom),
            gap: pdf_view::PAGE_GAP,
            margin: pdf_view::MARGIN,
            fit_page: 0,
        },
    )
}

fn mark(page_rect: Rect, kind: MarkKind, change: u32) -> Mark {
    Mark {
        rect: page_rect,
        kind,
        change,
    }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn marks_land_on_the_page_whatever_the_zoom_and_scroll() {
    let sizes = vec![Size::new(600.0, 800.0); 3];
    let viewport = Size::new(900.0, 700.0);
    let marks = [
        vec![mark(
            Rect::new(72.0, 100.0, 300.0, 112.0),
            MarkKind::Removed,
            0,
        )],
        vec![mark(
            Rect::new(72.0, 400.0, 200.0, 412.0),
            MarkKind::Added,
            1,
        )],
        vec![],
    ];
    for (zoom, scroll_y) in [(1.0, 0.0), (2.0, 1900.0), (0.5, 120.0)] {
        let l = layout(&sizes, zoom, viewport);
        let scroll = l.clamp_scroll(Point::new(10.0, scroll_y), viewport);
        let placed = mark_rects(&l, scroll, viewport, |p| {
            marks.get(p as usize).map_or(&[][..], Vec::as_slice)
        });
        for sm in &placed {
            let page = if sm.change == 0 { 0 } else { 1 };
            let m = marks[page][0].rect;
            let pr = l.page_rect(page as u32);
            let s = l.scale();
            assert!(close(sm.rect.x0, pr.x0 + m.x0 * s - scroll.x), "{zoom}");
            assert!(close(sm.rect.y0, pr.y0 + m.y0 * s - scroll.y), "{zoom}");
            assert!(close(sm.rect.x1, pr.x0 + m.x1 * s - scroll.x), "{zoom}");
            assert!(close(sm.rect.y1, pr.y0 + m.y1 * s - scroll.y), "{zoom}");
        }
        // Exactly the marks whose rectangle is in the viewport are there.
        let expected: Vec<u32> = [(0usize, 0u32), (1, 1)]
            .iter()
            .filter(|(page, _)| {
                let m = marks[*page][0].rect;
                let pr = l.page_rect(*page as u32);
                let y0 = pr.y0 + m.y0 * l.scale() - scroll.y;
                let y1 = pr.y0 + m.y1 * l.scale() - scroll.y;
                y1 >= 0.0 && y0 <= viewport.h
            })
            .map(|(_, c)| *c)
            .collect();
        let got: Vec<u32> = placed.iter().map(|m| m.change).collect();
        assert_eq!(got, expected, "zoom {zoom}, scroll {scroll_y}");
    }
}

#[test]
fn pages_outside_the_viewport_give_no_marks() {
    let sizes = vec![Size::new(600.0, 800.0); 3];
    let viewport = Size::new(900.0, 500.0);
    let l = layout(&sizes, 1.0, viewport);
    let asked = std::cell::RefCell::new(Vec::new());
    let marks = vec![mark(Rect::new(10.0, 10.0, 20.0, 20.0), MarkKind::Added, 0)];
    let placed = mark_rects(&l, Point::new(0.0, 0.0), viewport, |p| {
        asked.borrow_mut().push(p);
        marks.as_slice()
    });
    assert_eq!(*asked.borrow(), vec![0]);
    assert_eq!(placed.len(), 1);
    // Scrolled to the third page: the first two are not asked for.
    asked.borrow_mut().clear();
    let scroll = Point::new(0.0, l.page_rect(2).y0);
    mark_rects(&l, scroll, viewport, |p| {
        asked.borrow_mut().push(p);
        marks.as_slice()
    });
    assert_eq!(*asked.borrow(), vec![2]);
}

#[test]
fn removed_has_a_bar_on_the_left_and_added_on_the_right() {
    let r = Rect::new(100.0, 50.0, 200.0, 62.0);
    let left = change_bar(MarkKind::Removed, r).expect("bar");
    assert!(left.x1 < r.x0 && left.y0 == r.y0 && left.y1 == r.y1);
    let right = change_bar(MarkKind::Added, r).expect("bar");
    assert!(right.x0 > r.x1 && right.y0 == r.y0 && right.y1 == r.y1);
    assert_eq!(change_bar(MarkKind::ModifiedBlock, r), None);
    assert_eq!(change_bar(MarkKind::ModifiedWord, r), None);
}

/// Relative luminance of an sRGB color (WCAG).
fn luminance(rgb: [f64; 3]) -> f64 {
    let lin = |c: f64| {
        let c = c / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
}

/// `over` with alpha composed on `under`.
fn blend(over: [u8; 4], under: [f64; 3]) -> [f64; 3] {
    let a = f64::from(over[3]) / 255.0;
    [0, 1, 2].map(|i| f64::from(over[i]) * a + under[i] * (1.0 - a))
}

#[test]
fn black_text_under_every_mark_stays_readable_and_kinds_differ() {
    let kinds = [
        MarkKind::Removed,
        MarkKind::Added,
        MarkKind::ModifiedBlock,
        MarkKind::ModifiedWord,
    ];
    for kind in kinds {
        let fill = mark_fill(kind);
        let background = luminance(blend(fill, [255.0; 3]));
        let text = luminance(blend(fill, [0.0; 3]));
        let contrast = (background + 0.05) / (text + 0.05);
        assert!(contrast >= 4.5, "{kind:?}: contrast {contrast}");
        assert!(fill[3] > 0 && fill[3] < 128, "{kind:?} is translucent");
    }
    for (i, a) in kinds.iter().enumerate() {
        for b in &kinds[i + 1..] {
            assert_ne!(mark_fill(*a), mark_fill(*b));
        }
    }
    // The word marks are stronger than the paragraph marks they sit on.
    assert!(mark_fill(MarkKind::ModifiedWord)[3] > mark_fill(MarkKind::ModifiedBlock)[3]);
}

#[test]
fn pick_change_from_a_position_and_from_the_current_change() {
    let anchors = [100.0, 500.0, 500.0, 900.0];
    // From the start, forward: the first.
    assert_eq!(
        pick_change(&anchors, f64::NEG_INFINITY, None, true),
        Some(0)
    );
    // From the end, backward: the last.
    assert_eq!(pick_change(&anchors, f64::INFINITY, None, false), Some(3));
    // From a position, the first after it / the last before it.
    assert_eq!(pick_change(&anchors, 100.0, None, true), Some(1));
    assert_eq!(pick_change(&anchors, 700.0, None, false), Some(2));
    assert_eq!(pick_change(&anchors, 950.0, None, true), None);
    assert_eq!(pick_change(&anchors, 50.0, None, false), None);
    // From the current change: neighbors, even at the same place.
    assert_eq!(pick_change(&anchors, 500.0, Some(1), true), Some(2));
    assert_eq!(pick_change(&anchors, 500.0, Some(2), false), Some(1));
    assert_eq!(pick_change(&anchors, 900.0, Some(3), true), None);
    assert_eq!(pick_change(&anchors, 100.0, Some(0), false), None);
    assert_eq!(pick_change(&[], 0.0, None, true), None);
}

#[test]
fn reading_position_is_infinite_at_the_ends_of_the_scroll() {
    let sizes = vec![Size::new(600.0, 800.0); 4];
    let viewport = Size::new(700.0, 600.0);
    let l = layout(&sizes, 1.0, viewport);
    let pos = |y: f32| reading_pos(&l, Point::new(0.0, y), viewport, CHANGE_LINE, &sizes);
    assert_eq!(pos(0.0), f64::NEG_INFINITY);
    assert_eq!(pos(l.max_scroll(viewport).y), f64::INFINITY);
    let mid = l.page_rect(2).y0;
    let expected = stacked_y(
        &sizes,
        ref_location(&l, Point::new(0.0, mid), viewport, CHANGE_LINE),
    );
    assert_eq!(pos(mid), expected);
    assert!(expected > 1600.0 && expected < 2400.0, "{expected}");
}

#[test]
fn place_scroll_puts_the_location_on_the_line() {
    let sizes = vec![Size::new(600.0, 800.0); 4];
    let viewport = Size::new(700.0, 600.0);
    let l = layout(&sizes, 1.5, viewport);
    let loc = Location::new(2, 72.0, 300.0);
    let scroll = place_scroll(&l, loc, viewport, CHANGE_LINE, 7.0);
    assert_eq!(scroll.x, l.clamp_scroll(Point::new(7.0, 0.0), viewport).x);
    let back = ref_location(&l, scroll, viewport, CHANGE_LINE);
    assert_eq!(back.page, 2);
    assert!((back.y - 300.0).abs() < 0.01, "{back:?}");
    // Near the start it is limited to the top.
    let top = place_scroll(&l, Location::new(0, 0.0, 10.0), viewport, CHANGE_LINE, 0.0);
    assert_eq!(top.y, 0.0);
}

#[test]
fn texts_of_the_band() {
    assert_eq!(position_text(None, 4), "– / 4");
    assert_eq!(position_text(Some(1), 4), "2 / 4");
    assert_eq!(position_text(Some(9), 4), "– / 4");
    let result = DiffResult {
        added: 3,
        removed: 1,
        modified: 2,
        ..DiffResult::default()
    };
    let text = counts_text(&result);
    assert!(
        text.contains('3') && text.contains('1') && text.contains('2'),
        "{text}"
    );
}

#[test]
fn the_dialog_compares_the_two_chosen_documents() {
    let mut dialog = DiffDialog::new(Some(PathBuf::from(test_path!("/a.pdf"))), None);
    assert!(!dialog.can_compare());
    assert_eq!(dialog.action(), None);
    dialog.set(Side::Right, PathBuf::from(test_path!("/a.pdf")));
    assert!(
        dialog.can_compare(),
        "the same file on both sides is allowed"
    );
    dialog.set(Side::Right, PathBuf::from(test_path!("/x.pdf")));
    assert_eq!(
        dialog.action(),
        Some(Action::StartDiff {
            left: PathBuf::from(test_path!("/a.pdf")),
            right: PathBuf::from(test_path!("/x.pdf")),
        })
    );
    let choices = dialog_choices(
        &dialog,
        &[
            PathBuf::from(test_path!("/b.pdf")),
            PathBuf::from(test_path!("/a.pdf")),
        ],
    );
    assert_eq!(
        choices,
        vec![
            PathBuf::from(test_path!("/a.pdf")),
            PathBuf::from(test_path!("/b.pdf")),
            PathBuf::from(test_path!("/x.pdf")),
        ]
    );
}

#[test]
fn the_dialog_draws_without_a_window() {
    let ctx = egui::Context::default();
    let mut dialog = DiffDialog::new(Some(PathBuf::from(test_path!("/a.pdf"))), None);
    let mut queue = Vec::new();
    for _ in 0..2 {
        let mut keep = false;
        ctx.run_ui(egui::RawInput::default(), |ui| {
            keep = show_dialog(
                ui.ctx(),
                &mut dialog,
                &[PathBuf::from(test_path!("/b.pdf"))],
                &mut queue,
            );
        })
        .drop_without_applying_deltas();
        assert!(keep);
    }
    assert!(queue.is_empty());
}

// --------------------------------------------------------------------------------------------
// Comparison tabs with real documents
// --------------------------------------------------------------------------------------------

const WORDS: &[&str] = &[
    "the",
    "engine",
    "renders",
    "visible",
    "pages",
    "before",
    "background",
    "work",
    "and",
    "keeps",
    "extracted",
    "text",
    "while",
    "document",
    "stays",
    "open",
    "worker",
    "thread",
    "owns",
    "each",
    "request",
    "carries",
    "generation",
    "number",
    "results",
    "from",
    "older",
    "layout",
    "places",
    "vertically",
    "with",
    "small",
    "gap",
    "between",
];

/// `n` distinct paragraphs of 30 to 60 lowercase words.
fn paragraphs(n: usize, tag: &str) -> Vec<String> {
    (0..n)
        .map(|i| {
            let len = 30 + (i * 7) % 31;
            let words: Vec<&str> = (0..len)
                .map(|k| WORDS[(i * 5 + k * 3) % WORDS.len()])
                .collect();
            format!("Paragraph {tag}{i} {}.", words.join(" "))
        })
        .collect()
}

/// A paragraph of `words` words, long enough to fill most of a page when large.
fn long_paragraph(words: usize) -> String {
    let body: Vec<&str> = (0..words).map(|k| WORDS[(k * 11) % WORDS.len()]).collect();
    format!("Inserted {}.", body.join(" "))
}

struct Fixture {
    ctx: egui::Context,
    repaints: Repaints,
    state: AppState,
    tab: TabId,
    files: Vec<TempPdf>,
}

fn write(paras: &[String], stem: &str) -> TempPdf {
    flow_document(paras, &FlowOptions::default()).write_temp(stem)
}

fn start(left: &Path, right: &Path, files: Vec<TempPdf>) -> Fixture {
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let mut state = AppState::new();
    dispatch(
        &mut state,
        Action::StartDiff {
            left: left.to_path_buf(),
            right: right.to_path_buf(),
        },
        &ctx,
    );
    let tab = state.focus.expect("the comparison tab is focused");
    Fixture {
        ctx,
        repaints,
        state,
        tab,
        files,
    }
}

fn compare(left: &[String], right: &[String]) -> Fixture {
    let lf = write(left, "wp62-left");
    let rf = write(right, "wp62-right");
    let (l, r) = (lf.path().to_path_buf(), rf.path().to_path_buf());
    start(&l, &r, vec![lf, rf])
}

fn diff(state: &AppState, tab: TabId) -> &DiffTab {
    match state.tabs.get(tab) {
        Some(Tab::Diff(d)) => d,
        other => panic!("not a comparison tab: {other:?}"),
    }
}

fn diff_mut(state: &mut AppState, tab: TabId) -> &mut DiffTab {
    match state.tabs.get_mut(tab) {
        Some(Tab::Diff(d)) => d,
        _ => panic!("not a comparison tab"),
    }
}

impl Fixture {
    fn diff(&self) -> &DiffTab {
        diff(&self.state, self.tab)
    }

    fn diff_mut(&mut self) -> &mut DiffTab {
        diff_mut(&mut self.state, self.tab)
    }

    /// Waits (without sleeping) until `check` holds. egui calls the repaint callback only
    /// once until the next frame, so an empty frame runs before every check.
    fn wait_until(&mut self, what: &str, mut check: impl FnMut(&mut AppState) -> bool) {
        let (ctx, state) = (&self.ctx, &mut self.state);
        self.repaints.wait_until(what, || {
            ctx.run_ui(egui::RawInput::default(), |_| {})
                .drop_without_applying_deltas();
            check(state)
        });
    }

    /// Waits for the comparison to finish and returns its outcome.
    fn finish(&mut self) -> Outcome {
        let tab = self.tab;
        self.wait_until("the comparison", |state| {
            let d = diff_mut(state, tab);
            d.poll();
            d.job.is_none()
        });
        self.diff().outcome.clone().expect("finished")
    }

    fn result(&mut self) -> Arc<DiffResult> {
        self.finish().expect("the comparison succeeds")
    }

    fn dispatch(&mut self, action: Action) {
        dispatch(&mut self.state, action, &self.ctx);
    }

    fn doc(&self, side: Side) -> DocumentHandle {
        let id = self.diff().side(side).doc;
        self.state.docs.get(id).expect("open document").clone()
    }

    /// Lays out both views as the drawing would, for a viewport of this size.
    fn lay_out(&mut self, viewport: Size) {
        let AppState { tabs, docs, .. } = &mut self.state;
        let Some(Tab::Diff(d)) = tabs.get_mut(self.tab) else {
            panic!("not a comparison tab");
        };
        for side in [Side::Left, Side::Right] {
            let p = d.side_mut(side);
            let info = docs.get(p.doc).and_then(|doc| doc.info()).expect("info");
            p.ui.sync(
                &p.view,
                &info.page_sizes,
                info.kind,
                info.generation,
                viewport,
            );
            p.ui.commit(&mut p.view);
        }
    }

    /// The location on the line `line` of one view.
    fn at_line(&self, side: Side, line: f32) -> Location {
        let p = self.diff().side(side);
        ref_location(
            p.ui.layout().expect("laid out"),
            p.ui.scroll(),
            p.ui.viewport(),
            line,
        )
    }

    /// Scrolls one view by `dy` content pixels, as the user's wheel would.
    fn scroll(&mut self, side: Side, dy: f32) {
        let p = self.diff_mut().side_mut(side);
        p.ui.scroll_by(Point::new(0.0, dy));
        p.ui.commit(&mut p.view);
    }

    /// Draws the main window for one frame and returns the queued actions.
    fn frame(&mut self) -> Vec<Action> {
        let mut queue = Vec::new();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1200.0, 800.0),
            )),
            ..Default::default()
        };
        let state = &mut self.state;
        self.ctx
            .run_ui(input, |ui| {
                crate::windows::show_window(ui, state, 0, &mut queue)
            })
            .drop_without_applying_deltas();
        queue
    }
}

const VIEWPORT: Size = Size { w: 560.0, h: 700.0 };

/// 80 paragraphs, and the same with a long paragraph inserted after the 15th.
fn inserted_pair() -> (Vec<String>, Vec<String>) {
    let left = paragraphs(80, "p");
    let mut right = left.clone();
    right.insert(15, long_paragraph(420));
    (left, right)
}

/// The file chooser itself needs a screen; a thread of the test stands in for it.
#[test]
fn the_file_chosen_in_the_chooser_is_taken_for_its_side_and_a_cancelled_one_changes_nothing() {
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let (old, new) = (
        PathBuf::from(test_path!("/a.pdf")),
        PathBuf::from(test_path!("/b.pdf")),
    );
    let mut dialog = DiffDialog::new(Some(old.clone()), None);
    let pick = |dialog: &mut DiffDialog, side, picked: Option<PathBuf>| {
        let (answer, wait) = std::sync::mpsc::channel();
        let task = Background::spawn("test-picker", &ctx, move || wait.recv().expect("an answer"));
        dialog.picking = Some((side, task));
        dialog.poll();
        assert!(dialog.picking(), "still open");
        answer.send(picked).expect("the chooser is open");
        repaints.wait_until("the end of the chooser", || {
            ctx.run_ui(egui::RawInput::default(), |_| {})
                .drop_without_applying_deltas();
            dialog.poll();
            !dialog.picking()
        });
    };
    pick(&mut dialog, Side::Right, Some(new.clone()));
    assert_eq!(dialog.path(Side::Left), Some(&old));
    assert_eq!(dialog.path(Side::Right), Some(&new));
    pick(&mut dialog, Side::Left, None);
    assert_eq!(dialog.path(Side::Left), Some(&old));
}

#[test]
fn start_diff_opens_both_documents_in_a_focused_comparison_tab() {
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
    assert_eq!(tabs.len(), 1, "the start page made room");
    assert_eq!(state.focus, Some(tabs[0]));
    let d = diff(&state, tabs[0]);
    let path = |id| state.docs.get(id).expect("doc").path().to_path_buf();
    assert_eq!(path(d.left.doc), PathBuf::from(test_path!("/old.pdf")));
    assert_eq!(path(d.right.doc), PathBuf::from(test_path!("/new.pdf")));
    assert!(d.job.is_some(), "the comparison runs");
    let title = crate::windows::tab_title(&state, tabs[0]);
    assert!(
        title.contains("old.pdf") && title.contains("new.pdf"),
        "{title}"
    );
    assert!(d.to_session(&state.docs).is_some_and(|s| s
        == SessionTab::Diff {
            left: PathBuf::from(test_path!("/old.pdf")),
            right: PathBuf::from(test_path!("/new.pdf")),
        }));
}

#[test]
fn an_open_document_is_shared_and_closing_the_tab_releases_it() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(
        &mut state,
        Action::OpenFiles(vec![refdesk_core::OpenTarget::parse(test_path!(
            "/old.pdf"
        ))]),
        &ctx,
    );
    let (pdf, p) = state.focused_pdf().expect("pdf tab");
    let shared = p.doc;
    dispatch(
        &mut state,
        Action::StartDiff {
            left: PathBuf::from(test_path!("/old.pdf")),
            right: PathBuf::from(test_path!("/new.pdf")),
        },
        &ctx,
    );
    let tab = state.focus.expect("comparison");
    assert_eq!(state.docs.len(), 2);
    assert_eq!(diff(&state, tab).left.doc, shared);
    let right = diff(&state, tab).right.doc;

    // The comparison still uses the shared document after its own tab is closed.
    dispatch(&mut state, Action::CloseTab(pdf), &ctx);
    assert!(state.docs.get(shared).is_some());
    // Opening it again adds a tab on the same document instead of opening it twice.
    dispatch(
        &mut state,
        Action::OpenFiles(vec![refdesk_core::OpenTarget::parse(test_path!(
            "/old.pdf"
        ))]),
        &ctx,
    );
    let (again, p) = state.focused_pdf().expect("pdf tab");
    assert_eq!(p.doc, shared);
    assert_eq!(state.docs.len(), 2);

    dispatch(&mut state, Action::CloseTab(tab), &ctx);
    assert!(
        state.docs.get(right).is_none(),
        "only the comparison used it"
    );
    assert!(state.docs.get(shared).is_some(), "a pdf tab still shows it");
    dispatch(&mut state, Action::CloseTab(again), &ctx);
    assert_eq!(state.docs.len(), 0);
}

#[test]
fn a_file_compared_with_itself_has_no_changes() {
    let f = write(&paragraphs(8, "s"), "wp62-same");
    let path = f.path().to_path_buf();
    let mut fx = start(&path, &path, vec![f]);
    assert_eq!(fx.state.docs.len(), 1);
    let result = fx.result();
    assert!(result.changes.is_empty());
    assert_eq!(fx.diff().phase(&fx.state.docs), Phase::Done(result));
    assert_eq!(
        fx.diff_mut().go_to_change(&DiffResult::default(), true),
        NavOutcome::NoChanges
    );
    fx.frame();
    let tab = fx.tab;
    fx.dispatch(Action::CloseTab(tab));
    assert_eq!(fx.state.docs.len(), 0);
    assert!(!fx.files.is_empty());
}

#[test]
fn an_inserted_paragraph_is_one_addition_marked_on_the_right() {
    let (left, right) = inserted_pair();
    let mut fx = compare(&left, &right);
    let result = fx.result();
    assert_eq!((result.added, result.removed, result.modified), (1, 0, 0));
    let change = &result.changes[0];
    assert_eq!(change.kind, ChangeKind::Added);

    fx.lay_out(VIEWPORT);
    assert_eq!(
        fx.diff_mut().go_to_change(&result, true),
        NavOutcome::Moved(0)
    );
    let p = &fx.diff().right;
    let layout = p.ui.layout().expect("laid out");
    let placed = mark_rects(layout, p.ui.scroll(), p.ui.viewport(), |page| {
        result.marks(Side::Right, page)
    });
    assert!(
        placed
            .iter()
            .any(|m| m.kind == MarkKind::Added && m.change == 0),
        "{placed:?}"
    );
    let page = change.anchor.1.page;
    assert!(
        result
            .marks(Side::Right, page)
            .iter()
            .any(|m| m.kind == MarkKind::Added)
    );
    assert!(
        result
            .marks(Side::Left, change.anchor.0.page)
            .iter()
            .all(|m| m.kind != MarkKind::Added)
    );
}

#[test]
fn next_and_previous_change_move_both_views_to_the_anchor() {
    let mut left = paragraphs(60, "p");
    let mut right = left.clone();
    right.insert(12, long_paragraph(60));
    // A changed word further on.
    left[30] = left[30].replacen("engine", "motor", 1);
    if left[30] == right[31] {
        left[30] = format!("{} extra", left[30]);
    }
    let mut fx = compare(&left, &right);
    let result = fx.result();
    assert_eq!(result.changes.len(), 2, "{:?}", result.changes);
    fx.lay_out(VIEWPORT);

    let check_at = |fx: &Fixture, i: usize| {
        for side in [Side::Left, Side::Right] {
            let sizes = page_sizes(&result, side);
            let at = stacked_y(sizes, fx.at_line(side, CHANGE_LINE));
            let want = stacked_y(sizes, pick(result.changes[i].anchor, side));
            assert!(
                (at - want).abs() < 0.5,
                "change {i} {side:?}: {at} vs {want}"
            );
        }
    };
    let d = fx.diff_mut();
    assert_eq!(d.go_to_change(&result, true), NavOutcome::Moved(0));
    check_at(&fx, 0);
    assert_eq!(
        fx.diff_mut().go_to_change(&result, true),
        NavOutcome::Moved(1)
    );
    check_at(&fx, 1);
    let anchors = (fx.diff().left.view.anchor, fx.diff().right.view.anchor);
    assert_eq!(fx.diff_mut().go_to_change(&result, true), NavOutcome::AtEnd);
    assert_eq!(fx.diff().notice, Some("diff.last_change"));
    assert_eq!(fx.diff().current, Some(1));
    assert_eq!(
        (fx.diff().left.view.anchor, fx.diff().right.view.anchor),
        anchors
    );
    assert_eq!(
        fx.diff_mut().go_to_change(&result, false),
        NavOutcome::Moved(0)
    );
    check_at(&fx, 0);
    assert_eq!(
        fx.diff_mut().go_to_change(&result, false),
        NavOutcome::AtEnd
    );
    assert_eq!(fx.diff().notice, Some("diff.first_change"));

    // After scrolling away by hand, "next" counts from where the view is.
    fx.scroll(Side::Left, 100_000.0);
    assert_eq!(
        fx.diff_mut().go_to_change(&result, false),
        NavOutcome::Moved(1)
    );
}

#[test]
fn synchronized_scrolling_follows_the_moved_side() {
    let (left, right) = inserted_pair();
    let mut fx = compare(&left, &right);
    let result = fx.result();
    fx.lay_out(VIEWPORT);
    let d = fx.diff_mut();
    d.follow(Side::Left, Some(&result), false);

    // Far into the document, past the inserted paragraph.
    fx.scroll(Side::Left, 4000.0);
    assert!(fx.diff_mut().follow(Side::Left, Some(&result), false));
    let from = fx.at_line(Side::Left, SYNC_LINE);
    let want = result.map_location(Side::Left, from);
    let got = fx.at_line(Side::Right, SYNC_LINE);
    let rs = &result.right_page_sizes;
    assert!(
        (stacked_y(rs, got) - stacked_y(rs, want)).abs() < 0.5,
        "{got:?} vs {want:?}"
    );
    // The right document has the inserted paragraph (most of a page) before this place.
    let ls = &result.left_page_sizes;
    let ahead = stacked_y(rs, got) - stacked_y(ls, from);
    assert!(ahead > 400.0, "the right side is further on by {ahead} pt");

    // The follower does not push back: neither the same driver nor the other side moves
    // anything when nothing was scrolled.
    let before = (fx.diff().left.view.anchor, fx.diff().right.view.anchor);
    assert!(!fx.diff_mut().follow(Side::Left, Some(&result), false));
    assert!(!fx.diff_mut().follow(Side::Right, Some(&result), false));
    assert_eq!(
        (fx.diff().left.view.anchor, fx.diff().right.view.anchor),
        before
    );

    // Scrolling the right side moves the left one back the corresponding amount.
    fx.scroll(Side::Right, -3000.0);
    assert!(fx.diff_mut().follow(Side::Right, Some(&result), false));
    let from = fx.at_line(Side::Right, SYNC_LINE);
    let want = result.map_location(Side::Right, from);
    let got = fx.at_line(Side::Left, SYNC_LINE);
    assert!((stacked_y(ls, got) - stacked_y(ls, want)).abs() < 0.5);
}

#[test]
fn without_synchronized_scrolling_the_other_side_stays() {
    let (left, right) = inserted_pair();
    let mut fx = compare(&left, &right);
    let result = fx.result();
    fx.lay_out(VIEWPORT);
    fx.diff_mut().set_sync(false, Some(&result));
    fx.diff_mut().follow(Side::Left, Some(&result), false);
    let right_before = fx.diff().right.view.anchor;
    fx.scroll(Side::Left, 5000.0);
    assert!(!fx.diff_mut().follow(Side::Left, Some(&result), false));
    assert_eq!(fx.diff().right.view.anchor, right_before);

    // Turning it on again aligns the other side at once.
    fx.diff_mut().set_sync(true, Some(&result));
    let want = result.map_location(Side::Left, fx.at_line(Side::Left, SYNC_LINE));
    let got = fx.at_line(Side::Right, SYNC_LINE);
    let rs = &result.right_page_sizes;
    assert!((stacked_y(rs, got) - stacked_y(rs, want)).abs() < 0.5);
}

#[test]
fn the_zoom_follows_the_driver_while_synchronized() {
    let (left, right) = inserted_pair();
    let mut fx = compare(&left, &right);
    fx.result();
    fx.lay_out(VIEWPORT);
    let info = fx.doc(Side::Right).info();
    let d = fx.diff_mut();
    d.left.view.zoom = ZoomMode::Custom(2.0);
    assert!(d.sync_zoom(Side::Left, info.as_deref()));
    assert_eq!(d.right.view.zoom, ZoomMode::Custom(2.0));
    let scale = d.right.ui.layout().expect("laid out").scale();
    assert!((scale - 2.0 * refdesk_core::layout::PIXELS_PER_POINT_AT_100).abs() < 1e-4);
    assert!(!d.sync_zoom(Side::Left, info.as_deref()));
}

#[test]
fn changing_the_options_compares_again_and_swapping_exchanges_the_kinds() {
    let (left, right) = inserted_pair();
    let mut fx = compare(&left, &right);
    let first = fx.result();
    assert_eq!((first.added, first.removed), (1, 0));
    let tab = fx.tab;

    let options = DiffOptions {
        ignore_case: true,
        ..DiffOptions::default()
    };
    fx.dispatch(Action::SetDiffOptions { tab, options });
    assert_eq!(fx.diff().options, options);
    assert!(fx.diff().job.is_some() && fx.diff().outcome.is_none());
    let again = fx.result();
    assert_eq!((again.added, again.removed), (1, 0));
    // The same options do not start another run.
    fx.dispatch(Action::SetDiffOptions { tab, options });
    assert!(fx.diff().job.is_none());

    let (l, r) = (fx.diff().left.doc, fx.diff().right.doc);
    fx.dispatch(Action::SwapDiffSides(tab));
    assert_eq!((fx.diff().left.doc, fx.diff().right.doc), (r, l));
    let swapped = fx.result();
    assert_eq!((swapped.added, swapped.removed), (0, 1));
    assert_eq!(swapped.changes[0].kind, ChangeKind::Removed);
}

#[test]
fn cancelling_stops_the_comparison_and_it_can_run_again() {
    let (left, right) = inserted_pair();
    let mut fx = compare(&left, &right);
    let tab = fx.tab;
    fx.dispatch(Action::CancelDiff(tab));
    assert_eq!(fx.diff().phase(&fx.state.docs), Phase::Cancelled);
    fx.frame();
    fx.dispatch(Action::RerunDiff(tab));
    assert!(matches!(fx.diff().phase(&fx.state.docs), Phase::Running(_)));
    assert!(fx.finish().is_ok());
}

#[test]
fn a_reloaded_document_makes_the_result_stale() {
    let (left, right) = inserted_pair();
    let mut fx = compare(&left, &right);
    fx.result();
    assert!(fx.diff().fresh_result(&fx.state.docs).is_some());
    let doc = fx.doc(Side::Left);
    let old = doc.info().expect("info").generation;
    doc.reload();
    fx.wait_until("the reload", |_| {
        doc.info().is_some_and(|i| i.generation != old)
    });
    assert_eq!(fx.diff().phase(&fx.state.docs), Phase::Stale);
    assert!(fx.diff().fresh_result(&fx.state.docs).is_none());
    fx.frame();
    // Comparing again gives a fresh result.
    let tab = fx.tab;
    fx.dispatch(Action::RerunDiff(tab));
    fx.result();
    assert!(fx.diff().fresh_result(&fx.state.docs).is_some());
}

#[test]
fn a_missing_file_ends_in_an_error_message() {
    let f = write(&paragraphs(3, "m"), "wp62-missing");
    let path = f.path().to_path_buf();
    let mut fx = start(Path::new(test_path!("/does/not/exist.pdf")), &path, vec![f]);
    fx.frame();
    let outcome = fx.finish();
    let message = outcome.expect_err("an error");
    assert!(message.contains("exist.pdf"), "{message}");
    assert!(matches!(fx.diff().phase(&fx.state.docs), Phase::Failed(_)));
    for _ in 0..2 {
        assert!(fx.frame().is_empty());
    }
}

#[test]
fn a_comparison_tab_draws_while_running_finished_and_failed() {
    let (left, right) = inserted_pair();
    let mut fx = compare(&left, &right);
    // Running (the first frames come before the documents are even open).
    for _ in 0..2 {
        assert!(fx.frame().is_empty(), "nothing was clicked");
    }
    fx.result();
    // Finished: drawing lays both views out and keeps them aligned.
    for _ in 0..3 {
        assert!(fx.frame().is_empty(), "nothing was clicked");
    }
    let d = fx.diff();
    assert!(d.left.ui.layout().is_some() && d.right.ui.layout().is_some());
    let result = d.result().expect("result").clone();
    let tab = fx.tab;
    fx.dispatch(Action::NextChange(tab));
    assert_eq!(fx.diff().current, Some(0));
    for _ in 0..2 {
        assert!(fx.frame().is_empty());
    }
    // The drawn frames did not move the views away from the change.
    let at = stacked_y(
        &result.right_page_sizes,
        fx.at_line(Side::Right, CHANGE_LINE),
    );
    let want = stacked_y(&result.right_page_sizes, result.changes[0].anchor.1);
    assert!((at - want).abs() < 0.5, "{at} vs {want}");
    fx.dispatch(Action::PrevChange(tab));
    assert_eq!(fx.diff().notice, Some("diff.first_change"));

    // A status bar line for the comparison.
    let text = status_text(fx.diff(), &fx.state.docs);
    assert_eq!(text, counts_text(&result));
}

#[test]
fn change_navigation_commands_need_a_comparison_tab_with_changes() {
    let find = |id: &str| commands::command(id).expect("command");
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    for id in ["diff.next_change", "diff.prev_change"] {
        assert!(!(find(id).enabled)(&state), "{id} without a tab");
    }
    dispatch(
        &mut state,
        Action::OpenFiles(vec![refdesk_core::OpenTarget::parse(test_path!("/a.pdf"))]),
        &ctx,
    );
    for id in ["diff.next_change", "diff.prev_change"] {
        assert!(!(find(id).enabled)(&state), "{id} on a pdf tab");
        assert_eq!(find(id).run(&state), None);
    }
    assert_eq!(find("diff.start").run(&state), Some(Action::ShowDiffDialog));

    let (left, right) = inserted_pair();
    let mut fx = compare(&left, &right);
    assert!(
        !(find("diff.next_change").enabled)(&fx.state),
        "still running"
    );
    fx.result();
    let tab = fx.tab;
    assert_eq!(
        find("diff.next_change").run(&fx.state),
        Some(Action::NextChange(tab))
    );
    assert_eq!(
        find("diff.prev_change").run(&fx.state),
        Some(Action::PrevChange(tab))
    );
}

#[test]
fn the_dialog_opens_with_the_focused_document_on_the_left() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(
        &mut state,
        Action::OpenFiles(vec![refdesk_core::OpenTarget::parse(test_path!("/a.pdf"))]),
        &ctx,
    );
    dispatch(&mut state, Action::ShowDiffDialog, &ctx);
    let dialog = state.diff_dialog.as_ref().expect("dialog");
    assert_eq!(dialog.left, Some(PathBuf::from(test_path!("/a.pdf"))));
    assert_eq!(dialog.right, None);
    // Drawing the window with the dialog does not panic.
    let mut queue = Vec::new();
    ctx.run_ui(egui::RawInput::default(), |ui| {
        crate::windows::show_window(ui, &mut state, 0, &mut queue);
    })
    .drop_without_applying_deltas();
    assert!(state.diff_dialog.is_some());
}

// --------------------------------------------------------------------------------------------
// Change list and position strips (WP-63)
// --------------------------------------------------------------------------------------------

/// Like [`write`], with a table of contents: "1 First" on the first page, "2 Second" on the
/// third.
fn write_with_contents(paras: &[String], stem: &str) -> TempPdf {
    flow_document(paras, &FlowOptions::default())
        .outline_leaf("1 First", 1, 0.0)
        .outline_leaf("2 Second", 3, 0.0)
        .write_temp(stem)
}

/// Two documents with contents and a few changes spread over them.
fn changed_pair() -> (Vec<String>, Vec<String>) {
    let mut left = paragraphs(60, "p");
    let mut right = left.clone();
    right.insert(12, long_paragraph(60));
    left[30] = left[30].replacen("engine", "motor", 1);
    right.remove(50);
    (left, right)
}

fn compare_with_contents(left: &[String], right: &[String]) -> Fixture {
    let lf = write_with_contents(left, "wp63-left");
    let rf = write_with_contents(right, "wp63-right");
    let (l, r) = (lf.path().to_path_buf(), rf.path().to_path_buf());
    start(&l, &r, vec![lf, rf])
}

#[test]
fn the_change_list_groups_by_the_contents_of_the_real_documents() {
    let (left, right) = changed_pair();
    let mut fx = compare_with_contents(&left, &right);
    let result = fx.result();
    assert!(result.changes.len() >= 3, "{:?}", result.changes);
    // Drawing prepares the list.
    for _ in 0..2 {
        fx.frame();
    }
    let d = fx.diff();
    let grouping = d.changes.grouping().expect("prepared");
    let outline = |side| {
        fx.doc(side)
            .info()
            .map(|i| i.outline.clone())
            .expect("outline")
    };
    assert_eq!(outline(Side::Left).items.len(), 2);
    let expected =
        changes::group_changes(&result.changes, &outline(Side::Left), &outline(Side::Right));
    assert_eq!(grouping.groups, expected.groups);
    assert!(
        grouping.groups.iter().all(|g| matches!(
            g.key,
            changes::GroupKey::Section(_) | changes::GroupKey::Start
        )),
        "{:?}",
        grouping.groups
    );
    // Every change is in a group and the rows hold each of them once.
    let rows = fx.diff_mut().changes.rows();
    for i in 0..result.changes.len() as u32 {
        assert!(changes::row_of_change(&rows, i).is_some(), "change {i}");
    }
}

#[test]
fn clicking_a_row_moves_both_views_and_makes_it_the_current_change() {
    let (left, right) = changed_pair();
    let mut fx = compare(&left, &right);
    let result = fx.result();
    let last = result.changes.len() - 1;
    assert!(last >= 1);
    fx.lay_out(VIEWPORT);
    let tab = fx.tab;

    // The click of a row is this action; it goes where F7 goes.
    fx.dispatch(Action::GoToChange { tab, index: last });
    assert_eq!(fx.diff().current, Some(last));
    for side in [Side::Left, Side::Right] {
        let sizes = page_sizes(&result, side);
        let at = stacked_y(sizes, fx.at_line(side, CHANGE_LINE));
        let want = stacked_y(sizes, pick(result.changes[last].anchor, side));
        assert!((at - want).abs() < 0.5, "{side:?}: {at} vs {want}");
    }
    // Previous change continues from the clicked one.
    fx.dispatch(Action::PrevChange(tab));
    assert_eq!(fx.diff().current, Some(last - 1));
    // A change that does not exist is ignored.
    fx.dispatch(Action::GoToChange { tab, index: 9999 });
    assert_eq!(fx.diff().current, Some(last - 1));
}

#[test]
fn a_row_cannot_be_used_once_the_result_is_stale() {
    let (left, right) = inserted_pair();
    let mut fx = compare(&left, &right);
    fx.result();
    let doc = fx.doc(Side::Right);
    let old = doc.info().expect("info").generation;
    doc.reload();
    fx.wait_until("the reload", |_| {
        doc.info().is_some_and(|i| i.generation != old)
    });
    let tab = fx.tab;
    fx.dispatch(Action::GoToChange { tab, index: 0 });
    assert_eq!(fx.diff().current, None);
}

#[test]
fn moving_with_f7_unfolds_the_group_and_targets_the_row() {
    let (left, right) = changed_pair();
    let mut fx = compare(&left, &right);
    let result = fx.result();
    fx.lay_out(VIEWPORT);
    for _ in 0..2 {
        fx.frame();
    }
    let tab = fx.tab;
    // Fold the group the second change is in.
    let group = fx
        .diff()
        .changes
        .grouping()
        .and_then(|g| g.group_of(1))
        .expect("group");
    fx.diff_mut().changes.toggle_fold(group);
    assert!(changes::row_of_change(&fx.diff_mut().changes.rows(), 1).is_none());

    fx.dispatch(Action::NextChange(tab));
    fx.dispatch(Action::NextChange(tab));
    assert_eq!(fx.diff().current, Some(1));
    // The list notices on its next draw: the row comes back and is scrolled to.
    let current = fx.diff().current;
    fx.diff_mut().changes.note_current(current);
    assert_eq!(fx.diff().changes.pending_scroll(), Some(1));
    assert!(!fx.diff().changes.is_folded(group));
    assert!(changes::row_of_change(&fx.diff_mut().changes.rows(), 1).is_some());
    // Drawing uses the request up.
    fx.frame();
    assert_eq!(fx.diff().changes.pending_scroll(), None);
    assert!(!fx.diff().changes.is_folded(group));
    assert_eq!(
        result.changes.len(),
        fx.diff()
            .changes
            .grouping()
            .map_or(0, |g| g.groups.iter().map(|g| g.changes.len()).sum())
    );
}

#[test]
fn the_panel_toggles_and_the_kind_filter_only_touches_the_list() {
    let (left, right) = inserted_pair();
    let mut fx = compare(&left, &right);
    fx.result();
    for _ in 0..2 {
        assert!(fx.frame().is_empty());
    }
    let tab = fx.tab;
    assert!(fx.diff().changes.open, "open by default");
    fx.dispatch(Action::ToggleChangesPanel(tab));
    assert!(!fx.diff().changes.open);
    // The strips still have their data while the panel is closed.
    for _ in 0..2 {
        assert!(fx.frame().is_empty());
    }
    assert!(fx.diff().changes.overview().is_some());
    fx.dispatch(Action::ToggleChangesPanel(tab));
    assert!(fx.diff().changes.open);

    // Switching every kind off empties the list but not the marks or the counts.
    for kind in changes::KINDS {
        fx.diff_mut().changes.toggle_kind(kind);
    }
    assert!(fx.diff_mut().changes.rows().is_empty());
    for _ in 0..2 {
        assert!(fx.frame().is_empty());
    }
    let result = fx.result();
    assert_eq!((result.added, result.removed, result.modified), (1, 0, 0));
    assert!(!result.right_marks.iter().all(Vec::is_empty));
}

#[test]
fn the_change_list_draws_while_running_finished_without_changes_and_stale() {
    // Running, then finished with changes.
    let (left, right) = inserted_pair();
    let mut fx = compare(&left, &right);
    for _ in 0..2 {
        assert!(fx.frame().is_empty());
    }
    fx.result();
    for _ in 0..3 {
        assert!(fx.frame().is_empty());
    }
    assert!(fx.diff().changes.grouping().is_some());
    // Stale: the list stays, dimmed.
    let doc = fx.doc(Side::Left);
    let old = doc.info().expect("info").generation;
    doc.reload();
    fx.wait_until("the reload", |_| {
        doc.info().is_some_and(|i| i.generation != old)
    });
    assert_eq!(fx.diff().phase(&fx.state.docs), Phase::Stale);
    for _ in 0..2 {
        assert!(fx.frame().is_empty(), "a stale list cannot be clicked");
    }
    // Cancelled: nothing to list.
    let tab = fx.tab;
    fx.dispatch(Action::CancelDiff(tab));
    for _ in 0..2 {
        assert!(fx.frame().is_empty());
    }

    // A file against itself: no differences.
    let f = write(&paragraphs(8, "s"), "wp63-same");
    let path = f.path().to_path_buf();
    let mut same = start(&path, &path, vec![f]);
    same.result();
    for _ in 0..3 {
        assert!(same.frame().is_empty());
    }
    assert_eq!(
        same.diff().changes.grouping().map(|g| g.groups.len()),
        Some(0)
    );
    assert!(same.diff_mut().changes.rows().is_empty());
}

#[test]
fn a_click_on_a_strip_scrolls_that_view_to_the_place() {
    let (left, right) = inserted_pair();
    let mut fx = compare(&left, &right);
    let result = fx.result();
    for _ in 0..2 {
        fx.frame();
    }
    fx.lay_out(VIEWPORT);
    let overview = fx.diff().changes.overview().expect("overview");
    for side in [Side::Left, Side::Right] {
        let extent = overview.extent(side);
        for fraction in [0.1_f32, 0.5, 0.9] {
            let want = extent.location_at(fraction);
            let pdf = fx.diff_mut().side_mut(side);
            center_on(pdf, want);
            let sizes = page_sizes(&result, side);
            let at = fx.at_line(side, STRIP_LINE);
            let got = extent.fraction(at);
            assert!(
                (got - fraction).abs() < 0.01,
                "{side:?} {fraction}: scrolled to {got} ({at:?}, wanted {want:?}, {} pages)",
                sizes.len()
            );
        }
    }
    // The right strip has the addition; the left one has nothing (it is only in the right).
    assert_eq!(overview.points(Side::Right).len(), 1);
    assert!(overview.points(Side::Left).is_empty());
    let right_extent = overview.extent(Side::Right);
    let point = overview.points(Side::Right)[0];
    let want = right_extent.fraction(result.changes[0].anchor.1);
    assert_eq!(point.fraction, want);
    // A view that is not laid out does not move.
    let mut fresh = DiffTab::new(
        side_tab(DocId::for_test(1), PathBuf::from(test_path!("/a.pdf"))),
        side_tab(DocId::for_test(2), PathBuf::from(test_path!("/b.pdf"))),
    );
    assert!(!center_on(&mut fresh.left, Location::new(0, 0.0, 100.0)));
}

#[test]
fn copying_in_a_comparison_tab_takes_the_text_of_the_side_in_use() {
    use refdesk_core::{Selection, TextPos};
    let left = paragraphs(6, "p");
    let right = paragraphs(6, "q");
    let mut fx = compare(&left, &right);
    fx.result();
    let tab = fx.tab;
    let find = |id: &str| commands::command(id).expect("command");
    let select = |fx: &mut Fixture, side: Side| {
        fx.diff_mut()
            .side_mut(side)
            .ui
            .selection
            .set_for_test(Selection {
                anchor: TextPos { page: 0, ch: 0 },
                focus: TextPos { page: 0, ch: 14 },
            });
    };
    assert!(!(find("edit.copy").enabled)(&fx.state), "nothing selected");

    // Selected on the right while the left is in use: nothing to copy.
    select(&mut fx, Side::Right);
    fx.diff_mut().active = Side::Left;
    assert!(!(find("edit.copy").enabled)(&fx.state));
    fx.diff_mut().active = Side::Right;
    assert!((find("edit.copy").enabled)(&fx.state));
    assert_eq!(
        find("edit.copy").run(&fx.state),
        Some(Action::CopySelection(tab))
    );

    // The copy goes through a worker when the text is not extracted yet: wait for it.
    fx.dispatch(Action::CopySelection(tab));
    let copied = copied_text(&mut fx);
    assert!(copied.contains("q0"), "{copied:?}");
    assert!(!copied.contains("p0"), "{copied:?}");

    // The same selection on the left, in use now, copies the left text.
    select(&mut fx, Side::Left);
    fx.diff_mut().active = Side::Left;
    fx.dispatch(Action::CopySelection(tab));
    let copied = copied_text(&mut fx);
    assert!(copied.contains("p0"), "{copied:?}");
    assert!(!copied.contains("q0"), "{copied:?}");
}

/// Runs frames until the platform is asked to copy some text, and returns it.
fn copied_text(fx: &mut Fixture) -> String {
    let mut text = None;
    let ctx = fx.ctx.clone();
    fx.repaints.wait_until("the copied text", || {
        let output = ctx.run_ui(egui::RawInput::default(), |_| {});
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(t) = command {
                text = Some(t.clone());
            }
        }
        output.drop_without_applying_deltas();
        text.is_some()
    });
    text.unwrap_or_default()
}

#[test]
fn the_changes_command_belongs_to_comparison_tabs() {
    let find = |id: &str| commands::command(id).expect("command");
    let toggle = find("diff.toggle_changes");
    assert_eq!(toggle.menu, commands::MenuGroup::View);
    assert_eq!(
        toggle.shortcut,
        Some(egui::KeyboardShortcut::new(
            egui::Modifiers::NONE,
            egui::Key::F8
        ))
    );
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    assert!(!(toggle.enabled)(&state), "no tab");
    assert_eq!(toggle.run(&state), None);
    dispatch(
        &mut state,
        Action::OpenFiles(vec![refdesk_core::OpenTarget::parse(test_path!("/a.pdf"))]),
        &ctx,
    );
    assert!(!(toggle.enabled)(&state), "a pdf tab");
    assert_eq!(toggle.run(&state), None);

    let (left, right) = inserted_pair();
    let fx = compare(&left, &right);
    // Usable even while the comparison still runs.
    assert!((toggle.enabled)(&fx.state));
    assert_eq!(
        toggle.run(&fx.state),
        Some(Action::ToggleChangesPanel(fx.tab))
    );
}

// --------------------------------------------------------------------------------------------
// Excluded margins (DIFF-11)
// --------------------------------------------------------------------------------------------

fn top(v: f32) -> Margins {
    Margins {
        top: v,
        ..Margins::default()
    }
}

#[test]
fn dragging_a_margin_does_not_compare_until_it_is_let_go_or_stands_still() {
    let applied = Margins::default();
    let mut edit = MarginEdit::new(applied);
    assert_eq!(edit.due(applied, 1.0), None, "nothing changed");
    edit.dragging = true;
    assert!(edit.set(MarginSide::Top, 0.06, 1.0));
    assert!(edit.is_pending(applied));
    // Each change of the value starts the wait again.
    assert_eq!(edit.due(applied, 1.0), None);
    assert!(edit.set(MarginSide::Top, 0.065, 1.2));
    assert_eq!(edit.due(applied, 1.5), None, "0.3 s after the last change");
    assert!(
        edit.wait(applied, 1.5)
            .is_some_and(|w| (w - 0.1).abs() < 1e-9)
    );
    assert_eq!(edit.due(applied, 1.6), Some(top(0.065)));
    // Let go before that: at once.
    edit.set(MarginSide::Top, 0.07, 2.0);
    assert_eq!(edit.due(applied, 2.0), None);
    edit.dragging = false;
    assert_eq!(edit.due(applied, 2.0), Some(top(0.07)));
    assert_eq!(edit.wait(applied, 2.0), None, "nothing to wait for");
}

#[test]
fn the_same_margins_never_compare_again() {
    let applied = top(0.06);
    let mut edit = MarginEdit::new(applied);
    edit.dragging = true;
    assert!(!edit.set(MarginSide::Top, 0.06, 1.0), "no change");
    assert!(!edit.set(MarginSide::Top, 0.0612, 1.0), "snaps to the same");
    assert_eq!(edit.due(applied, 9.0), None);
    // Away and back to the margins in use before the comparison started again.
    assert!(edit.set(MarginSide::Top, 0.1, 2.0));
    assert!(edit.set(MarginSide::Top, 0.06, 2.1));
    edit.dragging = false;
    assert_eq!(edit.due(applied, 3.0), None);
    // Following the options in use (changed from outside) drops what was pending.
    edit.set(MarginSide::Left, 0.2, 4.0);
    edit.follow(applied);
    assert!(!edit.is_pending(applied));
    // "Reset all" goes to zero in one step, once.
    assert!(edit.reset(5.0));
    assert!(!edit.reset(5.1));
    assert_eq!(edit.due(applied, 5.1), Some(Margins::default()));
}

#[test]
fn values_of_the_controls_are_snapped_and_limited() {
    let mut edit = MarginEdit::new(Margins::default());
    edit.set(MarginSide::Bottom, 0.0537, 0.0);
    assert!((edit.shown().bottom - 0.055).abs() < 1e-6);
    edit.set(MarginSide::Left, 0.9, 0.0);
    assert_eq!(edit.shown().left, MAX_MARGIN);
    edit.set(MarginSide::Right, -0.2, 0.0);
    assert_eq!(edit.shown().right, 0.0);
    edit.set(MarginSide::Right, f32::NAN, 0.0);
    assert_eq!(edit.shown().right, 0.0);
}

#[test]
fn the_pages_show_bands_while_setting_and_lines_afterwards() {
    let none = Margins::default();
    let m = top(0.1);
    let settled = MarginEdit::new(m);
    // In use, options closed: only lines, and only with the guides on.
    assert_eq!(
        margin_paint(&settled, m, true),
        Some(MarginPaint {
            margins: m,
            fill: false
        })
    );
    assert_eq!(margin_paint(&settled, m, false), None);
    // Nothing set: nothing to draw.
    assert_eq!(margin_paint(&MarginEdit::new(none), none, true), None);
    // The controls are ahead of the comparison: bands, guides or not.
    let mut dragged = MarginEdit::new(none);
    dragged.set(MarginSide::Top, 0.1, 0.0);
    let paint = margin_paint(&dragged, none, false).expect("painted");
    assert!(paint.fill && paint.margins == m);
    // The options are open: bands too.
    let mut open = MarginEdit::new(m);
    open.open = true;
    assert!(margin_paint(&open, m, false).is_some_and(|p| p.fill));
    // Dragged down to nothing: nothing.
    let mut cleared = MarginEdit::new(m);
    cleared.reset(0.0);
    assert_eq!(margin_paint(&cleared, m, true), None);
}

#[test]
fn bands_follow_each_pages_size_zoom_and_scroll() {
    let sizes = vec![Size::new(600.0, 800.0), Size::new(300.0, 400.0)];
    let viewport = Size::new(700.0, 1500.0);
    let margins = Margins {
        top: 0.1,
        bottom: 0.05,
        left: 0.2,
        right: 0.0,
    };
    for zoom in [0.5, 1.0, 2.0] {
        let l = layout(&sizes, zoom, viewport);
        let scroll = Point::new(0.0, 0.0);
        let bands = margin_bands(&l, scroll, viewport, &margins);
        let visible = l.visible_pages(scroll, viewport);
        // Three bands per visible page; the right margin is 0.
        assert_eq!(bands.len(), 3 * visible.len() as usize);
        for (i, page) in visible.enumerate() {
            let pr = l.page_rect(page);
            let (w, h) = (pr.width(), pr.height());
            let of = |side| {
                bands[3 * i..3 * i + 3]
                    .iter()
                    .find(|b| b.side == side)
                    .unwrap()
                    .rect
            };
            let top_band = of(MarginSide::Top);
            assert!(close(top_band.x0, pr.x0) && close(top_band.x1, pr.x1));
            assert!(close(top_band.y0, pr.y0) && close(top_band.y1, pr.y0 + 0.1 * h));
            let bottom_band = of(MarginSide::Bottom);
            assert!(close(bottom_band.y0, pr.y1 - 0.05 * h) && close(bottom_band.y1, pr.y1));
            let left_band = of(MarginSide::Left);
            assert!(close(left_band.x0, pr.x0) && close(left_band.x1, pr.x0 + 0.2 * w));
            assert!(close(left_band.y0, top_band.y1) && close(left_band.y1, bottom_band.y0));
        }
    }
    // Scrolled down: the same bands, shifted up by the scroll.
    let l = layout(&sizes, 1.0, viewport);
    let at_top = margin_bands(&l, Point::new(0.0, 0.0), viewport, &margins);
    let scrolled = margin_bands(&l, Point::new(0.0, 100.0), viewport, &margins);
    assert!(close(scrolled[0].rect.y0, at_top[0].rect.y0 - 100.0));
    // No margins: no bands. Pages outside the viewport: none either.
    assert!(margin_bands(&l, Point::new(0.0, 0.0), viewport, &Margins::default()).is_empty());
    let small = Size::new(700.0, 100.0);
    let first_only = margin_bands(&l, Point::new(0.0, 0.0), small, &margins);
    assert_eq!(first_only.len(), 3);
}

#[test]
fn the_line_of_a_band_is_the_edge_facing_the_text() {
    let r = Rect::new(10.0, 20.0, 110.0, 70.0);
    let edge = |s| band_edge(s, r);
    assert_eq!(
        edge(MarginSide::Top),
        (Point::new(10.0, 70.0), Point::new(110.0, 70.0))
    );
    assert_eq!(
        edge(MarginSide::Bottom),
        (Point::new(10.0, 20.0), Point::new(110.0, 20.0))
    );
    assert_eq!(
        edge(MarginSide::Left),
        (Point::new(110.0, 20.0), Point::new(110.0, 70.0))
    );
    assert_eq!(
        edge(MarginSide::Right),
        (Point::new(10.0, 20.0), Point::new(10.0, 70.0))
    );
}

/// A document of `pages` pages, each with a header that differs from page to page (it starts
/// with `header`) and the same body, with `body_word` in the body of the second page.
fn margin_doc(header: &str, body_word: &str, stem: &str) -> TempPdf {
    let words = ["red", "green", "blue", "gold"];
    let mut pdf = refdesk_core::testutil::PdfBuilder::new();
    for (n, word) in words.iter().enumerate() {
        pdf = pdf.page(612.0, 792.0, |p| {
            p.text(72.0, 40.0, 10.0, &format!("{header} chapter {word} title"));
            let mid = if n == 1 { body_word } else { "steady" };
            p.text(
                72.0,
                300.0,
                10.0,
                &format!("The {mid} body text of page {n} stays here."),
            );
            p.text(
                72.0,
                400.0,
                10.0,
                &format!("A second paragraph of page {n} follows below."),
            );
        });
    }
    pdf.write_temp(stem)
}

fn compare_margin_docs() -> Fixture {
    let lf = margin_doc("Alpha", "quick", "wp64-left");
    let rf = margin_doc("Beta", "lazy", "wp64-right");
    let (l, r) = (lf.path().to_path_buf(), rf.path().to_path_buf());
    start(&l, &r, vec![lf, rf])
}

/// The text of every node of the accessibility tree of one frame.
fn tree_texts(fx: &mut Fixture) -> Vec<String> {
    fx.ctx.enable_accesskit();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            vec2(1200.0, 800.0),
        )),
        ..Default::default()
    };
    let state = &mut fx.state;
    let mut queue = Vec::new();
    let output = fx.ctx.run_ui(input, |ui| {
        crate::windows::show_window(ui, state, 0, &mut queue)
    });
    let update = output.platform_output.accesskit_update.clone();
    output.drop_without_applying_deltas();
    update
        .map(|u| u.nodes)
        .unwrap_or_default()
        .into_iter()
        .flat_map(|(_, n)| [n.label().map(str::to_owned), n.value().map(str::to_owned)])
        .flatten()
        .collect()
}

#[test]
fn changing_the_margins_compares_again_with_fewer_changes_and_says_so() {
    let mut fx = compare_margin_docs();
    let before = fx.result().changes.len();
    assert!(before >= 5, "four headers and a body change: {before}");
    let tab = fx.tab;
    let options = DiffOptions {
        margins: top(0.1),
        ..fx.diff().options
    };
    fx.dispatch(Action::SetDiffOptions { tab, options });
    assert!(fx.diff().job.is_some(), "compares again");
    assert_eq!(fx.diff().margins.shown(), top(0.1), "the controls follow");
    let after = fx.result();
    assert_eq!(after.changes.len(), 1, "{:?}", after.changes);
    assert_eq!(after.changes[0].kind, ChangeKind::Modified);
    // The same margins again do not start another comparison.
    fx.dispatch(Action::SetDiffOptions { tab, options });
    assert!(fx.diff().job.is_none());

    // The summary of the change list names the margins; the panel is open.
    for _ in 0..2 {
        fx.frame();
    }
    let want = changes::margins_summary(&top(0.1)).expect("summary");
    assert!(want.contains("10%"), "{want}");
    let texts = tree_texts(&mut fx);
    assert!(texts.contains(&want), "{want} not in {texts:?}");

    // Navigation still works on the shorter list.
    fx.dispatch(Action::NextChange(tab));
    assert_eq!(fx.diff().current, Some(0));
}

#[test]
fn a_frame_after_dragging_asks_to_compare_with_the_dragged_margins() {
    let mut fx = compare_margin_docs();
    fx.result();
    for _ in 0..2 {
        assert!(fx.frame().is_empty(), "nothing yet");
    }
    // While a drag is on (the control sets this each frame) nothing is asked for, but the
    // pages are drawn with the bands.
    fx.diff_mut().margins.set(MarginSide::Top, 0.1, 100.0);
    assert!(fx.diff().margins.is_pending(fx.diff().options.margins));
    let queue = fx.frame();
    // The drawing resets "dragging" because no control is being dragged: let go.
    let asked = queue.iter().find_map(|a| match a {
        Action::SetDiffOptions { options, .. } => Some(options.margins),
        _ => None,
    });
    assert_eq!(asked, Some(top(0.1)));
    // Applying it makes the frames quiet again.
    for a in queue {
        fx.dispatch(a);
    }
    fx.result();
    for _ in 0..3 {
        assert!(fx.frame().is_empty());
    }
}

#[test]
fn the_guides_command_belongs_to_comparison_tabs_and_toggles_the_lines() {
    let command = commands::command("diff.toggle_margin_guides").expect("command");
    assert_eq!(command.menu, commands::MenuGroup::View);
    assert!(command.shortcut.is_none());
    assert!(commands::in_menu(commands::MenuGroup::View).any(|c| c.id == command.id));
    let ctx = egui::Context::default();
    let state = AppState::new();
    assert!(!(command.enabled)(&state));
    assert_eq!(command.run(&state), None);
    let mut fx = compare_margin_docs();
    assert!((command.enabled)(&fx.state));
    let tab = fx.tab;
    assert_eq!(
        command.run(&fx.state),
        Some(Action::ToggleDiffMarginGuides(tab))
    );
    assert!(fx.diff().margin_guides);
    fx.dispatch(Action::ToggleDiffMarginGuides(tab));
    assert!(!fx.diff().margin_guides);
    fx.dispatch(Action::ToggleDiffMarginGuides(tab));
    assert!(fx.diff().margin_guides);
    drop(ctx);
}

#[test]
fn the_margins_are_remembered_for_new_comparisons_and_old_prefs_files_load() {
    use crate::action::scroll_tests::ScratchDir;
    let dir = ScratchDir::new("wp64-prefs");
    let lf = margin_doc("Alpha", "quick", "wp64-pl");
    let rf = margin_doc("Beta", "lazy", "wp64-pr");
    let (l, r) = (lf.path().to_path_buf(), rf.path().to_path_buf());
    let ctx = egui::Context::default();

    // A prefs file from before the item existed: a comparison starts without margins.
    let prefs_file = dir.paths().prefs_file();
    std::fs::create_dir_all(prefs_file.parent().expect("parent")).expect("mkdir");
    std::fs::write(&prefs_file, br#"{"version": 1, "scroll_speed": 3.0}"#).expect("write");
    let mut state = AppState::new();
    state.paths = Some(dir.paths());
    state.prefs = refdesk_core::Prefs::load(&prefs_file);
    let open = |state: &mut AppState| {
        dispatch(
            state,
            Action::StartDiff {
                left: l.clone(),
                right: r.clone(),
            },
            &ctx,
        );
        state.focus.expect("tab")
    };
    let tab = open(&mut state);
    assert!(diff(&state, tab).options.margins.is_zero());

    // Change them: they are in `prefs.json` at once.
    let margins = Margins {
        top: 0.06,
        bottom: 0.05,
        ..Margins::default()
    };
    let options = DiffOptions {
        margins,
        ..diff(&state, tab).options
    };
    dispatch(&mut state, Action::SetDiffOptions { tab, options }, &ctx);
    let saved = refdesk_core::Prefs::load(&prefs_file);
    assert_eq!(saved.diff_margins, margins);
    assert_eq!(saved.scroll_speed, Some(3.0), "the rest is kept");
    drop(state);

    // A new process: the next comparison starts with them, controls included.
    let mut state = AppState::new();
    state.paths = Some(dir.paths());
    state.prefs = refdesk_core::Prefs::load(&prefs_file);
    let tab = open(&mut state);
    assert_eq!(diff(&state, tab).options.margins, margins);
    assert_eq!(diff(&state, tab).margins.shown(), margins);
    assert!(!diff(&state, tab).margins.is_pending(margins));
    assert!(diff(&state, tab).job.is_some(), "and it compares with them");

    // Margins that are not allowed are cut down before they are remembered.
    let wild = DiffOptions {
        margins: Margins {
            top: 0.9,
            ..Margins::default()
        },
        ..diff(&state, tab).options
    };
    dispatch(
        &mut state,
        Action::SetDiffOptions { tab, options: wild },
        &ctx,
    );
    assert_eq!(diff(&state, tab).options.margins, top(0.4));
    assert_eq!(state.prefs.diff_margins, top(0.4));
}

#[test]
fn the_margin_controls_and_the_bands_draw_without_a_window() {
    let mut fx = compare_margin_docs();
    fx.result();
    let tab = fx.tab;
    // Set and open: bands and lines on both sides, then the lines alone.
    let options = DiffOptions {
        margins: Margins {
            top: 0.1,
            bottom: 0.1,
            left: 0.05,
            right: 0.05,
        },
        ..fx.diff().options
    };
    fx.dispatch(Action::SetDiffOptions { tab, options });
    fx.result();
    for open in [true, false] {
        fx.diff_mut().margins.open = open;
        for _ in 0..3 {
            fx.frame();
        }
    }
    fx.dispatch(Action::ToggleDiffMarginGuides(tab));
    for _ in 0..2 {
        fx.frame();
    }
}

#[test]
fn the_margin_controls_have_names_for_assistive_technology() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut edit = MarginEdit::new(Margins {
        top: 0.06,
        bottom: 0.055,
        ..Margins::default()
    });
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(400.0, 400.0),
            )),
            ..Default::default()
        },
        |ui| margin_controls(ui, &mut edit, 0.0),
    );
    let update = output.platform_output.accesskit_update.clone();
    output.drop_without_applying_deltas();
    let nodes = update.expect("accessibility update").nodes;
    let named = |name: &str| {
        nodes
            .iter()
            .filter(|(_, n)| n.label() == Some(name) || n.value() == Some(name))
            .count()
    };
    // Four controls, each with the name of its edge, and the button.
    for key in [
        "diff.margin_top",
        "diff.margin_bottom",
        "diff.margin_left",
        "diff.margin_right",
    ] {
        let name = tr(key);
        let found = nodes
            .iter()
            .any(|(_, n)| n.role() == egui::accesskit::Role::SpinButton && n.label() == Some(name));
        assert!(
            found,
            "no node named {name}: {:?}",
            nodes
                .iter()
                .map(|(_, n)| (
                    n.role(),
                    n.label().map(str::to_owned),
                    n.value().map(str::to_owned)
                ))
                .collect::<Vec<_>>()
        );
    }
    assert!(named(tr("diff.margin_reset")) >= 1);
    assert!(named(tr("diff.margins")) >= 1);
    assert!(!edit.dragging, "nothing was dragged");
}
