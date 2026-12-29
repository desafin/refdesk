use super::*;
use std::time::Instant;

use egui::{Event, Rect, Vec2};
use refdesk_core::testutil::{PdfBuilder, TempPdf};
use refdesk_core::{
    LayoutParams, MatchPart, OutlineNode, Selection, TextPos, ZoomMode, geom::Size,
};

use crate::action::{Action, OpenTarget, dispatch, dispatch_queued};
use crate::commands::{self, MenuGroup};
use crate::i18n::{current_lang, lookup};
use crate::views::test_support::{Repaints, watch_repaints};
use crate::windows::show_window;

// --- builders of matches without a document --------------------------------------------

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> PageRect {
    PageRect::new(x0, y0, x1, y1)
}

/// A match on `page` whose first line is at height `y`; `start` is its first character.
fn m(page: u32, start: u32, y: f32) -> SearchMatch {
    SearchMatch {
        page,
        chars: start..start + 3,
        rects: vec![rect(72.0, y, 100.0, y + 12.0)],
        cont: None,
        before: "before ".into(),
        matched: "abc".into(),
        after: " after".into(),
    }
}

fn at(page: u32, y: f32) -> Location {
    Location::new(page, 0.0, y)
}

fn snapshot(matches: Vec<SearchMatch>, finished: bool) -> SearchSnapshot {
    SearchSnapshot {
        matches,
        pages_done: 3,
        pages_total: 10,
        finished,
        truncated: false,
    }
}

fn template(key: &str) -> &'static str {
    lookup(current_lang(), key).expect("key exists")
}

// --- selected text as a query ------------------------------------------------------------

#[test]
fn ctrl_f_takes_a_selection_of_one_short_line_only() {
    assert_eq!(
        selection_query("  SWS_EM_01004 ", true).as_deref(),
        Some("SWS_EM_01004")
    );
    assert_eq!(selection_query("two\nlines", true), None);
    assert_eq!(selection_query("   ", true), None);
    let long = "x".repeat(MAX_SELECTION_CHARS + 1);
    assert_eq!(selection_query(&long, true), None);
    let limit = "x".repeat(MAX_SELECTION_CHARS);
    assert_eq!(
        selection_query(&limit, true).as_deref(),
        Some(limit.as_str())
    );
}

#[test]
fn the_menu_entry_joins_lines_and_cuts_long_text() {
    assert_eq!(
        selection_query("two\nlines  here", false).as_deref(),
        Some("two lines here")
    );
    let long = "x".repeat(MAX_SELECTION_CHARS * 2);
    assert_eq!(
        selection_query(&long, false).map(|s| s.chars().count()),
        Some(MAX_SELECTION_CHARS)
    );
    assert_eq!(selection_query(" \n ", false), None);
}

// --- the current match -------------------------------------------------------------------

#[test]
fn the_first_match_at_or_after_a_place_is_found() {
    let ms = vec![
        m(1, 0, 100.0),
        m(3, 0, 100.0),
        m(3, 50, 400.0),
        m(6, 0, 100.0),
    ];
    assert_eq!(next_from(&ms, at(0, 0.0), false), Some(0));
    assert_eq!(next_from(&ms, at(1, 100.0), false), Some(0));
    assert_eq!(next_from(&ms, at(1, 100.5), false), Some(1));
    assert_eq!(next_from(&ms, at(3, 200.0), false), Some(2));
    assert_eq!(next_from(&ms, at(4, 0.0), false), Some(3));
    // Past the last match: nothing yet, or the first one once the search is complete.
    assert_eq!(next_from(&ms, at(7, 0.0), false), None);
    assert_eq!(next_from(&ms, at(7, 0.0), true), Some(0));
    assert_eq!(next_from(&[], at(0, 0.0), true), None);
}

#[test]
fn the_previous_match_is_the_last_one_before_a_place() {
    let ms = vec![
        m(1, 0, 100.0),
        m(3, 0, 100.0),
        m(3, 50, 400.0),
        m(6, 0, 100.0),
    ];
    assert_eq!(prev_from(&ms, at(6, 0.0), false), Some(2));
    assert_eq!(prev_from(&ms, at(3, 100.0), false), Some(0));
    assert_eq!(prev_from(&ms, at(1, 100.0), false), None);
    assert_eq!(prev_from(&ms, at(1, 100.0), true), Some(3));
    assert_eq!(prev_from(&[], at(0, 0.0), true), None);
}

#[test]
fn stepping_wraps_around_only_when_the_search_is_complete() {
    assert_eq!(
        step_index(3, 0, true, false),
        Some(Step {
            index: 1,
            wrapped: false
        })
    );
    assert_eq!(
        step_index(3, 2, true, true),
        Some(Step {
            index: 0,
            wrapped: true
        })
    );
    assert_eq!(
        step_index(3, 0, false, true),
        Some(Step {
            index: 2,
            wrapped: true
        })
    );
    assert_eq!(
        step_index(3, 1, false, true),
        Some(Step {
            index: 0,
            wrapped: false
        })
    );
    // Later matches may still come: the end is not the end yet.
    assert_eq!(step_index(3, 2, true, false), None);
    assert_eq!(step_index(3, 0, false, false), None);
    assert_eq!(step_index(0, 0, true, true), None);
    // A single match steps to itself, wrapping.
    assert_eq!(
        step_index(1, 0, true, true),
        Some(Step {
            index: 0,
            wrapped: true
        })
    );
}

#[test]
fn a_match_is_found_again_by_its_key_when_matches_come_in_before_it() {
    let later = vec![m(3, 0, 100.0), m(5, 20, 100.0)];
    let key = match_key(&later[1]);
    assert_eq!(find_key(&later, key), Some(1));
    let more = vec![
        m(1, 0, 100.0),
        m(2, 0, 100.0),
        m(3, 0, 100.0),
        m(5, 20, 100.0),
    ];
    assert_eq!(find_key(&more, key), Some(3));
    assert_eq!(find_key(&more, (4, 0)), None);
}

// --- scrolling to a match ----------------------------------------------------------------

fn layout(zoom: f32) -> PageLayout {
    let sizes = vec![Size::new(595.0, 842.0); 10];
    PageLayout::new(
        &sizes,
        LayoutParams {
            viewport: Size::new(800.0, 600.0),
            zoom: ZoomMode::Custom(zoom),
            gap: 8.0,
            margin: 12.0,
            fit_page: 0,
        },
    )
}

const VIEWPORT: Size = Size { w: 800.0, h: 600.0 };

#[test]
fn a_match_outside_the_view_goes_a_third_below_the_top_edge() {
    let layout = layout(1.0);
    let r = rect(72.0, 300.0, 100.0, 312.0);
    let to = reveal_scroll(&layout, Point::new(0.0, 0.0), VIEWPORT, 5, r).expect("moves");
    let top = layout.page_rect(5).y0 + 300.0 * layout.scale();
    assert!((top - to.y - VIEWPORT.h / 3.0).abs() < 0.01, "{to:?} {top}");
}

#[test]
fn a_match_that_is_comfortably_in_view_does_not_move_the_view() {
    let layout = layout(1.0);
    let scroll = Point::new(0.0, 0.0);
    // Page 0, a line at 200 pt: 12 + 267 px, inside the view with margins.
    assert_eq!(
        reveal_scroll(
            &layout,
            scroll,
            VIEWPORT,
            0,
            rect(72.0, 200.0, 100.0, 212.0)
        ),
        None
    );
    // Five pixels below the top edge of the view: visible, but not comfortably.
    let scroll = Point::new(0.0, 600.0);
    let y_pt = (605.0 - layout.page_rect(0).y0) / layout.scale();
    let near_edge = rect(72.0, y_pt, 100.0, y_pt + 9.0);
    let to = reveal_scroll(&layout, scroll, VIEWPORT, 0, near_edge).expect("moves");
    assert!((to.y - (605.0 - VIEWPORT.h / 3.0)).abs() < 0.01, "{to:?}");
    // A match that is just past the bottom edge.
    let below = rect(
        72.0,
        y_pt + 600.0 / layout.scale(),
        100.0,
        y_pt + 612.0 / layout.scale(),
    );
    assert!(reveal_scroll(&layout, scroll, VIEWPORT, 0, below).is_some());
    // A page that does not exist is nothing to show.
    assert_eq!(
        reveal_scroll(&layout, scroll, VIEWPORT, 99, near_edge),
        None
    );
}

#[test]
fn a_match_off_to_the_side_scrolls_sideways_too() {
    let layout = layout(3.0);
    assert!(layout.max_scroll(VIEWPORT).x > 0.0);
    let r = rect(300.0, 100.0, 360.0, 112.0);
    let to = reveal_scroll(&layout, Point::new(0.0, 0.0), VIEWPORT, 0, r).expect("moves");
    let left = layout.page_rect(0).x0 + 300.0 * layout.scale();
    assert!((left - to.x - VIEWPORT.w / 3.0).abs() < 0.01);
}

// --- highlights --------------------------------------------------------------------------

#[test]
fn the_index_lists_the_matches_of_each_page_and_the_ones_that_run_on() {
    let mut across = m(2, 40, 700.0);
    across.cont = Some(MatchPart {
        page: 3,
        chars: 0..4,
        rects: vec![rect(72.0, 50.0, 90.0, 62.0)],
    });
    let ms = vec![m(0, 0, 100.0), m(2, 0, 100.0), across, m(3, 0, 300.0)];
    let index = PageIndex::build(&ms, 5);
    assert_eq!(index.starting_on(0), 0..1);
    assert_eq!(index.starting_on(1), 0..0);
    assert_eq!(index.starting_on(2), 1..3);
    assert_eq!(index.starting_on(3), 3..4);
    assert_eq!(index.starting_on(4), 0..0);
    assert_eq!(index.starting_on(99), 0..0);
    assert_eq!(index.continuing_on(3), &[2]);
    assert!(index.continuing_on(2).is_empty());
}

#[test]
fn only_the_rectangles_of_the_visible_pages_are_made_and_a_split_match_is_on_both_pages() {
    let layout = layout(1.0);
    let mut across = m(2, 40, 780.0);
    across.cont = Some(MatchPart {
        page: 3,
        chars: 0..4,
        rects: vec![rect(72.0, 50.0, 90.0, 62.0)],
    });
    let ms = vec![
        m(0, 0, 100.0),
        m(2, 0, 100.0),
        across,
        m(3, 0, 300.0),
        m(8, 0, 100.0),
    ];
    let index = PageIndex::build(&ms, 10);

    // Scrolled so that the bottom of page 2 and the top of page 3 are in view.
    let boundary = layout.page_rect(3).y0;
    let scroll = Point::new(0.0, boundary - 300.0);
    let rects = match_rects(&index, &ms, Some(2), &layout, scroll, VIEWPORT);
    // Page 2: matches 1 and 2, page 3: the continuation of 2 and match 3. Nothing of 0 or 4.
    assert_eq!(rects.len(), 4, "{rects:?}");
    assert_eq!(
        rects.iter().filter(|r| r.current).count(),
        2,
        "both halves of the current match"
    );

    // The rectangle of match 1 lies where its text is: page space → content → viewport.
    let s = layout.scale();
    let o = layout.page_rect(2);
    let expect = rect(
        o.x0 + 72.0 * s - scroll.x,
        o.y0 + 100.0 * s - scroll.y,
        o.x0 + 100.0 * s - scroll.x,
        o.y0 + 112.0 * s - scroll.y,
    );
    let found = rects
        .iter()
        .find(|r| (r.rect.y0 - expect.y0).abs() < 0.01 && !r.current)
        .expect("rectangle of match 1");
    assert_eq!(found.rect, expect);
    // The continuation is drawn on page 3, at its own place.
    let o3 = layout.page_rect(3);
    let cont_y = o3.y0 + 50.0 * s - scroll.y;
    assert!(
        rects
            .iter()
            .any(|r| r.current && (r.rect.y0 - cont_y).abs() < 0.01)
    );
}

#[test]
fn nothing_is_highlighted_while_the_bar_is_closed() {
    let layout = layout(1.0);
    let ms = vec![m(0, 0, 100.0)];
    let mut state = SearchState {
        snapshot: Arc::new(snapshot(ms.clone(), true)),
        index: PageIndex::build(&ms, 10),
        ..SearchState::default()
    };
    let scroll = Point::new(0.0, 0.0);
    assert!(state.highlights(&layout, scroll, VIEWPORT).is_empty());
    state.open = true;
    assert_eq!(state.highlights(&layout, scroll, VIEWPORT).len(), 1);
    state.close();
    assert!(state.highlights(&layout, scroll, VIEWPORT).is_empty());
}

// --- the count text and the input delay --------------------------------------------------

#[test]
fn the_count_text_covers_searching_done_nothing_and_the_limit() {
    let ms: Vec<SearchMatch> = (0..42).map(|i| m(i / 5, i, 100.0)).collect();
    let done = snapshot(ms.clone(), true);
    assert_eq!(count_text(Some(2), &done, None), "3 / 42");
    assert_eq!(count_text(None, &done, None), "– / 42");

    let running = snapshot(ms, false);
    assert_eq!(
        count_text(Some(2), &running, Some(37)),
        template("find.count_searching")
            .replace("{n}", "3")
            .replace("{total}", "42")
            .replace("{percent}", "37")
    );
    assert!(count_text(Some(2), &running, Some(37)).contains("37%"));

    let none = snapshot(Vec::new(), true);
    assert_eq!(count_text(None, &none, None), template("find.none"));
    // Nothing yet, but still looking: not "no match".
    let looking = snapshot(Vec::new(), false);
    assert_ne!(count_text(None, &looking, Some(5)), template("find.none"));

    let many: Vec<SearchMatch> = (0..refdesk_core::search::MAX_MATCHES as u32)
        .map(|i| m(i / 50, i % 50, 100.0))
        .collect();
    let capped = SearchSnapshot {
        truncated: true,
        ..snapshot(many, true)
    };
    assert_eq!(count_text(Some(0), &capped, None), "1 / 100000+");
}

#[test]
fn a_typed_query_is_due_after_the_input_delay() {
    assert!(input_delay_left(1.0, 1.05).is_some());
    let left = input_delay_left(1.0, 1.05).expect("not yet");
    assert!((left.as_secs_f64() - 0.10).abs() < 1e-6);
    assert!(input_delay_left(1.0, 1.16).is_none());
    assert!(input_delay_left(1.0, 2.0).is_none());
}

// --- the result list ---------------------------------------------------------------------

fn node(title: &str, page: u32, y: f32) -> OutlineNode {
    OutlineNode {
        title: title.to_string(),
        target: Some(Location::new(page, 0.0, y)),
        uri: None,
        children: Vec::new(),
    }
}

#[test]
fn the_list_groups_matches_by_page_with_counts_and_sections() {
    let outline = Outline::from_tree(vec![node("1 Intro", 0, 50.0), node("2 Design", 3, 50.0)]);
    let ms = vec![
        m(1, 0, 100.0),
        m(1, 20, 200.0),
        m(3, 0, 300.0),
        m(7, 5, 100.0),
    ];
    let rows = list_rows(&ms, &outline);
    assert_eq!(
        rows,
        vec![
            ListRow::Page {
                page: 1,
                first: 0,
                count: 2,
                section: Some(0)
            },
            ListRow::Match(0),
            ListRow::Match(1),
            ListRow::Page {
                page: 3,
                first: 2,
                count: 1,
                section: Some(1)
            },
            ListRow::Match(2),
            ListRow::Page {
                page: 7,
                first: 3,
                count: 1,
                section: Some(1)
            },
            ListRow::Match(3),
        ]
    );
    // The row of the current match.
    assert_eq!(row_of_match(&rows, &ms, 0), Some(1));
    assert_eq!(row_of_match(&rows, &ms, 2), Some(4));
    assert_eq!(row_of_match(&rows, &ms, 3), Some(6));
    assert_eq!(row_of_match(&rows, &ms, 9), None);
    assert!(list_rows(&[], &outline).is_empty());
}

#[test]
fn a_page_head_names_the_page_and_the_section() {
    let labels = vec!["i".to_string(), "ii".to_string()];
    assert_eq!(
        page_head_text(11, &[], Some("2 Design")),
        template("link.page_title")
            .replace("{page}", "12")
            .replace("{title}", "2 Design")
    );
    assert_eq!(
        page_head_text(11, &[], None),
        template("link.page").replace("{page}", "12")
    );
    // Without an outline there is no section; a blank title counts as none.
    assert_eq!(
        page_head_text(1, &labels, Some("  ")),
        template("link.page").replace("{page}", "ii")
    );
    let head = page_head_text(11, &[], Some("2 Design"));
    assert!(head.contains("12") && head.contains("2 Design"));
}

#[test]
fn a_line_has_the_text_before_the_match_and_after_it() {
    let mut one = m(0, 0, 100.0);
    one.before = "the quick brown fox jumps over the lazy dog and ".into();
    one.matched = "needle".into();
    one.after = " in\na\thaystack".into();
    let t = row_text(&one);
    assert!(t.before.starts_with('…') && t.before.ends_with("dog and "));
    assert_eq!(t.before.chars().count(), BEFORE_CHARS + 1);
    assert_eq!(t.matched, "needle");
    assert_eq!(t.after, " in a haystack");
    // Short text before the match is kept whole.
    assert_eq!(row_text(&m(0, 0, 1.0)).before, "before ");
}

#[test]
fn rows_that_arrive_above_the_top_row_keep_it_where_it_was() {
    let outline = Outline::default();
    let late: Vec<SearchMatch> = (0..5).map(|i| m(5, i * 10, 100.0 + i as f32)).collect();
    let rows = list_rows(&late, &outline);
    // The row at the top is match 2, scrolled out by 7 px.
    let top = (row_key(&rows[3], &late), 7.0);
    let stride = 20.0;
    assert_eq!(
        keep_top_offset(top, &rows, &late, stride),
        Some(3.0 * stride + 7.0)
    );

    // Matches of earlier pages arrive (the search wrapped around).
    let mut all: Vec<SearchMatch> = (0..4).map(|i| m(1, i * 10, 100.0 + i as f32)).collect();
    all.extend(late.iter().cloned());
    let rows2 = list_rows(&all, &outline);
    let offset = keep_top_offset(top, &rows2, &all, stride).expect("still there");
    let row = (offset / stride).floor() as usize;
    assert_eq!(row_key(&rows2[row], &all), top.0);
    // A row that is gone cannot be kept.
    assert_eq!(keep_top_offset(top, &rows2[..2], &all[..1], stride), None);
}

#[test]
fn twenty_thousand_matches_make_their_rows_quickly() {
    let outline = Outline::from_tree(
        (0..400)
            .map(|i| node(&format!("{i} Section"), i * 2, 50.0))
            .collect(),
    );
    let ms: Vec<SearchMatch> = (0..20_000u32)
        .map(|i| m(i / 25, i % 25 * 10, 50.0 + (i % 25) as f32 * 20.0))
        .collect();
    let t = Instant::now();
    let rows = list_rows(&ms, &outline);
    let rows_took = t.elapsed();
    let t = Instant::now();
    let texts: usize = ms.iter().map(|x| row_text(x).matched.len()).sum();
    let texts_took = t.elapsed();
    let t = Instant::now();
    let index = PageIndex::build(&ms, 800);
    let index_took = t.elapsed();
    eprintln!(
        "WP-53 timing for {} matches: list_rows {rows_took:?} ({} rows), row_text of all {texts_took:?}, \
             page index {index_took:?}",
        ms.len(),
        rows.len()
    );
    assert_eq!(rows.len(), 20_000 + 800);
    assert!(texts > 0 && index.starting_on(799).len() == 25);
    // Generous: the point is that nothing is quadratic.
    let limit = Duration::from_secs(1);
    assert!(rows_took < limit && texts_took < limit && index_took < limit);
}

// --- commands ----------------------------------------------------------------------------

#[test]
fn the_find_commands_are_in_the_edit_menu_with_their_keys() {
    let edit: Vec<&str> = commands::in_menu(MenuGroup::Edit).map(|c| c.id).collect();
    for id in ["edit.find", "edit.find_next", "edit.find_prev"] {
        assert!(edit.contains(&id), "{id} is in the Edit menu");
    }
    let key = |id: &str| commands::command(id).and_then(|c| c.shortcut).expect(id);
    assert_eq!(
        key("edit.find"),
        egui::KeyboardShortcut::new(Modifiers::CTRL, Key::F)
    );
    assert_eq!(
        key("edit.find_next"),
        egui::KeyboardShortcut::new(Modifiers::NONE, Key::F3)
    );
    assert_eq!(
        key("edit.find_prev"),
        egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::F3)
    );
    for entry in commands::SELECTION_MENU {
        assert!(lookup(current_lang(), entry.name_key).is_some());
    }
    assert!(
        commands::SELECTION_MENU
            .iter()
            .any(|e| e.name_key == "cmd.edit.search_selection")
    );
}

// --- with a document ---------------------------------------------------------------------

/// 8 pages with a heading; "a needle here" at the given (page, y) places.
fn needle_doc(stem: &str, places: &[(usize, f32)]) -> TempPdf {
    let mut b = PdfBuilder::new();
    for page in 0..8usize {
        b = b.page(595.0, 842.0, |p| {
            p.text(72.0, 60.0, 12.0, &format!("heading {page}"));
            for (at_page, y) in places {
                if *at_page == page {
                    p.text(72.0, *y, 12.0, "a needle here");
                }
            }
        });
    }
    b.write_temp(stem)
}

/// What a search job tells through its notifier, as a channel. A `Context` swallows repaint
/// requests that come while one is pending and no frame ran, which would make a wait on
/// them hang when the test does not run frames.
struct Pump {
    rx: std::sync::mpsc::Receiver<()>,
    notifier: Notifier,
}

impl Pump {
    fn new() -> Pump {
        let (tx, rx) = std::sync::mpsc::channel();
        // `Sender` is not `Sync`; the notifier must be.
        let tx = std::sync::Mutex::new(tx);
        let notifier: Notifier = Arc::new(move || {
            if let Ok(tx) = tx.lock() {
                let _ = tx.send(());
            }
        });
        Pump { rx, notifier }
    }

    /// Calls `check` until it holds, after each notification. Panics after the deadline.
    fn wait_until(&self, what: &str, mut check: impl FnMut() -> bool) {
        let deadline = Instant::now() + crate::views::test_support::TIMEOUT;
        while !check() {
            let left = deadline.saturating_duration_since(Instant::now());
            if self.rx.recv_timeout(left).is_err() {
                panic!("timed out waiting for {what}");
            }
        }
    }
}

struct Rig {
    ctx: egui::Context,
    pump: Pump,
    repaints: Repaints,
    state: AppState,
    time: f64,
    /// Seconds of egui time one frame takes. Tests about the two seconds of settling move
    /// `time` by hand and set this to 0: frames run as often as the search asks for them
    /// (more often on a busy machine), and they must not add up to those seconds.
    step: f64,
}

impl Rig {
    fn new() -> Rig {
        let ctx = egui::Context::default();
        let repaints = watch_repaints(&ctx);
        Rig {
            ctx,
            pump: Pump::new(),
            repaints,
            state: AppState::new(),
            time: 0.0,
            step: 1.0 / 60.0,
        }
    }

    /// Opens `pdf`, waits for its pages and runs frames until the view is laid out.
    fn open(&mut self, pdf: &TempPdf) -> TabId {
        let target = OpenTarget {
            path: pdf.path().to_path_buf(),
            page: None,
        };
        dispatch(&mut self.state, Action::OpenFiles(vec![target]), &self.ctx);
        let tab = self.state.focus.expect("focused");
        let doc = self.doc(tab);
        self.repaints
            .wait_until("the document info", || doc.info().is_some());
        self.frames_until("the layout", |rig| rig.pdf(tab).ui.layout().is_some());
        // 100 %: pages are taller than the view, so matches lie off screen.
        dispatch(
            &mut self.state,
            Action::SetZoom {
                tab,
                zoom: ZoomMode::Custom(1.0),
            },
            &self.ctx,
        );
        self.frames(2);
        tab
    }

    fn doc(&self, tab: TabId) -> DocumentHandle {
        let doc = self.state.tabs.pdf(tab).expect("pdf tab").doc;
        self.state.docs.get(doc).expect("doc").clone()
    }

    fn pdf(&self, tab: TabId) -> &PdfTab {
        self.state.tabs.pdf(tab).expect("pdf tab")
    }

    fn search(&self, tab: TabId) -> &SearchState {
        &self.pdf(tab).ui.search
    }

    /// One frame of the window: shortcuts, the window, then the actions it queued.
    fn frame(&mut self, events: Vec<Event>) {
        self.time += self.step;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(1000.0, 700.0),
            )),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let state = &mut self.state;
        let mut queue = Vec::new();
        self.ctx
            .run_ui(input, |ui| {
                queue.extend(commands::handle_shortcuts(ui.ctx(), state));
                show_window(ui, state, 0, &mut queue);
            })
            .drop_without_applying_deltas();
        self.state.actions.append(&mut queue);
        dispatch_queued(&mut self.state, &self.ctx);
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.frame(Vec::new());
        }
    }

    fn frames_until(&mut self, what: &str, mut check: impl FnMut(&Rig) -> bool) {
        let deadline = Instant::now() + crate::views::test_support::TIMEOUT;
        loop {
            self.frame(Vec::new());
            if check(self) {
                return;
            }
            self.repaints.wait_one(what, deadline);
        }
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(vec![
            Event::ModifiersChanged(modifiers),
            Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            },
        ]);
        self.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    }

    fn type_text(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.to_owned())]);
    }

    /// Moves the clock past the input delay, so that a typed query is searched in the next
    /// frame whatever `step` is.
    fn pass_input_delay(&mut self) {
        self.time += INPUT_DELAY_SECS + 0.05;
    }

    /// One frame like [`Rig::frame`], returning the buttons of the accessibility tree:
    /// label, bounds and whether they are disabled.
    fn button_nodes(&mut self) -> Vec<(String, Rect, bool)> {
        self.ctx.enable_accesskit();
        self.time += self.step;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(1000.0, 700.0),
            )),
            time: Some(self.time),
            ..Default::default()
        };
        let state = &mut self.state;
        let mut queue = Vec::new();
        let output = self.ctx.run_ui(input, |ui| {
            queue.extend(commands::handle_shortcuts(ui.ctx(), state));
            show_window(ui, state, 0, &mut queue);
        });
        let update = output.platform_output.accesskit_update.clone();
        output.drop_without_applying_deltas();
        self.state.actions.append(&mut queue);
        dispatch_queued(&mut self.state, &self.ctx);
        update
            .map(|u| u.nodes)
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, n)| n.role() == egui::accesskit::Role::Button)
            .filter_map(|(_, n)| {
                let b = n.bounds()?;
                Some((
                    n.label()?.to_owned(),
                    Rect::from_min_max(
                        egui::Pos2::new(b.x0 as f32, b.y0 as f32),
                        egui::Pos2::new(b.x1 as f32, b.y1 as f32),
                    ),
                    n.is_disabled(),
                ))
            })
            .collect()
    }

    /// The center of the button called `label` in the accessibility tree.
    fn button_center(&mut self, label: &str) -> egui::Pos2 {
        let nodes = self.button_nodes();
        nodes
            .iter()
            .find(|(l, _, _)| l == label)
            .unwrap_or_else(|| panic!("no button {label:?} in {nodes:?}"))
            .1
            .center()
    }

    /// A primary click at `pos`, over three frames.
    fn click(&mut self, pos: egui::Pos2) {
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
    }

    fn history_texts(&self) -> Vec<String> {
        self.state
            .search_history
            .entries()
            .iter()
            .map(|e| e.text.clone())
            .collect()
    }

    /// Opens the bar with Ctrl+F and waits until its field has the keyboard.
    fn open_bar(&mut self, tab: TabId) {
        self.key(Key::F, Modifiers::CTRL);
        self.frames(2);
        assert!(self.search(tab).open, "Ctrl+F opened the bar");
        assert!(self.ctx.text_edit_focused(), "the field has the keyboard");
    }

    /// Types a query and runs frames until the search finished and chose a current match.
    fn search_for(&mut self, tab: TabId, text: &str) {
        self.type_text(text);
        self.pass_input_delay();
        self.frames_until("the search to finish", |rig| {
            let s = rig.search(tab);
            s.live && s.snapshot().finished && !s.is_searching()
        });
    }
}

fn generation_of(doc: &DocumentHandle) -> u32 {
    doc.info()
        .map(|i| i.generation)
        .expect("the document is open")
}

fn state_on(rig: &Rig) -> (SearchState, Notifier) {
    (SearchState::default(), rig.pump.notifier.clone())
}

/// Ticks until the job has finished and its matches are shown.
fn finish(
    st: &mut SearchState,
    rig: &Rig,
    doc: &DocumentHandle,
    notifier: &Notifier,
    anchor: Location,
    now: f64,
) {
    rig.pump.wait_until("the search to finish", || {
        st.tick(doc, notifier, doc.info().map(|i| i.generation), anchor, now);
        st.live && st.snapshot().finished
    });
}

#[test]
fn typing_starts_the_search_and_the_results_come_into_the_tab() {
    let pdf = needle_doc(
        "wp53-typing",
        &[(1, 100.0), (3, 300.0), (3, 500.0), (6, 100.0)],
    );
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    assert_eq!(rig.search(tab).starts, 0, "an empty field searches nothing");
    rig.search_for(tab, "needle");
    let s = rig.search(tab);
    assert_eq!(s.query.text, "needle");
    assert_eq!(s.starts, 1);
    assert_eq!(s.snapshot().matches.len(), 4);
    assert!(s.current_index().is_some(), "a current match was chosen");
    assert_eq!(
        s.snapshot()
            .matches
            .iter()
            .map(|x| x.page)
            .collect::<Vec<_>>(),
        vec![1, 3, 3, 6]
    );
}

#[test]
fn a_new_query_cancels_the_old_search_and_replaces_its_results() {
    let pdf = needle_doc("wp53-replace", &[(1, 100.0), (3, 300.0)]);
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    let doc = rig.doc(tab);
    let (mut st, notifier) = state_on(&rig);
    st.query.text = "needle".into();
    st.start(&doc, &notifier, at(0, 0.0), Some(generation_of(&doc)));
    let first_job = Arc::downgrade(st.job.as_ref().expect("job"));
    finish(&mut st, &rig, &doc, &notifier, at(0, 0.0), 0.0);
    assert_eq!(st.snapshot().matches.len(), 2);

    st.query.text = "heading".into();
    st.start(&doc, &notifier, at(0, 0.0), Some(generation_of(&doc)));
    assert!(
        first_job.upgrade().is_none(),
        "the first job was dropped, which cancels it"
    );
    assert_eq!(st.starts, 2);
    // Until the new job has something, the old matches stay on screen.
    assert!(!st.live);
    assert_eq!(st.snapshot().matches.len(), 2);
    rig.pump.wait_until("the second search", || {
        st.tick(&doc, &notifier, Some(generation_of(&doc)), at(0, 0.0), 0.0);
        st.live && st.snapshot().finished
    });
    assert_eq!(st.snapshot().matches.len(), 8, "one heading per page");
    assert!(
        st.snapshot()
            .matches
            .iter()
            .all(|x| x.matched.to_lowercase() == "heading")
    );
}

#[test]
fn typing_within_the_delay_starts_one_search() {
    let pdf = needle_doc("wp53-delay", &[(1, 100.0)]);
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    let doc = rig.doc(tab);
    let (mut st, notifier) = state_on(&rig);
    let generation = Some(generation_of(&doc));
    st.query.text = "n".into();
    st.edited(10.00);
    assert!(
        st.tick(&doc, &notifier, generation, at(0, 0.0), 10.05)
            .repaint_after
            .is_some()
    );
    st.query.text = "ne".into();
    st.edited(10.05);
    st.tick(&doc, &notifier, generation, at(0, 0.0), 10.10);
    st.query.text = "nee".into();
    st.edited(10.10);
    let wait = st
        .tick(&doc, &notifier, generation, at(0, 0.0), 10.20)
        .repaint_after;
    assert_eq!(st.starts, 0, "still within the delay of the last keystroke");
    assert!(wait.is_some_and(|w| w.as_secs_f64() <= INPUT_DELAY_SECS));
    st.tick(&doc, &notifier, generation, at(0, 0.0), 10.26);
    assert_eq!(st.starts, 1);
    assert_eq!(st.running.as_ref().map(|q| q.text.as_str()), Some("nee"));
    // Nothing more is due.
    st.tick(&doc, &notifier, generation, at(0, 0.0), 11.0);
    assert_eq!(st.starts, 1);
}

#[test]
fn the_first_match_after_the_viewed_page_becomes_the_current_one() {
    let pdf = needle_doc("wp53-current", &[(1, 100.0), (3, 300.0), (6, 100.0)]);
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    let doc = rig.doc(tab);
    let (mut st, notifier) = state_on(&rig);
    st.query.text = "needle".into();
    // Reading page 5 (index 4): the search begins there and goes on to the end.
    let anchor = at(4, 0.0);
    st.start(&doc, &notifier, anchor, Some(generation_of(&doc)));
    let mut revealed = false;
    rig.pump.wait_until("the current match", || {
        revealed |= st
            .tick(&doc, &notifier, Some(generation_of(&doc)), anchor, 0.0)
            .reveal;
        st.current_index().is_some()
    });
    assert!(revealed, "the view is asked to show it");
    assert_eq!(st.current_match().map(|x| x.page), Some(6));
    finish(&mut st, &rig, &doc, &notifier, anchor, 0.0);
    assert_eq!(
        st.current_match().map(|x| x.page),
        Some(6),
        "it stays when matches before it arrive"
    );
    assert_eq!(st.snapshot().matches.len(), 3);
    assert_eq!(st.current_index(), Some(2));

    // Next wraps to the first match of the document and says so; previous wraps back.
    assert_eq!(st.step(true, anchor, 5.0), Some(0));
    assert_eq!(st.wrap_notice(5.5).map(|n| n.0), Some(Wrap::ToStart));
    assert_eq!(st.wrap_notice(5.0 + WRAP_NOTICE_SECS + 0.1), None);
    assert_eq!(st.step(true, anchor, 6.0), Some(1));
    assert_eq!(st.step(false, anchor, 7.0), Some(0));
    assert_eq!(st.step(false, anchor, 8.0), Some(2));
    assert_eq!(st.wrap_notice(8.1).map(|n| n.0), Some(Wrap::ToEnd));
    assert_eq!(st.current_match().map(|x| x.page), Some(6));
    assert!(st.list_follow, "the list scrolls to the new current match");
}

#[test]
fn a_match_off_screen_is_shown_a_third_down_and_one_in_view_does_not_move_the_view() {
    let pdf = needle_doc("wp53-reveal", &[(0, 150.0), (4, 300.0)]);
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    let start = rig.pdf(tab).view.anchor;
    rig.open_bar(tab);
    rig.search_for(tab, "needle");
    rig.frames(2);
    // The first match is on page 0, in view: the view stayed.
    assert_eq!(rig.search(tab).current_match().map(|x| x.page), Some(0));
    assert_eq!(rig.pdf(tab).view.anchor, start, "the view stayed");
    assert_eq!(
        rig.pdf(tab).view.history.len(),
        1,
        "no move, no history entry"
    );

    // Next goes to page 4, which is far below: its line is a third down from the top.
    rig.key(Key::Enter, Modifiers::NONE);
    rig.frames(2);
    let pdf_tab = rig.pdf(tab);
    let current = rig.search(tab).current_match().expect("current");
    assert_eq!(current.page, 4);
    let layout = pdf_tab.ui.layout().expect("layout");
    let line = layout.page_rect(4).y0 + current.rects[0].y0 * layout.scale();
    let on_screen = line - pdf_tab.ui.scroll().y;
    let third = pdf_tab.ui.viewport().h / 3.0;
    assert!(
        (on_screen - third).abs() < 1.5,
        "line at {on_screen}, a third is {third}"
    );

    // Another look at the same match (F3 on a one-match search wraps to it): in view, so the
    // view does not move.
    let before = rig.pdf(tab).ui.scroll();
    let Some(Tab::Pdf(pdf_tab)) = rig.state.tabs.get_mut(tab) else {
        panic!("pdf tab");
    };
    assert!(!reveal_current(pdf_tab, Record::FirstDeparture));
    assert_eq!(rig.pdf(tab).ui.scroll(), before);
}

#[test]
fn many_steps_make_one_history_entry_and_a_click_in_the_list_makes_another() {
    let places = [
        (2, 100.0),
        (3, 100.0),
        (4, 100.0),
        (5, 100.0),
        (6, 100.0),
        (7, 100.0),
    ];
    let pdf = needle_doc("wp53-history", &places);
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    let start = rig.pdf(tab).view.anchor;
    rig.open_bar(tab);
    rig.search_for(tab, "needle");
    rig.frames(2);
    // Searching moved the view to the first match (page 2): one entry.
    assert_eq!(rig.search(tab).current_match().map(|x| x.page), Some(2));
    assert_eq!(rig.pdf(tab).view.history.len(), 2);
    for _ in 0..5 {
        rig.key(Key::Enter, Modifiers::NONE);
        rig.frames(2);
    }
    assert_eq!(rig.search(tab).current_match().map(|x| x.page), Some(7));
    assert_eq!(rig.pdf(tab).view.history.len(), 2, "stepping adds nothing");
    // One step back is where the search began.
    dispatch(&mut rig.state, Action::Back(tab), &rig.ctx);
    rig.frames(2);
    let back = rig.pdf(tab).view.anchor;
    assert_eq!((back.page, back.y.round()), (start.page, start.y.round()));
    assert!(!rig.pdf(tab).view.history.can_back());

    // A click on a row of the list goes far away: a long jump with its own entry.
    dispatch(&mut rig.state, Action::Forward(tab), &rig.ctx);
    rig.frames(2);
    let len = rig.pdf(tab).view.history.len();
    let Some(Tab::Pdf(pdf_tab)) = rig.state.tabs.get_mut(tab) else {
        panic!("pdf tab");
    };
    assert!(go_to_result(pdf_tab, 0));
    assert_eq!(rig.pdf(tab).view.history.len(), len + 1);
    assert_eq!(rig.search(tab).current_index(), Some(0));
    // The match is a third down from the top edge: the top edge is above its page.
    assert!((1..=2).contains(&rig.pdf(tab).view.anchor.page));
    // Going back from there returns to the place the click left.
    rig.frames(2);
    dispatch(&mut rig.state, Action::Back(tab), &rig.ctx);
    assert!(
        rig.pdf(tab).view.anchor.page >= 6,
        "{:?}",
        rig.pdf(tab).view.anchor
    );
}

#[test]
fn the_options_change_the_results_and_a_bad_regex_is_an_error() {
    let pdf = {
        let mut b = PdfBuilder::new();
        b = b.page(595.0, 842.0, |p| {
            p.text(72.0, 100.0, 12.0, "Foo foo FOO food");
        });
        b.write_temp("wp53-options")
    };
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    let doc = rig.doc(tab);
    let (mut st, notifier) = state_on(&rig);
    let count = |st: &mut SearchState, rig: &Rig, doc: &DocumentHandle, notifier: &Notifier| {
        st.start(doc, notifier, at(0, 0.0), Some(generation_of(doc)));
        rig.pump.wait_until("the search", || {
            st.tick(doc, notifier, Some(generation_of(doc)), at(0, 0.0), 0.0);
            st.live && st.snapshot().finished
        });
        st.snapshot().matches.len()
    };
    st.query.text = "foo".into();
    assert_eq!(
        count(&mut st, &rig, &doc, &notifier),
        4,
        "ignoring case, inside words"
    );
    st.query.case_sensitive = true;
    assert_eq!(
        count(&mut st, &rig, &doc, &notifier),
        2,
        "foo and the one in food"
    );
    st.query.case_sensitive = false;
    st.query.whole_word = true;
    assert_eq!(
        count(&mut st, &rig, &doc, &notifier),
        3,
        "not the one in food"
    );
    st.query.whole_word = false;
    st.query.regex = true;
    st.query.text = "fo+d".into();
    assert_eq!(count(&mut st, &rig, &doc, &notifier), 1);

    // A regular expression that does not compile: an error, and the old results are gone.
    st.query.text = "(".into();
    st.start(&doc, &notifier, at(0, 0.0), Some(generation_of(&doc)));
    assert!(st.error().is_some());
    assert!(st.snapshot().matches.is_empty());
    assert!(st.current_index().is_none());
    assert!(st.job.is_none(), "nothing runs");
    assert!(!st.no_match(), "an error is not \"no match\"");
    // Fixing it searches again and clears the error.
    st.query.text = "fo+".into();
    assert_eq!(count(&mut st, &rig, &doc, &notifier), 4);
    assert!(st.error().is_none());
}

#[test]
fn no_match_is_told_once_the_search_is_over() {
    let pdf = needle_doc("wp53-nomatch", &[(1, 100.0)]);
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    rig.search_for(tab, "zzzz");
    let s = rig.search(tab);
    assert!(s.no_match());
    assert!(s.snapshot().matches.is_empty() && s.current_index().is_none());
    assert_eq!(count_text(None, s.snapshot(), None), template("find.none"));
}

fn select(pdf: &mut PdfTab, from: u32, to: u32, page: u32) {
    pdf.ui.selection.set_for_test(Selection {
        anchor: TextPos { page, ch: from },
        focus: TextPos { page, ch: to },
    });
}

#[test]
fn ctrl_f_with_a_selected_word_searches_for_it_and_long_or_multiline_selections_are_not_taken() {
    let pdf = {
        let long = "L".repeat(250);
        PdfBuilder::new()
            .page(3000.0, 842.0, |p| {
                p.text(72.0, 100.0, 12.0, "alpha beta");
                p.text(72.0, 130.0, 12.0, "gamma delta");
                p.text(72.0, 200.0, 12.0, &long);
            })
            .write_temp("wp53-selection")
    };
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    let doc = rig.doc(tab);
    let page_text = doc.page_text_wait(0).expect("page text");
    let chars: String = page_text.chars.iter().map(|c| c.ch).collect();
    let start = chars.find("beta").expect("beta") as u32;

    let Some(Tab::Pdf(p)) = rig.state.tabs.get_mut(tab) else {
        panic!("pdf tab");
    };
    select(p, start, start + 4, 0);
    dispatch(&mut rig.state, Action::Find(tab), &rig.ctx);
    let s = rig.search(tab);
    assert!(s.open);
    assert_eq!(s.query.text, "beta");
    assert_eq!(s.starts, 1, "searched at once");
    rig.frames_until("the result", |rig| {
        let s = rig.search(tab);
        s.live && s.snapshot().finished
    });
    assert_eq!(rig.search(tab).snapshot().matches.len(), 1);

    // Two lines: not taken over (the old query stays).
    let end = chars.find("delta").expect("delta") as u32 + 5;
    let Some(Tab::Pdf(p)) = rig.state.tabs.get_mut(tab) else {
        panic!("pdf tab");
    };
    p.ui.search.close();
    p.ui.search.query.text.clear();
    select(p, start, end, 0);
    dispatch(&mut rig.state, Action::Find(tab), &rig.ctx);
    assert!(rig.search(tab).open);
    assert_eq!(rig.search(tab).query.text, "");
    assert_eq!(rig.search(tab).starts, 1, "nothing new was started");

    // The context menu entry takes the same two lines, joined.
    dispatch(&mut rig.state, Action::FindSelection(tab), &rig.ctx);
    let text = rig.search(tab).query.text.clone();
    assert!(
        text.starts_with("beta") && text.ends_with("delta") && !text.contains('\n'),
        "{text:?}"
    );
    assert_eq!(rig.search(tab).starts, 2);

    // Too long for Ctrl+F.
    let long_start = chars.find(&"L".repeat(250)).expect("long line") as u32;
    let Some(Tab::Pdf(p)) = rig.state.tabs.get_mut(tab) else {
        panic!("pdf tab");
    };
    p.ui.search.close();
    p.ui.search.query.text.clear();
    select(p, long_start, long_start + 250, 0);
    dispatch(&mut rig.state, Action::Find(tab), &rig.ctx);
    assert_eq!(rig.search(tab).query.text, "");
}

#[test]
fn escape_closes_the_bar_clears_the_highlights_and_keeps_the_query() {
    let pdf = needle_doc("wp53-escape", &[(0, 150.0)]);
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    rig.search_for(tab, "needle");
    rig.frames(2);
    {
        let pdf_tab = rig.pdf(tab);
        let layout = pdf_tab.ui.layout().expect("layout");
        let rects =
            pdf_tab
                .ui
                .search
                .highlights(layout, pdf_tab.ui.scroll(), pdf_tab.ui.viewport());
        assert_eq!(rects.len(), 1);
        assert!(rects[0].current);
    }
    rig.key(Key::Escape, Modifiers::NONE);
    rig.frames(2);
    let pdf_tab = rig.pdf(tab);
    assert!(!pdf_tab.ui.search.open);
    assert_eq!(pdf_tab.ui.search.query.text, "needle", "remembered");
    let layout = pdf_tab.ui.layout().expect("layout");
    assert!(
        pdf_tab
            .ui
            .search
            .highlights(layout, pdf_tab.ui.scroll(), pdf_tab.ui.viewport())
            .is_empty()
    );
    assert!(pdf_tab.ui.search.job.is_none(), "the search was cancelled");
    assert!(
        !rig.ctx.text_edit_focused(),
        "the field gave up the keyboard"
    );

    // Ctrl+F again: the remembered text is in the field and is searched again.
    rig.open_bar(tab);
    assert_eq!(rig.search(tab).query.text, "needle");
    rig.frames_until("the second search", |rig| {
        let s = rig.search(tab);
        s.live && s.snapshot().finished
    });
    assert_eq!(rig.search(tab).snapshot().matches.len(), 1);
}

#[test]
fn enter_and_f3_move_between_matches_without_a_panic() {
    let pdf = needle_doc("wp53-enter", &[(1, 100.0), (3, 100.0), (5, 100.0)]);
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    rig.search_for(tab, "needle");
    let first = rig.search(tab).current_index();
    assert_eq!(first, Some(0));
    rig.key(Key::Enter, Modifiers::NONE);
    assert_eq!(rig.search(tab).current_index(), Some(1));
    rig.key(Key::F3, Modifiers::NONE);
    assert_eq!(rig.search(tab).current_index(), Some(2));
    rig.key(Key::Enter, Modifiers::SHIFT);
    assert_eq!(rig.search(tab).current_index(), Some(1));
    rig.key(Key::F3, Modifiers::SHIFT);
    assert_eq!(rig.search(tab).current_index(), Some(0));
    // Wraps from the first back to the last and says so.
    rig.key(Key::F3, Modifiers::SHIFT);
    assert_eq!(rig.search(tab).current_index(), Some(2));
    assert!(rig.search(tab).wrap_notice(rig.time).is_some());
    assert!(
        rig.ctx.text_edit_focused(),
        "the field keeps the keyboard through Enter"
    );
    assert_eq!(
        rig.search(tab).query.text,
        "needle",
        "Enter does not change the text"
    );
}

#[test]
fn f3_works_from_the_view_through_the_command_table() {
    let pdf = needle_doc("wp53-f3", &[(1, 100.0), (3, 100.0)]);
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    rig.search_for(tab, "needle");
    // Esc leaves the field; the bar stays open only if Esc did not close it... so click out
    // by closing and reopening through F3 with the remembered query instead.
    rig.key(Key::Escape, Modifiers::NONE);
    assert!(!rig.search(tab).open);
    rig.key(Key::F3, Modifiers::NONE);
    assert!(rig.search(tab).open, "F3 without a search opens it");
    rig.frames_until("the search", |rig| {
        let s = rig.search(tab);
        s.live && s.snapshot().finished && s.current_index().is_some()
    });
    let at_first = rig.search(tab).current_index();
    rig.ctx.memory_mut(|m| m.surrender_focus(input_id(tab)));
    rig.frames(2);
    assert!(!rig.ctx.text_edit_focused());
    rig.key(Key::F3, Modifiers::NONE);
    assert_ne!(rig.search(tab).current_index(), at_first, "F3 stepped");
    rig.key(Key::F3, Modifiers::SHIFT);
    assert_eq!(
        rig.search(tab).current_index(),
        at_first,
        "Shift+F3 stepped back"
    );
}

#[test]
fn typing_in_the_field_does_not_scroll_the_view_but_the_same_keys_do_without_it() {
    let pdf = needle_doc("wp53-keys", &[(0, 150.0)]);
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    let key_event = |key| Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    let before = rig.pdf(tab).ui.scroll();
    rig.frame(vec![
        key_event(Key::Space),
        Event::Text(" ".into()),
        key_event(Key::ArrowDown),
        key_event(Key::PageDown),
        Event::Text("zz".into()),
    ]);
    rig.frames(2);
    assert_eq!(rig.pdf(tab).ui.scroll(), before, "the view did not move");
    assert_eq!(
        rig.search(tab).query.text,
        " zz",
        "the keys went to the field"
    );

    // With the bar closed the same keys scroll the view.
    rig.key(Key::Escape, Modifiers::NONE);
    assert!(!rig.search(tab).open);
    rig.frame(vec![key_event(Key::PageDown)]);
    rig.frames(2);
    assert!(
        rig.pdf(tab).ui.scroll().y > before.y + 10.0,
        "PageDown scrolls once the field is gone"
    );
}

#[test]
fn find_is_disabled_on_the_start_page_and_in_a_comparison_tab() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    assert!(matches!(
        state.tabs.get(state.focus.expect("focus")),
        Some(Tab::Start)
    ));
    for id in ["edit.find", "edit.find_next", "edit.find_prev"] {
        let command = commands::command(id).expect(id);
        assert!(!(command.enabled)(&state), "{id} on the start page");
        assert_eq!(command.run(&state), None);
    }

    let a = needle_doc("wp53-cmp-a", &[(1, 100.0)]);
    let b = needle_doc("wp53-cmp-b", &[(2, 100.0)]);
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget {
            path: a.path().to_path_buf(),
            page: None,
        }]),
        &ctx,
    );
    let pdf_tab = state.focus.expect("pdf tab");
    for id in ["edit.find", "edit.find_next", "edit.find_prev"] {
        let command = commands::command(id).expect(id);
        assert!((command.enabled)(&state), "{id} on a PDF tab");
    }
    assert_eq!(
        commands::command("edit.find").and_then(|c| c.run(&state)),
        Some(Action::Find(pdf_tab))
    );
    dispatch(
        &mut state,
        Action::StartDiff {
            left: a.path().to_path_buf(),
            right: b.path().to_path_buf(),
        },
        &ctx,
    );
    let diff_tab = state.focus.expect("diff tab");
    assert!(state.tabs.diff(diff_tab).is_some());
    for id in ["edit.find", "edit.find_next", "edit.find_prev"] {
        let command = commands::command(id).expect(id);
        assert!(!(command.enabled)(&state), "{id} in a comparison tab");
        assert_eq!(command.run(&state), None);
    }
    // The actions do nothing for a tab that is not a PDF tab.
    for action in [
        Action::Find(diff_tab),
        Action::FindNext(diff_tab),
        Action::FindPrev(diff_tab),
        Action::FindSelection(diff_tab),
    ] {
        dispatch(&mut state, action, &ctx);
    }
}

#[test]
fn the_list_panel_draws_while_results_grow_and_follows_the_current_match() {
    let places: Vec<(usize, f32)> = (0..8).flat_map(|p| [(p, 100.0), (p, 300.0)]).collect();
    let pdf = needle_doc("wp53-list", &places);
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    // Open the list: the toggle is part of the bar, so set it as its click does.
    if let Some(Tab::Pdf(p)) = rig.state.tabs.get_mut(tab) {
        p.ui.search.list_open = true;
    }
    rig.search_for(tab, "needle");
    rig.frames(3);
    assert_eq!(rig.search(tab).snapshot().matches.len(), 16);
    for _ in 0..5 {
        rig.key(Key::Enter, Modifiers::NONE);
    }
    rig.frames(3);
    assert_eq!(rig.search(tab).current_index(), Some(5));
    // The rows are cached for the snapshot and cover every match.
    let outline = Outline::default();
    let rows = {
        let Some(Tab::Pdf(p)) = rig.state.tabs.get_mut(tab) else {
            panic!("pdf tab");
        };
        p.ui.search.rows(&outline, 1)
    };
    assert_eq!(rows.len(), 16 + 8);
    let again = {
        let Some(Tab::Pdf(p)) = rig.state.tabs.get_mut(tab) else {
            panic!("pdf tab");
        };
        p.ui.search.rows(&outline, 1)
    };
    assert!(
        Arc::ptr_eq(&rows, &again),
        "no new rows without new matches"
    );
    // Closing the bar hides the list with it.
    rig.key(Key::Escape, Modifiers::NONE);
    rig.frames(2);
    assert!(!rig.search(tab).open);
}

// --- the search history (WP-56) ----------------------------------------------------------

fn hist_q(text: &str, whole_word: bool) -> SearchQuery {
    SearchQuery {
        text: text.to_string(),
        whole_word,
        ..SearchQuery::default()
    }
}

#[test]
fn enter_records_the_query_but_typing_alone_does_not() {
    let pdf = needle_doc("wp56-enter", &[(1, 100.0), (3, 100.0)]);
    let mut rig = Rig::new();
    rig.step = 0.0;
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    rig.search_for(tab, "needle");
    rig.frames(2);
    assert!(rig.history_texts().is_empty(), "not before it is used");
    rig.key(Key::Enter, Modifiers::NONE);
    rig.frames(2);
    assert_eq!(rig.history_texts(), ["needle"]);
    // Shift+Enter and more Enters keep it one entry.
    rig.key(Key::Enter, Modifiers::SHIFT);
    rig.key(Key::Enter, Modifiers::NONE);
    assert_eq!(rig.history_texts(), ["needle"]);
}

#[test]
fn closing_the_bar_records_a_query_that_was_searched_but_not_an_empty_one() {
    let pdf = needle_doc("wp56-close", &[(1, 100.0)]);
    let mut rig = Rig::new();
    rig.step = 0.0;
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    rig.key(Key::Escape, Modifiers::NONE);
    assert!(!rig.search(tab).open);
    assert!(
        rig.history_texts().is_empty(),
        "an empty query is not recorded"
    );

    rig.open_bar(tab);
    rig.search_for(tab, "needle");
    rig.key(Key::Escape, Modifiers::NONE);
    rig.frames(2);
    assert!(!rig.search(tab).open);
    assert_eq!(rig.history_texts(), ["needle"]);

    // The × button of the bar closes and records too.
    dispatch(&mut rig.state, Action::ClearSearchHistory, &rig.ctx);
    rig.open_bar(tab);
    rig.frames_until("the search", |rig| rig.search(tab).snapshot().finished);
    let close = rig.button_center("×");
    rig.click(close);
    rig.frames(2);
    assert!(!rig.search(tab).open);
    assert_eq!(rig.history_texts(), ["needle"]);
}

#[test]
fn a_click_in_the_result_list_records_the_query() {
    let pdf = needle_doc("wp56-list", &[(1, 100.0), (4, 100.0)]);
    let mut rig = Rig::new();
    rig.step = 0.0;
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    rig.search_for(tab, "needle");
    rig.frames(2);
    assert!(rig.history_texts().is_empty());
    let Some(Tab::Pdf(p)) = rig.state.tabs.get_mut(tab) else {
        panic!("pdf tab");
    };
    assert!(go_to_result(p, 1));
    rig.frames(2);
    assert_eq!(rig.history_texts(), ["needle"]);
}

#[test]
fn f3_records_the_query_and_does_not_rewrite_the_history_each_time() {
    let pdf = needle_doc("wp56-f3", &[(1, 100.0), (3, 100.0), (5, 100.0)]);
    let mut rig = Rig::new();
    rig.step = 0.0;
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    rig.search_for(tab, "needle");
    rig.key(Key::Escape, Modifiers::NONE);
    dispatch(&mut rig.state, Action::ClearSearchHistory, &rig.ctx);
    // F3 with the bar closed opens it and searches again; the field gives up the keyboard so
    // that F3 reaches the command table.
    rig.key(Key::F3, Modifiers::NONE);
    rig.frames_until("the search", |rig| {
        let s = rig.search(tab);
        s.live && s.snapshot().finished && s.current_index().is_some()
    });
    rig.ctx.memory_mut(|m| m.surrender_focus(input_id(tab)));
    rig.frames(2);
    assert!(!rig.ctx.text_edit_focused());
    assert!(rig.history_texts().is_empty(), "opening records nothing");
    rig.key(Key::F3, Modifiers::NONE);
    assert_eq!(rig.history_texts(), ["needle"]);
    let stamp = rig.state.search_history.entries()[0].last_used;
    rig.state
        .memory
        .set_clock(std::sync::Arc::new(move || stamp + 500));
    rig.key(Key::F3, Modifiers::SHIFT);
    rig.key(Key::F3, Modifiers::NONE);
    assert_eq!(rig.history_texts(), ["needle"]);
    assert_eq!(
        rig.state.search_history.entries()[0].last_used,
        stamp,
        "the newest query is not touched again"
    );
}

#[test]
fn a_query_that_stays_with_results_is_recorded_after_two_seconds_and_a_beginning_is_replaced() {
    let pdf = needle_doc("wp56-settle", &[(1, 100.0)]);
    let mut rig = Rig::new();
    rig.step = 0.0;
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    rig.search_for(tab, "nee");
    rig.time += 3.0;
    rig.frames(3);
    assert_eq!(rig.history_texts(), ["nee"]);
    rig.type_text("dle");
    rig.pass_input_delay();
    rig.frames_until("the search", |rig| {
        let s = rig.search(tab);
        s.query.text == "needle" && s.live && s.snapshot().finished && !s.is_searching()
    });
    assert_eq!(rig.history_texts(), ["nee"], "not yet: it keeps changing");
    rig.time += 3.0;
    rig.frames(3);
    assert_eq!(
        rig.history_texts(),
        ["needle"],
        "the beginning was replaced"
    );
    // A query without results is never recorded.
    rig.type_text("zzz");
    rig.pass_input_delay();
    rig.frames_until("the search", |rig| {
        let s = rig.search(tab);
        s.query.text == "needlezzz" && s.no_match()
    });
    rig.time += 5.0;
    rig.frames(3);
    assert_eq!(rig.history_texts(), ["needle"]);
}

#[test]
fn ctrl_f_in_a_tab_that_never_searched_takes_the_newest_history_entry() {
    let pdf = needle_doc("wp56-fill", &[(1, 100.0), (3, 100.0)]);
    let mut rig = Rig::new();
    rig.step = 0.0;
    let tab = rig.open(&pdf);
    rig.state.search_history.record(&hist_q("other", false), 1);
    rig.state.search_history.record(&hist_q("needle", true), 2);
    rig.open_bar(tab);
    let s = rig.search(tab);
    assert_eq!(s.query.text, "needle");
    assert!(s.query.whole_word, "the options come along");
    assert_eq!(s.starts, 1, "searched at once");
    rig.frames_until("the search", |rig| rig.search(tab).snapshot().finished);
    assert_eq!(rig.search(tab).snapshot().matches.len(), 2);
    // The text is selected, so typing replaces it.
    let state = TextEdit::load_state(&rig.ctx, input_id(tab)).expect("field state");
    let range = state.cursor.char_range().expect("a selection");
    let sorted = range.as_sorted_char_range();
    assert_eq!((sorted.start.0, sorted.end.0), (0, 6));
}

#[test]
fn ctrl_f_with_an_empty_history_or_a_selected_word_or_an_old_query_does_not_take_it() {
    let pdf = needle_doc("wp56-fill2", &[(0, 150.0)]);
    let mut rig = Rig::new();
    rig.step = 0.0;
    let tab = rig.open(&pdf);
    // No history: an empty field, nothing started.
    rig.open_bar(tab);
    assert_eq!(rig.search(tab).query.text, "");
    assert_eq!(rig.search(tab).starts, 0);
    rig.key(Key::Escape, Modifiers::NONE);

    // A selected word wins over the history.
    rig.state
        .search_history
        .record(&hist_q("history", false), 1);
    let doc = rig.doc(tab);
    let page_text = doc.page_text_wait(0).expect("page text");
    let chars: String = page_text.chars.iter().map(|c| c.ch).collect();
    let start = chars.find("heading").expect("heading") as u32;
    let Some(Tab::Pdf(p)) = rig.state.tabs.get_mut(tab) else {
        panic!("pdf tab");
    };
    select(p, start, start + 7, 0);
    rig.open_bar(tab);
    assert_eq!(rig.search(tab).query.text, "heading");
    rig.key(Key::Escape, Modifiers::NONE);

    // A tab that has a query keeps it.
    rig.state.search_history.record(&hist_q("newer", false), 2);
    rig.open_bar(tab);
    assert_eq!(rig.search(tab).query.text, "heading");
}

#[test]
fn up_and_down_in_the_field_walk_through_the_history_without_scrolling_the_view() {
    let pdf = needle_doc("wp56-recall", &[(0, 150.0)]);
    let mut rig = Rig::new();
    rig.step = 0.0;
    let tab = rig.open(&pdf);
    rig.state.search_history.record(&hist_q("alpha", false), 1);
    rig.state.search_history.record(&hist_q("beta", true), 2);
    // Ctrl+F puts "beta" in the field (FIND-15); ↑ then skips it and shows "alpha".
    rig.open_bar(tab);
    rig.frames(2);
    assert_eq!(rig.search(tab).query.text, "beta");
    let scroll = rig.pdf(tab).ui.scroll();
    let starts = rig.search(tab).starts;
    rig.key(Key::ArrowUp, Modifiers::NONE);
    rig.frames(2);
    let s = rig.search(tab);
    assert_eq!(s.query.text, "alpha");
    assert!(!s.query.whole_word && !s.query.case_sensitive);
    assert_eq!(
        s.starts,
        starts + 1,
        "searched at once, without the input delay"
    );
    assert_eq!(rig.pdf(tab).ui.scroll(), scroll, "the view did not move");
    assert!(rig.ctx.text_edit_focused(), "the field keeps the keyboard");
    // At the oldest: ↑ stays.
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.search(tab).query.text, "alpha");
    // ↓ comes back to what was typed before the walk.
    rig.key(Key::ArrowDown, Modifiers::NONE);
    rig.frames(2);
    assert_eq!(rig.search(tab).query.text, "beta");
    assert!(rig.search(tab).query.whole_word);
    assert_eq!(rig.pdf(tab).ui.scroll(), scroll);
    // The whole text is selected after a walk step.
    let state = TextEdit::load_state(&rig.ctx, input_id(tab)).expect("field state");
    let range = state.cursor.char_range().expect("a selection");
    assert_ne!(range.primary.index, range.secondary.index);

    // Typing makes the field the user's own again: ↑ starts at the newest entry.
    rig.type_text("zz");
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.search(tab).query.text, "beta");
    assert_eq!(rig.pdf(tab).ui.scroll(), scroll);
}

#[test]
fn up_and_down_scroll_the_view_when_the_field_does_not_have_the_keyboard() {
    let pdf = needle_doc("wp56-view-keys", &[(0, 150.0)]);
    let mut rig = Rig::new();
    rig.step = 0.0;
    let tab = rig.open(&pdf);
    rig.state.search_history.record(&hist_q("alpha", false), 1);
    // The bar is closed: ↓ is the view's.
    let before = rig.pdf(tab).ui.scroll();
    rig.key(Key::ArrowDown, Modifiers::NONE);
    rig.frames(2);
    assert!(rig.pdf(tab).ui.scroll().y > before.y, "the view scrolled");
    assert!(!rig.search(tab).open);
}

#[test]
fn the_field_passes_the_keys_of_the_search_in_all_documents_on() {
    use crate::panels::sidebar::SidebarView;
    let pdf = needle_doc("wp57-keys", &[(0, 150.0), (1, 150.0)]);
    let mut rig = Rig::new();
    rig.step = 0.0;
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    // Ctrl+Shift+F in the field of the bar is not Ctrl+F: it shows the search view.
    rig.key(Key::F, Modifiers::CTRL | Modifiers::SHIFT);
    rig.frames(2);
    assert_eq!(rig.state.windows[0].sidebar_view, SidebarView::Search);
    assert!(rig.state.windows[0].toc_open);

    // F4 in the field of the bar steps through the results of the search in all documents.
    dispatch(
        &mut rig.state,
        Action::GlobalSearchFor("needle".to_owned()),
        &rig.ctx,
    );
    // This rig draws frames without the application's logic step, where that search runs.
    let deadline = Instant::now() + crate::views::test_support::TIMEOUT;
    while !rig.state.global_search.finished() {
        assert!(Instant::now() < deadline, "the search in all documents");
        crate::panels::global_search::tick(&mut rig.state, &rig.ctx);
        rig.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    rig.state.global_search.focus_input = None;
    rig.open_bar(tab);
    assert_eq!(rig.state.global_search.current(), None);
    rig.key(Key::F4, Modifiers::NONE);
    let first = rig.state.global_search.current().expect("a result");
    rig.key(Key::F4, Modifiers::NONE);
    let second = rig.state.global_search.current().expect("a result");
    assert_ne!(first, second);
    rig.key(Key::F4, Modifiers::SHIFT);
    assert_eq!(rig.state.global_search.current(), Some(first));
}

#[test]
fn the_history_button_has_a_name_is_disabled_when_empty_and_its_list_works() {
    let pdf = needle_doc("wp56-button", &[(0, 150.0)]);
    let mut rig = Rig::new();
    rig.step = 0.0;
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    // Empty history: the button is there and disabled.
    let nodes = rig.button_nodes();
    let found = nodes
        .iter()
        .find(|(label, _, _)| label == tr("find.history_label"))
        .expect("the history button has a name");
    assert!(found.2, "disabled without history");

    rig.state.search_history.record(&hist_q("alpha", false), 1);
    rig.state.search_history.record(&hist_q("beta", true), 2);
    rig.frames(2);
    let nodes = rig.button_nodes();
    let found = nodes
        .iter()
        .find(|(label, _, _)| label == tr("find.history_label"))
        .expect("the history button");
    assert!(!found.2, "enabled with history");

    // Open the list: a line per entry, newest first, and the clear button.
    let center = rig.button_center(tr("find.history_label"));
    rig.click(center);
    rig.frames(2);
    let nodes = rig.button_nodes();
    let position = |name: &str| {
        nodes
            .iter()
            .position(|(l, _, _)| l == name)
            .unwrap_or_else(|| panic!("no {name:?} in {nodes:?}"))
    };
    let beta_line = format!("beta ({})", tr("find.word_label"));
    let _ = (
        position(&beta_line),
        position("alpha"),
        position(tr("find.history_clear")),
    );

    // × removes the line and the list stays open.
    let remove_alpha = format!("{}: alpha", tr("find.history_remove"));
    let center = rig.button_center(&remove_alpha);
    rig.click(center);
    rig.frames(2);
    assert_eq!(rig.history_texts(), ["beta"]);
    assert!(
        rig.button_nodes().iter().any(|(l, _, _)| l == &beta_line),
        "the list is still open"
    );

    // A click on a line puts that search in the field, with its options, and closes the list.
    let center = rig.button_center(&beta_line);
    rig.click(center);
    rig.frames(3);
    assert_eq!(rig.search(tab).query.text, "beta");
    assert!(rig.search(tab).query.whole_word);
    assert!(
        !rig.button_nodes().iter().any(|(l, _, _)| l == &beta_line),
        "the list closed"
    );
    assert!(rig.ctx.text_edit_focused(), "the field has the keyboard");

    // Clear Search History empties the history.
    let center = rig.button_center(tr("find.history_label"));
    rig.click(center);
    rig.frames(2);
    let center = rig.button_center(tr("find.history_clear"));
    rig.click(center);
    rig.frames(2);
    assert!(rig.history_texts().is_empty());
}

#[test]
fn the_clear_command_is_in_the_edit_menu_and_needs_a_history() {
    let edit: Vec<&str> = commands::in_menu(MenuGroup::Edit).map(|c| c.id).collect();
    assert!(edit.contains(&"edit.clear_search_history"));
    let command = commands::command("edit.clear_search_history").expect("command");
    assert_eq!(command.shortcut, None);
    assert!(lookup(current_lang(), command.name_key).is_some());
    let mut state = AppState::new();
    assert!(!(command.enabled)(&state), "nothing to clear");
    assert_eq!(command.run(&state), None);
    state.search_history.record(&hist_q("x", false), 1);
    assert!((command.enabled)(&state));
    assert_eq!(command.run(&state), Some(Action::ClearSearchHistory));
}

// --- searching a part of the document (FIND-16) -----------------------------------------

/// Eight pages with "needle" at (page, y): chapter "A" runs from page 1 to the top of page 4
/// and holds the section "A.1" (page 2, 200 pt, to the top of page 4); chapter "B" starts on
/// page 5.
fn scoped_doc(stem: &str, with_outline: bool) -> TempPdf {
    let places = [(1, 100.0), (2, 300.0), (3, 300.0), (5, 200.0), (6, 100.0)];
    let mut b = PdfBuilder::new();
    for page in 0..8usize {
        b = b.page(595.0, 842.0, |p| {
            p.text(72.0, 60.0, 12.0, &format!("heading {page}"));
            for (at_page, y) in places {
                if at_page == page {
                    p.text(72.0, y, 12.0, "a needle here");
                }
            }
        });
    }
    if with_outline {
        b = b
            .outline("A", 2, 60.0, |o| {
                o.child("A.1", 3, 200.0);
            })
            .outline_leaf("B", 6, 60.0);
    }
    b.write_temp(stem)
}

impl Rig {
    /// Every node of the accessibility tree of a frame: role, name (the value of a label)
    /// and whether it is disabled.
    fn named_nodes(&mut self) -> Vec<(egui::accesskit::Role, String, bool)> {
        self.ctx.enable_accesskit();
        self.time += self.step;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(1000.0, 700.0),
            )),
            time: Some(self.time),
            ..Default::default()
        };
        let state = &mut self.state;
        let mut queue = Vec::new();
        let output = self.ctx.run_ui(input, |ui| {
            queue.extend(commands::handle_shortcuts(ui.ctx(), state));
            show_window(ui, state, 0, &mut queue);
        });
        let update = output.platform_output.accesskit_update.clone();
        output.drop_without_applying_deltas();
        self.state.actions.append(&mut queue);
        dispatch_queued(&mut self.state, &self.ctx);
        update
            .map(|u| u.nodes)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(_, n)| {
                let name = n.label().or_else(|| n.value())?.to_owned();
                Some((n.role(), name, n.is_disabled()))
            })
            .collect()
    }

    fn has_name(&mut self, name: &str) -> bool {
        self.named_nodes().iter().any(|(_, n, _)| n == name)
    }

    /// Opens the scope list and clicks the entry called `entry`.
    fn pick_scope(&mut self, entry: &str) {
        let button = self.button_center(tr("find.scope_label"));
        self.click(button);
        self.frames(2);
        let item = self.button_center(entry);
        self.click(item);
        self.frames(2);
    }

    fn wait_finished(&mut self, tab: TabId) {
        self.frames_until("the search to finish", |rig| {
            let s = rig.search(tab);
            s.live && s.snapshot().finished && !s.is_searching()
        });
    }

    fn match_pages(&self, tab: TabId) -> Vec<u32> {
        self.search(tab)
            .snapshot()
            .matches
            .iter()
            .map(|m| m.page)
            .collect()
    }

    /// Puts the view at `page`, `y` pt down, and lets a frame take it over.
    fn read_at(&mut self, tab: TabId, page: u32, y: f32) {
        let Some(Tab::Pdf(pdf)) = self.state.tabs.get_mut(tab) else {
            panic!("pdf tab");
        };
        pdf.view.anchor = at(page, y);
        self.frames(2);
    }
}

#[test]
fn a_scope_cuts_the_results_shows_a_chip_and_is_lifted_with_its_cross() {
    let pdf = scoped_doc("wp58-scope-bar", true);
    let mut rig = Rig::new();
    rig.step = 0.001;
    let tab = rig.open(&pdf);
    // Reading in section A.1.
    rig.read_at(tab, 2, 250.0);
    rig.open_bar(tab);
    rig.search_for(tab, "needle");
    assert_eq!(rig.match_pages(tab), [1, 2, 3, 5, 6]);

    // The scope button has its name; there is no chip yet.
    let nodes = rig.named_nodes();
    let button = nodes
        .iter()
        .find(|(_, n, _)| n == tr("find.scope_label"))
        .expect("the scope button has a name");
    assert!(!button.2, "enabled for a document with an outline");
    assert!(!nodes.iter().any(|(_, n, _)| n.starts_with("Scope: ")));

    // The list offers the document and each step of the path down to A.1.
    let list = rig.button_center(tr("find.scope_label"));
    rig.click(list);
    rig.frames(2);
    let names: Vec<String> = rig.button_nodes().into_iter().map(|(l, _, _)| l).collect();
    for want in [tr("find.scope_all"), "A", "A.1"] {
        assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
    }
    assert!(
        !names.iter().any(|n| n == "B"),
        "B does not contain the place"
    );

    // Chapter A: the three matches inside it, a chip with its name.
    let item = rig.button_center("A");
    rig.click(item);
    rig.wait_finished(tab);
    assert_eq!(rig.match_pages(tab), [1, 2, 3]);
    assert_eq!(rig.search(tab).scope().map(|c| c.title.as_str()), Some("A"));
    let chip = tr("find.scope_chip").replace("{}", "A");
    assert!(rig.has_name(&chip), "the chip says {chip}");
    let count = count_text(
        rig.search(tab).current_index(),
        rig.search(tab).snapshot(),
        None,
    );
    assert!(count.ends_with("/ 3"), "{count}");

    // Section A.1 inside it: two matches, and the chip shows the whole path.
    rig.pick_scope("A.1");
    rig.wait_finished(tab);
    assert_eq!(rig.match_pages(tab), [2, 3]);
    let chip = tr("find.scope_chip").replace("{}", "A › A.1");
    assert!(rig.has_name(&chip), "the chip says {chip}");

    // The cross lifts the scope: every match again, no chip.
    let cross = rig.button_center(tr("find.scope_clear_label"));
    rig.click(cross);
    rig.wait_finished(tab);
    assert_eq!(rig.match_pages(tab), [1, 2, 3, 5, 6]);
    assert!(rig.search(tab).scope().is_none());
    let nodes = rig.named_nodes();
    assert!(!nodes.iter().any(|(_, n, _)| n.starts_with("Scope: ")));
    assert!(
        !nodes
            .iter()
            .any(|(_, n, _)| n == tr("find.scope_clear_label")),
        "the cross goes with the chip"
    );

    // "Whole document" in the list lifts it too.
    rig.pick_scope("A");
    rig.wait_finished(tab);
    assert_eq!(rig.match_pages(tab), [1, 2, 3]);
    rig.pick_scope(tr("find.scope_all"));
    rig.wait_finished(tab);
    assert_eq!(rig.match_pages(tab), [1, 2, 3, 5, 6]);
    assert!(rig.search(tab).scope().is_none());
}

#[test]
fn next_and_previous_go_round_inside_the_scope_and_the_history_keeps_no_scope() {
    let pdf = scoped_doc("wp58-scope-step", true);
    let mut rig = Rig::new();
    rig.step = 0.001;
    let tab = rig.open(&pdf);
    rig.read_at(tab, 2, 250.0);
    rig.open_bar(tab);
    rig.search_for(tab, "needle");
    rig.pick_scope("A.1");
    rig.wait_finished(tab);
    assert_eq!(rig.match_pages(tab), [2, 3]);
    let current = |rig: &Rig| rig.search(tab).current_match().map(|m| m.page);
    // The first match from where the view is.
    assert_eq!(current(&rig), Some(2));
    rig.key(Key::Enter, Modifiers::NONE);
    assert_eq!(current(&rig), Some(3));
    // Past the last match of the scope it wraps to its first, not to the document's.
    rig.key(Key::Enter, Modifiers::NONE);
    assert_eq!(current(&rig), Some(2));
    assert!(rig.search(tab).wrap_notice(rig.time).is_some());
    rig.key(Key::Enter, Modifiers::SHIFT);
    assert_eq!(
        current(&rig),
        Some(3),
        "backwards from the first wraps to the last"
    );
    // The query is remembered, without a scope in it.
    assert_eq!(rig.history_texts(), ["needle"]);
}

#[test]
fn the_scope_stays_where_it_was_picked_and_goes_with_the_bar_and_a_reload() {
    let pdf = scoped_doc("wp58-scope-life", true);
    let mut rig = Rig::new();
    rig.step = 0.001;
    let tab = rig.open(&pdf);
    rig.read_at(tab, 2, 250.0);
    rig.open_bar(tab);
    rig.search_for(tab, "needle");
    rig.pick_scope("A");
    rig.wait_finished(tab);
    assert_eq!(rig.match_pages(tab), [1, 2, 3]);

    // Scrolling into chapter B does not move the scope.
    rig.read_at(tab, 6, 100.0);
    rig.frames(3);
    assert_eq!(rig.search(tab).scope().map(|c| c.title.as_str()), Some("A"));
    assert_eq!(rig.match_pages(tab), [1, 2, 3]);

    // Closing the bar lifts it; the next search is over the whole document.
    rig.key(Key::Escape, Modifiers::NONE);
    assert!(!rig.search(tab).open);
    assert!(rig.search(tab).scope().is_none());
    rig.open_bar(tab);
    rig.frames_until("the search to finish", |rig| {
        let s = rig.search(tab);
        s.live && s.snapshot().finished && !s.is_searching()
    });
    assert_eq!(rig.match_pages(tab), [1, 2, 3, 5, 6]);

    // A reloaded document lifts it and searches again.
    rig.read_at(tab, 2, 250.0);
    rig.pick_scope("A");
    rig.wait_finished(tab);
    assert!(rig.search(tab).scope().is_some());
    let doc = rig.doc(tab);
    let before = generation_of(&doc);
    doc.reload();
    rig.frames_until("the new generation", |_| generation_of(&doc) != before);
    rig.wait_finished(tab);
    assert!(rig.search(tab).scope().is_none());
    assert_eq!(rig.match_pages(tab), [1, 2, 3, 5, 6]);
}

#[test]
fn the_scope_button_is_disabled_for_a_document_without_a_table_of_contents() {
    let pdf = scoped_doc("wp58-scope-none", false);
    let mut rig = Rig::new();
    rig.step = 0.001;
    let tab = rig.open(&pdf);
    rig.open_bar(tab);
    let nodes = rig.button_nodes();
    let button = nodes
        .iter()
        .find(|(l, _, _)| l == tr("find.scope_label"))
        .expect("the scope button");
    assert!(button.2, "disabled");
    rig.search_for(tab, "needle");
    assert_eq!(rig.match_pages(tab), [1, 2, 3, 5, 6]);
}

#[test]
fn find_in_this_chapter_opens_the_bar_limited_to_the_top_level_chapter() {
    let pdf = scoped_doc("wp58-scope-cmd", true);
    let mut rig = Rig::new();
    rig.step = 0.001;
    let tab = rig.open(&pdf);
    // Deep inside chapter A, in section A.1.
    rig.read_at(tab, 3, 250.0);
    let command = commands::command("edit.find_in_chapter").expect("command");
    let action = command.run(&rig.state).expect("enabled with an outline");
    assert_eq!(action, Action::FindInChapter(tab));
    dispatch(&mut rig.state, action, &rig.ctx);
    rig.frames(2);
    assert!(rig.search(tab).open, "the bar opened");
    let scope = rig.search(tab).scope().expect("a scope");
    assert_eq!((scope.title.as_str(), scope.item), ("A", Some(0)));

    // With a query it is searched in the chapter only. (Typed, then the clock is moved past
    // the input delay: frames do not run on their own while a timer is set.)
    rig.search_for(tab, "needle");
    assert_eq!(rig.match_pages(tab), [1, 2, 3]);

    // Before the first chapter: the bar opens and nothing is limited; the status bar says why.
    rig.key(Key::Escape, Modifiers::NONE);
    rig.read_at(tab, 0, 5.0);
    dispatch(&mut rig.state, Action::FindInChapter(tab), &rig.ctx);
    rig.frames(2);
    assert!(rig.search(tab).open);
    assert!(rig.search(tab).scope().is_none());
    assert_eq!(
        rig.state.status_notice.as_ref().map(|n| n.text.as_str()),
        Some(tr("status.no_section"))
    );
}

#[test]
fn choosing_the_scope_that_is_set_does_not_start_another_search() {
    let pdf = scoped_doc("wp58-scope-same", true);
    let mut rig = Rig::new();
    let tab = rig.open(&pdf);
    let doc = rig.doc(tab);
    let info = doc.info().expect("info");
    let choice = ScopeChoice::section(&info.outline, 0, 8).expect("choice");
    let (mut st, notifier) = state_on(&rig);
    st.query.text = "needle".into();
    st.set_scope(Some(choice.clone()));
    finish(&mut st, &rig, &doc, &notifier, at(2, 0.0), 0.0);
    assert_eq!(st.starts, 1);
    st.set_scope(Some(choice));
    finish(&mut st, &rig, &doc, &notifier, at(2, 0.0), 0.0);
    assert_eq!(st.starts, 1, "the same scope changes nothing");
    // The whole-document choice has no range: it lifts the scope.
    st.set_scope(Some(ScopeChoice::whole_document()));
    assert!(st.scope().is_none());
    finish(&mut st, &rig, &doc, &notifier, at(2, 0.0), 0.0);
    assert_eq!(st.starts, 2);
    assert_eq!(st.snapshot().matches.len(), 5);
    // A reload (a new generation) lifts a scope and searches again.
    let generation = generation_of(&doc);
    st.set_scope(ScopeChoice::section(&info.outline, 0, 8));
    finish(&mut st, &rig, &doc, &notifier, at(2, 0.0), 0.0);
    assert_eq!(st.snapshot().matches.len(), 3);
    st.tick(&doc, &notifier, Some(generation + 1), at(2, 0.0), 0.0);
    assert!(st.scope().is_none());
    st.close();
    assert!(st.scope().is_none());
}
