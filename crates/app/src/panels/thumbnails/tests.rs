use super::*;

// --- the width ----------------------------------------------------------------------------

#[test]
fn the_width_steps_within_its_range() {
    assert_eq!(clamp_width(f32::NAN), DEFAULT_WIDTH);
    assert_eq!(clamp_width(10.0), WIDTH_RANGE.0);
    assert_eq!(clamp_width(1000.0), WIDTH_RANGE.1);
    assert_eq!(stepped_width(120.0, 1), 140.0);
    assert_eq!(stepped_width(120.0, -1), 100.0);
    assert_eq!(stepped_width(WIDTH_RANGE.0, -1), WIDTH_RANGE.0);
    assert_eq!(stepped_width(WIDTH_RANGE.1, 1), WIDTH_RANGE.1);
    // From the default the range is reached after a few presses and never left.
    let mut w = DEFAULT_WIDTH;
    for _ in 0..50 {
        w = stepped_width(w, 1);
    }
    assert_eq!(w, WIDTH_RANGE.1);
}

// --- columns and rows ---------------------------------------------------------------------

#[test]
fn columns_follow_the_width_of_the_list_and_of_the_thumbnails() {
    // 240 wide, 120 thumbnails: two do not fit with the pad and the gap.
    assert_eq!(metrics(240.0, 120.0).cols, 1);
    // 2 * 120 + 6 + 2 * 3 = 252.
    assert_eq!(metrics(252.0, 120.0).cols, 2);
    assert_eq!(metrics(251.0, 120.0).cols, 1);
    assert_eq!(metrics(400.0, 80.0).cols, 4);
    assert_eq!(metrics(400.0, 320.0).cols, 1);
    // Never zero columns, even for a list of no width.
    assert_eq!(metrics(0.0, 120.0).cols, 1);
    assert_eq!(metrics(-5.0, 120.0).cols, 1);
    // A list narrower than a thumbnail shrinks the one column to fit.
    let narrow = metrics(60.0, 120.0);
    assert_eq!(narrow.cols, 1);
    assert!((narrow.cell_w - (60.0 - 2.0 * SIDE_PAD)).abs() < 1e-4);
    // A thumbnail width out of range counts as the nearest in range.
    assert_eq!(metrics(1000.0, 5.0), metrics(1000.0, WIDTH_RANGE.0));
}

#[test]
fn the_cells_are_centered_and_always_inside_the_list() {
    for avail in [0.0, 50.0, 200.0, 252.0, 300.0, 777.0] {
        for width in [80.0, 120.0, 200.0, 320.0] {
            let m = metrics(avail, width);
            let right = m.left + m.cols as f32 * m.cell_w + (m.cols - 1) as f32 * GAP;
            assert!(m.left >= SIDE_PAD - 1e-4, "{avail} {width}: {m:?}");
            if avail > 2.0 * SIDE_PAD + 1.0 {
                assert!(right <= avail - SIDE_PAD + 1e-3, "{avail} {width}: {m:?}");
                // Centered: the room left and right of the cells is the same.
                assert!(((avail - right) - m.left).abs() < 1e-3, "{avail} {width}");
            }
        }
    }
}

#[test]
fn a_page_is_as_high_as_its_shape_says_within_limits() {
    let a4 = Size::new(595.0, 842.0);
    assert!((thumb_height(a4, 120.0) - 120.0 * 842.0 / 595.0).abs() < 1e-3);
    assert!((thumb_height(Size::new(842.0, 595.0), 120.0) - 120.0 * 595.0 / 842.0).abs() < 1e-3);
    // No usable size: A4-like.
    for bad in [
        Size::new(0.0, 0.0),
        Size::new(f32::NAN, 10.0),
        Size::new(10.0, f32::INFINITY),
        Size::new(-1.0, 5.0),
    ] {
        let h = thumb_height(bad, 100.0);
        assert!((h - 141.4).abs() < 1e-3, "{bad:?}: {h}");
    }
    // A very long and a very flat page are limited.
    assert_eq!(thumb_height(Size::new(10.0, 10_000.0), 100.0), 400.0);
    assert_eq!(thumb_height(Size::new(10_000.0, 10.0), 100.0), 25.0);
}

#[test]
fn a_row_is_as_high_as_its_highest_thumbnail() {
    // Portrait, landscape, portrait | landscape, landscape | tall.
    let heights = vec![140.0, 80.0, 140.0, 80.0, 80.0, 200.0];
    let grid = Grid::build(heights, 3, 12.0);
    let extra = CAPTION_GAP + 12.0 + GAP;
    assert_eq!(grid.rows(), 2);
    assert_eq!(grid.row_top(0), 0.0);
    assert!((grid.row_top(1) - (140.0 + extra)).abs() < 1e-4);
    assert!((grid.total_height() - (140.0 + extra + 200.0 + extra)).abs() < 1e-4);
    // The second row has two landscapes and a tall page: the tall one decides.
    assert!((grid.row_bottom(1) - grid.total_height()).abs() < 1e-4);
    assert_eq!(grid.slot(0), (0, 0));
    assert_eq!(grid.slot(4), (1, 1));
    assert_eq!(grid.slot(5), (1, 2));
    assert_eq!(grid.thumb_h(1), 80.0);
    assert_eq!(grid.thumb_h(99), 0.0);
}

#[test]
fn a_last_row_that_is_not_full_counts_only_its_own_pages() {
    let grid = Grid::build(vec![100.0, 100.0, 100.0, 100.0, 50.0], 2, 10.0);
    let extra = CAPTION_GAP + 10.0 + GAP;
    assert_eq!(grid.rows(), 3);
    assert!((grid.row_top(2) - 2.0 * (100.0 + extra)).abs() < 1e-4);
    assert!((grid.total_height() - (200.0 + 3.0 * extra + 50.0 - 0.0)).abs() < 1e-3);
    assert_eq!(grid.len(), 5);
}

#[test]
fn an_empty_grid_has_no_height_and_nothing_visible() {
    let grid = Grid::build(Vec::new(), 3, 10.0);
    assert!(grid.is_empty());
    assert_eq!(grid.rows(), 0);
    assert_eq!(grid.total_height(), 0.0);
    assert_eq!(grid.visible(0.0, 500.0), 0..0);
    assert_eq!(grid.scroll_to(0, 0.0, 100.0), None);
}

// --- the visible cells --------------------------------------------------------------------

/// 10 rows of 3 cells, each row 100 high (thumbnail 80 + 2 + 12 + 6).
fn ten_rows() -> Grid {
    Grid::build(vec![80.0; 30], 3, 12.0)
}

#[test]
fn the_visible_cells_are_those_of_the_rows_that_overlap_the_view() {
    let grid = ten_rows();
    assert_eq!(grid.total_height(), 1000.0);
    // From the top: rows 0 and 1 fill 200; row 2 starts at 200 (the bottom edge).
    assert_eq!(grid.visible(0.0, 200.0), 0..6);
    assert_eq!(grid.visible(0.0, 200.5), 0..9);
    // Scrolled into the middle of a row: that row and the ones below.
    assert_eq!(grid.visible(150.0, 100.0), 3..9);
    // A row that ends exactly at the top edge is not seen.
    assert_eq!(grid.visible(100.0, 100.0), 3..6);
    // At the very end.
    assert_eq!(grid.visible(900.0, 300.0), 27..30);
    // Past the end (an offset that was not clamped yet): nothing.
    assert_eq!(grid.visible(5000.0, 300.0), 30..30);
    // A view of no height still shows the row at its top.
    assert_eq!(grid.visible(50.0, 0.0), 0..3);
}

#[test]
fn a_last_row_that_is_not_full_has_no_cells_past_the_end() {
    let grid = Grid::build(vec![80.0; 7], 3, 12.0);
    assert_eq!(grid.visible(0.0, 10_000.0), 0..7);
    assert_eq!(grid.visible(250.0, 100.0), 6..7);
}

#[test]
fn thousands_of_pages_are_looked_up_in_a_bisection() {
    // Mixed sizes: portrait and landscape alternate; 6000 pages, 4 columns.
    let heights: Vec<f32> = (0..6000)
        .map(|n| if n % 7 == 3 { 90.0 } else { 160.0 })
        .collect();
    let started = std::time::Instant::now();
    let grid = Grid::build(heights, 4, 12.0);
    let mut seen = 0usize;
    for step in 0..2000 {
        let top = step as f32 * 3.7;
        let range = grid.visible(top, 700.0);
        // Only what the view needs: a few rows, whatever the size of the document.
        assert!(range.len() <= 4 * 8, "{top}: {range:?}");
        seen += range.len();
    }
    assert!(seen > 0);
    // Generous: it takes microseconds; a scan of all rows per lookup would take far more.
    assert!(
        started.elapsed() < std::time::Duration::from_millis(500),
        "took {:?}",
        started.elapsed()
    );
    // The last page is in the last row.
    let last = grid.rows() - 1;
    assert_eq!(grid.slot(5999).0, last);
    assert_eq!(grid.visible(grid.total_height() - 1.0, 10.0).end, 6000);
}

#[test]
fn the_grid_of_a_big_document_is_not_walked_cell_by_cell_per_frame() {
    // Where the n-th page is comes from the summed rows: rows are contiguous.
    let grid = Grid::build(vec![100.0; 5000], 5, 10.0);
    for n in [0usize, 1, 4, 5, 999, 4999] {
        let (row, _) = grid.slot(n);
        assert!(grid.row_top(row) <= grid.row_bottom(row));
        let seen = grid.visible(grid.row_top(row) + 1.0, 1.0);
        assert!(seen.contains(&n), "{n} in {seen:?}");
    }
}

// --- scrolling to a page ------------------------------------------------------------------

#[test]
fn a_band_that_is_visible_stays_and_one_that_is_not_scrolls_the_least() {
    // Viewport 300 high at offset 200: shows 200..500.
    assert_eq!(reveal_offset(250.0, 350.0, 200.0, 300.0), None);
    assert_eq!(
        reveal_offset(200.0, 500.0, 200.0, 300.0),
        None,
        "exactly fits"
    );
    // Above: its top goes to the top edge.
    assert_eq!(reveal_offset(100.0, 200.0, 200.0, 300.0), Some(100.0));
    // Partly above.
    assert_eq!(reveal_offset(150.0, 250.0, 200.0, 300.0), Some(150.0));
    // Below: its bottom goes to the bottom edge.
    assert_eq!(reveal_offset(600.0, 700.0, 200.0, 300.0), Some(400.0));
    assert_eq!(reveal_offset(450.0, 550.0, 200.0, 300.0), Some(250.0));
    // Higher than the view: the top.
    assert_eq!(reveal_offset(600.0, 1000.0, 200.0, 300.0), Some(600.0));
    // Unknown view height: the top of the band; never negative.
    assert_eq!(reveal_offset(80.0, 180.0, 0.0, 0.0), Some(80.0));
    assert_eq!(reveal_offset(-5.0, 50.0, 100.0, 300.0), Some(0.0));
}

#[test]
fn the_list_follows_the_current_page_by_its_row() {
    let grid = ten_rows();
    // Page 14 is in row 4, 400..500; the view shows 0..300.
    assert_eq!(grid.scroll_to(14, 0.0, 300.0), Some(200.0));
    // The view shows 300..600: it is in view.
    assert_eq!(grid.scroll_to(14, 300.0, 300.0), None);
    // Page 2 shares row 0 with page 0.
    assert_eq!(grid.scroll_to(2, 300.0, 300.0), Some(0.0));
    assert_eq!(grid.scroll_to(30, 0.0, 300.0), None, "no such cell");
}

#[test]
fn it_follows_only_when_something_changed_and_the_pointer_is_not_on_the_list() {
    let grid = ten_rows();
    let go = |changed, pointer| follow_offset(&grid, Some(14), 0.0, 300.0, changed, pointer);
    assert_eq!(go(true, false), Some(200.0));
    assert_eq!(
        go(false, false),
        None,
        "nothing changed: the user may have scrolled away"
    );
    assert_eq!(go(true, true), None, "the user is browsing the list");
    assert_eq!(
        follow_offset(&grid, None, 0.0, 300.0, true, false),
        None,
        "no current page in the list"
    );
    // A current page that is in view stays.
    assert_eq!(
        follow_offset(&grid, Some(14), 300.0, 300.0, true, false),
        None
    );
}

// --- the pages with results ---------------------------------------------------------------

fn hit(page: u32) -> SearchMatch {
    SearchMatch {
        page,
        chars: 0..1,
        rects: Vec::new(),
        cont: None,
        before: String::new(),
        matched: "x".into(),
        after: String::new(),
    }
}

fn hits_on(pages: &[u32]) -> Vec<SearchMatch> {
    pages.iter().map(|p| hit(*p)).collect()
}

#[test]
fn matches_are_counted_per_page_in_page_order() {
    assert_eq!(page_counts(&hits_on(&[]), 10), vec![]);
    assert_eq!(
        page_counts(&hits_on(&[1, 1, 1, 4, 7, 7]), 10),
        vec![(1, 3), (4, 1), (7, 2)]
    );
    // Not in order: sorted, and still counted once per page.
    assert_eq!(
        page_counts(&hits_on(&[7, 1, 7, 1, 4]), 10),
        vec![(1, 2), (4, 1), (7, 2)]
    );
    // Pages the document does not have are dropped.
    assert_eq!(
        page_counts(&hits_on(&[2, 9, 10, 50]), 10),
        vec![(2, 1), (9, 1)]
    );
    assert_eq!(page_counts(&hits_on(&[0]), 0), vec![]);
}

#[test]
fn the_search_of_the_tab_comes_before_the_search_in_all_documents() {
    let own = hits_on(&[1, 1, 3]);
    let all = hits_on(&[0, 2, 2, 2]);
    let both = hits(&own, Some(&all), 10).expect("hits");
    assert_eq!(both.source, Source::InDocument);
    assert_eq!(both.pages, vec![(1, 2), (3, 1)]);
    // Without a result of its own the search in all documents counts.
    let fallback = hits(&[], Some(&all), 10).expect("hits");
    assert_eq!(fallback.source, Source::AllDocuments);
    assert_eq!(fallback.pages, vec![(0, 1), (2, 3)]);
    // Its own search with results only past the end of the document does not count either.
    let outside = hits(&hits_on(&[40]), Some(&all), 10).expect("hits");
    assert_eq!(outside.source, Source::AllDocuments);
}

#[test]
fn without_any_result_there_is_nothing_to_filter_by() {
    assert_eq!(hits(&[], None, 10), None);
    assert_eq!(hits(&[], Some(&[]), 10), None);
    assert_eq!(hits(&hits_on(&[12]), Some(&hits_on(&[13])), 10), None);
}

#[test]
fn a_listing_of_every_page_or_of_the_pages_with_hits() {
    let all = Listing::all(5);
    assert_eq!(all.len(), 5);
    assert_eq!(
        (all.page(0), all.page(4), all.page(5)),
        (Some(0), Some(4), None)
    );
    assert_eq!(all.count(2), None, "no counts when every page is listed");
    assert_eq!(all.position(3), Some((3, true)));
    assert_eq!(
        all.position(99),
        Some((4, false)),
        "past the end: the last page"
    );
    assert_eq!(Listing::all(0).position(0), None);

    let pages = [(2, 5), (4, 1), (9, 3)];
    let some = Listing::only(&pages);
    assert_eq!(some.len(), 3);
    assert_eq!(some.page(1), Some(4));
    assert_eq!(some.count(1), Some(1));
    assert_eq!(some.count(3), None);
    assert_eq!(some.position(4), Some((1, true)));
    // A page without hits: the next listed page, not exactly it.
    assert_eq!(some.position(3), Some((1, false)));
    assert_eq!(some.position(0), Some((0, false)));
    assert_eq!(some.position(7), Some((2, false)));
    // Past the last listed page: the last one.
    assert_eq!(some.position(20), Some((2, false)));
    assert_eq!(Listing::only(&[]).position(0), None);
}

// --- names --------------------------------------------------------------------------------

#[test]
fn a_cell_is_named_by_its_page_label_and_its_results() {
    assert_eq!(
        cell_label("12", None),
        tr("link.page").replace("{page}", "12")
    );
    let page = tr("link.page").replace("{page}", "iv");
    let three = cell_label("iv", Some(3));
    assert_eq!(
        three,
        tr("pages.item_count")
            .replace("{page}", &page)
            .replace("{n}", "3")
    );
    assert!(three.contains('3') && three.starts_with(&page));
    let one = cell_label("iv", Some(1));
    assert_eq!(
        one,
        tr("pages.item_count_one")
            .replace("{page}", &page)
            .replace("{n}", "1")
    );
}

// --- with documents, frame by frame ---------------------------------------------------------

use std::path::{Path, PathBuf};
use std::time::Instant;

use refdesk_core::testutil::PdfBuilder;

use crate::action::{OpenTarget, dispatch, dispatch_queued};
use crate::commands::{self, MenuGroup};
use crate::panels::sidebar::SidebarView;
use crate::state::AppState;
use crate::views::test_support::{Repaints, TIMEOUT, watch_repaints};
use crate::views::{preload, textures};
use crate::windows::show_window;

/// A folder for the test's documents, removed at the end.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("refdesk-wp73-{}-{tag}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        Dir(path)
    }

    /// A document of `pages` pages; "say hello there" is on the pages in `hits`, as many
    /// times as the entry says.
    fn doc(&self, name: &str, pages: usize, hits: &[(usize, usize)]) -> PathBuf {
        let mut b = PdfBuilder::new();
        for page in 0..pages {
            b = b.page(595.0, 842.0, |p| {
                p.text(72.0, 60.0, 12.0, &format!("heading {page}"));
                for (at, times) in hits {
                    if *at == page {
                        for k in 0..*times {
                            p.text(72.0, 100.0 + 60.0 * k as f32, 12.0, "say hello there");
                        }
                    }
                }
            });
        }
        let path = self.0.join(name);
        std::fs::write(&path, b.build()).expect("write pdf");
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Rig {
    ctx: egui::Context,
    repaints: Repaints,
    state: AppState,
    time: f64,
}

impl Rig {
    fn new() -> Rig {
        let ctx = egui::Context::default();
        let repaints = watch_repaints(&ctx);
        Rig {
            ctx,
            repaints,
            state: AppState::new(),
            time: 0.0,
        }
    }

    fn open(&mut self, path: &Path) -> TabId {
        let target = OpenTarget {
            path: path.to_path_buf(),
            page: None,
        };
        dispatch(&mut self.state, Action::OpenFiles(vec![target]), &self.ctx);
        let tab = self.state.focus.expect("focused");
        self.frames_until("the layout", |rig| {
            rig.state
                .tabs
                .pdf(tab)
                .is_some_and(|p| p.ui.layout().is_some())
        });
        tab
    }

    /// One frame like the app runs it: the logic steps, the window, the queued actions.
    fn frame(&mut self, events: Vec<egui::Event>) -> Vec<String> {
        self.time += 1.0 / 60.0;
        textures::collect_rendered(&self.ctx, &self.state.docs, &mut self.state.textures);
        preload::step(&self.ctx, &mut self.state);
        crate::panels::global_search::tick(&mut self.state, &self.ctx);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let state = &mut self.state;
        let mut queue = Vec::new();
        let output = self
            .ctx
            .run_ui(input, |ui| show_window(ui, state, 0, &mut queue));
        let update = output.platform_output.accesskit_update.clone();
        output.drop_without_applying_deltas();
        self.state.actions.append(&mut queue);
        dispatch_queued(&mut self.state, &self.ctx);
        update
            .map(|u| u.nodes)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(_, n)| {
                let b = n.bounds()?;
                let label = n.label().or(n.value())?;
                Some(format!(
                    "{label}@{},{}",
                    (b.x0 + b.x1) / 2.0,
                    (b.y0 + b.y1) / 2.0
                ))
            })
            .collect()
    }

    fn frames_until(&mut self, what: &str, mut check: impl FnMut(&Rig) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.frame(Vec::new());
            if check(self) {
                return;
            }
            self.repaints.wait_one(what, deadline);
        }
    }

    /// The names of the nodes of one frame, with the center of each (`name@x,y`).
    fn nodes(&mut self) -> Vec<String> {
        self.ctx.enable_accesskit();
        self.frame(Vec::new())
    }

    /// The center of the node named exactly `name`.
    fn center(&mut self, name: &str) -> Pos2 {
        let nodes = self.nodes();
        nodes
            .iter()
            .find_map(|n| {
                let (label, at) = n.rsplit_once('@')?;
                let (x, y) = at.split_once(',')?;
                (label == name).then_some(())?;
                Some(Pos2::new(x.parse().ok()?, y.parse().ok()?))
            })
            .unwrap_or_else(|| panic!("no node {name} in {nodes:?}"))
    }

    fn click(&mut self, pos: Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        // The pointer leaves again: the list may follow the view.
        self.frame(vec![egui::Event::PointerGone]);
    }

    fn show_pages(&mut self) {
        dispatch(&mut self.state, Action::ShowPages, &self.ctx);
        self.frame(Vec::new());
    }

    /// The names of the nodes in the sidebar's list, below its controls, top to bottom.
    fn cells(&mut self) -> Vec<String> {
        let mut found: Vec<((f32, f32), String)> = Vec::new();
        for n in self.nodes() {
            let Some((label, at)) = n.rsplit_once('@') else {
                continue;
            };
            let Some((x, y)) = at.split_once(',') else {
                continue;
            };
            let (x, y): (f32, f32) = (x.parse().unwrap_or(0.0), y.parse().unwrap_or(0.0));
            let prefix = tr("link.page").replace("{page}", "");
            if x < 250.0
                && y > 60.0
                && y < 660.0
                && label.starts_with(prefix.trim())
                && !label.contains(" of ")
            {
                found.push(((y.round(), x), label.to_owned()));
            }
        }
        found.sort_by(|a, b| a.0.0.total_cmp(&b.0.0).then(a.0.1.total_cmp(&b.0.1)));
        found.into_iter().map(|(_, l)| l).collect()
    }
}

fn page_name(n: u32) -> String {
    cell_label(&n.to_string(), None)
}

#[test]
fn show_pages_opens_the_sidebar_on_the_pages_view_and_the_cells_are_named_by_page() {
    let dir = Dir::new("names");
    let mut rig = Rig::new();
    rig.open(&dir.doc("a.pdf", 4, &[]));
    rig.state.windows[0].thumbnails.width = WIDTH_RANGE.0;
    assert!(!rig.state.main_window().toc_open);
    rig.show_pages();
    assert!(rig.state.main_window().toc_open);
    assert_eq!(rig.state.main_window().sidebar_view, SidebarView::Pages);
    let cells = rig.cells();
    assert_eq!(cells, (1..=4).map(page_name).collect::<Vec<_>>());
    // The switch has its three buttons, the third named "Pages" (in English).
    let nodes = rig.nodes();
    for key in ["sidebar.files", "sidebar.search", "sidebar.pages"] {
        assert!(
            nodes
                .iter()
                .any(|n| n.starts_with(&format!("{}@", tr(key)))),
            "{key} in {nodes:?}"
        );
    }
    // The other views are one click away, and back.
    dispatch(&mut rig.state, Action::ShowExplorer, &rig.ctx);
    assert_eq!(rig.state.main_window().sidebar_view, SidebarView::Files);
    dispatch(&mut rig.state, Action::ShowGlobalSearch, &rig.ctx);
    assert_eq!(rig.state.main_window().sidebar_view, SidebarView::Search);
    let to_pages = rig.center(tr("sidebar.pages"));
    rig.click(to_pages);
    assert_eq!(rig.state.main_window().sidebar_view, SidebarView::Pages);
}

#[test]
fn the_cells_use_the_textures_of_the_cache_and_arrive_as_previews_fill_in() {
    let dir = Dir::new("textures");
    let mut rig = Rig::new();
    let tab = rig.open(&dir.doc("a.pdf", 3, &[]));
    let doc = rig.state.tabs.pdf(tab).expect("pdf").doc;
    rig.show_pages();
    // The preview layer fills itself; the view only reads it.
    rig.frames_until("all previews", |r| r.state.textures.preview_count(doc) == 3);
    rig.frame(Vec::new());
    let generation = rig
        .state
        .docs
        .get(doc)
        .and_then(|d| d.info())
        .expect("info")
        .generation;
    for page in 0..3 {
        assert!(
            rig.state
                .textures
                .nearest(doc, page, generation, 200)
                .is_some(),
            "page {page}"
        );
    }
}

#[test]
fn clicking_a_cell_goes_to_the_top_of_that_page_and_back_returns() {
    let dir = Dir::new("click");
    let mut rig = Rig::new();
    let tab = rig.open(&dir.doc("a.pdf", 5, &[]));
    rig.show_pages();
    assert_eq!(rig.state.tabs.pdf(tab).expect("pdf").view.anchor.page, 0);
    let at = rig.center(&page_name(3));
    rig.click(at);
    let anchor = rig.state.tabs.pdf(tab).expect("pdf").view.anchor;
    assert_eq!((anchor.page, anchor.y), (2, 0.0));
    dispatch(&mut rig.state, Action::Back(tab), &rig.ctx);
    assert_eq!(rig.state.tabs.pdf(tab).expect("pdf").view.anchor.page, 0);
}

#[test]
fn a_ctrl_click_and_a_middle_click_open_the_page_in_a_new_tab() {
    let dir = Dir::new("newtab");
    let mut rig = Rig::new();
    let tab = rig.open(&dir.doc("a.pdf", 5, &[]));
    rig.show_pages();
    let at = rig.center(&page_name(2));
    let before = rig.state.tabs.len();
    let press = |button, modifiers| {
        [true, false].map(|pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers,
        })
    };
    rig.frame(vec![egui::Event::PointerMoved(at)]);
    let [down, up] = press(egui::PointerButton::Middle, egui::Modifiers::NONE);
    rig.frame(vec![down]);
    rig.frame(vec![up]);
    assert_eq!(rig.state.tabs.len(), before + 1, "a new tab");
    // The asking view stays where it was; the new tab is at page 2 (index 1).
    assert_eq!(rig.state.tabs.pdf(tab).expect("pdf").view.anchor.page, 0);
    let new = rig.state.focus.expect("focus");
    assert_ne!(new, tab);
    assert_eq!(rig.state.tabs.pdf(new).expect("pdf").view.anchor.page, 1);

    // Ctrl+click on a cell opens another.
    rig.show_pages();
    let at = rig.center(&page_name(3));
    rig.frame(vec![egui::Event::PointerMoved(at)]);
    let [down, up] = press(egui::PointerButton::Primary, egui::Modifiers::CTRL);
    rig.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::CTRL)]);
    rig.frame(vec![down]);
    rig.frame(vec![up]);
    assert_eq!(rig.state.tabs.len(), before + 2);
}

#[test]
fn the_filter_keeps_the_pages_with_results_and_names_their_counts() {
    let dir = Dir::new("filter");
    let mut rig = Rig::new();
    rig.open(&dir.doc("a.pdf", 6, &[(1, 2), (4, 1)]));
    rig.state.windows[0].thumbnails.width = WIDTH_RANGE.0;
    rig.show_pages();
    assert_eq!(rig.cells().len(), 6);

    // Without a search the toggle does nothing and every page stays.
    rig.state.windows[0].thumbnails.only_matches = true;
    assert_eq!(rig.cells().len(), 6, "nothing to filter by");

    // The search in all documents has results: they are the filter.
    dispatch(
        &mut rig.state,
        Action::GlobalSearchFor("hello".into()),
        &rig.ctx,
    );
    rig.show_pages();
    rig.frames_until("the search", |r| r.state.global_search.finished());
    let cells = rig.cells();
    assert_eq!(
        cells,
        vec![cell_label("2", Some(2)), cell_label("5", Some(1))]
    );
    assert!(cells[1].contains('1'));

    // Off: all pages again, without counts.
    rig.state.windows[0].thumbnails.only_matches = false;
    assert_eq!(rig.cells().len(), 6);
    // On again, then the search goes: the list follows.
    rig.state.windows[0].thumbnails.only_matches = true;
    assert_eq!(rig.cells().len(), 2);
    dispatch(&mut rig.state, Action::ClearGlobalSearch, &rig.ctx);
    rig.frames_until("the results gone", |r| !r.state.global_search.searched());
    assert_eq!(rig.cells().len(), 6);
}

#[test]
fn the_toggle_can_be_clicked() {
    let dir = Dir::new("toggle");
    let mut rig = Rig::new();
    rig.open(&dir.doc("a.pdf", 6, &[(2, 1)]));
    rig.show_pages();
    dispatch(
        &mut rig.state,
        Action::GlobalSearchFor("hello".into()),
        &rig.ctx,
    );
    rig.show_pages();
    rig.frames_until("the search", |r| r.state.global_search.finished());
    let at = rig.center(tr("pages.only_matches"));
    rig.click(at);
    assert!(rig.state.windows[0].thumbnails.only_matches);
    assert_eq!(rig.cells(), vec![cell_label("3", Some(1))]);
}

#[test]
fn a_comparison_tab_or_the_start_page_shows_a_note_instead_of_pages() {
    let dir = Dir::new("diff");
    let mut rig = Rig::new();
    // The start page is focused.
    rig.show_pages();
    let nodes = rig.nodes();
    assert_eq!(rig.cells(), Vec::<String>::new(), "{nodes:?}");
    assert!(
        nodes.iter().any(|n| n.starts_with(tr("pages.no_doc"))),
        "{nodes:?}"
    );
    // A comparison.
    let (old, new) = (dir.doc("old.pdf", 2, &[]), dir.doc("new.pdf", 2, &[]));
    dispatch(
        &mut rig.state,
        Action::StartDiff {
            left: old,
            right: new,
        },
        &rig.ctx,
    );
    rig.show_pages();
    let nodes = rig.nodes();
    assert!(rig.cells().is_empty());
    assert!(nodes.iter().any(|n| n.starts_with(tr("pages.no_doc"))));
}

#[test]
fn the_list_follows_the_view_but_not_while_the_pointer_is_on_it() {
    let dir = Dir::new("follow");
    let mut rig = Rig::new();
    let tab = rig.open(&dir.doc("a.pdf", 80, &[]));
    rig.show_pages();
    rig.frame(Vec::new());
    let offset = |rig: &Rig| rig.state.windows[0].thumbnails.offset;
    assert_eq!(offset(&rig), 0.0);

    // The view goes far away: the list scrolls to show that page.
    dispatch(&mut rig.state, Action::GoToPage { tab, page: 70 }, &rig.ctx);
    rig.frame(Vec::new());
    rig.frame(Vec::new());
    let followed = offset(&rig);
    assert!(followed > 100.0, "followed to {followed}");
    // The cell of that page is in the list now.
    assert!(rig.cells().contains(&page_name(71)));

    // With the pointer on the list it stays where the user has it.
    let on_list = Pos2::new(60.0, 400.0);
    rig.frame(vec![egui::Event::PointerMoved(on_list)]);
    dispatch(&mut rig.state, Action::GoToPage { tab, page: 2 }, &rig.ctx);
    rig.frame(Vec::new());
    rig.frame(Vec::new());
    assert_eq!(offset(&rig), followed, "the list was left alone");
}

#[test]
fn the_thumbnail_width_is_per_window_and_changes_the_columns() {
    let dir = Dir::new("width");
    let mut rig = Rig::new();
    rig.open(&dir.doc("a.pdf", 3, &[]));
    rig.show_pages();
    let smaller = rig.center(tr("pages.smaller"));
    rig.click(smaller);
    assert_eq!(
        rig.state.windows[0].thumbnails.width,
        DEFAULT_WIDTH - WIDTH_STEP
    );
    let larger = rig.center(tr("pages.larger"));
    rig.click(larger);
    rig.click(larger);
    assert_eq!(
        rig.state.windows[0].thumbnails.width,
        DEFAULT_WIDTH + WIDTH_STEP
    );
}

#[test]
fn the_new_command_is_in_the_view_menu_without_a_shortcut() {
    let command = commands::command("view.show_pages").expect("the command");
    assert_eq!(command.menu, MenuGroup::View);
    assert_eq!(command.shortcut, None);
    let state = AppState::new();
    assert_eq!(command.run(&state), Some(Action::ShowPages));
    assert!(commands::in_menu(MenuGroup::View).any(|c| c.id == "view.show_pages"));
    // Its name exists in both languages.
    assert!(
        crate::i18n::TABLE
            .iter()
            .any(|(k, ko, en)| { *k == command.name_key && !ko.is_empty() && !en.is_empty() })
    );
}
