use super::*;
use refdesk_core::OutlineNode;
use refdesk_core::ZoomMode;
use refdesk_core::geom::Size;
use refdesk_core::layout::LayoutParams;

fn node(title: &str, at: Option<(u32, f32)>, children: Vec<OutlineNode>) -> OutlineNode {
    OutlineNode {
        title: title.to_string(),
        target: at.map(|(p, y)| Location::new(p, 0.0, y)),
        uri: None,
        children,
    }
}

/// 1 Intro (p0 y100)
///   1.1 Scope (p0 y400)
///     1.1.1 Terms (p1 y100)
///   1.2 Goals (p1 y500)
/// 2 Design (p2 y100)
///   2.1 Parts (p2 y400)
/// 3 Appendix (p3 y100)
fn sample() -> Outline {
    Outline::from_tree(vec![
        node(
            "1 Intro",
            Some((0, 100.0)),
            vec![
                node(
                    "1.1 Scope",
                    Some((0, 400.0)),
                    vec![node("1.1.1 Terms", Some((1, 100.0)), vec![])],
                ),
                node("1.2 Goals", Some((1, 500.0)), vec![]),
            ],
        ),
        node(
            "2 Design",
            Some((2, 100.0)),
            vec![node("2.1 Parts", Some((2, 400.0)), vec![])],
        ),
        node("3 Appendix", Some((3, 100.0)), vec![]),
    ])
}

fn titles<'a>(outline: &'a Outline, rows: &[Row]) -> Vec<&'a str> {
    rows.iter()
        .map(|r| outline.items[r.idx as usize].title.as_str())
        .collect()
}

fn at(page: u32, y: f32) -> Location {
    Location::new(page, 0.0, y)
}

// --- visible rows -------------------------------------------------------------------

#[test]
fn the_first_state_shows_only_the_top_level() {
    let outline = sample();
    let rows = visible_rows(&outline, &initial_collapsed(&outline));
    assert_eq!(
        titles(&outline, &rows),
        vec!["1 Intro", "2 Design", "3 Appendix"]
    );
    assert_eq!(rows[0].fold, Fold::Closed);
    assert_eq!(rows[2].fold, Fold::Leaf);
}

#[test]
fn opening_one_entry_shows_its_children_but_not_their_children() {
    let outline = sample();
    let mut collapsed = initial_collapsed(&outline);
    collapsed.remove(&0);
    let rows = visible_rows(&outline, &collapsed);
    assert_eq!(
        titles(&outline, &rows),
        vec![
            "1 Intro",
            "1.1 Scope",
            "1.2 Goals",
            "2 Design",
            "3 Appendix"
        ]
    );
    assert_eq!(rows[0].fold, Fold::Open);
    assert_eq!(rows[1].fold, Fold::Closed);
    assert_eq!(rows[1].depth, 1);
}

#[test]
fn three_levels_of_nesting_unfold_one_level_at_a_time() {
    let outline = sample();
    let mut state = TocState::default();
    let before = state.prepare(&outline, 0, at(3, 500.0));
    assert_eq!(before.rows.len(), 3);
    state.toggle(&outline, 0);
    state.toggle(&outline, 1);
    let rows = state.prepare(&outline, 0, at(3, 500.0)).rows;
    assert_eq!(
        titles(&outline, &rows),
        vec![
            "1 Intro",
            "1.1 Scope",
            "1.1.1 Terms",
            "1.2 Goals",
            "2 Design",
            "3 Appendix"
        ]
    );
    assert_eq!(rows[2].depth, 2);
    // Folding the top entry hides everything below it again, however it was left.
    state.toggle(&outline, 0);
    assert_eq!(state.prepare(&outline, 0, at(3, 500.0)).rows.len(), 3);
}

#[test]
fn expand_all_and_collapse_all() {
    let outline = sample();
    let mut state = TocState::default();
    // Far away from every entry with children: the reading position is in the appendix.
    let reading = at(3, 500.0);
    state.prepare(&outline, 0, reading);
    state.expand_all();
    let all = state.prepare(&outline, 0, reading).rows;
    assert_eq!(all.len(), outline.items.len());
    assert!(all.iter().all(|r| r.fold != Fold::Closed));
    state.collapse_all(&outline);
    let top = state.prepare(&outline, 0, reading).rows;
    assert_eq!(top.len(), 3);
}

#[test]
fn entries_without_children_have_no_triangle_and_do_not_fold() {
    let outline = sample();
    let mut state = TocState::default();
    let rows = state.prepare(&outline, 0, at(3, 500.0)).rows;
    assert_eq!(rows[2].fold, Fold::Leaf); // 3 Appendix
    let before = state.collapsed().cloned();
    state.toggle(&outline, 2);
    assert_eq!(state.collapsed().cloned(), before);
    state.expand_all();
    let rows = state.prepare(&outline, 0, at(3, 500.0)).rows;
    for r in rows.iter() {
        assert_eq!(
            r.fold == Fold::Leaf,
            !outline.has_children(r.idx),
            "{}",
            outline.items[r.idx as usize].title
        );
    }
}

// --- current section ----------------------------------------------------------------

#[test]
fn the_path_to_the_current_section_is_opened() {
    let outline = sample();
    let mut state = TocState::default();
    // On page 1 at y 200: after 1.1.1 Terms (page 1 y 100), before 1.2 Goals.
    let p = state.prepare(&outline, 0, at(1, 200.0));
    assert_eq!(p.current, Some(2));
    assert_eq!(p.ancestors, vec![1, 0]);
    assert!(p.current_changed);
    assert_eq!(
        titles(&outline, &p.rows),
        vec![
            "1 Intro",
            "1.1 Scope",
            "1.1.1 Terms",
            "1.2 Goals",
            "2 Design",
            "3 Appendix"
        ]
    );
    assert_eq!(p.current_row, Some(2));
}

#[test]
fn before_the_first_entry_there_is_no_current_section() {
    let outline = Outline::from_tree(vec![node("Chapter", Some((1, 300.0)), vec![])]);
    let mut state = TocState::default();
    let p = state.prepare(&outline, 0, at(0, 700.0));
    assert_eq!(p.current, None);
    assert!(p.ancestors.is_empty());
    assert!(!p.current_changed);
    assert_eq!(p.current_row, None);
    let p = state.prepare(&outline, 0, at(1, 299.0));
    assert_eq!(p.current, None);
    assert_eq!(state.prepare(&outline, 0, at(1, 300.0)).current, Some(0));
}

#[test]
fn an_entry_without_a_target_is_never_the_current_section() {
    let outline = Outline::from_tree(vec![
        node(
            "Part I",
            None,
            vec![node("Chapter 1", Some((0, 100.0)), vec![])],
        ),
        node("Part II", None, vec![]),
        node("Chapter 2", Some((2, 100.0)), vec![]),
    ]);
    let mut state = TocState::default();
    let p = state.prepare(&outline, 0, at(1, 0.0));
    assert_eq!(p.current, Some(1)); // Chapter 1, not Part II
    assert_eq!(p.ancestors, vec![0]); // but its parent has no target and is still an ancestor
    assert_eq!(state.prepare(&outline, 0, at(5, 0.0)).current, Some(3));
}

#[test]
fn the_list_scrolls_only_when_the_current_section_changes() {
    let outline = sample();
    let mut state = TocState::default();
    assert!(state.prepare(&outline, 0, at(2, 150.0)).current_changed);
    // Reading on within the same section: nothing to follow.
    assert!(!state.prepare(&outline, 0, at(2, 300.0)).current_changed);
    assert!(!state.prepare(&outline, 0, at(2, 300.0)).current_changed);
    let p = state.prepare(&outline, 0, at(2, 450.0));
    assert!(p.current_changed);
    assert_eq!(p.current, Some(5));
    // Back to no current section: a change, but nothing to scroll to.
    let none = Outline::from_tree(vec![node("X", Some((5, 0.0)), vec![])]);
    let mut state = TocState::default();
    state.prepare(&none, 0, at(5, 10.0));
    let p = state.prepare(&none, 0, at(0, 10.0));
    assert_eq!(p.current, None);
    assert!(!p.current_changed);
}

#[test]
fn folding_the_current_branch_by_hand_sticks_until_the_section_changes() {
    let outline = sample();
    let mut state = TocState::default();
    state.prepare(&outline, 0, at(1, 200.0)); // opens 1 and 1.1
    state.toggle(&outline, 0); // the reader folds "1 Intro"
    let p = state.prepare(&outline, 0, at(1, 210.0));
    assert_eq!(
        p.rows.len(),
        3,
        "the fold is kept while the section is the same"
    );
    let p = state.prepare(&outline, 0, at(1, 600.0)); // now in 1.2 Goals
    assert!(
        p.rows.iter().any(|r| r.idx == 3),
        "the new section is shown"
    );
}

#[test]
fn a_new_document_generation_starts_over() {
    let outline = sample();
    let mut state = TocState::default();
    state.prepare(&outline, 0, at(3, 500.0));
    state.expand_all();
    assert_eq!(state.prepare(&outline, 0, at(3, 500.0)).rows.len(), 7);
    assert_eq!(state.prepare(&outline, 1, at(3, 500.0)).rows.len(), 3);
}

#[test]
fn the_reading_line_is_a_quarter_of_the_viewport_below_the_top() {
    let sizes = vec![Size::new(600.0, 800.0); 3];
    let layout = PageLayout::new(
        &sizes,
        LayoutParams {
            viewport: Size::new(600.0, 400.0),
            zoom: ZoomMode::Custom(1.0),
            gap: 10.0,
            margin: 0.0,
            fit_page: 0,
        },
    );
    let s = layout.scale();
    // The viewport top is at page 1, y 0. A quarter of 400px down is 100px / scale pt.
    let l = reading_location(at(1, 0.0), Some(&layout), 400.0);
    assert_eq!(l.page, 1);
    assert!((l.y - 100.0 / s).abs() < 0.01, "{l:?}");
    // Without a layout (nothing drawn yet) it is the anchor.
    assert_eq!(reading_location(at(1, 5.0), None, 400.0), at(1, 5.0));
    // A view whose viewport is not known yet is judged at its top.
    let l = reading_location(at(1, 40.0), Some(&layout), 0.0);
    assert!((l.y - 40.0).abs() < 0.01 && l.page == 1);
    // An anchor beyond the last page does not panic.
    assert_eq!(
        reading_location(at(9, 0.0), Some(&layout), 400.0),
        at(9, 0.0)
    );
}

#[test]
fn a_heading_in_the_top_quarter_of_the_viewport_is_already_the_current_section() {
    let sizes = vec![Size::new(600.0, 800.0)];
    let layout = PageLayout::new(
        &sizes,
        LayoutParams {
            viewport: Size::new(600.0, 400.0),
            zoom: ZoomMode::Custom(1.0),
            gap: 10.0,
            margin: 0.0,
            fit_page: 0,
        },
    );
    // The reading line is `quarter` pt below the viewport top.
    let quarter = 100.0 / layout.scale();
    let top = 200.0;
    let outline = Outline::from_tree(vec![
        node("A", Some((0, 50.0)), vec![]),
        node("B", Some((0, top + quarter * 0.5)), vec![]),
        node("C", Some((0, top + quarter * 2.0)), vec![]),
    ]);
    let line = reading_location(at(0, top), Some(&layout), 400.0);
    assert_eq!(
        outline.current(line),
        Some(1),
        "B is below the top but above the line"
    );
    // The anchor itself would still say A.
    assert_eq!(outline.current(at(0, top)), Some(0));
}

#[test]
fn scroll_target_leaves_visible_rows_alone() {
    // 20 px per row, viewport 100 px high showing rows 5..10.
    assert_eq!(scroll_target(5, 20.0, 100.0, 100.0), None);
    assert_eq!(scroll_target(9, 20.0, 100.0, 100.0), None);
    // Above: moves up; below: moves down; both put the row a third from the top.
    let up = scroll_target(2, 20.0, 100.0, 100.0).expect("scrolls");
    let down = scroll_target(30, 20.0, 100.0, 100.0).expect("scrolls");
    assert!((up - (40.0 - 100.0 / 3.0)).abs() < 0.01);
    assert!((down - (600.0 - 100.0 / 3.0)).abs() < 0.01);
    // A row partly hidden counts as hidden.
    assert!(scroll_target(10, 20.0, 110.0, 100.0).is_some());
    // The top row never asks for a negative offset; an unknown viewport scrolls to the row.
    assert_eq!(scroll_target(0, 20.0, 300.0, 100.0), Some(0.0));
    assert_eq!(scroll_target(4, 20.0, 0.0, 0.0), Some(80.0));
}

// --- filter -------------------------------------------------------------------------

#[test]
fn the_filter_shows_matches_and_their_ancestors_only() {
    let outline = sample();
    let rows = filtered_rows(&outline, "terms");
    assert_eq!(
        titles(&outline, &rows),
        vec!["1 Intro", "1.1 Scope", "1.1.1 Terms"]
    );
    // Ancestors are open; the match is a leaf of the shown tree.
    assert_eq!(rows[0].fold, Fold::Open);
    assert_eq!(rows[2].fold, Fold::Leaf);
    // Only the matching row carries highlight ranges.
    assert!(rows[0].matches.is_empty() && rows[1].matches.is_empty());
    assert_eq!(rows[2].matches, vec![6..11]);
    // Several matches in different branches.
    let rows = filtered_rows(&outline, "s");
    assert_eq!(
        titles(&outline, &rows),
        vec![
            "1 Intro",
            "1.1 Scope",
            "1.1.1 Terms",
            "1.2 Goals",
            "2 Design",
            "2.1 Parts",
        ]
    );
}

#[test]
fn the_filter_ignores_case_and_surrounding_blanks() {
    let outline = sample();
    let a = filtered_rows(&outline, "SCOPE");
    let b = filtered_rows(&outline, "  scope ");
    assert_eq!(a, b);
    assert_eq!(titles(&outline, &a), vec!["1 Intro", "1.1 Scope"]);
    let outline = Outline::from_tree(vec![node("Ünïcode ÄÖ", None, vec![])]);
    let rows = filtered_rows(&outline, "äö");
    assert_eq!(rows.len(), 1);
    let range = rows[0].matches[0].clone();
    assert_eq!(&outline.items[0].title[range], "ÄÖ");
}

#[test]
fn a_filter_without_matches_shows_nothing() {
    let outline = sample();
    assert!(filtered_rows(&outline, "zzz").is_empty());
    let mut state = TocState {
        filter: "zzz".into(),
        ..TocState::default()
    };
    let p = state.prepare(&outline, 0, at(0, 0.0));
    assert!(p.filtering && p.rows.is_empty());
}

#[test]
fn match_ranges_are_byte_ranges_without_overlap() {
    let needle: Vec<char> = "aa".chars().collect();
    assert_eq!(match_ranges("aaaaa", &needle), vec![0..2, 2..4]);
    let needle: Vec<char> = "é".chars().collect();
    assert_eq!(match_ranges("café É", &needle), vec![3..5, 6..8]);
    assert!(match_ranges("abc", &[]).is_empty());
    assert!(match_ranges("", &['a']).is_empty());
}

#[test]
fn clearing_the_filter_restores_the_folding_from_before() {
    let outline = sample();
    let mut state = TocState::default();
    let reading = at(3, 500.0);
    state.prepare(&outline, 0, reading);
    state.toggle(&outline, 2 - 2); // open "1 Intro"
    let before = state.prepare(&outline, 0, reading).rows;
    let folding = state.collapsed().cloned();

    state.filter = "terms".into();
    let filtered = state.prepare(&outline, 0, reading);
    assert!(filtered.filtering);
    assert_eq!(filtered.rows.len(), 3);
    assert_eq!(
        state.collapsed().cloned(),
        folding,
        "the filter leaves the folding alone"
    );

    state.filter.clear();
    let after = state.prepare(&outline, 0, reading).rows;
    assert_eq!(after, before);
    assert_eq!(state.collapsed().cloned(), folding);
}

#[test]
fn a_section_that_changed_during_filtering_is_revealed_afterwards() {
    let outline = sample();
    let mut state = TocState::default();
    state.prepare(&outline, 0, at(3, 500.0));
    state.filter = "x".into();
    let p = state.prepare(&outline, 0, at(1, 200.0));
    assert!(!p.current_changed, "no scrolling while filtering");
    state.filter.clear();
    let p = state.prepare(&outline, 0, at(1, 200.0));
    assert!(p.current_changed);
    assert!(p.rows.iter().any(|r| r.idx == 2), "1.1.1 is shown now");
}

// --- saving the folding -------------------------------------------------------------

#[test]
fn the_folding_survives_a_round_trip() {
    let outline = sample();
    let mut state = TocState::default();
    state.prepare(&outline, 0, at(3, 500.0));
    state.toggle(&outline, 0); // open "1 Intro"; "1.1 Scope" and "2 Design" stay folded
    let saved = state.collapsed_paths(&outline);
    assert_eq!(
        saved,
        vec![
            vec![
                "1 Intro\0".trim_end_matches('\0').to_string(),
                "1.1 Scope".into()
            ],
            vec!["2 Design".to_string()],
        ]
    );

    let mut restored = TocState::default();
    restored.set_collapsed_paths(saved);
    let rows = restored.prepare(&outline, 0, at(3, 500.0)).rows;
    assert_eq!(
        rows,
        state.prepare(&outline, 0, at(3, 500.0)).rows,
        "same rows after restoring"
    );
    assert_eq!(restored.collapsed(), state.collapsed());
}

#[test]
fn a_fully_open_folding_round_trips_as_an_empty_list() {
    let outline = sample();
    assert!(export_collapsed(&outline, &BTreeSet::new()).is_empty());
    let mut state = TocState::default();
    state.set_collapsed_paths(Vec::new());
    state.prepare(&outline, 0, at(3, 500.0));
    assert_eq!(state.prepare(&outline, 0, at(3, 500.0)).rows.len(), 7);
}

#[test]
fn siblings_with_the_same_title_keep_their_own_folding() {
    let outline = Outline::from_tree(vec![
        node("Notes", Some((0, 0.0)), vec![node("a", None, vec![])]),
        node("Notes", Some((1, 0.0)), vec![node("b", None, vec![])]),
        node("Notes", Some((2, 0.0)), vec![node("c", None, vec![])]),
    ]);
    // The three "Notes" are items 0, 2 and 4.
    for folded in [
        vec![0u32],
        vec![2],
        vec![4],
        vec![0, 4],
        vec![2, 4],
        vec![0, 2, 4],
        vec![],
    ] {
        let set: BTreeSet<u32> = folded.iter().copied().collect();
        let paths = export_collapsed(&outline, &set);
        assert_eq!(paths.len(), set.len(), "{folded:?}");
        assert_eq!(import_collapsed(&outline, &paths), set, "{folded:?}");
    }
}

#[test]
fn paths_of_a_changed_document_are_ignored_and_the_rest_applies() {
    let outline = sample();
    let saved = vec![
        vec!["1 Intro".to_string(), "1.1 Scope".to_string()],
        vec!["Removed chapter".to_string()],
        vec!["1 Intro".to_string(), "Moved".to_string()],
        vec!["3 Appendix".to_string()], // exists, but has no children
        vec![],
    ];
    let set = import_collapsed(&outline, &saved);
    assert_eq!(set, BTreeSet::from([1]));
    let mut state = TocState::default();
    state.set_collapsed_paths(saved);
    let p = state.prepare(&outline, 0, at(3, 500.0));
    // Everything is open except 1.1 Scope.
    assert_eq!(p.rows.len(), 6);
    assert!(p.rows.iter().any(|r| r.idx == 1 && r.fold == Fold::Closed));
}

#[test]
fn collapsed_paths_before_the_outline_is_seen_return_what_was_set() {
    let outline = sample();
    let mut state = TocState::default();
    let saved = vec![vec!["2 Design".to_string()]];
    state.set_collapsed_paths(saved.clone());
    assert_eq!(state.collapsed_paths(&outline), saved);
}

// --- speed --------------------------------------------------------------------------

fn big_outline() -> Outline {
    // 25 parts x 20 chapters x 10 sections = 5525 entries.
    let parts = (0..25)
        .map(|p| {
            let chapters = (0..20)
                .map(|c| {
                    let sections = (0..10)
                        .map(|s| {
                            node(
                                &format!("Section {p}.{c}.{s} Handling"),
                                Some((p, c as f32 * 30.0 + s as f32)),
                                vec![],
                            )
                        })
                        .collect();
                    node(
                        &format!("Chapter {p}.{c}"),
                        Some((p, c as f32 * 30.0)),
                        sections,
                    )
                })
                .collect();
            node(&format!("Part {p}"), Some((p, 0.0)), chapters)
        })
        .collect();
    Outline::from_tree(parts)
}

#[test]
fn five_thousand_entries_are_cheap_to_lay_out_and_filter() {
    use std::time::Instant;
    let outline = big_outline();
    assert!(outline.items.len() >= 5000);
    let collapsed = initial_collapsed(&outline);

    let started = Instant::now();
    let mut rows = Vec::new();
    for _ in 0..20 {
        rows = visible_rows(&outline, &collapsed);
    }
    let per_rows = started.elapsed() / 20;
    assert_eq!(rows.len(), 25);

    let started = Instant::now();
    let mut matched = Vec::new();
    for _ in 0..20 {
        matched = filtered_rows(&outline, "7.1.2 handling");
    }
    let per_filter = started.elapsed() / 20;
    assert!(!matched.is_empty());

    let mut state = TocState::default();
    let started = Instant::now();
    let p = state.prepare(&outline, 0, at(12, 100.0));
    let per_prepare = started.elapsed();
    assert!(p.current.is_some());

    // A frame in which only the filter text stayed the same does not search again.
    state.filter = "7.1.2 handling".into();
    state.prepare(&outline, 0, at(12, 100.0));
    let started = Instant::now();
    let again = state.prepare(&outline, 0, at(12, 100.0));
    let per_cached = started.elapsed();
    assert!(!again.rows.is_empty());

    eprintln!(
        "WP-31 timing for {} entries: visible_rows {per_rows:?}, filtered_rows {per_filter:?}, \
             first prepare {per_prepare:?}, \
             prepare with a cached filter {per_cached:?}",
        outline.items.len()
    );
    // Generous: the point is that nothing is quadratic or per-entry expensive.
    let limit = std::time::Duration::from_millis(100);
    assert!(per_rows < limit && per_filter < limit && per_prepare < limit && per_cached < limit);
}

// --- drawing, without a window ------------------------------------------------------

use crate::action::{OpenTarget, dispatch};
use crate::state::AppState;
use crate::views::test_support::watch_repaints;
use crate::windows::show_window;
use refdesk_core::testutil::PdfBuilder;

fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> Vec<Action> {
    frame_with(ctx, state, events, egui::Modifiers::NONE)
}

fn frame_with(
    ctx: &egui::Context,
    state: &mut AppState,
    events: Vec<egui::Event>,
    modifiers: egui::Modifiers,
) -> Vec<Action> {
    let mut queue = Vec::new();
    let mut all = vec![egui::Event::ModifiersChanged(modifiers)];
    all.extend(events);
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 700.0))),
        events: all,
        ..Default::default()
    };
    ctx.run_ui(input, |ui| show_window(ui, state, 0, &mut queue))
        .drop_without_applying_deltas();
    queue
}

fn open_ready(
    ctx: &egui::Context,
    state: &mut AppState,
    pdf: &refdesk_core::testutil::TempPdf,
) -> TabId {
    let repaints = watch_repaints(ctx);
    dispatch(
        state,
        Action::OpenFiles(vec![OpenTarget::parse(
            pdf.path().to_str().expect("utf-8 temp path"),
        )]),
        ctx,
    );
    let tab = state.focus.expect("focused");
    let doc = state
        .docs
        .get(state.tabs.pdf(tab).expect("pdf").doc)
        .expect("doc")
        .clone();
    repaints.wait_until("the document info", || doc.info().is_some());
    tab
}

#[test]
fn the_panel_draws_for_a_document_with_an_outline() {
    let pdf = PdfBuilder::new()
        .page(595.0, 842.0, |p| {
            p.text(72.0, 100.0, 18.0, "1 Introduction");
        })
        .page(595.0, 842.0, |p| {
            p.text(72.0, 100.0, 18.0, "2 Design");
        })
        .outline("1 Introduction", 1, 100.0, |o| {
            o.child("1.1 Scope", 1, 300.0);
        })
        .outline_leaf("2 Design", 2, 100.0)
        .write_temp("wp31-panel");
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let tab = open_ready(&ctx, &mut state, &pdf);
    dispatch(&mut state, Action::ToggleToc, &ctx);
    assert!(state.main_window().toc_open);
    for _ in 0..4 {
        let queue = frame(&ctx, &mut state, Vec::new());
        assert!(queue.is_empty(), "nothing was clicked: {queue:?}");
    }
    // The view was laid out beside the panel, and the panel shows the top-level entries.
    let toc = &state.tabs.pdf(tab).expect("pdf").toc;
    assert_eq!(toc.collapsed().map(|c| c.len()), Some(1));
    assert!(state.main_window().toc_width >= TOC_WIDTH_RANGE.0);
    // Closing the panel draws without it.
    dispatch(&mut state, Action::ToggleToc, &ctx);
    frame(&ctx, &mut state, Vec::new());
    assert!(!state.main_window().toc_open);
}

#[test]
fn the_panel_draws_for_the_start_page() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(&mut state, Action::ToggleToc, &ctx);
    for _ in 0..3 {
        assert!(frame(&ctx, &mut state, Vec::new()).is_empty());
    }
}

#[test]
fn the_panel_draws_for_a_document_without_an_outline() {
    let pdf = PdfBuilder::new()
        .page(595.0, 842.0, |p| {
            p.text(72.0, 100.0, 18.0, "No outline here");
        })
        .write_temp("wp31-no-outline");
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    // The document is opened before any frame: see `watch_repaints` in `open_ready`.
    let tab = open_ready(&ctx, &mut state, &pdf);
    dispatch(&mut state, Action::ToggleToc, &ctx);
    for _ in 0..3 {
        assert!(frame(&ctx, &mut state, Vec::new()).is_empty());
    }
    let toc = &state.tabs.pdf(tab).expect("pdf").toc;
    assert!(
        toc.collapsed().is_none(),
        "no outline: nothing was prepared"
    );
}

#[test]
fn the_panel_draws_while_the_document_is_still_opening_or_missing() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(&mut state, Action::ToggleToc, &ctx);
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(test_path!("/missing-toc.pdf"))]),
        &ctx,
    );
    for _ in 0..3 {
        assert!(frame(&ctx, &mut state, Vec::new()).is_empty());
    }
}

#[test]
fn clicking_a_title_in_the_panel_navigates_here_and_the_triangle_only_folds() {
    let pdf = PdfBuilder::new()
        .page(595.0, 842.0, |p| {
            p.text(72.0, 100.0, 18.0, "1 Introduction");
        })
        .page(595.0, 842.0, |p| {
            p.text(72.0, 100.0, 18.0, "2 Design");
        })
        .outline("1 Introduction", 1, 100.0, |o| {
            o.child("1.1 Scope", 1, 300.0);
        })
        .outline_leaf("2 Design", 2, 120.0)
        .write_temp("wp31-click");
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let tab = open_ready(&ctx, &mut state, &pdf);
    dispatch(&mut state, Action::ToggleToc, &ctx);
    for _ in 0..3 {
        frame(&ctx, &mut state, Vec::new());
    }
    // Rows start below the heading, the separator and the filter box; find the row by
    // probing the panel from the top: the second row is "2 Design".
    let click_at = |ctx: &egui::Context,
                    state: &mut AppState,
                    pos: Pos2,
                    modifiers: egui::Modifiers,
                    button: egui::PointerButton| {
        let ev = |pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        };
        let mut queue = Vec::new();
        queue.extend(frame_with(
            ctx,
            state,
            vec![egui::Event::PointerMoved(pos)],
            modifiers,
        ));
        queue.extend(frame_with(ctx, state, vec![ev(true)], modifiers));
        queue.extend(frame_with(ctx, state, vec![ev(false)], modifiers));
        queue
    };
    let mut found = None;
    for y in (40..200).step_by(4) {
        let pos = Pos2::new(100.0, y as f32);
        let queue = click_at(
            &ctx,
            &mut state,
            pos,
            egui::Modifiers::NONE,
            egui::PointerButton::Primary,
        );
        if let Some(Action::Navigate { to, how, .. }) = queue
            .into_iter()
            .find(|a| matches!(a, Action::Navigate { .. }))
            && to.page == 1
        {
            found = Some((to, how));
            break;
        }
    }
    let (to, how) = found.expect("a click on a title queued a Navigate to page 2");
    assert_eq!((to.page, to.y), (1, 120.0));
    assert_eq!(how, OpenHow::Here);

    // Ctrl+click opens a new tab.
    let mut queue = Vec::new();
    for y in (40..200).step_by(4) {
        let pos = Pos2::new(100.0, y as f32);
        queue = click_at(
            &ctx,
            &mut state,
            pos,
            egui::Modifiers::CTRL,
            egui::PointerButton::Primary,
        );
        if queue
            .iter()
            .any(|a| matches!(a, Action::Navigate { to, .. } if to.page == 1))
        {
            break;
        }
    }
    assert!(
        queue.iter().any(
            |a| matches!(a, Action::Navigate { tab: t, how: OpenHow::NewTab, .. } if *t == tab)
        ),
        "{queue:?}"
    );
    // Middle click too.
    let mut queue = Vec::new();
    for y in (40..200).step_by(4) {
        let pos = Pos2::new(100.0, y as f32);
        queue = click_at(
            &ctx,
            &mut state,
            pos,
            egui::Modifiers::NONE,
            egui::PointerButton::Middle,
        );
        if queue
            .iter()
            .any(|a| matches!(a, Action::Navigate { to, .. } if to.page == 1))
        {
            break;
        }
    }
    assert!(
        queue.iter().any(|a| matches!(
            a,
            Action::Navigate {
                how: OpenHow::NewTab,
                ..
            }
        )),
        "{queue:?}"
    );
}

#[test]
fn escape_in_the_filter_box_clears_it() {
    let pdf = PdfBuilder::new()
        .page(595.0, 842.0, |p| {
            p.text(72.0, 100.0, 18.0, "1 Introduction");
        })
        .outline_leaf("1 Introduction", 1, 100.0)
        .outline_leaf("2 Design", 1, 200.0)
        .write_temp("wp31-esc");
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let tab = open_ready(&ctx, &mut state, &pdf);
    dispatch(&mut state, Action::ToggleToc, &ctx);
    for _ in 0..3 {
        frame(&ctx, &mut state, Vec::new());
    }
    // Find the filter box by clicking down the top of the panel (below the row that switches
    // the sidebar's view) until typing reaches it.
    let mut typed = false;
    let below_switch = crate::panels::sidebar::SWITCH_H as i32;
    for y in (below_switch + 4..below_switch + 90).step_by(3) {
        let pos = Pos2::new(100.0, y as f32);
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(pos)]);
        frame(&ctx, &mut state, vec![click(true)]);
        frame(&ctx, &mut state, vec![click(false)]);
        frame(&ctx, &mut state, vec![egui::Event::Text("des".into())]);
        if !state.tabs.pdf(tab).expect("pdf").toc.filter.is_empty() {
            typed = true;
            break;
        }
    }
    assert!(typed, "the filter box takes typed text");
    assert_eq!(state.tabs.pdf(tab).expect("pdf").toc.filter, "des");
    let esc = |pressed| egui::Event::Key {
        key: Key::Escape,
        physical_key: Some(Key::Escape),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&ctx, &mut state, vec![esc(true)]);
    frame(&ctx, &mut state, vec![esc(false)]);
    assert_eq!(state.tabs.pdf(tab).expect("pdf").toc.filter, "");
}

#[test]
fn titles_are_laid_out_on_one_line_with_the_matches_marked() {
    let ctx = egui::Context::default();
    let font = egui::FontId::proportional(14.0);
    let job = title_job(
        "A very long title that cannot possibly fit into forty pixels",
        &std::iter::once(2..6).collect::<Vec<_>>(),
        font,
        egui::Color32::WHITE,
        egui::Color32::YELLOW,
        40.0,
    );
    assert_eq!(job.sections.len(), 3);
    assert_eq!(
        job.text,
        "A very long title that cannot possibly fit into forty pixels"
    );
    let mut elided = false;
    ctx.run_ui(egui::RawInput::default(), |ui| {
        elided = ui.painter().layout_job(job.clone()).elided;
    })
    .drop_without_applying_deltas();
    assert!(elided, "a long title is shortened");
}
