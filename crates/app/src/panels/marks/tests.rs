use super::*;
use std::time::Instant;

use egui::{Event, Modifiers as Mods, Vec2};
use refdesk_core::testutil::{PdfBuilder, TempPdf};
use refdesk_core::{
    DocumentHandle, LayoutParams, OutlineItem, Paths, Point, TextPos, ViewState, ZoomMode,
};

use crate::action::dispatch_queued;
use crate::commands::{self, MenuGroup};
use crate::state::PdfTab;
use crate::views::test_support::{Repaints, TIMEOUT, watch_repaints};
use crate::windows::show_window;

// --- pure logic --------------------------------------------------------------------------

fn loc(page: u32, y: f32) -> Location {
    Location::new(page, 0.0, y)
}

fn outline() -> Outline {
    let item = |title: &str, depth: u16, page: u32, y: f32| OutlineItem {
        title: title.into(),
        depth,
        parent: None,
        target: Some(loc(page, y)),
        uri: None,
    };
    Outline::from_items(vec![
        item("1 Introduction", 0, 0, 60.0),
        item("7.3  State\nmanagement", 0, 3, 100.0),
    ])
}

#[test]
fn a_new_bookmark_is_named_after_its_section_or_its_page() {
    let o = outline();
    assert_eq!(
        default_bookmark_name(&o, &[], loc(4, 10.0)),
        "7.3 State management"
    );
    assert_eq!(
        default_bookmark_name(&o, &[], loc(0, 300.0)),
        "1 Introduction"
    );
    let labels = vec!["i".to_string(), "ii".to_string(), "1".to_string()];
    let none = Outline::default();
    assert_eq!(
        default_bookmark_name(&none, &labels, loc(1, 0.0)),
        tr("marks.page_name").replace("{}", "ii")
    );
    assert_eq!(
        default_bookmark_name(&none, &[], loc(9, 0.0)),
        tr("marks.page_name").replace("{}", "10")
    );
}

#[test]
fn stepping_finds_the_next_place_below_and_the_previous_above() {
    let locs = [loc(1, 100.0), loc(1, 300.0), loc(4, 0.0)];
    assert_eq!(step_index(&locs, loc(0, 500.0), true), Some(0));
    assert_eq!(
        step_index(&locs, loc(1, 100.0), true),
        Some(1),
        "here is passed over"
    );
    assert_eq!(step_index(&locs, loc(1, 100.5), true), Some(1));
    assert_eq!(step_index(&locs, loc(1, 300.0), false), Some(0));
    assert_eq!(step_index(&locs, loc(4, 0.0), true), None);
    assert_eq!(step_index(&locs, loc(1, 99.5), false), None);
    assert_eq!(step_index(&locs, loc(9, 0.0), false), Some(2));
    assert_eq!(step_index(&[], loc(0, 0.0), true), None);
}

fn layout(pages: usize) -> PageLayout {
    PageLayout::new(
        &vec![Size::new(612.0, 792.0); pages],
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
fn the_reading_anchor_puts_the_place_on_the_reading_line_within_the_scroll_limits() {
    let l = layout(10);
    let viewport = Size::new(800.0, 600.0);
    let target = loc(4, 300.0);
    let anchor = reading_anchor(Some(&l), viewport, loc(0, 0.0), target);
    let read = reading_location(anchor, Some(&l), viewport.h);
    assert_eq!(read.page, 4);
    assert!((read.y - 300.0).abs() < 0.5, "{read:?}");
    // Near the end the view stops at its last scroll position.
    let end = reading_anchor(Some(&l), viewport, loc(0, 0.0), loc(9, 780.0));
    let max = l.max_scroll(viewport);
    assert!((l.content_pos(end).y - max.y).abs() < 0.5);
    // Without a layout: a little above the place.
    assert_eq!(
        reading_anchor(None, viewport, loc(0, 0.0), loc(3, 200.0)),
        Location::new(3, 0.0, 128.0)
    );
}

fn line_page(text: &str) -> Arc<PageText> {
    let mut pt = PageText::default();
    for (i, ch) in text.chars().enumerate() {
        let x = 72.0 + i as f32 * 10.0;
        pt.chars.push(refdesk_core::TextChar {
            ch,
            quad: refdesk_core::Quad {
                ul: refdesk_core::Point::new(x, 100.0),
                ur: refdesk_core::Point::new(x + 10.0, 100.0),
                ll: refdesk_core::Point::new(x, 112.0),
                lr: refdesk_core::Point::new(x + 10.0, 112.0),
            },
            size: 10.0,
        });
    }
    let n = pt.chars.len() as u32;
    let bounds = refdesk_core::Rect::new(72.0, 100.0, 72.0 + n as f32 * 10.0, 112.0);
    pt.lines.push(refdesk_core::TextLine {
        chars: 0..n,
        bounds,
    });
    pt.blocks.push(refdesk_core::TextBlock {
        lines: 0..1,
        bounds,
    });
    Arc::new(pt)
}

fn sel(a: (u32, u32), b: (u32, u32)) -> Selection {
    Selection {
        anchor: TextPos { page: a.0, ch: a.1 },
        focus: TextPos { page: b.0, ch: b.1 },
    }
}

#[test]
fn the_pieces_of_a_selection_need_the_text_of_every_page() {
    let texts = |p: u32| (p < 3).then(|| line_page("The Execution Management"));
    assert_eq!(
        selection_pieces(&sel((0, 4), (2, 3)), &texts),
        Some(vec![(0, 4..24), (1, 0..24), (2, 0..3)])
    );
    assert_eq!(
        selection_pieces(&sel((1, 9), (1, 4)), &texts),
        Some(vec![(1, 4..9)]),
        "a backwards selection"
    );
    let missing = |p: u32| (p != 1).then(|| line_page("abc"));
    assert_eq!(selection_pieces(&sel((0, 1), (2, 1)), &missing), None);
}

fn texts3(p: u32) -> Option<Arc<PageText>> {
    (p < 10_000).then(|| line_page("The Execution Management shall start"))
}

fn store_with(path: &str) -> Annotations {
    let mut store = Annotations::default();
    let doc = store.doc_mut(Path::new(path), None, 1);
    doc.add_bookmark("7.3 State management", loc(86, 100.0), 1);
    doc.add_bookmark("1 Introduction", loc(0, 60.0), 1);
    let g = doc
        .add_highlight(
            HighlightColor::Yellow,
            &[(90, 4..24)],
            &texts3,
            COPY_OPTIONS,
            1,
        )
        .expect("hl");
    doc.set_highlight_note(g, "check the states");
    doc.add_highlight(HighlightColor::Blue, &[(2, 0..3)], &texts3, COPY_OPTIONS, 1)
        .expect("hl");
    doc.set_mark('a', loc(11, 0.0));
    store
}

#[test]
fn copying_all_highlights_lists_page_text_and_note_in_order() {
    let store = store_with("/d/spec.pdf");
    let doc = &store.docs()[0];
    let text = all_highlights_text(doc, &[]);
    let first = tr("marks.copy_entry")
        .replace("{page}", "3")
        .replace("{text}", "The");
    let second = format!(
        "{}\n{}",
        tr("marks.copy_entry")
            .replace("{page}", "91")
            .replace("{text}", "Execution Management"),
        tr("marks.copy_note").replace("{}", "check the states")
    );
    assert_eq!(text, format!("{first}\n\n{second}"));
}

fn query(scope: Scope, current: Option<usize>) -> RowQuery {
    RowQuery {
        scope,
        current,
        filter: String::new(),
        color: None,
        bookmarks_open: true,
        highlights_open: true,
    }
}

#[test]
fn rows_follow_scope_filter_and_colour() {
    let store = store_with("/d/spec.pdf");
    let rows = build_rows(&store, &query(Scope::ThisDocument, Some(0)));
    assert_eq!(
        rows,
        vec![
            Row::Section {
                section: Section::Bookmarks,
                count: 2
            },
            Row::Bookmark { doc: 0, index: 0 },
            Row::Bookmark { doc: 0, index: 1 },
            Row::Mark {
                doc: 0,
                letter: 'a'
            },
            Row::Section {
                section: Section::Highlights,
                count: 2
            },
            Row::Highlight { doc: 0, index: 0 },
            Row::Highlight { doc: 0, index: 1 },
            Row::Note { doc: 0, index: 1 },
        ]
    );
    assert!(build_rows(&store, &query(Scope::ThisDocument, None)).len() == 2);

    let mut q = query(Scope::ThisDocument, Some(0));
    q.filter = "STATE".into();
    let rows = build_rows(&store, &q);
    // The bookmark by its name, the highlight by its note; no marks while filtering.
    assert_eq!(
        rows,
        vec![
            Row::Section {
                section: Section::Bookmarks,
                count: 1
            },
            Row::Bookmark { doc: 0, index: 1 },
            Row::Section {
                section: Section::Highlights,
                count: 1
            },
            Row::Highlight { doc: 0, index: 1 },
            Row::Note { doc: 0, index: 1 },
        ]
    );
    let mut q = query(Scope::ThisDocument, Some(0));
    q.color = Some(HighlightColor::Blue);
    let rows = build_rows(&store, &q);
    assert!(rows.contains(&Row::Highlight { doc: 0, index: 0 }));
    assert!(!rows.contains(&Row::Highlight { doc: 0, index: 1 }));
    assert!(!rows.iter().any(|r| matches!(r, Row::Mark { .. })));
}

#[test]
fn all_documents_are_grouped_by_name_in_natural_order() {
    let mut store = Annotations::default();
    for (path, name) in [("/x/doc10.pdf", "ten"), ("/y/doc2.pdf", "two")] {
        store
            .doc_mut(Path::new(path), None, 1)
            .add_bookmark(name, loc(0, 0.0), 1);
    }
    store.doc_mut(Path::new("/z/empty.pdf"), None, 1);
    store.set_global_mark('Q', Path::new("/x/doc10.pdf"), None, loc(3, 0.0));
    let rows = build_rows(&store, &query(Scope::AllDocuments, None));
    assert_eq!(
        rows,
        vec![
            Row::Section {
                section: Section::Bookmarks,
                count: 2
            },
            Row::Doc { doc: 1 },
            Row::Bookmark { doc: 1, index: 0 },
            Row::Doc { doc: 0 },
            Row::Bookmark { doc: 0, index: 0 },
            Row::Mark {
                doc: 0,
                letter: 'Q'
            },
            Row::Section {
                section: Section::Highlights,
                count: 0
            },
        ]
    );
}

#[test]
fn folded_sections_keep_their_heads_and_counts() {
    let store = store_with("/d/spec.pdf");
    let mut q = query(Scope::ThisDocument, Some(0));
    q.bookmarks_open = false;
    q.highlights_open = false;
    assert_eq!(
        build_rows(&store, &q),
        vec![
            Row::Section {
                section: Section::Bookmarks,
                count: 2
            },
            Row::Section {
                section: Section::Highlights,
                count: 2
            },
        ]
    );
}

#[test]
fn the_nearest_row_is_the_last_item_above_the_reader() {
    let store = store_with("/d/spec.pdf");
    let rows = build_rows(&store, &query(Scope::ThisDocument, Some(0)));
    // Rows: 1 = bookmark p.1, 2 = bookmark p.87, 5 = highlight p.3, 6 = highlight p.91.
    assert_eq!(nearest_rows(&store, &rows, 0, loc(50, 0.0)), vec![1, 5]);
    assert_eq!(nearest_rows(&store, &rows, 0, loc(95, 0.0)), vec![2, 6]);
    assert_eq!(
        nearest_rows(&store, &rows, 0, loc(0, 10.0)),
        Vec::<usize>::new()
    );
    assert_eq!(
        nearest_rows(&store, &rows, 0, loc(0, 60.0)),
        vec![1],
        "at counts"
    );
}

#[test]
fn rows_have_accessible_names() {
    let store = store_with("/d/spec.pdf");
    let none = |_: &Path| Vec::new();
    let label = |row| row_label(&store, row, &none);
    assert_eq!(
        label(Row::Bookmark { doc: 0, index: 1 }),
        tr("marks.a11y_bookmark")
            .replace("{name}", "7.3 State management")
            .replace("{page}", "87")
    );
    assert_eq!(
        label(Row::Highlight { doc: 0, index: 1 }),
        tr("marks.a11y_highlight")
            .replace("{color}", highlights::color_name(HighlightColor::Yellow))
            .replace("{text}", "Execution Management")
            .replace("{page}", "91")
    );
    let labels = |_: &Path| vec!["x".to_string(); 100];
    assert!(row_label(&store, Row::Bookmark { doc: 0, index: 1 }, &labels).contains('x'));
    assert!(
        label(Row::Mark {
            doc: 0,
            letter: 'a'
        })
        .contains("12")
    );
    assert!(label(Row::Note { doc: 0, index: 1 }).contains("check the states"));
    assert_eq!(shorten("a  b\nc", 10), "a b c");
    assert_eq!(shorten("abcdef", 3), "abc…");
}

#[test]
fn thousands_of_rows_are_built_and_searched_quickly() {
    let mut store = Annotations::default();
    let doc = store.doc_mut(Path::new("/d/big.pdf"), None, 1);
    for p in 0..5000 {
        doc.add_highlight(
            HighlightColor::ALL[p as usize % 5],
            &[(p, 4..13)],
            &texts3,
            COPY_OPTIONS,
            1,
        );
    }
    let n = store.docs()[0].group_heads().len();
    assert!(n > 1000, "{n}");
    let started = Instant::now();
    let rows = build_rows(&store, &query(Scope::ThisDocument, Some(0)));
    let mut q = query(Scope::AllDocuments, None);
    q.filter = "execution".into();
    let filtered = build_rows(&store, &q);
    let near = nearest_rows(&store, &rows, 0, loc(2500, 0.0));
    let elapsed = started.elapsed();
    assert_eq!(rows.len(), n + 2);
    assert!(filtered.len() > 2);
    assert_eq!(near.len(), 1);
    assert!(elapsed.as_millis() < 200, "{elapsed:?}");
}

// --- the application ---------------------------------------------------------------------

const SCREEN: Vec2 = Vec2::new(1000.0, 700.0);

struct Rig {
    ctx: egui::Context,
    repaints: Repaints,
    state: AppState,
    time: f64,
    /// Seconds of egui time a frame takes. Tests about timing set it to 0 and move `time`.
    step: f64,
    copied: Vec<String>,
}

impl Rig {
    fn new() -> Rig {
        let ctx = egui::Context::default();
        let repaints = watch_repaints(&ctx);
        let mut state = AppState::new();
        state.memory.set_clock(Arc::new(|| 1_800_000_000));
        Rig {
            ctx,
            repaints,
            state,
            time: 1.0,
            step: 1.0 / 60.0,
            copied: Vec::new(),
        }
    }

    /// One frame like the app's: the upkeep of `logic()`, shortcuts, the window, dispatch.
    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.time += self.step;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let state = &mut self.state;
        let mut queue = Vec::new();
        let output = self.ctx.run_ui(input, |ui| {
            crate::session::poll_fingerprints(state, ui.ctx());
            tick(state, ui.ctx());
            queue.extend(commands::handle_shortcuts(ui.ctx(), state));
            show_window(ui, state, 0, &mut queue);
        });
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.copied.push(text.clone());
            }
        }
        self.state.actions.append(&mut queue);
        dispatch_queued(&mut self.state, &self.ctx);
        output
    }

    fn run(&mut self, events: Vec<Event>) {
        self.frame(events).drop_without_applying_deltas();
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.run(Vec::new());
        }
    }

    fn frames_until(&mut self, what: &str, mut check: impl FnMut(&Rig) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.run(Vec::new());
            if check(self) {
                return;
            }
            self.repaints.wait_one(what, deadline);
        }
    }

    fn open(&mut self, path: &Path) -> TabId {
        let target = OpenTarget {
            path: path.to_path_buf(),
            page: None,
        };
        self.act(Action::OpenFiles(vec![target]));
        let tab = self.state.focus.expect("focused");
        let doc = self.doc(tab);
        self.frames_until("the document info", |_| doc.info().is_some());
        self.act(Action::SetZoom {
            tab,
            zoom: ZoomMode::Custom(1.0),
        });
        self.frames_until("the layout", |rig| rig.pdf(tab).ui.layout().is_some());
        self.frames(2);
        tab
    }

    fn act(&mut self, action: Action) {
        dispatch_action(&mut self.state, action, &self.ctx);
    }

    fn marks(&mut self, action: MarksAction) {
        self.act(Action::Marks(action));
    }

    fn doc(&self, tab: TabId) -> DocumentHandle {
        let doc = self.pdf(tab).doc;
        self.state.docs.get(doc).expect("doc").clone()
    }

    fn pdf(&self, tab: TabId) -> &PdfTab {
        self.state.tabs.pdf(tab).expect("pdf tab")
    }

    fn view_mut(&mut self, tab: TabId) -> &mut ViewState {
        match self.state.tabs.get_mut(tab) {
            Some(Tab::Pdf(p)) => &mut p.view,
            _ => panic!("not a pdf tab"),
        }
    }

    /// Scrolls `tab` so that its reading line is at `loc`, and lets a frame settle it.
    fn read_at(&mut self, tab: TabId, at: Location) {
        let pdf = self.pdf(tab);
        let anchor = reading_anchor(pdf.ui.layout(), pdf.ui.viewport(), pdf.view.anchor, at);
        self.view_mut(tab).anchor = anchor;
        self.frames(2);
    }

    fn key(&mut self, key: Key, modifiers: Mods) {
        self.run(vec![
            Event::ModifiersChanged(modifiers),
            Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            },
        ]);
        self.run(vec![Event::ModifiersChanged(Mods::NONE)]);
    }

    fn record(&self, tab: TabId) -> Option<&DocAnnotations> {
        let path = self.doc(tab).path().to_path_buf();
        self.state.marks.store.doc(&path, None)
    }

    fn texts_of(&mut self, tab: TabId, pages: &[u32]) {
        let doc = self.doc(tab);
        for &p in pages {
            self.frames_until("the page text", |_| doc.page_text(p).is_some());
        }
    }

    /// The labels of the buttons in the accessibility tree of one frame.
    fn button_labels(&mut self) -> Vec<(String, Rect)> {
        self.ctx.enable_accesskit();
        let output = self.frame(Vec::new());
        let update = output.platform_output.accesskit_update.clone();
        output.drop_without_applying_deltas();
        update
            .map(|u| u.nodes)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(_, n)| {
                let b = n.bounds()?;
                Some((
                    n.label()?.to_owned(),
                    Rect::from_min_max(
                        Pos2::new(b.x0 as f32, b.y0 as f32),
                        Pos2::new(b.x1 as f32, b.y1 as f32),
                    ),
                ))
            })
            .collect()
    }

    fn click(&mut self, at: Pos2) {
        self.run(vec![Event::PointerMoved(at)]);
        self.run(vec![Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Mods::NONE,
        }]);
        self.run(vec![Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Mods::NONE,
        }]);
    }
}

fn spec_doc(stem: &str) -> TempPdf {
    PdfBuilder::new()
        .page(612.0, 792.0, |p| {
            p.text(72.0, 60.0, 14.0, "1 Introduction");
            p.text(72.0, 100.0, 12.0, "intro body one");
        })
        .page(612.0, 792.0, |p| {
            p.text(72.0, 60.0, 14.0, "2 Functional specification");
            p.text(72.0, 100.0, 12.0, "The Execution Management shall");
            p.text(72.0, 300.0, 14.0, "2.1 States");
            p.text(72.0, 360.0, 12.0, "state machine text");
        })
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, "state body page two");
            p.text(72.0, 400.0, 14.0, "2.2 Errors");
        })
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, "error body page three");
        })
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, "annex body");
        })
        .outline_leaf("1 Introduction", 1, 60.0)
        .outline("2 Functional specification", 2, 60.0, |o| {
            o.child("2.1 States", 2, 300.0);
            o.child("2.2 Errors", 3, 400.0);
        })
        .write_temp(stem)
}

fn close(a: Location, b: Location) -> bool {
    a.page == b.page && (a.y - b.y).abs() < 1.5
}

// --- bookmarks ---------------------------------------------------------------------------

#[test]
fn adding_a_bookmark_names_it_after_the_section_and_opens_the_marks_view() {
    let pdf = spec_doc("wp74-add");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    rig.read_at(tab, loc(1, 320.0));
    // Ctrl+D, through the shortcut table.
    rig.key(Key::D, Mods::CTRL);
    let rec = rig.record(tab).expect("a record");
    assert_eq!(rec.bookmarks().len(), 1);
    let b = &rec.bookmarks()[0];
    assert_eq!(b.name, "2.1 States");
    assert!(close(b.loc, loc(1, 320.0)), "{:?}", b.loc);
    let window = &rig.state.windows[0];
    assert!(window.toc_open);
    assert_eq!(window.sidebar_view, SidebarView::Marks);
    let editing = window
        .marks
        .editing
        .clone()
        .expect("the new row is renamed");
    assert_eq!(editing.kind, EditKind::Name);
    assert_eq!(editing.text, "2.1 States");
    assert_eq!(editing.item.id, b.id);

    // Typing replaces the selected name; Enter keeps it.
    rig.frames(2);
    rig.run(vec![Event::Text("Lifecycle".into())]);
    rig.key(Key::Enter, Mods::NONE);
    let rec = rig.record(tab).expect("a record");
    assert_eq!(rec.bookmarks()[0].name, "Lifecycle");
    assert!(rig.state.windows[0].marks.editing.is_none());
}

#[test]
fn escape_keeps_the_default_name_and_a_second_bookmark_at_the_same_spot_is_not_added() {
    let pdf = spec_doc("wp74-same");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    rig.read_at(tab, loc(2, 100.0));
    rig.marks(MarksAction::AddBookmark(tab));
    rig.frames(2);
    rig.key(Key::Escape, Mods::NONE);
    assert!(rig.state.windows[0].marks.editing.is_none());
    let rec = rig.record(tab).expect("record");
    assert_eq!(rec.bookmarks()[0].name, "2.1 States");
    // 30 points lower: the same spot.
    rig.read_at(tab, loc(2, 130.0));
    rig.marks(MarksAction::AddBookmark(tab));
    assert_eq!(rig.record(tab).map(|r| r.bookmarks().len()), Some(1));
    let window = &rig.state.windows[0];
    assert!(
        window.marks.editing.is_none(),
        "the existing row is only shown"
    );
    assert_eq!(
        window.marks.reveal.as_ref().map(|r| r.id),
        Some(rig.record(tab).expect("record").bookmarks()[0].id)
    );
}

#[test]
fn a_page_without_a_section_names_the_bookmark_after_its_page() {
    let pdf = PdfBuilder::new()
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, "plain");
        })
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, "plain two");
        })
        .write_temp("wp74-plain");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    rig.read_at(tab, loc(1, 200.0));
    rig.marks(MarksAction::AddBookmark(tab));
    assert_eq!(
        rig.record(tab).expect("record").bookmarks()[0].name,
        tr("marks.page_name").replace("{}", "2")
    );
}

#[test]
fn bookmarks_are_renamed_removed_and_stepped_through_with_history() {
    let pdf = spec_doc("wp74-step");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    for at in [loc(1, 320.0), loc(3, 100.0), loc(0, 300.0)] {
        rig.read_at(tab, at);
        rig.marks(MarksAction::AddBookmark(tab));
    }
    let path = rig.doc(tab).path().to_path_buf();
    let ids: Vec<u64> = rig
        .record(tab)
        .expect("record")
        .bookmarks()
        .iter()
        .map(|b| b.id)
        .collect();
    assert_eq!(ids.len(), 3);
    rig.marks(MarksAction::RenameBookmark {
        doc: path.clone(),
        id: ids[1],
        name: "  States  ".into(),
    });
    assert_eq!(rig.record(tab).expect("r").bookmarks()[1].name, "States");

    // From the top: next goes to page 1, then page 2, then page 4; previous goes back.
    rig.read_at(tab, loc(0, 0.0));
    let start = rig.pdf(tab).view.anchor;
    let mut seen = Vec::new();
    for _ in 0..3 {
        rig.marks(MarksAction::StepBookmark { tab, forward: true });
        rig.frames(2);
        seen.push(reading_place(rig.pdf(tab)).page);
    }
    assert_eq!(seen, vec![0, 1, 3]);
    rig.marks(MarksAction::StepBookmark { tab, forward: true });
    assert_eq!(
        rig.state.status_notice.as_ref().map(|n| n.text.as_str()),
        Some(tr("marks.no_more_bookmarks"))
    );
    rig.marks(MarksAction::StepBookmark {
        tab,
        forward: false,
    });
    rig.frames(2);
    assert_eq!(reading_place(rig.pdf(tab)).page, 1);
    // Every step was a jump: Back goes the way it came, to the start in the end.
    for _ in 0..4 {
        rig.act(Action::Back(tab));
    }
    rig.frames(2);
    assert!(
        close(rig.pdf(tab).view.anchor, start),
        "{:?}",
        rig.pdf(tab).view.anchor
    );

    rig.marks(MarksAction::RemoveBookmark {
        doc: path,
        id: ids[0],
    });
    assert_eq!(rig.record(tab).expect("r").bookmarks().len(), 2);
}

// --- marks -------------------------------------------------------------------------------

#[test]
fn m_and_a_letter_set_a_mark_and_the_wait_ends() {
    let pdf = spec_doc("wp74-mark");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    rig.read_at(tab, loc(2, 200.0));
    rig.key(Key::M, Mods::NONE);
    assert_eq!(rig.state.key_grab, Some(KeyGrab::SetMark(tab)));
    assert_eq!(
        rig.state.status_notice.as_ref().map(|n| n.text.as_str()),
        Some(tr("marks.press_letter"))
    );
    rig.key(Key::A, Mods::NONE);
    assert_eq!(rig.state.key_grab, None);
    let at = rig.record(tab).and_then(|r| r.mark('a')).expect("mark a");
    assert!(close(at, loc(2, 200.0)), "{at:?}");
    assert_eq!(
        rig.state.status_notice.as_ref().map(|n| n.text.clone()),
        Some(tr("marks.mark_name").replace("{}", "a"))
    );
}

#[test]
fn going_to_a_mark_is_a_jump_and_back_returns() {
    let pdf = spec_doc("wp74-goto");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    rig.read_at(tab, loc(3, 150.0));
    rig.key(Key::M, Mods::NONE);
    rig.key(Key::B, Mods::NONE);
    rig.read_at(tab, loc(0, 50.0));
    let before = rig.pdf(tab).view.anchor;
    rig.key(Key::Quote, Mods::NONE);
    assert_eq!(rig.state.key_grab, Some(KeyGrab::GoToMark(tab)));
    rig.key(Key::B, Mods::NONE);
    assert_eq!(rig.state.key_grab, None);
    rig.frames(2);
    assert!(close(reading_place(rig.pdf(tab)), loc(3, 150.0)));
    rig.act(Action::Back(tab));
    rig.frames(2);
    assert!(close(rig.pdf(tab).view.anchor, before));
}

#[test]
fn a_global_mark_goes_to_its_document_even_when_it_was_closed() {
    let a = spec_doc("wp74-global-a");
    // Another content: a copy of A would be the same document by its fingerprint.
    let b = PdfBuilder::new()
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, "another document");
        })
        .write_temp("wp74-global-b");
    let mut rig = Rig::new();
    let ta = rig.open(a.path());
    rig.read_at(ta, loc(2, 250.0));
    rig.key(Key::M, Mods::NONE);
    rig.key(Key::G, Mods::SHIFT);
    let mark = rig
        .state
        .marks
        .store
        .global_mark('G')
        .cloned()
        .expect("mark G");
    assert_eq!(mark.path, rig.doc(ta).path());
    let tb = rig.open(b.path());
    // Open: the tab of document A gets the focus and goes there.
    rig.key(Key::Quote, Mods::NONE);
    rig.key(Key::G, Mods::SHIFT);
    assert_eq!(rig.state.focus, Some(ta));
    rig.frames(2);
    assert!(close(reading_place(rig.pdf(ta)), loc(2, 250.0)));
    // Closed: it is opened again.
    rig.act(Action::CloseTab(ta));
    rig.act(Action::FocusTab(tb));
    rig.frames(2);
    rig.key(Key::Quote, Mods::NONE);
    rig.key(Key::G, Mods::SHIFT);
    let focus = rig.state.focus.expect("focus");
    assert_ne!(focus, tb);
    assert_eq!(rig.doc(focus).path(), mark.path);
    assert_eq!(rig.pdf(focus).view.anchor.page, 2);
}

#[test]
fn the_wait_for_a_letter_ends_on_escape_another_key_time_and_a_closed_tab() {
    let pdf = spec_doc("wp74-cancel");
    let other = spec_doc("wp74-cancel-other");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    rig.key(Key::M, Mods::NONE);
    rig.key(Key::Escape, Mods::NONE);
    assert_eq!(rig.state.key_grab, None);
    assert!(rig.state.status_notice.is_none(), "the prompt goes");

    rig.key(Key::M, Mods::NONE);
    rig.key(Key::Num1, Mods::NONE);
    assert_eq!(rig.state.key_grab, None);
    assert!(rig.record(tab).is_none_or(|r| r.marks().is_empty()));

    // Time runs out: two seconds of egui time, however many frames.
    rig.step = 0.0;
    rig.key(Key::M, Mods::NONE);
    rig.time += 1.9;
    rig.frames(3);
    assert!(rig.state.key_grab.is_some());
    rig.time += 0.2;
    rig.frames(1);
    assert_eq!(rig.state.key_grab, None);

    // The focus goes to another tab.
    let tab2 = rig.open(other.path());
    rig.act(Action::FocusTab(tab));
    rig.frames(1);
    rig.key(Key::M, Mods::NONE);
    rig.act(Action::FocusTab(tab2));
    rig.frames(1);
    assert_eq!(rig.state.key_grab, None);

    // The tab closes.
    rig.key(Key::M, Mods::NONE);
    assert!(rig.state.key_grab.is_some());
    rig.act(Action::CloseTab(tab2));
    rig.frames(1);
    assert_eq!(rig.state.key_grab, None);
}

#[test]
fn a_missing_mark_is_announced() {
    let pdf = spec_doc("wp74-missing");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    let before = rig.pdf(tab).view.anchor;
    rig.key(Key::Quote, Mods::NONE);
    rig.key(Key::X, Mods::NONE);
    assert_eq!(
        rig.state.status_notice.as_ref().map(|n| n.text.clone()),
        Some(tr("marks.no_mark").replace("{}", "x"))
    );
    rig.key(Key::Quote, Mods::NONE);
    rig.key(Key::X, Mods::SHIFT);
    assert_eq!(
        rig.state.status_notice.as_ref().map(|n| n.text.clone()),
        Some(tr("marks.no_mark").replace("{}", "X"))
    );
    assert_eq!(rig.pdf(tab).view.anchor, before);
}

#[test]
fn the_letter_after_m_does_not_run_a_command() {
    let pdf = spec_doc("wp74-noshortcut");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    // M again names mark m instead of starting over.
    rig.key(Key::M, Mods::NONE);
    rig.key(Key::M, Mods::NONE);
    assert_eq!(rig.state.key_grab, None);
    assert!(rig.record(tab).and_then(|r| r.mark('m')).is_some());
    // Ctrl+D while waiting cancels the wait and adds no bookmark.
    rig.key(Key::M, Mods::NONE);
    rig.key(Key::D, Mods::CTRL);
    assert_eq!(rig.state.key_grab, None);
    assert!(rig.record(tab).is_some_and(|r| r.bookmarks().is_empty()));
}

// --- highlights --------------------------------------------------------------------------

/// The selection of `text` on `page` (its text must be there).
fn find(rig: &Rig, tab: TabId, page: u32, text: &str) -> Selection {
    let pt = rig.doc(tab).page_text(page).expect("page text");
    let all: String = pt.chars.iter().map(|c| c.ch).collect();
    let at = all.find(text).expect("text on the page");
    let start = all[..at].chars().count() as u32;
    let end = start + text.chars().count() as u32;
    sel((page, start), (page, end))
}

fn select(rig: &mut Rig, tab: TabId, s: Selection) {
    if let Some(Tab::Pdf(p)) = rig.state.tabs.get_mut(tab) {
        p.ui.selection.set_for_test(s);
    }
}

#[test]
fn highlighting_the_selection_records_it_and_clears_the_selection() {
    let pdf = spec_doc("wp74-hl");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    rig.texts_of(tab, &[1]);
    let s = find(&rig, tab, 1, "Execution Management");
    select(&mut rig, tab, s);
    rig.key(Key::H, Mods::CTRL);
    assert!(!rig.pdf(tab).ui.has_selection());
    let rec = rig.record(tab).expect("record");
    let heads = rec.group_heads();
    assert_eq!(heads.len(), 1);
    assert_eq!(heads[0].text, "Execution Management");
    assert_eq!(heads[0].color, HighlightColor::Yellow);
    assert_eq!(heads[0].page, 1);

    // The menu's colour becomes the colour of the next Ctrl+H.
    let s = find(&rig, tab, 1, "2 Functional");
    select(&mut rig, tab, s);
    rig.marks(MarksAction::Highlight {
        tab,
        color: Some(HighlightColor::Green),
    });
    let s = find(&rig, tab, 1, "shall");
    select(&mut rig, tab, s);
    rig.key(Key::H, Mods::CTRL);
    let colors: Vec<HighlightColor> = rig
        .record(tab)
        .expect("record")
        .group_heads()
        .iter()
        .map(|h| h.color)
        .collect();
    assert_eq!(
        colors,
        vec![
            HighlightColor::Green,
            HighlightColor::Yellow,
            HighlightColor::Green
        ]
    );
    // The view gets the snapshot and draws it without panicking.
    rig.frames(2);
    let env = rig.pdf(tab).ui.highlights.env.clone().expect("env");
    assert_eq!(env.doc.highlights.len(), 3);
}

#[test]
fn a_selection_over_pages_is_one_highlight_removed_together() {
    let pdf = spec_doc("wp74-pages");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    // Page 3 has never been shown: its text is fetched on a thread.
    select(&mut rig, tab, sel((1, 10), (3, 5)));
    rig.marks(MarksAction::Highlight { tab, color: None });
    assert!(!rig.pdf(tab).ui.has_selection());
    rig.frames_until("the highlight", |rig| {
        rig.record(tab).is_some_and(|r| !r.highlights().is_empty())
    });
    let rec = rig.record(tab).expect("record");
    let pages: Vec<u32> = rec.highlights().iter().map(|h| h.page).collect();
    assert_eq!(pages, vec![1, 2, 3]);
    let group = rec.highlights()[0].group;
    assert!(rec.highlights().iter().all(|h| h.group == group));
    let path = rig.doc(tab).path().to_path_buf();
    rig.marks(MarksAction::RemoveHighlight { doc: path, group });
    assert!(rig.record(tab).expect("record").highlights().is_empty());
}

#[test]
fn colour_note_copy_and_stepping_work_on_a_highlight() {
    let pdf = spec_doc("wp74-edit");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    rig.texts_of(tab, &[0, 1, 2]);
    let picks = [
        find(&rig, tab, 2, "state"),
        find(&rig, tab, 0, "intro"),
        find(&rig, tab, 1, "Execution"),
    ];
    for s in picks {
        select(&mut rig, tab, s);
        rig.marks(MarksAction::Highlight { tab, color: None });
    }
    let path = rig.doc(tab).path().to_path_buf();
    let group = rig.record(tab).expect("r").group_heads()[1].group;
    rig.marks(MarksAction::SetColor {
        doc: path.clone(),
        group,
        color: HighlightColor::Pink,
    });
    rig.marks(MarksAction::EditNote {
        doc: path.clone(),
        group,
    });
    let editing = rig.state.windows[0].marks.editing.clone().expect("editing");
    assert_eq!(editing.kind, EditKind::Note);
    rig.marks(MarksAction::SetNote {
        doc: path.clone(),
        group,
        note: "the states".into(),
    });
    let head = rig.record(tab).expect("r").group(group)[0].clone();
    assert_eq!(head.color, HighlightColor::Pink);
    assert_eq!(head.note, "the states");

    rig.marks(MarksAction::CopyHighlight {
        doc: path.clone(),
        group,
    });
    rig.marks(MarksAction::CopyAllHighlights(tab));
    rig.frames(1);
    assert_eq!(rig.copied.first().map(String::as_str), Some("Execution"));
    let all = rig.copied.get(1).cloned().unwrap_or_default();
    assert!(
        all.contains("the states") && all.contains("Execution"),
        "{all}"
    );

    rig.read_at(tab, loc(0, 0.0));
    let mut pages = Vec::new();
    for _ in 0..3 {
        rig.marks(MarksAction::StepHighlight { tab, forward: true });
        rig.frames(2);
        pages.push(reading_place(rig.pdf(tab)).page);
    }
    assert_eq!(pages, vec![0, 1, 2]);
}

#[test]
fn same_colour_overlaps_merge_through_the_view() {
    let pdf = spec_doc("wp74-merge");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    rig.texts_of(tab, &[1]);
    let s = find(&rig, tab, 1, "Execution");
    select(&mut rig, tab, s);
    rig.marks(MarksAction::Highlight { tab, color: None });
    let s = find(&rig, tab, 1, "tion Management");
    select(&mut rig, tab, s);
    rig.marks(MarksAction::Highlight { tab, color: None });
    let rec = rig.record(tab).expect("r");
    assert_eq!(rec.group_heads().len(), 1);
    assert_eq!(rec.highlights()[0].text, "Execution Management");
}

// --- the sidebar view --------------------------------------------------------------------

#[test]
fn the_marks_view_lists_its_rows_for_accessibility_and_a_click_goes_there() {
    let pdf = spec_doc("wp74-view");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    rig.texts_of(tab, &[1]);
    rig.read_at(tab, loc(3, 100.0));
    rig.marks(MarksAction::AddBookmark(tab));
    rig.key(Key::Escape, Mods::NONE);
    let s = find(&rig, tab, 1, "Execution Management");
    select(&mut rig, tab, s);
    rig.marks(MarksAction::Highlight { tab, color: None });
    rig.read_at(tab, loc(0, 0.0));
    rig.frames(2);

    let labels = rig.button_labels();
    let names: Vec<&str> = labels.iter().map(|(l, _)| l.as_str()).collect();
    let bookmark = tr("marks.a11y_bookmark")
        .replace("{name}", "2.2 Errors")
        .replace("{page}", "4");
    let highlight = tr("marks.a11y_highlight")
        .replace("{color}", highlights::color_name(HighlightColor::Yellow))
        .replace("{text}", "Execution Management")
        .replace("{page}", "2");
    assert!(names.contains(&bookmark.as_str()), "{names:?}");
    assert!(names.contains(&highlight.as_str()), "{names:?}");
    assert!(names.contains(&tr("sidebar.marks")), "{names:?}");
    assert!(names.contains(&tr("marks.scope_all")), "{names:?}");
    let chip = tr("marks.only_color").replace("{}", highlights::color_name(HighlightColor::Pink));
    assert!(names.contains(&chip.as_str()), "{names:?}");

    let rect = labels
        .iter()
        .find(|(l, _)| *l == bookmark)
        .map(|(_, r)| *r)
        .expect("the bookmark row");
    rig.click(rect.center());
    rig.frames(2);
    assert!(close(reading_place(rig.pdf(tab)), loc(3, 100.0)));
    assert!(rig.pdf(tab).view.history.can_back());
}

#[test]
fn pages_with_highlights_and_notes_draw_and_open_their_menu_without_panicking() {
    let pdf = spec_doc("wp74-paint");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    rig.texts_of(tab, &[0]);
    select(&mut rig, tab, sel((0, 0), (0, 12)));
    rig.marks(MarksAction::Highlight { tab, color: None });
    let path = rig.doc(tab).path().to_path_buf();
    let group = rig.record(tab).expect("r").highlights()[0].group;
    rig.marks(MarksAction::SetNote {
        doc: path,
        group,
        note: "n".into(),
    });
    rig.read_at(tab, loc(0, 0.0));
    // A right click on the highlight: the menu knows which one it is about.
    let layout = rig.pdf(tab).ui.layout().cloned().expect("layout");
    let scroll = rig.pdf(tab).ui.scroll();
    let env = rig.pdf(tab).ui.highlights.env.clone().expect("env");
    let r = highlights::visible_rects(&env.doc, &layout, scroll, rig.pdf(tab).ui.viewport())[0];
    // The view starts below the menu bar and the section path line; find it by trying the
    // rectangle's centre with the offset of the view's top-left corner.
    let mut found = false;
    for dy in (0..120).step_by(4) {
        let at = Pos2::new(
            (r.rect.x0 + r.rect.x1) / 2.0 + rig_view_left(&rig),
            (r.rect.y0 + r.rect.y1) / 2.0 + dy as f32,
        );
        rig.run(vec![Event::PointerMoved(at)]);
        rig.run(vec![Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: Mods::NONE,
        }]);
        rig.run(vec![Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed: false,
            modifiers: Mods::NONE,
        }]);
        if rig.pdf(tab).ui.highlights.menu_target() == Some(group) {
            found = true;
            break;
        }
        rig.key(Key::Escape, Mods::NONE);
    }
    assert!(found, "a right click on the highlight finds it");
    rig.frames(3);
}

/// The left edge of the PDF view in the window (the sidebar is closed in these tests).
fn rig_view_left(rig: &Rig) -> f32 {
    if rig.state.windows[0].toc_open {
        rig.state.windows[0].toc_width
    } else {
        0.0
    }
}

// --- saving ------------------------------------------------------------------------------

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let path = std::env::temp_dir().join(format!(
            "refdesk-wp74-{}-{name}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("dir");
        Dir(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn changes_are_saved_two_seconds_later_and_are_there_after_a_restart() {
    let dir = Dir::new("save");
    let pdf = spec_doc("wp74-save");
    let mut rig = Rig::new();
    rig.state.paths = Some(Paths::under(&dir.0));
    let tab = rig.open(pdf.path());
    // A fingerprint that arrives after the bookmark attaches itself to the record, which is
    // a change of its own and restarts the two seconds (slow machines, such as the Windows VM).
    let doc_path = rig.doc(tab).path().to_path_buf();
    rig.frames_until("the fingerprint", |rig| {
        rig.state.memory.fingerprint_of(&doc_path).is_some()
    });
    rig.step = 0.0;
    rig.read_at(tab, loc(1, 320.0));
    rig.marks(MarksAction::AddBookmark(tab));
    // The app runs a frame right after a dispatch; the two seconds count from there.
    rig.frames(1);
    let file = Paths::under(&dir.0).annotations_file();
    rig.time += 1.5;
    rig.frames(5);
    assert_eq!(rig.state.marks.saver.writes, 0, "not yet");
    rig.time += 0.6;
    rig.frames(1);
    assert_eq!(rig.state.marks.saver.writes, 1);
    rig.state.marks.wait_for_writer();
    assert!(file.exists());
    assert!(!rig.state.marks.is_dirty());

    let mut again = AppState::new();
    again.paths = Some(Paths::under(&dir.0));
    load_into(&mut again);
    let path = rig.doc(tab).path().to_path_buf();
    let rec = again.marks.store.doc(&path, None).expect("record");
    assert_eq!(rec.bookmarks()[0].name, "2.1 States");

    // A change just before exit is written by `save_now`.
    rig.marks(MarksAction::RenameBookmark {
        doc: path.clone(),
        id: rec.bookmarks()[0].id,
        name: "Renamed".into(),
    });
    save_now(&mut rig.state);
    let reread = Annotations::load(&file);
    assert_eq!(
        reread.doc(&path, None).expect("r").bookmarks()[0].name,
        "Renamed"
    );
}

/// Puts a folder where `file` belongs, so that writing `file` fails until the folder is gone.
fn block(file: &Path) {
    std::fs::create_dir_all(file.join("in the way")).expect("mkdir");
}

/// A rig with a bookmark whose first write failed because of [`block`]; the clock stands still.
fn rig_with_a_failed_write(dir: &Dir, pdf: &TempPdf) -> (Rig, TabId, PathBuf) {
    let file = Paths::under(&dir.0).annotations_file();
    let mut rig = Rig::new();
    rig.state.paths = Some(Paths::under(&dir.0));
    let tab = rig.open(pdf.path());
    let doc_path = rig.doc(tab).path().to_path_buf();
    rig.frames_until("the fingerprint", |rig| {
        rig.state.memory.fingerprint_of(&doc_path).is_some()
    });
    rig.step = 0.0;
    block(&file);
    rig.marks(MarksAction::AddBookmark(tab));
    rig.frames(1);
    rig.time += 2.1;
    rig.frames(1);
    rig.state.marks.wait_for_writer();
    assert!(file.is_dir(), "the write failed");
    std::fs::remove_dir_all(&file).expect("rmdir");
    (rig, tab, file)
}

/// Bookmark names, in the order of their places.
fn bookmarks_in(file: &Path, doc: &Path) -> Vec<String> {
    let read = Annotations::load(file);
    read.doc(doc, None)
        .map(|r| r.bookmarks().iter().map(|b| b.name.clone()).collect())
        .unwrap_or_default()
}

#[test]
fn marks_whose_write_failed_are_written_again_without_another_change() {
    let dir = Dir::new("retry");
    let pdf = spec_doc("wp110-retry");
    let (mut rig, tab, file) = rig_with_a_failed_write(&dir, &pdf);
    rig.frames(1);
    rig.time += 2.1;
    rig.frames(1);
    rig.state.marks.wait_for_writer();
    let doc = rig.doc(tab).path().to_path_buf();
    assert_eq!(
        bookmarks_in(&file, &doc).len(),
        1,
        "written the second time"
    );
}

#[test]
fn marks_whose_write_failed_are_written_at_exit() {
    let dir = Dir::new("retry-exit");
    let pdf = spec_doc("wp110-retry-exit");
    let (mut rig, tab, file) = rig_with_a_failed_write(&dir, &pdf);
    save_now(&mut rig.state);
    let doc = rig.doc(tab).path().to_path_buf();
    assert_eq!(bookmarks_in(&file, &doc).len(), 1, "written at exit");
}

#[test]
fn a_bookmark_added_during_a_write_goes_out_with_the_next_one() {
    let dir = Dir::new("during");
    let pdf = spec_doc("wp110-during");
    let mut rig = Rig::new();
    let disk = crate::persist::fake::FakeDisk::new();
    rig.state.marks.saver.set_write(disk.write_fn());
    rig.state.paths = Some(Paths::under(&dir.0));
    let file = Paths::under(&dir.0).annotations_file();
    let tab = rig.open(pdf.path());
    let doc = rig.doc(tab).path().to_path_buf();
    rig.frames_until("the fingerprint", |rig| {
        rig.state.memory.fingerprint_of(&doc).is_some()
    });
    rig.step = 0.0;
    disk.hold();
    rig.marks(MarksAction::AddBookmark(tab));
    rig.frames(1);
    // A little past the delay: the clock is a float, and `(t + 2.0) - t` can come out under 2.
    rig.time += 2.1;
    rig.frames(1);
    assert!(rig.state.marks.saver.is_writing());
    rig.read_at(tab, loc(2, 100.0));
    rig.marks(MarksAction::AddBookmark(tab));
    for _ in 0..5 {
        rig.time += 2.1;
        rig.frames(1);
    }
    assert_eq!(rig.state.marks.saver.writes, 1, "one write at a time");
    disk.release();
    rig.frames_until("the first write", |rig| !rig.state.marks.saver.is_writing());
    assert_eq!(bookmarks_in(&file, &doc).len(), 1);
    assert!(rig.state.marks.is_dirty(), "the second one is not saved");
    rig.time += 2.1;
    rig.frames(1);
    rig.frames_until("the second write", |rig| {
        !rig.state.marks.saver.is_writing()
    });
    assert_eq!(bookmarks_in(&file, &doc).len(), 2);
    assert!(!rig.state.marks.is_dirty());
    assert_eq!(rig.state.marks.saver.writes, 2);
    assert_eq!(disk.most_active(), 1);
}

#[test]
fn without_a_save_path_marks_work_and_nothing_is_written() {
    let pdf = spec_doc("wp74-nopath");
    let mut rig = Rig::new();
    let tab = rig.open(pdf.path());
    rig.marks(MarksAction::AddBookmark(tab));
    rig.time += 3.0;
    rig.frames(2);
    assert_eq!(rig.state.marks.saver.writes, 0);
    // Not on disk, and not taken for saved.
    assert!(rig.state.marks.is_dirty());
    save_now(&mut rig.state);
    assert_eq!(rig.record(tab).map(|r| r.bookmarks().len()), Some(1));
}

#[test]
fn a_moved_file_keeps_its_marks() {
    let dir = Dir::new("moved");
    let old = dir.0.join("spec.pdf");
    std::fs::copy(spec_doc("wp74-moved").path(), &old).expect("copy");
    let mut rig = Rig::new();
    rig.state.paths = Some(Paths::under(&dir.0.join("state")));
    let tab = rig.open(&old);
    let path = rig.doc(tab).path().to_path_buf();
    rig.frames_until("the fingerprint", |rig| {
        rig.state.memory.fingerprint_of(&path).is_some()
    });
    rig.read_at(tab, loc(2, 100.0));
    rig.marks(MarksAction::AddBookmark(tab));
    rig.frames(1);
    save_now(&mut rig.state);

    let new = dir.0.join("renamed.pdf");
    std::fs::rename(&old, &new).expect("rename");
    let mut rig = Rig::new();
    rig.state.paths = Some(Paths::under(&dir.0.join("state")));
    load_into(&mut rig.state);
    let tab = rig.open(&new);
    let new_path = rig.doc(tab).path().to_path_buf();
    rig.frames_until("the record follows the file", |rig| {
        rig.state
            .marks
            .store
            .doc(&new_path, None)
            .is_some_and(|r| r.bookmarks().len() == 1)
    });
    assert_eq!(rig.state.marks.store.docs().len(), 1);
    assert_eq!(rig.state.marks.store.docs()[0].path, new_path);
    let env = rig.pdf(tab).ui.highlights.env.clone().expect("env");
    assert_eq!(env.doc.path, new_path);
}

// --- commands ----------------------------------------------------------------------------

#[test]
fn the_mark_commands_are_in_their_menus_with_their_shortcuts() {
    use egui::KeyboardShortcut;
    let expect = [
        (
            "edit.add_bookmark",
            MenuGroup::Edit,
            Some((Mods::CTRL, Key::D)),
        ),
        ("edit.next_bookmark", MenuGroup::Edit, None),
        ("edit.prev_bookmark", MenuGroup::Edit, None),
        ("edit.set_mark", MenuGroup::Edit, Some((Mods::NONE, Key::M))),
        (
            "edit.go_to_mark",
            MenuGroup::Edit,
            Some((Mods::NONE, Key::Quote)),
        ),
        (
            "edit.highlight",
            MenuGroup::Edit,
            Some((Mods::CTRL, Key::H)),
        ),
        ("edit.next_highlight", MenuGroup::Edit, None),
        ("edit.prev_highlight", MenuGroup::Edit, None),
        ("edit.copy_highlights", MenuGroup::Edit, None),
        ("view.show_marks", MenuGroup::View, None),
    ];
    for (id, menu, keys) in expect {
        let c = commands::command(id).expect(id);
        assert_eq!(c.menu, menu, "{id}");
        assert_eq!(
            c.shortcut,
            keys.map(|(m, k)| KeyboardShortcut::new(m, k)),
            "{id}"
        );
        assert!(commands::in_menu(menu).any(|x| x.id == id), "{id}");
        assert_ne!(tr(c.name_key), "???", "{id}");
    }
    // Without a document only the view command can run.
    let state = AppState::new();
    assert!(
        commands::command("edit.add_bookmark")
            .expect("c")
            .run(&state)
            .is_none()
    );
    assert_eq!(
        commands::command("view.show_marks").expect("c").run(&state),
        Some(Action::Marks(MarksAction::Show))
    );
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch_action(&mut state, Action::Marks(MarksAction::Show), &ctx);
    assert_eq!(state.windows[0].sidebar_view, SidebarView::Marks);
    assert!(state.windows[0].toc_open);
    let _ = Point::new(0.0, 0.0);
}
