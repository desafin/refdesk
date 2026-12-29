use super::*;
use crate::task::Poll;
use crate::views::pdf_view::{MARGIN, PAGE_GAP};
use crate::views::test_support::watch_repaints;
use refdesk_core::testutil::{PdfBuilder, TempPdf};
use refdesk_core::{LayoutParams, ZoomMode};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Duration;

const VIEWPORT: Size = Size { w: 800.0, h: 600.0 };

/// A document opened through the engine, its page texts, and a layout of it.
struct Fixture {
    doc: DocumentHandle,
    _pdf: TempPdf,
    texts: HashMap<u32, Arc<PageText>>,
    layout: PageLayout,
    scroll: Point,
}

impl Fixture {
    fn open(builder: &PdfBuilder, stem: &str) -> (DocumentHandle, TempPdf) {
        let pdf = builder.write_temp(stem);
        (DocumentHandle::open(pdf.path(), Arc::new(|| {})), pdf)
    }

    fn new(builder: &PdfBuilder, stem: &str, zoom: f32) -> Fixture {
        let (doc, pdf) = Fixture::open(builder, stem);
        let mut texts = HashMap::new();
        for page in 0..builder.page_count() as u32 {
            texts.insert(page, doc.page_text_wait(page).expect("page text"));
        }
        let info = loop {
            if let Some(info) = doc.info() {
                break info;
            }
            // `page_text_wait` returned, so the document is open.
            std::thread::yield_now();
        };
        let layout = PageLayout::new(
            &info.page_sizes,
            LayoutParams {
                viewport: VIEWPORT,
                zoom: ZoomMode::Custom(zoom),
                gap: PAGE_GAP,
                margin: MARGIN,
                fit_page: 0,
            },
        );
        Fixture {
            doc,
            _pdf: pdf,
            texts,
            layout,
            scroll: Point::default(),
        }
    }

    fn page(&self, page: u32) -> &PageText {
        self.texts.get(&page).expect("page")
    }

    fn lookup(&self) -> impl Fn(u32) -> Option<Arc<PageText>> + '_ {
        |p| self.texts.get(&p).cloned()
    }

    /// The viewport position of a page-space point.
    fn at(&self, page: u32, x: f32, y: f32) -> Point {
        let r = self.layout.page_rect(page);
        let s = self.layout.scale();
        Point::new(r.x0 + x * s - self.scroll.x, r.y0 + y * s - self.scroll.y)
    }

    fn hit(&self, vp: Point) -> Hit {
        locate(&self.layout, self.scroll, vp).expect("hit")
    }

    /// Just inside the left edge of character `i`, at mid height (page space).
    fn left_of(&self, page: u32, i: u32) -> Point {
        let b = self.page(page).chars[i as usize].quad.bounds();
        self.at(page, b.x0 + 0.3, (b.y0 + b.y1) / 2.0)
    }

    /// Just inside the right edge of character `i`.
    fn right_of(&self, page: u32, i: u32) -> Point {
        let b = self.page(page).chars[i as usize].quad.bounds();
        self.at(page, b.x1 - 0.3, (b.y0 + b.y1) / 2.0)
    }

    fn centre_of(&self, page: u32, i: u32) -> Point {
        let b = self.page(page).chars[i as usize].quad.bounds();
        self.at(page, (b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0)
    }

    /// Index of the first character of `needle` on `page`.
    fn find(&self, page: u32, needle: &str) -> u32 {
        let all: String = self.page(page).chars.iter().map(|c| c.ch).collect();
        let byte = all.find(needle).expect("needle on the page");
        all[..byte].chars().count() as u32
    }

    /// Press at `from`, move to `to`, release; at `time`.
    fn drag(&self, st: &mut SelectionState, from: Point, to: Point, time: f64) -> Released {
        let texts = self.lookup();
        st.press(&texts, from, self.hit(from), time, false);
        st.drag_to(&texts, to, self.hit(to));
        st.release().expect("a press was in progress")
    }

    /// A click (press and release without moving) at `at`.
    fn click(&self, st: &mut SelectionState, at: Point, time: f64, shift: bool) -> Released {
        let texts = self.lookup();
        st.press(&texts, at, self.hit(at), time, shift);
        st.release().expect("a press was in progress")
    }

    fn text_of(&self, sel: &Selection) -> String {
        selection_string(sel, &self.lookup())
    }
}

fn lines_doc() -> PdfBuilder {
    PdfBuilder::new().page(612.0, 792.0, |p| {
        p.text(72.0, 100.0, 12.0, "Alpha beta gamma");
        p.text(72.0, 116.0, 12.0, "delta epsilon zeta");
        p.text(72.0, 132.0, 12.0, "eta theta iota");
        p.text(72.0, 180.0, 12.0, "See SWS_EM_01004 for details");
        p.text(72.0, 240.0, 12.0, "A long speci-");
        p.text(72.0, 256.0, 12.0, "fication of the thing.");
    })
}

fn two_pages_doc() -> PdfBuilder {
    PdfBuilder::new()
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, "First page opens here");
            p.text(72.0, 700.0, 12.0, "First page ends here");
        })
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, "Second page begins now");
            p.text(72.0, 116.0, 12.0, "and continues below");
        })
}

fn two_columns_doc() -> PdfBuilder {
    PdfBuilder::new().page(612.0, 792.0, |p| {
        // Content stream order is reading order: the left column, then the right one.
        for (i, w) in ["left one", "left two", "left three"].iter().enumerate() {
            p.text(72.0, 100.0 + 16.0 * i as f32, 12.0, w);
        }
        for (i, w) in ["right one", "right two", "right three"].iter().enumerate() {
            p.text(330.0, 100.0 + 16.0 * i as f32, 12.0, w);
        }
    })
}

fn pos(page: u32, ch: u32) -> TextPos {
    TextPos { page, ch }
}

// ---- positions ----

#[test]
fn a_viewport_point_becomes_a_page_and_a_page_space_point_at_any_zoom_and_scroll() {
    for zoom in [1.0_f32, 2.0, 0.5] {
        let mut f = Fixture::new(&two_pages_doc(), "sel-locate", zoom);
        let s = f.layout.scale();
        // Scrolled so that page 1 is on screen, page 0 only partly.
        f.scroll = Point::new(0.0, f.layout.page_rect(1).y0 - 150.0);
        let at = f.at(1, 100.0, 40.0);
        let hit = f.hit(at);
        assert_eq!(hit.loc.page, 1, "zoom {zoom}");
        assert!((hit.loc.x - 100.0).abs() < 0.01, "x at zoom {zoom}");
        assert!((hit.loc.y - 40.0).abs() < 0.01, "y at zoom {zoom}");
        assert!(hit.on_page);
        // The same point on page 0 above it.
        let above = f.at(0, 30.0, 700.0);
        let hit = f.hit(above);
        assert_eq!(hit.loc.page, 0);
        assert!((hit.loc.y - 700.0).abs() < 0.01);
        // The gap between the pages belongs to the nearer page and is not "on" a page.
        let gap = Point::new(
            100.0,
            f.layout.page_rect(1).y0 - PAGE_GAP / 2.0 - f.scroll.y,
        );
        assert!(!f.hit(gap).on_page);
        let _ = s;
    }
}

#[test]
fn a_point_in_the_margin_is_off_the_page_and_not_clamped() {
    let f = Fixture::new(&lines_doc(), "sel-margin", 1.0);
    let r = f.layout.page_rect(0);
    let hit = f.hit(Point::new(r.x0 - 5.0, r.y0 + 100.0));
    assert!(!hit.on_page);
    assert!(hit.loc.x < 0.0);
    assert_eq!(
        locate(&f.layout, Point::default(), Point::new(0.0, 0.0)).map(|h| h.loc.page),
        Some(0)
    );
}

// ---- drag ----

#[test]
fn dragging_inside_a_line_selects_those_characters() {
    let f = Fixture::new(&lines_doc(), "sel-line", 1.0);
    let beta = f.find(0, "beta");
    let mut st = SelectionState::default();
    let out = f.drag(&mut st, f.left_of(0, beta), f.right_of(0, beta + 3), 1.0);
    assert_eq!(out, Released::Selected);
    let sel = st.active().expect("selection");
    assert_eq!(sel.anchor, pos(0, beta));
    assert_eq!(sel.focus, pos(0, beta + 4));
    assert_eq!(f.text_of(&sel), "beta");
}

#[test]
fn dragging_over_several_lines_joins_them_into_a_paragraph() {
    let f = Fixture::new(&lines_doc(), "sel-lines", 2.0);
    let gamma = f.find(0, "gamma");
    let theta = f.find(0, "theta");
    let mut st = SelectionState::default();
    f.drag(&mut st, f.left_of(0, gamma), f.right_of(0, theta + 4), 1.0);
    let sel = st.active().expect("selection");
    assert_eq!(f.text_of(&sel), "gamma delta epsilon zeta eta theta");
}

#[test]
fn dragging_backwards_selects_the_same_text() {
    let f = Fixture::new(&lines_doc(), "sel-backwards", 1.0);
    let gamma = f.find(0, "gamma");
    let theta = f.find(0, "theta");
    let forward = {
        let mut st = SelectionState::default();
        f.drag(&mut st, f.left_of(0, gamma), f.right_of(0, theta + 4), 1.0);
        st.active().expect("selection")
    };
    let backward = {
        let mut st = SelectionState::default();
        f.drag(&mut st, f.right_of(0, theta + 4), f.left_of(0, gamma), 1.0);
        st.active().expect("selection")
    };
    assert_eq!(backward.anchor, forward.focus);
    assert_eq!(backward.focus, forward.anchor);
    assert_eq!(f.text_of(&backward), f.text_of(&forward));
    assert_eq!(f.text_of(&backward), "gamma delta epsilon zeta eta theta");
}

#[test]
fn dragging_across_two_pages_selects_the_end_of_one_and_the_start_of_the_next() {
    let mut f = Fixture::new(&two_pages_doc(), "sel-pages", 1.0);
    let ends = f.find(0, "ends");
    let now = f.find(1, "now");
    // Both ends have to be on screen to drag; put the end of page 0 and the start of page
    // 1 in the viewport.
    f.scroll = Point::new(0.0, f.layout.page_rect(1).y0 - 400.0);
    let mut st = SelectionState::default();
    f.drag(&mut st, f.left_of(0, ends), f.right_of(1, now + 2), 1.0);
    let sel = st.active().expect("selection");
    assert_eq!(sel.anchor.page, 0);
    assert_eq!(sel.focus.page, 1);
    assert_eq!(f.text_of(&sel), "ends here\nSecond page begins now");
}

#[test]
fn dragging_in_the_left_column_selects_the_left_column_only() {
    let f = Fixture::new(&two_columns_doc(), "sel-columns", 1.0);
    let one = f.find(0, "left one");
    let three = f.find(0, "left three");
    let mut st = SelectionState::default();
    // The pointer ends to the right of the left column's text, over the gap between the
    // columns, on the line of "left three".
    let end = f.right_of(0, three + 9);
    f.drag(&mut st, f.left_of(0, one), end, 1.0);
    let sel = st.active().expect("selection");
    let text = f.text_of(&sel);
    assert!(text.starts_with("left one"), "{text}");
    assert!(text.ends_with("left three"), "{text}");
    assert!(!text.contains("right"), "{text}");

    let rects = highlight_rects(&sel, &f.layout, f.scroll, VIEWPORT, &f.lookup());
    assert_eq!(rects.len(), 3, "one rectangle per line");
    let right_column_x = f.at(0, 330.0, 0.0).x;
    for h in &rects {
        assert!(h.rect.x1 < right_column_x, "{h:?} stays in the left column");
    }
}

#[test]
fn a_page_without_text_selects_nothing_and_does_not_panic() {
    let b = PdfBuilder::new().page(612.0, 792.0, |_| {});
    let f = Fixture::new(&b, "sel-empty-page", 1.0);
    let mut st = SelectionState::default();
    let from = f.at(0, 100.0, 100.0);
    let to = f.at(0, 300.0, 300.0);
    f.drag(&mut st, from, to, 1.0);
    assert!(!st.has_selection());
    assert!(!over_text(&f.lookup(), &f.hit(from)));
}

#[test]
fn a_small_movement_is_a_click_and_a_large_one_a_drag() {
    let f = Fixture::new(&lines_doc(), "sel-threshold", 1.0);
    let at = f.centre_of(0, 2);
    let mut st = SelectionState::default();
    let nudge = Point::new(at.x + DRAG_START_DISTANCE - 1.0, at.y);
    assert!(matches!(
        f.drag(&mut st, at, nudge, 1.0),
        Released::Click { .. }
    ));
    assert!(!st.has_selection());
    let far = Point::new(at.x + DRAG_START_DISTANCE + 1.0, at.y);
    assert_eq!(f.drag(&mut st, at, far, 5.0), Released::Selected);
}

// ---- clicks ----

#[test]
fn double_click_selects_the_word_and_a_code_identifier_whole() {
    let f = Fixture::new(&lines_doc(), "sel-word", 1.0);
    let mut st = SelectionState::default();
    let beta = f.find(0, "beta");
    let at = f.centre_of(0, beta + 1);
    assert!(matches!(
        f.click(&mut st, at, 1.0, false),
        Released::Click { .. }
    ));
    assert_eq!(f.click(&mut st, at, 1.2, false), Released::Selected);
    assert_eq!(f.text_of(&st.active().expect("selection")), "beta");

    // "SWS_EM_01004" is one word, wherever inside it the click lands.
    let id = f.find(0, "SWS_EM_01004");
    for inside in [0, 3, 7, 11] {
        let mut st = SelectionState::default();
        let at = f.centre_of(0, id + inside);
        f.click(&mut st, at, 1.0, false);
        f.click(&mut st, at, 1.2, false);
        assert_eq!(
            f.text_of(&st.active().expect("selection")),
            "SWS_EM_01004",
            "click at {inside}"
        );
    }
}

#[test]
fn triple_click_selects_the_line() {
    let f = Fixture::new(&lines_doc(), "sel-triple", 1.0);
    let mut st = SelectionState::default();
    let at = f.centre_of(0, f.find(0, "epsilon") + 2);
    f.click(&mut st, at, 1.0, false);
    f.click(&mut st, at, 1.2, false);
    f.click(&mut st, at, 1.4, false);
    let sel = st.active().expect("selection");
    let line = f.page(0).lines[1].chars.clone();
    assert_eq!((sel.anchor.ch, sel.focus.ch), (line.start, line.end));
    assert_eq!(f.text_of(&sel), "delta epsilon zeta");
    // A fourth quick click starts over with a single click.
    assert!(matches!(
        f.click(&mut st, at, 1.6, false),
        Released::Click { .. }
    ));
    assert!(!st.has_selection());
}

#[test]
fn double_click_where_there_is_no_text_clears_the_selection() {
    let f = Fixture::new(&lines_doc(), "sel-double-empty", 1.0);
    let mut st = SelectionState::default();
    let beta = f.find(0, "beta");
    f.drag(&mut st, f.left_of(0, beta), f.right_of(0, beta + 3), 1.0);
    assert!(st.has_selection());
    // Far below the text, on the page.
    let blank = f.at(0, 300.0, 600.0);
    f.click(&mut st, blank, 10.0, false);
    f.click(&mut st, blank, 10.2, false);
    assert!(!st.has_selection());
    // And off the page, in the margin.
    let r = f.layout.page_rect(0);
    let margin = Point::new(r.x0 - 6.0, f.centre_of(0, 3).y);
    f.click(&mut st, margin, 20.0, false);
    f.click(&mut st, margin, 20.2, false);
    assert!(!st.has_selection());
}

#[test]
fn a_plain_click_clears_the_selection_and_reports_a_click() {
    let f = Fixture::new(&lines_doc(), "sel-click", 1.0);
    let mut st = SelectionState::default();
    let beta = f.find(0, "beta");
    f.drag(&mut st, f.left_of(0, beta), f.right_of(0, beta + 3), 1.0);
    assert!(st.has_selection());
    let at = f.centre_of(0, f.find(0, "iota"));
    let out = f.click(&mut st, at, 9.0, false);
    match out {
        Released::Click { hit, shift } => {
            assert!(!shift);
            assert_eq!(hit.loc.page, 0);
        }
        other => panic!("expected a click, got {other:?}"),
    }
    assert!(!st.has_selection());
    assert!(!st.is_dragging());
}

#[test]
fn shift_click_extends_and_shrinks_from_the_start_of_the_selection() {
    let f = Fixture::new(&lines_doc(), "sel-shift", 1.0);
    let mut st = SelectionState::default();
    let beta = f.find(0, "beta");
    let gamma = f.find(0, "gamma");
    // "beta" selected by a double click.
    let at = f.centre_of(0, beta + 1);
    f.click(&mut st, at, 1.0, false);
    f.click(&mut st, at, 1.2, false);
    assert_eq!(f.text_of(&st.active().expect("selection")), "beta");

    // Extend to the end of "gamma".
    let out = f.click(&mut st, f.right_of(0, gamma + 4), 5.0, true);
    assert_eq!(out, Released::Selected);
    let sel = st.active().expect("selection");
    assert_eq!(sel.anchor, pos(0, beta), "the start stays");
    assert_eq!(f.text_of(&sel), "beta gamma");

    // Shrink: click inside "beta" again.
    f.click(&mut st, f.right_of(0, beta + 1), 9.0, true);
    let sel = st.active().expect("selection");
    assert_eq!(sel.anchor, pos(0, beta));
    assert_eq!(f.text_of(&sel), "be");

    // Shift+click before the start swaps the direction but keeps the anchor.
    f.click(&mut st, f.left_of(0, 2), 13.0, true);
    let sel = st.active().expect("selection");
    assert_eq!(sel.anchor, pos(0, beta));
    assert_eq!(sel.focus, pos(0, 2));
    assert_eq!(f.text_of(&sel), "pha");
}

#[test]
fn shift_click_without_a_selection_is_a_plain_click() {
    let f = Fixture::new(&lines_doc(), "sel-shift-none", 1.0);
    let mut st = SelectionState::default();
    let out = f.click(&mut st, f.centre_of(0, 3), 1.0, true);
    assert_eq!(
        out,
        Released::Click {
            hit: f.hit(f.centre_of(0, 3)),
            shift: true
        }
    );
    assert!(!st.has_selection());
}

#[test]
fn shift_drag_keeps_following_the_pointer() {
    let f = Fixture::new(&lines_doc(), "sel-shift-drag", 1.0);
    let mut st = SelectionState::default();
    let beta = f.find(0, "beta");
    f.drag(&mut st, f.left_of(0, beta), f.right_of(0, beta + 3), 1.0);
    let texts = f.lookup();
    let delta = f.find(0, "delta");
    st.press(
        &texts,
        f.centre_of(0, delta),
        f.hit(f.centre_of(0, delta)),
        9.0,
        true,
    );
    assert!(st.is_selecting());
    let p = f.right_of(0, delta + 4);
    st.drag_to(&texts, p, f.hit(p));
    assert_eq!(st.release(), Some(Released::Selected));
    assert_eq!(
        f.text_of(&st.active().expect("selection")),
        "beta gamma delta"
    );
}

#[test]
fn click_tracker_counts_one_two_three_and_starts_over() {
    let mut t = ClickTracker::default();
    let p = Point::new(10.0, 10.0);
    assert_eq!(t.press(1.0, p), 1);
    assert_eq!(t.press(1.2, Point::new(12.0, 11.0)), 2);
    assert_eq!(t.press(1.4, p), 3);
    assert_eq!(t.press(1.5, p), 1, "a fourth press starts over");
    // Too slow, or too far.
    assert_eq!(t.press(1.5 + MULTI_CLICK_SECS + 0.1, p), 1);
    assert_eq!(
        t.press(2.2, Point::new(10.0 + MULTI_CLICK_DISTANCE + 1.0, 10.0)),
        1
    );
}

// ---- text that has not arrived ----

#[test]
fn a_press_on_a_page_without_text_waits_for_it_and_carries_on() {
    let f = Fixture::new(&lines_doc(), "sel-pending", 1.0);
    let ready = Cell::new(false);
    let asked = RefCell::new(Vec::new());
    let texts = |p: u32| {
        asked.borrow_mut().push(p);
        if ready.get() {
            f.texts.get(&p).cloned()
        } else {
            None
        }
    };
    let beta = f.find(0, "beta");
    let (from, to) = (f.left_of(0, beta), f.right_of(0, beta + 3));
    let mut st = SelectionState::default();
    st.press(&texts, from, f.hit(from), 1.0, false);
    st.drag_to(&texts, to, f.hit(to));
    assert!(!st.has_selection(), "nothing starts without text");
    assert!(asked.borrow().contains(&0), "the text was requested");
    assert!(st.is_dragging());
    // The text arrives; the next frame goes on.
    ready.set(true);
    st.frame(&texts);
    let sel = st.active().expect("selection after the text arrived");
    assert_eq!(f.text_of(&sel), "beta");
    assert_eq!(st.release(), Some(Released::Selected));
}

#[test]
fn a_double_click_on_a_page_without_text_waits_for_it() {
    let f = Fixture::new(&lines_doc(), "sel-pending-word", 1.0);
    let ready = Cell::new(false);
    let texts = |p: u32| ready.get().then(|| f.texts.get(&p).cloned()).flatten();
    let at = f.centre_of(0, f.find(0, "gamma") + 1);
    let mut st = SelectionState::default();
    st.press(&texts, at, f.hit(at), 1.0, false);
    st.release();
    st.press(&texts, at, f.hit(at), 1.2, false);
    assert!(!st.has_selection());
    ready.set(true);
    st.frame(&texts);
    assert_eq!(f.text_of(&st.active().expect("selection")), "gamma");
}

#[test]
fn dragging_requests_the_text_of_every_page_in_between() {
    let mut f = Fixture::new(
        &PdfBuilder::new()
            .page(612.0, 792.0, |p| {
                p.text(72.0, 700.0, 12.0, "one");
            })
            .page(612.0, 792.0, |p| {
                p.text(72.0, 100.0, 12.0, "two");
            })
            .page(612.0, 792.0, |p| {
                p.text(72.0, 100.0, 12.0, "three");
            }),
        "sel-between",
        0.25,
    );
    f.scroll = Point::default();
    let asked = RefCell::new(Vec::new());
    let texts = |p: u32| {
        asked.borrow_mut().push(p);
        // The middle page has not been extracted.
        if p == 1 {
            None
        } else {
            f.texts.get(&p).cloned()
        }
    };
    let (from, to) = (f.left_of(0, 0), f.right_of(2, 2));
    let mut st = SelectionState::default();
    st.press(&texts, from, f.hit(from), 1.0, false);
    st.drag_to(&texts, to, f.hit(to));
    let sel = st.active().expect("selection");
    assert_eq!((sel.anchor.page, sel.focus.page), (0, 2));
    assert!(asked.borrow().contains(&1), "page 1 was requested");
}

// ---- highlight ----

#[test]
fn highlight_has_one_rectangle_per_line_inside_the_page() {
    for zoom in [1.0_f32, 2.0] {
        let mut f = Fixture::new(&lines_doc(), "sel-highlight", zoom);
        f.scroll = Point::new(0.0, 30.0);
        let gamma = f.find(0, "gamma");
        let theta = f.find(0, "theta");
        let mut st = SelectionState::default();
        f.drag(&mut st, f.left_of(0, gamma), f.right_of(0, theta + 4), 1.0);
        let sel = st.active().expect("selection");
        let rects = highlight_rects(&sel, &f.layout, f.scroll, VIEWPORT, &f.lookup());
        assert_eq!(rects.len(), 3, "gamma / delta epsilon zeta / eta theta");
        let page = f.layout.page_rect(0);
        for h in &rects {
            let r = h.rect;
            assert_eq!(h.page, 0);
            // Viewport coordinates, inside the page rectangle.
            assert!(r.x0 >= page.x0 - f.scroll.x - 0.01 && r.x1 <= page.x1 - f.scroll.x + 0.01);
            assert!(r.y0 >= page.y0 - f.scroll.y - 0.01 && r.y1 <= page.y1 - f.scroll.y + 0.01);
            assert!(r.width() > 0.0 && r.height() > 0.0);
        }
        // Top to bottom.
        assert!(rects.windows(2).all(|w| w[0].rect.y0 < w[1].rect.y0));
        // The first line starts at "gamma".
        let b = f.page(0).chars[gamma as usize].quad.bounds();
        let expected = f.at(0, b.x0, b.y0);
        assert!((rects[0].rect.x0 - expected.x).abs() < 0.01);
        assert!((rects[0].rect.y0 - expected.y).abs() < 0.01);
    }
}

#[test]
fn highlight_skips_pages_that_are_not_visible() {
    let mut f = Fixture::new(&two_pages_doc(), "sel-highlight-visible", 1.0);
    let sel = Selection {
        anchor: pos(0, 0),
        focus: pos(1, f.page(1).chars.len() as u32),
    };
    // Only page 1 on screen.
    f.scroll = Point::new(0.0, f.layout.page_rect(1).y0 + 50.0);
    let rects = highlight_rects(&sel, &f.layout, f.scroll, VIEWPORT, &f.lookup());
    assert!(!rects.is_empty());
    assert!(rects.iter().all(|h| h.page == 1), "{rects:?}");
    // Both on screen.
    f.scroll = Point::new(0.0, f.layout.page_rect(1).y0 - 300.0);
    let rects = highlight_rects(&sel, &f.layout, f.scroll, VIEWPORT, &f.lookup());
    assert!(rects.iter().any(|h| h.page == 0) && rects.iter().any(|h| h.page == 1));
    // An empty selection has nothing.
    let empty = Selection {
        anchor: pos(0, 3),
        focus: pos(0, 3),
    };
    assert!(highlight_rects(&empty, &f.layout, f.scroll, VIEWPORT, &f.lookup()).is_empty());
    // A page whose text is pending is skipped.
    let none = |_: u32| None;
    assert!(highlight_rects(&sel, &f.layout, f.scroll, VIEWPORT, &none).is_empty());
}

// ---- copy ----

#[test]
fn copied_text_joins_lines_with_spaces_and_removes_the_hyphen_of_a_broken_word() {
    let f = Fixture::new(&lines_doc(), "sel-copy", 1.0);
    let all = Selection {
        anchor: pos(0, 0),
        focus: pos(0, f.page(0).chars.len() as u32),
    };
    let text = f.text_of(&all);
    assert!(
        text.contains("Alpha beta gamma delta epsilon zeta eta theta iota"),
        "{text}"
    );
    assert!(
        text.contains("A long specification of the thing."),
        "{text}"
    );
    assert!(!text.contains("speci-"), "{text}");
    // Paragraphs stay apart.
    assert!(
        text.contains("iota\nSee SWS_EM_01004 for details\nA long"),
        "{text}"
    );
}

#[test]
fn copy_options_are_the_documented_ones() {
    const { assert!(COPY_OPTIONS.join_lines && COPY_OPTIONS.dehyphenate) };
}

#[test]
fn a_copy_with_every_text_present_runs_at_once() {
    let f = Fixture::new(&two_pages_doc(), "sel-copy-now", 1.0);
    let sel = Selection {
        anchor: pos(0, 0),
        focus: pos(1, 5),
    };
    let CopyText::Now(text) = start_copy(&f.doc, sel, &egui::Context::default()) else {
        panic!("every text is there");
    };
    assert!(text.starts_with("First page opens here"), "{text}");
    assert!(text.ends_with("\nSecon"), "{text}");
}

#[test]
fn a_copy_over_pages_without_text_does_not_block_and_still_delivers_everything() {
    // Freshly opened: no page text has been requested yet, so the first `page_text` call of
    // `start_copy` is certain to miss.
    let b = two_pages_doc();
    let (doc, _pdf) = Fixture::open(&b, "sel-copy-wait");
    let sel = Selection {
        anchor: pos(0, 0),
        focus: pos(1, 22),
    };
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let CopyText::Later(mut task) = start_copy(&doc, sel, &ctx) else {
        panic!("no text is there yet");
    };
    let mut text = Poll::Running;
    repaints.wait_until("the copy", || {
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        text = task.poll();
        text != Poll::Running
    });
    assert_eq!(
        text,
        Poll::Done(Some(
            "First page opens here\nFirst page ends here\nSecond page begins now".to_owned()
        ))
    );
}

#[test]
fn a_copy_is_announced_once() {
    let mut st = SelectionState::default();
    st.announce_copy(42);
    assert_eq!(st.copy_notice(1.0).map(|(chars, _)| chars), Some(42));
    assert_eq!(st.copy_notice(1.0 + COPY_NOTICE_SECS), None);
    assert_eq!(st.copy_notice(1.1 + COPY_NOTICE_SECS), None);
}

#[test]
fn the_copy_notice_shows_for_a_while_and_then_goes() {
    let mut st = SelectionState::default();
    assert_eq!(st.copy_notice(1.0), None);
    st.announce_copy(12);
    let (chars, left) = st.copy_notice(10.0).expect("notice");
    assert_eq!(chars, 12);
    assert_eq!(left, Duration::from_secs_f64(COPY_NOTICE_SECS));
    let (_, left) = st.copy_notice(10.5).expect("still up");
    assert!(left < Duration::from_secs_f64(COPY_NOTICE_SECS));
    assert_eq!(st.copy_notice(10.0 + COPY_NOTICE_SECS + 0.1), None);
    assert_eq!(st.notice_chars(), None);
}

// ---- auto-scroll ----

#[test]
fn autoscroll_is_zero_inside_and_grows_towards_and_past_the_edges() {
    let h = 600.0;
    assert_eq!(autoscroll_speed(300.0, h), 0.0);
    assert_eq!(
        autoscroll_speed(AUTOSCROLL_EDGE, h),
        0.0,
        "edge zone starts here"
    );
    assert_eq!(autoscroll_speed(h - AUTOSCROLL_EDGE, h), 0.0);
    // In the zone: towards the edge, faster.
    let near = autoscroll_speed(AUTOSCROLL_EDGE / 2.0, h);
    let at_edge = autoscroll_speed(0.0, h);
    assert!(
        near < 0.0 && at_edge < near,
        "up is negative: {near}, {at_edge}"
    );
    assert_eq!(at_edge, -AUTOSCROLL_SPEED);
    let near = autoscroll_speed(h - AUTOSCROLL_EDGE / 2.0, h);
    let at_edge = autoscroll_speed(h, h);
    assert!(
        near > 0.0 && at_edge > near,
        "down is positive: {near}, {at_edge}"
    );
    // Outside: faster still, up to the cap.
    assert!(autoscroll_speed(-20.0, h) < autoscroll_speed(0.0, h));
    assert!(autoscroll_speed(h + 20.0, h) > autoscroll_speed(h, h));
    let cap = AUTOSCROLL_SPEED * AUTOSCROLL_MAX_FACTOR;
    assert_eq!(autoscroll_speed(-10_000.0, h), -cap);
    assert_eq!(autoscroll_speed(h + 10_000.0, h), cap);
    // A tiny view still scrolls towards the nearer edge.
    assert!(autoscroll_speed(2.0, 20.0) < 0.0);
    assert!(autoscroll_speed(18.0, 20.0) > 0.0);
    assert_eq!(autoscroll_speed(10.0, 20.0), 0.0);
    assert_eq!(autoscroll_speed(f32::NAN, h), 0.0);
    assert_eq!(autoscroll_speed(5.0, 0.0), 0.0);
}

// ---- state ----

#[test]
fn a_new_generation_clears_the_selection() {
    let f = Fixture::new(&lines_doc(), "sel-generation", 1.0);
    let mut st = SelectionState::default();
    st.sync_generation(0);
    let beta = f.find(0, "beta");
    f.drag(&mut st, f.left_of(0, beta), f.right_of(0, beta + 3), 1.0);
    assert!(st.has_selection());
    st.sync_generation(0);
    assert!(st.has_selection(), "the same generation keeps it");
    st.sync_generation(1);
    assert!(!st.has_selection());
    assert!(!st.is_dragging());
    st.sync_generation(1);
    assert_eq!(st.selection(), None);
}

#[test]
fn the_cursor_is_an_i_beam_only_over_text() {
    let f = Fixture::new(&lines_doc(), "sel-cursor", 1.0);
    let texts = f.lookup();
    assert!(over_text(&texts, &f.hit(f.centre_of(0, 3))));
    assert!(!over_text(&texts, &f.hit(f.at(0, 300.0, 600.0))));
    let none = |_: u32| None;
    assert!(!over_text(&none, &f.hit(f.centre_of(0, 3))));
}
