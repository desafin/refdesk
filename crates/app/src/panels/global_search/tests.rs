use super::*;
use std::time::Instant;

use refdesk_core::testutil::PdfBuilder;
use refdesk_core::{LayoutParams, Location, Selection, TextPos, ZoomMode};

use crate::action::{OpenTarget, dispatch, dispatch_queued};
use crate::commands::{self, MenuGroup};
use crate::views::test_support::{Repaints, TIMEOUT, watch_repaints};
use crate::windows::show_window;

fn d(n: u64) -> DocId {
    DocId::for_test(n)
}

fn t(n: u64) -> TabId {
    TabId::for_test(n)
}

/// A match on `page` whose first line is at height `y`; `start` is its first character.
fn m(page: u32, start: u32, y: f32) -> SearchMatch {
    SearchMatch {
        page,
        chars: start..start + 5,
        rects: vec![PageRect::new(72.0, y, 110.0, y + 12.0)],
        cont: None,
        before: "say ".into(),
        matched: "hello".into(),
        after: " there".into(),
    }
}

// --- which documents ---------------------------------------------------------------------

#[test]
fn targets_are_ordered_by_the_natural_order_of_their_names_then_by_path() {
    let docs = vec![
        (d(1), PathBuf::from("/x/doc10.pdf")),
        (d(2), PathBuf::from("/x/doc2.pdf")),
        (d(3), PathBuf::from("/x/B.pdf")),
        (d(4), PathBuf::from("/y/a.pdf")),
        (d(5), PathBuf::from("/x/a.pdf")),
        (d(2), PathBuf::from("/x/doc2.pdf")),
    ];
    let order: Vec<u64> = target_order(docs)
        .iter()
        .map(|(id, _)| match *id {
            id if id == d(1) => 1,
            id if id == d(2) => 2,
            id if id == d(3) => 3,
            id if id == d(4) => 4,
            _ => 5,
        })
        .collect();
    // a.pdf (two folders, by path), B.pdf (case does not count), doc2 before doc10.
    assert_eq!(order, vec![5, 4, 3, 2, 1]);
}

#[test]
fn targets_are_the_documents_of_pdf_tabs_once_without_comparisons_and_start_pages() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let open = |state: &mut AppState, path: &str| {
        dispatch(
            state,
            Action::OpenFiles(vec![OpenTarget::parse(path)]),
            &ctx,
        );
        state.focus.expect("focus")
    };
    let a = open(&mut state, test_path!("/wp55/doc10.pdf"));
    let b = open(&mut state, test_path!("/wp55/doc2.pdf"));
    dispatch(&mut state, Action::DuplicateTab(a), &ctx);
    dispatch(
        &mut state,
        Action::StartDiff {
            left: PathBuf::from(test_path!("/wp55/old.pdf")),
            right: PathBuf::from(test_path!("/wp55/new.pdf")),
        },
        &ctx,
    );
    // A start page in a second window.
    let id = state.new_window_id();
    let start = state.tabs.insert(Tab::Start);
    let mut window = WindowState::new(id);
    window.dock.add_tab(start, None);
    state.windows.push(window);

    let found = targets(&state.windows, &state.tabs, &state.docs);
    let names: Vec<String> = found.iter().map(|(_, p)| file_name(p)).collect();
    assert_eq!(names, vec!["doc2.pdf", "doc10.pdf"]);
    let doc_of = |tab| state.tabs.pdf(tab).expect("pdf").doc;
    assert_eq!(found[0].0, doc_of(b));
    assert_eq!(found[1].0, doc_of(a));
}

// --- summary -----------------------------------------------------------------------------

#[test]
fn the_percent_is_over_the_pages_of_all_documents() {
    assert_eq!(progress_percent([(10, 10, true), (5, 30, false)]), Some(37));
    assert_eq!(progress_percent([(10, 10, true), (30, 30, true)]), None);
    // A document not known yet has no pages to count.
    assert_eq!(progress_percent([(0, 0, false)]), Some(0));
    assert_eq!(progress_percent([(0, 0, true), (1, 4, false)]), Some(25));
    assert_eq!(progress_percent(std::iter::empty()), None);
}

#[test]
fn the_summary_tells_results_searching_nothing_and_no_documents() {
    let totals = Totals {
        matches: 124,
        docs_with_matches: 3,
        percent: None,
        truncated: false,
    };
    let found = tr("gsearch.summary")
        .replace("{docs}", "3")
        .replace("{n}", "124");
    assert_eq!(summary_text(&totals, true, true), Some(found.clone()));
    let running = Totals {
        percent: Some(62),
        ..totals
    };
    assert_eq!(
        summary_text(&running, true, true),
        Some(format!(
            "{found} {}",
            tr("gsearch.searching").replace("{percent}", "62")
        ))
    );
    let none = Totals::default();
    assert_eq!(
        summary_text(&none, true, true).as_deref(),
        Some(tr("gsearch.none"))
    );
    assert_eq!(
        summary_text(
            &Totals {
                percent: Some(5),
                ..none
            },
            true,
            true
        ),
        Some(tr("gsearch.searching_alone").replace("{percent}", "5"))
    );
    assert_eq!(summary_text(&none, true, false), None);
    assert_eq!(
        summary_text(&none, false, true).as_deref(),
        Some(tr("gsearch.no_docs"))
    );
}

// --- rows --------------------------------------------------------------------------------

#[test]
fn one_result_and_one_document_are_singular_in_english() {
    use crate::i18n::{Lang, lookup};
    let fill = |key: &str, n: &str, docs: &str| tr(key).replace("{n}", n).replace("{docs}", docs);
    assert_eq!(found_text(1, 1), fill("gsearch.summary_one", "1", "1"));
    assert_eq!(found_text(5, 1), fill("gsearch.summary_one_doc", "5", "1"));
    assert_eq!(found_text(5, 2), fill("gsearch.summary", "5", "2"));
    assert_eq!(
        head_label("a.pdf", 1),
        tr("gsearch.head_one")
            .replace("{name}", "a.pdf")
            .replace("{n}", "1")
    );
    assert_eq!(
        lookup(Lang::En, "gsearch.summary_one"),
        Some("{n} result in {docs} document")
    );
    assert_eq!(
        lookup(Lang::En, "gsearch.summary_one_doc"),
        Some("{n} results in {docs} document")
    );
    assert_eq!(
        lookup(Lang::En, "gsearch.head_one"),
        Some("{name}, {n} result")
    );
}

#[test]
fn rows_are_a_head_per_document_with_matches_followed_by_its_matches() {
    let counts = [(d(1), 2), (d(2), 0), (d(3), 3)];
    let rows = RowIndex::build(&counts, &HashSet::new());
    assert_eq!(rows.len(), 1 + 2 + 1 + 3);
    let head = |doc, count| Row::Head {
        doc,
        count,
        collapsed: false,
    };
    let all: Vec<Row> = (0..rows.len()).filter_map(|n| rows.row(n)).collect();
    assert_eq!(
        all,
        vec![
            head(d(1), 2),
            Row::Match {
                doc: d(1),
                index: 0
            },
            Row::Match {
                doc: d(1),
                index: 1
            },
            head(d(3), 3),
            Row::Match {
                doc: d(3),
                index: 0
            },
            Row::Match {
                doc: d(3),
                index: 1
            },
            Row::Match {
                doc: d(3),
                index: 2
            },
        ]
    );
    assert_eq!(rows.row(7), None);
    assert_eq!(rows.row_of(d(1), 1), Some(2));
    assert_eq!(rows.row_of(d(3), 0), Some(4));
    assert_eq!(rows.row_of(d(3), 3), None);
    assert_eq!(
        rows.row_of(d(2), 0),
        None,
        "a document without matches has no row"
    );
}

#[test]
fn a_folded_document_keeps_only_its_head() {
    let counts = [(d(1), 2), (d(3), 3)];
    let folded: HashSet<DocId> = [d(1)].into_iter().collect();
    let rows = RowIndex::build(&counts, &folded);
    assert_eq!(rows.len(), 1 + 1 + 3);
    assert_eq!(
        rows.row(0),
        Some(Row::Head {
            doc: d(1),
            count: 2,
            collapsed: true
        })
    );
    assert_eq!(
        rows.row(1),
        Some(Row::Head {
            doc: d(3),
            count: 3,
            collapsed: false
        })
    );
    assert_eq!(rows.row_of(d(1), 0), None);
    assert_eq!(rows.row_of(d(3), 2), Some(4));
    assert!(RowIndex::build(&[], &folded).is_empty());
}

#[test]
fn rows_of_two_hundred_thousand_matches_are_looked_up_quickly() {
    let counts = [(d(1), 100_000), (d(2), 0), (d(3), 100_000)];
    let started = Instant::now();
    let rows = RowIndex::build(&counts, &HashSet::new());
    assert_eq!(rows.len(), 200_002);
    let mut x: u64 = 12345;
    for _ in 0..200_000 {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let n = (x >> 33) as usize % rows.len();
        match rows.row(n) {
            Some(Row::Match { doc, index }) => assert_eq!(rows.row_of(doc, index), Some(n)),
            Some(Row::Head { .. }) => assert!(n == 0 || n == 100_001),
            None => panic!("row {n} is in range"),
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
}

// --- next and previous -------------------------------------------------------------------

#[test]
fn a_step_moves_within_a_document_and_over_to_the_next() {
    let counts = [(d(1), 2), (d(2), 0), (d(3), 3)];
    let step = |from, forward| step_target(&counts, from, forward);
    assert_eq!(step(StepFrom::Current(d(1), 0), true), Some((d(1), 1)));
    assert_eq!(step(StepFrom::Current(d(1), 1), true), Some((d(3), 0)));
    assert_eq!(step(StepFrom::Current(d(3), 0), false), Some((d(1), 1)));
    assert_eq!(step(StepFrom::Current(d(3), 2), false), Some((d(3), 1)));
}

#[test]
fn a_step_past_the_end_wraps_to_the_start_and_back() {
    let counts = [(d(1), 2), (d(3), 3)];
    let step = |from, forward| step_target(&counts, from, forward);
    assert_eq!(step(StepFrom::Current(d(3), 2), true), Some((d(1), 0)));
    assert_eq!(step(StepFrom::Current(d(1), 0), false), Some((d(3), 2)));
    // One document with one match steps to itself.
    assert_eq!(
        step_target(&[(d(1), 1)], StepFrom::Current(d(1), 0), true),
        Some((d(1), 0))
    );
}

#[test]
fn without_a_current_result_a_step_starts_where_the_focused_view_is() {
    let counts = [(d(1), 2), (d(2), 4), (d(3), 3)];
    let step = |from, forward| step_target(&counts, from, forward);
    // Two matches of document 2 lie above the view.
    assert_eq!(step(StepFrom::Position(d(2), 2), true), Some((d(2), 2)));
    assert_eq!(step(StepFrom::Position(d(2), 2), false), Some((d(2), 1)));
    // Below its last match the next document follows; above its first, the one before.
    assert_eq!(step(StepFrom::Position(d(2), 4), true), Some((d(3), 0)));
    assert_eq!(step(StepFrom::Position(d(2), 0), false), Some((d(1), 1)));
    // A focused document without matches, or no focused document: the very first or last.
    assert_eq!(step(StepFrom::Position(d(9), 0), true), Some((d(1), 0)));
    assert_eq!(step(StepFrom::Nowhere, true), Some((d(1), 0)));
    assert_eq!(step(StepFrom::Nowhere, false), Some((d(3), 2)));
    // A current result whose match is gone counts as none.
    assert_eq!(step(StepFrom::Current(d(1), 7), true), Some((d(1), 0)));
}

#[test]
fn without_any_match_a_step_goes_nowhere() {
    assert_eq!(step_target(&[], StepFrom::Nowhere, true), None);
    assert_eq!(
        step_target(&[(d(1), 0)], StepFrom::Current(d(1), 0), false),
        None
    );
}

// --- which tab ---------------------------------------------------------------------------

#[test]
fn the_focused_tab_then_the_asking_window_then_other_windows_show_a_result() {
    let (w1, w2) = (WindowId::MAIN, crate::state::WindowId::MAIN);
    // A second window id that is not the main one.
    let mut state = AppState::new();
    let w2 = if w2 == w1 { state.new_window_id() } else { w2 };
    let spot = |tab, window, visible| TabSpot {
        tab: t(tab),
        window,
        visible,
    };
    let spots = [
        spot(1, w1, false),
        spot(2, w1, true),
        spot(3, w2, false),
        spot(4, w2, true),
    ];
    // ① The focused tab when it shows the document.
    assert_eq!(pick_tab(&spots, Some(t(3)), Some(w1)), Some(t(3)));
    // ② Else a tab of the asking window, a visible one first.
    assert_eq!(pick_tab(&spots, Some(t(9)), Some(w1)), Some(t(2)));
    assert_eq!(pick_tab(&spots, None, Some(w2)), Some(t(4)));
    assert_eq!(
        pick_tab(&[spot(1, w1, false), spot(3, w2, false)], None, Some(w2)),
        Some(t(3))
    );
    // ③ Else a tab of another window, a visible one first.
    assert_eq!(pick_tab(&spots[2..], Some(t(9)), Some(w1)), Some(t(4)));
    assert_eq!(pick_tab(&spots[..1], None, Some(w2)), Some(t(1)));
    // No tab shows it (any more).
    assert_eq!(pick_tab(&[], Some(t(1)), Some(w1)), None);
    drop(state);
}

// --- highlights without a document -------------------------------------------------------

fn layout() -> PageLayout {
    let sizes = vec![Size::new(595.0, 842.0); 6];
    PageLayout::new(
        &sizes,
        LayoutParams {
            viewport: Size::new(800.0, 600.0),
            zoom: ZoomMode::Custom(1.0),
            gap: 8.0,
            margin: 12.0,
            fit_page: 0,
        },
    )
}

#[test]
fn marks_give_the_rectangles_of_the_visible_pages_and_tell_the_current_one() {
    let matches = vec![m(0, 0, 100.0), m(0, 40, 300.0), m(4, 0, 100.0)];
    let index = PageIndex::build(&matches, 6);
    let marks = DocMarks {
        index: &index,
        matches: &matches,
        current: Some(1),
    };
    let layout = layout();
    let rects = marks.rects(&layout, Point::new(0.0, 0.0), Size::new(800.0, 600.0));
    assert_eq!(rects.len(), 2, "page 4 is off screen: {rects:?}");
    assert_eq!(rects.iter().filter(|r| r.current).count(), 1);
    assert!(rects[1].current);
}

// --- with documents ----------------------------------------------------------------------

/// A folder for the test's documents, removed at the end.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("refdesk-wp55-{}-{tag}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        Dir(path)
    }

    /// A document of `pages` pages with "say hello there" at the (page, y) places.
    fn doc(&self, name: &str, pages: usize, hits: &[(usize, f32)]) -> PathBuf {
        let mut b = PdfBuilder::new();
        for page in 0..pages {
            b = b.page(595.0, 842.0, |p| {
                p.text(72.0, 60.0, 12.0, &format!("heading {page}"));
                for (at, y) in hits {
                    if *at == page {
                        p.text(72.0, *y, 12.0, "say hello there");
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
    /// How far the clock goes with every frame. Tests of the two-second settling set it to
    /// 0 and move `time` themselves: frames run as often as the searches ask for them.
    step: f64,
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
            step: 1.0 / 60.0,
        }
    }

    /// Opens `path` in the focused pane and runs frames until its view is laid out.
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

    fn doc(&self, tab: TabId) -> DocId {
        self.state.tabs.pdf(tab).expect("pdf tab").doc
    }

    fn input(&mut self, events: Vec<egui::Event>) -> egui::RawInput {
        self.time += self.step;
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        }
    }

    /// One frame: the logic step of the search, the window, then the actions it queued.
    fn frame(&mut self, events: Vec<egui::Event>) {
        tick(&mut self.state, &self.ctx);
        let input = self.input(events);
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

    /// Searches all documents for `text` and runs frames until every search finished.
    fn search(&mut self, text: &str) {
        dispatch(
            &mut self.state,
            Action::GlobalSearchFor(text.to_owned()),
            &self.ctx,
        );
        self.settle();
    }

    /// Runs frames until every search finished.
    fn settle(&mut self) {
        self.frames_until("the searches to finish", |rig| {
            rig.state.global_search.finished()
        });
    }

    fn counts(&self) -> Vec<(DocId, usize)> {
        self.state.global_search.counts()
    }

    /// The texts of the accessibility tree of one drawn frame of the main window.
    fn texts(&mut self) -> Vec<String> {
        self.ctx.enable_accesskit();
        tick(&mut self.state, &self.ctx);
        let input = self.input(Vec::new());
        let state = &mut self.state;
        let mut queue = Vec::new();
        let output = self
            .ctx
            .run_ui(input, |ui| show_window(ui, state, 0, &mut queue));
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
}

/// Three documents with 2, 1 and 3 matches, and one without.
fn three_docs(rig: &mut Rig, dir: &Dir) -> [TabId; 4] {
    let a = rig.open(&dir.doc("alpha.pdf", 6, &[(1, 100.0), (4, 500.0)]));
    let b = rig.open(&dir.doc("beta.pdf", 3, &[(2, 300.0)]));
    let c = rig.open(&dir.doc("gamma.pdf", 6, &[(0, 100.0), (0, 400.0), (5, 700.0)]));
    let z = rig.open(&dir.doc("zeta.pdf", 2, &[]));
    [a, b, c, z]
}

#[test]
fn three_documents_are_searched_at_once_with_counts_per_document_and_in_total() {
    let dir = Dir::new("three");
    let mut rig = Rig::new();
    let [a, b, c, z] = three_docs(&mut rig, &dir);
    rig.search("hello");
    let counts = rig.counts();
    assert_eq!(
        counts,
        vec![
            (rig.doc(a), 2),
            (rig.doc(b), 1),
            (rig.doc(c), 3),
            (rig.doc(z), 0)
        ]
    );
    let totals = rig.state.global_search.totals();
    assert_eq!(totals.matches, 6);
    assert_eq!(totals.docs_with_matches, 3);
    assert_eq!(totals.percent, None);
    assert_eq!(
        summary_text(&totals, true, true),
        Some(
            tr("gsearch.summary")
                .replace("{docs}", "3")
                .replace("{n}", "6")
        )
    );
    // The document without a match has no row.
    let rows = rig.state.global_search.rows();
    assert_eq!(rows.len(), 3 + 6);
    let heads: Vec<DocId> = (0..rows.len())
        .filter_map(|n| match rows.row(n) {
            Some(Row::Head { doc, .. }) => Some(doc),
            _ => None,
        })
        .collect();
    assert_eq!(heads, vec![rig.doc(a), rig.doc(b), rig.doc(c)]);
    // Nothing changed: the rows are not made again.
    assert!(Arc::ptr_eq(&rows, &rig.state.global_search.rows()));
    assert_eq!(rig.state.global_search.running_jobs(), 4);
}

#[test]
fn a_typed_query_waits_for_the_input_delay_options_start_at_once_and_new_input_drops_old_jobs() {
    let dir = Dir::new("delay");
    let mut rig = Rig::new();
    rig.open(&dir.doc("one.pdf", 2, &[(0, 100.0)]));
    rig.open(&dir.doc("two.pdf", 2, &[(1, 100.0)]));
    let found = targets(&rig.state.windows, &rig.state.tabs, &rig.state.docs);
    let notifier: Notifier = Arc::new(|| {});
    let search = &mut rig.state.global_search;
    let docs = &rig.state.docs;
    search.query.text = "hello".into();
    search.edited(10.0);
    let wait = search.update(&found, docs, &notifier, 10.05);
    assert_eq!(search.starts, 0, "not within the delay");
    assert!(wait.is_some_and(|w| w.as_secs_f64() <= search::INPUT_DELAY_SECS));
    search.update(
        &found,
        docs,
        &notifier,
        10.0 + search::INPUT_DELAY_SECS + 0.01,
    );
    assert_eq!(
        search.starts, 2,
        "one job per document once the delay is over"
    );
    // Typing again within the delay starts nothing; after it, both again, replacing the jobs.
    search.query.text = "hell".into();
    search.edited(11.0);
    search.update(&found, docs, &notifier, 11.1);
    assert_eq!(search.starts, 2);
    search.update(&found, docs, &notifier, 11.2);
    assert_eq!(search.starts, 4);
    assert_eq!(search.running_jobs(), 2);
    // An option starts at once.
    search.query.case_sensitive = true;
    search.search_now();
    search.update(&found, docs, &notifier, 11.21);
    assert_eq!(search.starts, 6);
    // Nothing due: nothing starts.
    search.update(&found, docs, &notifier, 20.0);
    assert_eq!(search.starts, 6);
}

#[test]
fn an_opened_document_joins_the_search_and_a_closed_one_leaves_it() {
    let dir = Dir::new("join");
    let mut rig = Rig::new();
    let a = rig.open(&dir.doc("a.pdf", 3, &[(0, 100.0), (2, 100.0)]));
    rig.search("hello");
    assert_eq!(rig.counts(), vec![(rig.doc(a), 2)]);
    // Opened while the search is on: searched too.
    let b = rig.open(&dir.doc("b.pdf", 3, &[(1, 100.0)]));
    rig.settle();
    assert_eq!(rig.counts(), vec![(rig.doc(a), 2), (rig.doc(b), 1)]);
    // Two tabs of a: closing one leaves it in.
    dispatch(&mut rig.state, Action::DuplicateTab(a), &rig.ctx);
    let a2 = rig.state.focus.expect("the copy");
    dispatch(&mut rig.state, Action::CloseTab(a), &rig.ctx);
    rig.frame(Vec::new());
    assert_eq!(rig.counts(), vec![(rig.doc(a2), 2), (rig.doc(b), 1)]);
    // Closing the last one drops it, with its highlights.
    let doc_a = rig.doc(a2);
    dispatch(&mut rig.state, Action::CloseTab(a2), &rig.ctx);
    rig.frame(Vec::new());
    assert_eq!(rig.counts(), vec![(rig.doc(b), 1)]);
    assert!(rig.state.global_search.marks(doc_a).is_none());
    assert_eq!(rig.state.global_search.totals().matches, 1);
}

#[test]
fn a_reloaded_document_alone_is_searched_again() {
    let dir = Dir::new("reload");
    let mut rig = Rig::new();
    let a = rig.open(&dir.doc("a.pdf", 2, &[(0, 100.0)]));
    let b = rig.open(&dir.doc("b.pdf", 2, &[(1, 100.0)]));
    rig.search("hello");
    assert_eq!(rig.state.global_search.starts, 2);
    let handle = rig.state.docs.get(rig.doc(a)).expect("doc").clone();
    let before = handle.info().map(|i| i.generation);
    handle.reload();
    rig.frames_until("the reload", |_| {
        handle
            .info()
            .map(|i| i.generation)
            .is_some_and(|g| Some(g) != before)
    });
    rig.settle();
    assert_eq!(rig.state.global_search.starts, 3, "only the reloaded one");
    assert_eq!(rig.counts(), vec![(rig.doc(a), 1), (rig.doc(b), 1)]);
}

#[test]
fn an_invalid_regex_is_an_error_without_results_and_an_empty_query_searches_nothing() {
    let dir = Dir::new("regex");
    let mut rig = Rig::new();
    let a = rig.open(&dir.doc("a.pdf", 2, &[(0, 100.0)]));
    rig.state.global_search.query.regex = true;
    dispatch(
        &mut rig.state,
        Action::GlobalSearchFor("hel(lo".into()),
        &rig.ctx,
    );
    rig.frame(Vec::new());
    rig.frame(Vec::new());
    let search = &rig.state.global_search;
    assert!(search.error().is_some());
    assert_eq!(search.totals(), Totals::default());
    assert_eq!(search.running_jobs(), 0);
    assert!(search.marks(rig.doc(a)).is_none());
    // Fixed, it searches.
    rig.search("hel+o");
    assert!(rig.state.global_search.error().is_none());
    assert_eq!(rig.counts(), vec![(rig.doc(a), 1)]);
    // Emptied, nothing runs and nothing is shown.
    let now = rig.time;
    rig.state.global_search.query.text.clear();
    rig.state.global_search.edited(now - 1.0);
    rig.frame(Vec::new());
    let search = &rig.state.global_search;
    assert_eq!(search.running_jobs(), 0);
    assert!(!search.searched());
    assert_eq!(search.totals(), Totals::default());
    let starts = search.starts;
    rig.frame(Vec::new());
    assert_eq!(rig.state.global_search.starts, starts);
}

#[test]
fn stepping_as_often_as_there_are_matches_visits_each_once_and_comes_back() {
    let dir = Dir::new("steps");
    let mut rig = Rig::new();
    let [a, b, c, _] = three_docs(&mut rig, &dir);
    rig.search("hello");
    // From the top of the first document.
    dispatch(&mut rig.state, Action::FocusTab(a), &rig.ctx);
    if let Some(Tab::Pdf(pdf)) = rig.state.tabs.get_mut(a) {
        pdf.view.anchor = Location::new(0, 0.0, 0.0);
    }
    let mut seen = Vec::new();
    for _ in 0..6 {
        dispatch(
            &mut rig.state,
            Action::GlobalSearchStep { forward: true },
            &rig.ctx,
        );
        seen.push(rig.state.global_search.current().expect("a result"));
    }
    let expect: Vec<(DocId, usize)> = [(a, 0), (a, 1), (b, 0), (c, 0), (c, 1), (c, 2)]
        .iter()
        .map(|(tab, i)| (rig.doc(*tab), *i))
        .collect();
    assert_eq!(seen, expect);
    // Each step focused the tab of the result.
    assert_eq!(rig.state.focus, Some(c));
    dispatch(
        &mut rig.state,
        Action::GlobalSearchStep { forward: true },
        &rig.ctx,
    );
    assert_eq!(rig.state.global_search.current(), Some(expect[0]));
    assert_eq!(rig.state.focus, Some(a));
    dispatch(
        &mut rig.state,
        Action::GlobalSearchStep { forward: false },
        &rig.ctx,
    );
    assert_eq!(rig.state.global_search.current(), Some(expect[5]));
    assert_eq!(rig.state.global_search.last_use, Some(QueryUse::Step));
}

#[test]
fn going_to_a_result_focuses_its_tab_moves_its_view_and_back_returns() {
    let dir = Dir::new("goto");
    let mut rig = Rig::new();
    let a = rig.open(&dir.doc("a.pdf", 6, &[(0, 100.0)]));
    let b = rig.open(&dir.doc("b.pdf", 6, &[(4, 500.0)]));
    rig.search("hello");
    dispatch(&mut rig.state, Action::FocusTab(a), &rig.ctx);
    let before = rig.state.tabs.pdf(b).expect("b").view.anchor;
    let main = rig.state.main_window().id;
    let doc_b = rig.doc(b);
    dispatch(
        &mut rig.state,
        Action::GlobalSearchGoTo {
            doc: doc_b,
            index: 0,
            window: main,
        },
        &rig.ctx,
    );
    assert_eq!(rig.state.focus, Some(b));
    assert_eq!(rig.state.main_window().dock.focused_tab(), Some(b));
    assert_eq!(rig.state.tabs.pdf(b).expect("b").view.anchor.page, 4);
    assert_eq!(rig.state.global_search.current(), Some((rig.doc(b), 0)));
    assert_eq!(
        rig.state.global_search.last_use,
        Some(QueryUse::ResultClicked)
    );
    dispatch(&mut rig.state, Action::Back(b), &rig.ctx);
    assert_eq!(rig.state.tabs.pdf(b).expect("b").view.anchor, before);
    // A result of a document no tab shows any more goes nowhere.
    dispatch(&mut rig.state, Action::CloseTab(b), &rig.ctx);
    assert!(!go_to_result(
        &mut rig.state,
        doc_b,
        0,
        Some(main),
        &rig.ctx
    ));
}

#[test]
fn going_to_a_result_in_another_window_brings_that_window_forward() {
    // Headless, only the root viewport keeps commands, so the result is in the main window
    // and the focus in another one.
    let dir = Dir::new("raise");
    let mut rig = Rig::new();
    let a = rig.open(&dir.doc("a.pdf", 3, &[(0, 100.0)]));
    let b = rig.open(&dir.doc("b.pdf", 3, &[(2, 100.0)]));
    rig.search("hello");
    dispatch(&mut rig.state, Action::DetachTab(a), &rig.ctx);
    assert_eq!(rig.state.windows.len(), 2);
    dispatch(&mut rig.state, Action::FocusTab(a), &rig.ctx);
    let other = rig.state.windows[1].id;
    let doc_b = rig.doc(b);
    let state = &mut rig.state;
    let ctx = rig.ctx.clone();
    let output = ctx.run_ui(egui::RawInput::default(), |_ui| {
        dispatch(
            state,
            Action::GlobalSearchGoTo {
                doc: doc_b,
                index: 0,
                window: other,
            },
            &ctx,
        );
    });
    let sent = output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .map(|v| v.commands.clone())
        .unwrap_or_default();
    output.drop_without_applying_deltas();
    assert!(sent.contains(&egui::ViewportCommand::Focus), "{sent:?}");
    assert_eq!(rig.state.focus, Some(b));
}

#[test]
fn show_global_search_opens_the_sidebar_on_search_and_takes_a_selected_word() {
    let dir = Dir::new("show");
    let mut rig = Rig::new();
    let a = rig.open(&dir.doc("a.pdf", 2, &[(0, 100.0)]));
    let main = rig.state.main_window().id;
    assert!(!rig.state.main_window().toc_open);
    dispatch(&mut rig.state, Action::ShowGlobalSearch, &rig.ctx);
    let w = rig.state.main_window();
    assert!(w.toc_open);
    assert_eq!(w.sidebar_view, SidebarView::Search);
    assert_eq!(rig.state.global_search.focus_input, Some(main));
    assert!(!rig.state.global_search.has_query(), "nothing selected");
    rig.frame(Vec::new());
    assert!(rig.ctx.text_edit_focused(), "the field has the keyboard");

    // A selected word becomes the query and is searched at once.
    let handle = rig.state.docs.get(rig.doc(a)).expect("doc").clone();
    let text = handle.page_text_wait(0).expect("page text");
    let chars: String = text.chars.iter().map(|c| c.ch).collect();
    let at = chars.find("hello").expect("hello") as u32;
    if let Some(Tab::Pdf(pdf)) = rig.state.tabs.get_mut(a) {
        pdf.ui.selection.set_for_test(Selection {
            anchor: TextPos { page: 0, ch: at },
            focus: TextPos {
                page: 0,
                ch: at + 5,
            },
        });
    }
    dispatch(&mut rig.state, Action::ShowGlobalSearch, &rig.ctx);
    assert_eq!(rig.state.global_search.query.text, "hello");
    rig.settle();
    assert_eq!(rig.counts(), vec![(rig.doc(a), 1)]);

    // The explorer command turns the sidebar back to its files.
    dispatch(&mut rig.state, Action::ShowExplorer, &rig.ctx);
    assert_eq!(rig.state.main_window().sidebar_view, SidebarView::Files);
    // Hiding and showing the whole sidebar keeps the view.
    dispatch(&mut rig.state, Action::ShowGlobalSearch, &rig.ctx);
    dispatch(&mut rig.state, Action::ToggleToc, &rig.ctx);
    dispatch(&mut rig.state, Action::ToggleToc, &rig.ctx);
    assert_eq!(rig.state.main_window().sidebar_view, SidebarView::Search);
    // Folding a section is a files thing too.
    dispatch(
        &mut rig.state,
        Action::ToggleSidebarSection {
            window: main,
            section: crate::panels::sidebar::SidebarSection::Outline,
        },
        &rig.ctx,
    );
    assert_eq!(rig.state.main_window().sidebar_view, SidebarView::Files);
}

#[test]
fn f4_without_a_query_shows_the_search_view() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(&mut state, Action::GlobalSearchStep { forward: true }, &ctx);
    assert!(state.main_window().toc_open);
    assert_eq!(state.main_window().sidebar_view, SidebarView::Search);
}

#[test]
fn clearing_drops_the_query_the_results_and_the_highlights() {
    let dir = Dir::new("clear");
    let mut rig = Rig::new();
    let a = rig.open(&dir.doc("a.pdf", 2, &[(0, 100.0)]));
    rig.search("hello");
    assert!(rig.state.global_search.marks(rig.doc(a)).is_some());
    dispatch(&mut rig.state, Action::ClearGlobalSearch, &rig.ctx);
    let search = &rig.state.global_search;
    assert_eq!(search.last_use, Some(QueryUse::Cleared));
    assert!(!search.has_query() && !search.searched());
    assert_eq!(search.totals(), Totals::default());
    assert!(search.marks(rig.doc(a)).is_none());
    assert_eq!(search.running_jobs(), 0);
    assert!(search.doc_ids().is_empty());
    let starts = search.starts;
    rig.frame(Vec::new());
    assert_eq!(
        rig.state.global_search.starts, starts,
        "nothing starts again"
    );
}

#[test]
fn views_tint_the_matches_of_their_document_even_with_their_own_search_closed() {
    let dir = Dir::new("marks");
    let mut rig = Rig::new();
    let a = rig.open(&dir.doc("a.pdf", 4, &[(0, 100.0), (0, 300.0), (3, 100.0)]));
    let old = dir.doc("old.pdf", 1, &[(0, 100.0)]);
    rig.search("hello");
    let pdf = rig.state.tabs.pdf(a).expect("a");
    assert!(!pdf.ui.search.open, "the view's own search is closed");
    let rects_of = |rig: &Rig| {
        let tab = rig.state.tabs.get(a).expect("tab");
        let pdf = rig.state.tabs.pdf(a).expect("a");
        let layout = pdf.ui.layout().expect("laid out");
        marks_for_tab(&rig.state.global_search, tab)
            .map(|m| m.rects(layout, pdf.ui.scroll(), pdf.ui.viewport()))
            .unwrap_or_default()
    };
    let rects = rects_of(&rig);
    assert!(!rects.is_empty());
    assert!(rects.iter().all(|r| !r.current));
    rig.state.global_search.set_current(rig.doc(a), 1);
    let rects = rects_of(&rig);
    assert_eq!(rects.iter().filter(|r| r.current).count(), 1);
    // A comparison tab of the same document gets no marks.
    let path = rig
        .state
        .docs
        .get(rig.doc(a))
        .expect("doc")
        .path()
        .to_path_buf();
    dispatch(
        &mut rig.state,
        Action::StartDiff {
            left: old,
            right: path,
        },
        &rig.ctx,
    );
    let diff = rig.state.focus.expect("the comparison");
    let tab = rig.state.tabs.get(diff).expect("tab");
    assert!(matches!(tab, Tab::Diff(_)));
    assert!(marks_for_tab(&rig.state.global_search, tab).is_none());
    // Cleared: nothing.
    dispatch(&mut rig.state, Action::ClearGlobalSearch, &rig.ctx);
    assert!(rects_of(&rig).is_empty());
}

#[test]
fn the_search_view_draws_the_summary_heads_and_lines_for_the_accessibility_tree() {
    let dir = Dir::new("a11y");
    let mut rig = Rig::new();
    let [a, ..] = three_docs(&mut rig, &dir);
    dispatch(&mut rig.state, Action::ShowGlobalSearch, &rig.ctx);
    rig.search("hello");
    rig.state.global_search.set_current(rig.doc(a), 1);
    for _ in 0..2 {
        rig.frame(Vec::new());
    }
    let texts = rig.texts();
    let has = |needle: &str| texts.iter().any(|t| t.contains(needle));
    let summary = tr("gsearch.summary")
        .replace("{docs}", "3")
        .replace("{n}", "6");
    assert!(has(&summary), "{summary} in {texts:?}");
    assert!(has(&head_label("alpha.pdf", 2)), "{texts:?}");
    assert!(has(&head_label("gamma.pdf", 3)), "{texts:?}");
    assert!(
        !has(&head_label("zeta.pdf", 0)),
        "no row for a document without matches"
    );
    // The second match of alpha.pdf, on its fifth page, with the text around it.
    let line = format!(
        "{}: heading 4 say hello there",
        tr("link.page").replace("{page}", "5")
    );
    assert!(
        texts.iter().any(|t| t.starts_with(&line)),
        "{line} in {texts:?}"
    );
    let switch = tr("sidebar.search_count").replace("{n}", "6");
    assert!(has(&switch), "{switch} in {texts:?}");

    // Folding a document by its head drops its lines.
    rig.state.global_search.toggle_collapsed(rig.doc(a));
    rig.frame(Vec::new());
    let texts = rig.texts();
    assert!(texts.iter().any(|t| t == &head_label("alpha.pdf", 2)));
    assert!(!texts.iter().any(|t| t.starts_with(&line)));

    // The files view draws the explorer and the contents as before.
    rig.state.windows[0].sidebar_view = SidebarView::Files;
    rig.frame(Vec::new());
    let texts = rig.texts();
    let has = |needle: &str| texts.iter().any(|t| t.contains(needle));
    assert!(has(tr("explorer.no_folder")), "the explorer: {texts:?}");
    assert!(has(tr("toc.empty")), "the contents: {texts:?}");
    assert!(!has(&summary));
}

/// The bounds of the accessibility node whose label starts with `prefix`, in one drawn frame.
fn node_center(rig: &mut Rig, prefix: &str) -> Pos2 {
    rig.ctx.enable_accesskit();
    tick(&mut rig.state, &rig.ctx);
    let input = rig.input(Vec::new());
    let state = &mut rig.state;
    let mut queue = Vec::new();
    let output = rig
        .ctx
        .run_ui(input, |ui| show_window(ui, state, 0, &mut queue));
    let update = output.platform_output.accesskit_update.clone();
    output.drop_without_applying_deltas();
    let nodes = update.map(|u| u.nodes).unwrap_or_default();
    let b = nodes
        .iter()
        .find(|(_, n)| n.label().is_some_and(|l| l.starts_with(prefix)))
        .and_then(|(_, n)| n.bounds())
        .unwrap_or_else(|| panic!("no node {prefix}"));
    Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

fn click(rig: &mut Rig, pos: Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    rig.frame(vec![egui::Event::PointerMoved(pos)]);
    rig.frame(vec![button(true)]);
    rig.frame(vec![button(false)]);
}

#[test]
fn clicking_a_line_goes_to_its_match_and_clicking_a_head_folds_it() {
    let dir = Dir::new("click");
    let mut rig = Rig::new();
    let [a, b, ..] = three_docs(&mut rig, &dir);
    dispatch(&mut rig.state, Action::ShowGlobalSearch, &rig.ctx);
    rig.search("hello");
    assert_ne!(rig.state.focus, Some(b));
    // beta.pdf's only match is on its third page.
    let line = format!("{}: ", tr("link.page").replace("{page}", "3"));
    let at = node_center(&mut rig, &line);
    click(&mut rig, at);
    assert_eq!(rig.state.global_search.current(), Some((rig.doc(b), 0)));
    assert_eq!(rig.state.focus, Some(b));
    assert_eq!(rig.state.tabs.pdf(b).expect("b").view.anchor.page, 2);
    // The head of alpha.pdf folds its lines away.
    let at = node_center(&mut rig, &head_label("alpha.pdf", 2));
    click(&mut rig, at);
    let rows = rig.state.global_search.rows();
    assert_eq!(
        rows.row(0),
        Some(Row::Head {
            doc: rig.doc(a),
            count: 2,
            collapsed: true
        })
    );
}

#[test]
fn typing_in_the_field_searches_and_enter_steps() {
    let dir = Dir::new("typing");
    let mut rig = Rig::new();
    let a = rig.open(&dir.doc("a.pdf", 3, &[(0, 100.0), (2, 100.0)]));
    dispatch(&mut rig.state, Action::ShowGlobalSearch, &rig.ctx);
    rig.frame(Vec::new());
    rig.frame(vec![egui::Event::Text("hello".into())]);
    assert_eq!(rig.state.global_search.query.text, "hello");
    rig.settle();
    assert_eq!(rig.counts(), vec![(rig.doc(a), 2)]);
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    };
    rig.frame(vec![key(Key::Enter, Modifiers::NONE)]);
    let first = rig.state.global_search.current().expect("a result");
    assert!(rig.ctx.text_edit_focused(), "the field keeps the keyboard");
    rig.frame(vec![key(Key::F4, Modifiers::NONE)]);
    let second = rig.state.global_search.current().expect("a result");
    assert_ne!(first, second);
    rig.frame(vec![
        egui::Event::ModifiersChanged(Modifiers::SHIFT),
        key(Key::Enter, Modifiers::SHIFT),
    ]);
    assert_eq!(rig.state.global_search.current(), Some(first));
    // Esc gives the keyboard back and keeps the search.
    rig.frame(vec![
        egui::Event::ModifiersChanged(Modifiers::NONE),
        key(Key::Escape, Modifiers::NONE),
    ]);
    rig.frame(Vec::new());
    assert!(!rig.ctx.text_edit_focused());
    assert!(rig.state.global_search.has_query());
    // From the view, F4 goes through the command table.
    rig.frame(vec![key(Key::F4, Modifiers::NONE)]);
    assert_eq!(rig.state.global_search.current(), Some(second));
}

#[test]
fn the_new_commands_are_in_the_edit_menu_with_their_keys() {
    let edit: Vec<&commands::Command> = commands::COMMANDS
        .iter()
        .filter(|c| c.menu == MenuGroup::Edit)
        .collect();
    let find = |id: &str| {
        edit.iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("{id} in the edit menu"))
    };
    let ctrl_shift = Modifiers::CTRL.plus(Modifiers::SHIFT);
    assert_eq!(
        find("edit.find_all").shortcut,
        Some(egui::KeyboardShortcut::new(ctrl_shift, Key::F))
    );
    assert_eq!(
        find("edit.find_all_next").shortcut,
        Some(egui::KeyboardShortcut::new(Modifiers::NONE, Key::F4))
    );
    assert_eq!(
        find("edit.find_all_prev").shortcut,
        Some(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::F4))
    );
    let state = AppState::new();
    assert_eq!(
        find("edit.find_all").run(&state),
        Some(Action::ShowGlobalSearch)
    );
    assert_eq!(
        find("edit.find_all_prev").run(&state),
        Some(Action::GlobalSearchStep { forward: false })
    );
    assert_eq!(
        find("edit.find_all_clear").run(&state),
        None,
        "nothing to clear"
    );
    // "Find in All Documents" comes right after "Find" and "Find in This Chapter".
    let ids: Vec<&str> = edit.iter().map(|c| c.id).collect();
    let at = ids.iter().position(|i| *i == "edit.find").expect("find");
    assert_eq!(ids[at + 1], "edit.find_in_chapter");
    assert_eq!(ids[at + 2], "edit.find_all");
}

#[test]
fn ctrl_shift_f_and_shift_f4_are_told_apart_from_ctrl_f_and_f4() {
    let dir = Dir::new("keys");
    let mut rig = Rig::new();
    rig.open(&dir.doc("a.pdf", 2, &[(0, 100.0)]));
    let ctrl_shift = Modifiers::CTRL.plus(Modifiers::SHIFT);
    let key = |key, modifiers| {
        vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            },
        ]
    };
    let input = rig.input(key(Key::F, ctrl_shift));
    let state = &rig.state;
    let mut action = None;
    rig.ctx
        .run_ui(input, |ui| {
            action = commands::handle_shortcuts(ui.ctx(), state)
        })
        .drop_without_applying_deltas();
    assert_eq!(action, Some(Action::ShowGlobalSearch));
    let input = rig.input(key(Key::F4, Modifiers::SHIFT));
    let state = &rig.state;
    rig.ctx
        .run_ui(input, |ui| {
            action = commands::handle_shortcuts(ui.ctx(), state)
        })
        .drop_without_applying_deltas();
    assert_eq!(action, Some(Action::GlobalSearchStep { forward: false }));
}

// -----------------------------------------------------------------------------------------
// The search history (WP-57: FIND-13, FIND-14 for this input field)
// -----------------------------------------------------------------------------------------

fn history_texts(rig: &Rig) -> Vec<String> {
    let entries = rig.state.search_history.entries();
    entries.iter().map(|e| e.text.clone()).collect()
}

fn plain(text: &str) -> SearchQuery {
    SearchQuery {
        text: text.to_owned(),
        ..Default::default()
    }
}

fn press(key: Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

/// Types `text` into the focused field, lets the input delay pass and waits for the
/// searches. The clock stands still otherwise (see `Rig::step`).
fn type_text(rig: &mut Rig, text: &str) {
    rig.step = 0.0;
    rig.frame(vec![egui::Event::Text(text.into())]);
    rig.time += search::INPUT_DELAY_SECS + 0.05;
    // `tick` reads the clock of the frame before it: one frame to move the clock on, one
    // in which the search that is due starts.
    rig.frame(Vec::new());
    rig.frame(Vec::new());
    rig.settle();
}

/// Shows the search view, types `text` into its field and waits for the searches.
fn type_query(rig: &mut Rig, text: &str) {
    dispatch(&mut rig.state, Action::ShowGlobalSearch, &rig.ctx);
    rig.frame(Vec::new());
    type_text(rig, text);
    assert_eq!(rig.state.global_search.query.text, text);
}

#[test]
fn stepping_clicking_and_clearing_record_the_query_but_typing_alone_does_not() {
    let dir = Dir::new("history-used");
    let mut rig = Rig::new();
    let a = rig.open(&dir.doc("a.pdf", 3, &[(0, 100.0), (2, 100.0)]));
    type_query(&mut rig, "hello");
    assert!(
        history_texts(&rig).is_empty(),
        "typing alone records nothing"
    );

    dispatch(
        &mut rig.state,
        Action::GlobalSearchStep { forward: true },
        &rig.ctx,
    );
    assert_eq!(history_texts(&rig), ["hello"]);

    rig.state.search_history.clear();
    let (doc, window) = (rig.doc(a), rig.state.windows[0].id);
    let go = Action::GlobalSearchGoTo {
        doc,
        index: 1,
        window,
    };
    dispatch(&mut rig.state, go, &rig.ctx);
    assert_eq!(history_texts(&rig), ["hello"]);

    rig.state.search_history.clear();
    dispatch(&mut rig.state, Action::ClearGlobalSearch, &rig.ctx);
    assert_eq!(history_texts(&rig), ["hello"], "remembered before it goes");
    assert!(!rig.state.global_search.has_query());

    // A text that was never searched is not remembered when it is cleared.
    rig.state.search_history.clear();
    rig.state.global_search.query.text = "never".to_owned();
    dispatch(&mut rig.state, Action::ClearGlobalSearch, &rig.ctx);
    assert!(history_texts(&rig).is_empty());
}

#[test]
fn a_text_asked_for_by_name_is_recorded_at_once() {
    let dir = Dir::new("history-find");
    let mut rig = Rig::new();
    rig.open(&dir.doc("a.pdf", 2, &[(0, 100.0)]));
    rig.search("hello");
    assert_eq!(history_texts(&rig), ["hello"]);
    // Asking again does not make a second entry.
    rig.search("hello");
    assert_eq!(history_texts(&rig), ["hello"]);
}

#[test]
fn a_query_that_stays_with_results_is_recorded_after_two_seconds() {
    let dir = Dir::new("history-settle");
    let mut rig = Rig::new();
    rig.open(&dir.doc("a.pdf", 2, &[(0, 100.0)]));
    type_query(&mut rig, "hello");
    rig.frame(Vec::new());
    assert!(history_texts(&rig).is_empty(), "not yet");
    rig.time += search_history::SETTLE_SECS + 0.5;
    rig.frame(Vec::new());
    assert_eq!(history_texts(&rig), ["hello"]);

    // A query without results is not recorded however long it stays.
    type_text(&mut rig, "zz");
    assert_eq!(rig.state.global_search.query.text, "hellozz");
    assert_eq!(rig.state.global_search.totals().matches, 0);
    rig.time += search_history::SETTLE_SECS + 0.5;
    rig.frame(Vec::new());
    rig.frame(Vec::new());
    assert_eq!(history_texts(&rig), ["hello"]);
}

#[test]
fn up_and_down_in_the_field_walk_through_the_history_and_search_at_once() {
    let dir = Dir::new("history-recall");
    let mut rig = Rig::new();
    let a = rig.open(&dir.doc("a.pdf", 3, &[(0, 100.0), (2, 100.0)]));
    rig.state.search_history.record(&plain("heading"), 1);
    rig.state.search_history.record(&plain("hello"), 2);
    dispatch(&mut rig.state, Action::ShowGlobalSearch, &rig.ctx);
    // The field keeps the arrow keys from its second frame with the keyboard on.
    rig.frame(Vec::new());
    rig.frame(Vec::new());
    assert!(rig.ctx.text_edit_focused(), "the field has the keyboard");

    rig.frame(vec![press(Key::ArrowUp)]);
    assert_eq!(rig.state.global_search.query.text, "hello", "the newest");
    rig.settle();
    assert_eq!(rig.counts(), vec![(rig.doc(a), 2)], "searched at once");
    assert!(rig.ctx.text_edit_focused(), "the field keeps the keyboard");

    rig.frame(vec![press(Key::ArrowUp)]);
    assert_eq!(rig.state.global_search.query.text, "heading");
    rig.frame(vec![press(Key::ArrowUp)]);
    assert_eq!(rig.state.global_search.query.text, "heading", "the oldest");
    rig.frame(vec![press(Key::ArrowDown)]);
    assert_eq!(rig.state.global_search.query.text, "hello");
    rig.frame(vec![press(Key::ArrowDown)]);
    assert_eq!(
        rig.state.global_search.query.text, "",
        "back at what was typed"
    );
    // Walking through the history is not using a query.
    assert_eq!(history_texts(&rig), ["hello", "heading"]);
}

#[test]
fn the_history_button_stands_beside_the_field() {
    let dir = Dir::new("history-button");
    let mut rig = Rig::new();
    rig.open(&dir.doc("a.pdf", 2, &[(0, 100.0)]));
    dispatch(&mut rig.state, Action::ShowGlobalSearch, &rig.ctx);
    rig.frame(Vec::new());
    let texts = rig.texts();
    assert!(
        texts.iter().any(|t| t == tr("find.history_label")),
        "no history button in {texts:?}"
    );
}
