use super::*;
use refdesk_core::OutlineNode;
use std::time::Instant;

fn loc(page: u32, y: f32) -> Location {
    Location::new(page, 0.0, y)
}

fn change(kind: ChangeKind, left: Location, right: Location, text: &str) -> Change {
    let (left_text, right_text) = match kind {
        ChangeKind::Added => (String::new(), text.to_owned()),
        ChangeKind::Removed => (text.to_owned(), String::new()),
        ChangeKind::Modified => (format!("old {text}"), text.to_owned()),
    };
    Change {
        kind,
        left: None,
        right: None,
        left_text,
        right_text,
        anchor: (left, right),
    }
}

/// "1 Intro" at page 0 y 100, "1.1 Scope" below it at page 1 y 50, "2 Design" at page 3.
fn outline() -> Outline {
    let node = |title: &str, page: u32, y: f32, children: Vec<OutlineNode>| OutlineNode {
        title: title.to_owned(),
        target: Some(loc(page, y)),
        uri: None,
        children,
    };
    Outline::from_tree(vec![
        node(
            "1 Intro",
            0,
            100.0,
            vec![node("1.1 Scope", 1, 50.0, vec![])],
        ),
        node("2 Design", 3, 0.0, vec![]),
    ])
}

/// A different outline for the older document: "2 Design" starts a page later.
fn old_outline() -> Outline {
    let node = |title: &str, page: u32, y: f32| OutlineNode {
        title: title.to_owned(),
        target: Some(loc(page, y)),
        uri: None,
        children: vec![],
    };
    Outline::from_tree(vec![node("1 Intro", 0, 100.0), node("2 Design", 4, 0.0)])
}

fn sample() -> Vec<Change> {
    vec![
        // Before the first section.
        change(
            ChangeKind::Added,
            loc(0, 10.0),
            loc(0, 10.0),
            "preface added",
        ),
        // In 1 Intro.
        change(
            ChangeKind::Modified,
            loc(0, 300.0),
            loc(0, 320.0),
            "intro changed",
        ),
        // In 1 › 1.1 Scope.
        change(
            ChangeKind::Added,
            loc(1, 200.0),
            loc(1, 220.0),
            "scope added",
        ),
        change(
            ChangeKind::Removed,
            loc(1, 400.0),
            loc(1, 420.0),
            "scope removed",
        ),
        // Left page 3 is still in 1.1 of the old outline; right page 3 is "2 Design".
        change(
            ChangeKind::Removed,
            loc(3, 100.0),
            loc(3, 100.0),
            "old design text",
        ),
        change(
            ChangeKind::Added,
            loc(3, 100.0),
            loc(3, 100.0),
            "new design text",
        ),
    ]
}

fn labels(grouping: &Grouping) -> Vec<String> {
    grouping
        .groups
        .iter()
        .map(|g| group_label(&g.key))
        .collect()
}

// --------------------------------------------------------------------------------------------
// Grouping
// --------------------------------------------------------------------------------------------

#[test]
fn changes_are_grouped_by_section_in_document_order() {
    let changes = sample();
    let grouping = group_changes(&changes, &old_outline(), &outline());
    let keys: Vec<&GroupKey> = grouping.groups.iter().map(|g| &g.key).collect();
    let path = |p: &[&str]| GroupKey::Section(p.iter().map(|s| (*s).to_owned()).collect());
    assert_eq!(
        keys,
        vec![
            &GroupKey::Start,
            &path(&["1 Intro"]),
            &path(&["1 Intro", "1.1 Scope"]),
            // The removal is judged by the old outline (page 3 is still in 1 Intro there)...
            &path(&["1 Intro"]),
            // ...the addition by the new one.
            &path(&["2 Design"]),
        ]
    );
    // Document order is kept and every change is in exactly one group.
    let flat: Vec<u32> = grouping
        .groups
        .iter()
        .flat_map(|g| g.changes.iter().copied())
        .collect();
    assert_eq!(flat, (0..changes.len() as u32).collect::<Vec<_>>());
    for (i, _) in changes.iter().enumerate() {
        let g = grouping.group_of(i as u32).expect("group");
        assert!(grouping.groups[g as usize].changes.contains(&(i as u32)));
    }
    assert_eq!(grouping.group_of(99), None);
}

#[test]
fn additions_and_modifications_use_the_newer_outline_and_removals_the_older() {
    // The same place (page 3, y 100): "2 Design" in the new outline, "1 Intro" in the old.
    let (new, old) = (outline(), old_outline());
    let at = loc(3, 100.0);
    let key = |kind| group_key(&change(kind, at, at, "x"), &old, &new);
    let design = GroupKey::Section(vec!["2 Design".to_owned()]);
    let intro = GroupKey::Section(vec!["1 Intro".to_owned()]);
    assert_eq!(key(ChangeKind::Added), design);
    assert_eq!(key(ChangeKind::Modified), design);
    assert_eq!(key(ChangeKind::Removed), intro);
    // A modification on different pages is judged at its right place.
    let m = change(ChangeKind::Modified, loc(0, 10.0), loc(3, 100.0), "x");
    assert_eq!(group_key(&m, &old, &new), design);
}

#[test]
fn a_document_without_contents_is_grouped_by_page() {
    let none = Outline::new();
    let changes = vec![
        change(ChangeKind::Added, loc(0, 10.0), loc(0, 10.0), "a"),
        change(ChangeKind::Added, loc(0, 20.0), loc(0, 30.0), "b"),
        change(ChangeKind::Removed, loc(2, 10.0), loc(3, 10.0), "c"),
        change(ChangeKind::Modified, loc(5, 10.0), loc(6, 10.0), "d"),
    ];
    let grouping = group_changes(&changes, &none, &none);
    let keys: Vec<GroupKey> = grouping.groups.iter().map(|g| g.key.clone()).collect();
    // Added and modified: the right page; removed: the left page.
    assert_eq!(
        keys,
        vec![GroupKey::Page(0), GroupKey::Page(2), GroupKey::Page(6)]
    );
    assert_eq!(grouping.groups[0].changes, vec![0, 1]);
    assert_eq!(labels(&grouping)[0], page_label(0));
    // Only one side with contents: the other side's changes go by page.
    let g = group_changes(&changes, &none, &outline());
    assert_eq!(
        g.groups[1].key,
        GroupKey::Page(2),
        "the removal: old document has no contents"
    );
    assert!(matches!(
        g.groups[0].key,
        GroupKey::Start | GroupKey::Section(_)
    ));
}

#[test]
fn a_change_before_the_first_section_is_in_the_start_group() {
    let changes = vec![change(ChangeKind::Added, loc(0, 5.0), loc(0, 5.0), "a")];
    let g = group_changes(&changes, &outline(), &outline());
    assert_eq!(g.groups.len(), 1);
    assert_eq!(g.groups[0].key, GroupKey::Start);
    assert_eq!(group_label(&GroupKey::Start), tr("changes.start"));
}

#[test]
fn a_section_label_is_its_last_two_titles() {
    let p = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        section_label(&p(&["7 A", "7.3 State", "7.3.2 Transitions"])),
        "7.3 State › 7.3.2 Transitions"
    );
    assert_eq!(section_label(&p(&["7 A", "7.3 State"])), "7 A › 7.3 State");
    assert_eq!(section_label(&p(&["7 A"])), "7 A");
    assert_eq!(section_label(&[]), "");
}

// --------------------------------------------------------------------------------------------
// Rows
// --------------------------------------------------------------------------------------------

fn rows_of(changes: &[Change], filter: KindFilter, folded: &[u32]) -> (Grouping, Vec<Row>) {
    let grouping = group_changes(changes, &old_outline(), &outline());
    let folded: BTreeSet<u32> = folded.iter().copied().collect();
    let rows = visible_rows(&grouping, changes, filter, &folded);
    (grouping, rows)
}

#[test]
fn rows_are_headers_followed_by_their_changes() {
    let changes = sample();
    let (_, rows) = rows_of(&changes, KindFilter::default(), &[]);
    assert_eq!(rows.len(), 5 + 6);
    assert_eq!(
        rows[0],
        Row::Header {
            group: 0,
            shown: 1,
            folded: false
        }
    );
    assert_eq!(
        rows[1],
        Row::Change {
            group: 0,
            change: 0
        }
    );
    assert_eq!(row_of_change(&rows, 3), Some(7));
    assert_eq!(row_of_change(&rows, 42), None);
}

#[test]
fn folding_a_group_removes_its_change_rows() {
    let changes = sample();
    let (_, rows) = rows_of(&changes, KindFilter::default(), &[3]);
    // Group 3 (1 Intro again, by the old outline) holds the removals 3 and 4.
    assert_eq!(row_of_change(&rows, 3), None);
    assert_eq!(row_of_change(&rows, 4), None);
    assert!(row_of_change(&rows, 1).is_some() && row_of_change(&rows, 5).is_some());
    assert!(rows.contains(&Row::Header {
        group: 3,
        shown: 2,
        folded: true
    }));
    assert_eq!(rows.len(), 11 - 2);
}

#[test]
fn switching_a_kind_off_removes_it_and_empty_groups() {
    let changes = sample();
    let filter = KindFilter {
        added: false,
        ..KindFilter::default()
    };
    let (grouping, rows) = rows_of(&changes, filter, &[]);
    for change in [0u32, 2, 5] {
        assert_eq!(row_of_change(&rows, change), None, "added change {change}");
    }
    // Groups 0 (the start), 2 (1.1 Scope) and 4 (2 Design) only held additions: gone with
    // their header.
    let header_groups: Vec<u32> = rows
        .iter()
        .filter_map(|r| match r {
            Row::Header { group, .. } => Some(*group),
            _ => None,
        })
        .collect();
    assert_eq!(header_groups, vec![1, 3]);
    // The count of a header is what is shown of it.
    assert!(rows.contains(&Row::Header {
        group: 3,
        shown: 2,
        folded: false
    }));
    assert_eq!(grouping.groups[3].changes.len(), 2);

    let none = KindFilter {
        added: false,
        removed: false,
        modified: false,
    };
    assert!(rows_of(&changes, none, &[]).1.is_empty());
}

#[test]
fn the_summary_counts_ignore_the_filter() {
    let result = DiffResult {
        changes: sample(),
        added: 3,
        removed: 2,
        modified: 1,
        ..DiffResult::default()
    };
    let before = counts_text(&result);
    let mut state = ChangesState::default();
    state.toggle_kind(ChangeKind::Added);
    state.toggle_kind(ChangeKind::Modified);
    assert!(!state.filter().added && !state.filter().modified && state.filter().removed);
    assert_eq!(counts_text(&result), before);
    assert!(before.contains('3') && before.contains('2') && before.contains('1'));
}

#[test]
fn percentages_have_at_most_one_decimal() {
    assert_eq!(percent_text(0.06), "6%");
    assert_eq!(percent_text(0.065), "6.5%");
    assert_eq!(percent_text(0.005), "0.5%");
    assert_eq!(percent_text(0.4), "40%");
    assert_eq!(percent_text(0.125), "12.5%");
    assert_eq!(percent_text(0.0), "0%");
}

#[test]
fn the_summary_names_only_the_margins_that_are_set() {
    assert_eq!(margins_summary(&Margins::default()), None);
    let margins = Margins {
        top: 0.06,
        bottom: 0.05,
        ..Margins::default()
    };
    let list = format!(
        "{} 6%, {} 5%",
        tr("diff.margin_top"),
        tr("diff.margin_bottom")
    );
    assert_eq!(
        margins_summary(&margins),
        Some(tr("diff.margin_summary").replace("{}", &list))
    );
    // Every side, in the order top, bottom, left, right.
    let all = Margins {
        top: 0.01,
        bottom: 0.02,
        left: 0.035,
        right: 0.4,
    };
    let text = margins_summary(&all).expect("summary");
    let at = |key: &str| text.find(tr(key)).expect(key);
    assert!(at("diff.margin_top") < at("diff.margin_bottom"));
    assert!(at("diff.margin_bottom") < at("diff.margin_left"));
    assert!(at("diff.margin_left") < at("diff.margin_right"));
    assert!(text.contains("3.5%") && text.contains("40%"), "{text}");
    // Both languages have the line, and it takes the list.
    for lang in [crate::i18n::Lang::Ko, crate::i18n::Lang::En] {
        let line = crate::i18n::lookup(lang, "diff.margin_summary").expect("text");
        assert!(line.contains("{}"));
    }
}

#[test]
fn symbols_differ_and_texts_of_a_row() {
    let symbols: Vec<&str> = KINDS.iter().map(|k| kind_symbol(*k)).collect();
    assert_eq!(symbols, vec!["＋", "－", "～"]);
    for dark in [false, true] {
        let colors: Vec<[u8; 3]> = KINDS.iter().map(|k| kind_color(*k, dark)).collect();
        assert!(colors[0] != colors[1] && colors[1] != colors[2] && colors[0] != colors[2]);
    }

    let added = change(
        ChangeKind::Added,
        loc(11, 0.0),
        loc(11, 0.0),
        "new text here",
    );
    assert_eq!(change_snippet(&added), "new text here");
    let removed = change(ChangeKind::Removed, loc(11, 0.0), loc(11, 0.0), "gone text");
    assert_eq!(change_snippet(&removed), "gone text");
    let modified = change(ChangeKind::Modified, loc(11, 0.0), loc(12, 0.0), "after");
    assert_eq!(change_snippet(&modified), "after", "the newer text");

    // Same page / different pages.
    assert_eq!(change_pages(&added), page_label(11));
    assert!(page_label(11).contains("12"));
    let both = change_pages(&modified);
    assert!(both.contains("12") && both.contains("13"), "{both}");
    assert_ne!(both, page_label(11));

    // Tooltip: both sides, and none for the side without text.
    let tip = change_tooltip(&modified);
    assert!(tip.contains("old after") && tip.contains("after"));
    assert_eq!(tip.lines().count(), 2);
    assert_eq!(change_tooltip(&added).lines().count(), 1);
    let long = change(
        ChangeKind::Modified,
        loc(0, 0.0),
        loc(0, 0.0),
        &"x".repeat(500),
    );
    for line in change_tooltip(&long).lines() {
        let body = line.split_once(": ").map_or(line, |(_, b)| b);
        assert!(
            body.chars().count() <= TOOLTIP_CHARS,
            "{}",
            body.chars().count()
        );
    }
}

#[test]
fn a_long_text_is_cut_to_one_line() {
    assert_eq!(first_line("one line", 20), "one line");
    assert_eq!(first_line("  first\nsecond line", 20), "first");
    assert_eq!(first_line("\n\n  after blanks \n x", 20), "after blanks");
    assert_eq!(first_line("a   b\tc", 20), "a b c");
    assert_eq!(first_line("", 20), "");
    let cut = first_line(&"word ".repeat(100), 30);
    assert_eq!(cut.chars().count(), 30);
    assert!(cut.ends_with('…'));
    // Characters, not bytes.
    let korean = first_line(&"가".repeat(50), 10);
    assert_eq!(korean.chars().count(), 10);
    assert_eq!(clip("abc", 3), "abc");
    assert_eq!(clip("abcd", 3), "ab…");
}

// --------------------------------------------------------------------------------------------
// State
// --------------------------------------------------------------------------------------------

fn prepared_state(changes: Vec<Change>) -> (ChangesState, Arc<DiffResult>) {
    let result = Arc::new(DiffResult {
        changes,
        ..DiffResult::default()
    });
    let mut state = ChangesState::default();
    state.prepare(&result, &old_outline(), &outline());
    (state, result)
}

#[test]
fn the_grouping_is_made_again_only_for_a_different_result() {
    let (mut state, result) = prepared_state(sample());
    assert!(state.open, "the panel starts open");
    state.toggle_fold(1);
    let rows = state.rows();
    // The same result again: nothing is recomputed and the fold stays.
    state.prepare(&result, &old_outline(), &outline());
    assert!(state.is_folded(1));
    assert!(
        Arc::ptr_eq(&rows, &state.rows()),
        "the rows are kept between frames"
    );
    // A different result starts over.
    let other = Arc::new(DiffResult {
        changes: sample()[..2].to_vec(),
        ..DiffResult::default()
    });
    state.prepare(&other, &old_outline(), &outline());
    assert!(!state.is_folded(1));
    assert_eq!(state.grouping().map(|g| g.groups.len()), Some(2));
    assert!(!Arc::ptr_eq(&rows, &state.rows()));
}

#[test]
fn the_current_change_unfolds_its_group_and_becomes_the_scroll_target() {
    let (mut state, _) = prepared_state(sample());
    state.note_current(None);
    assert_eq!(state.pending_scroll(), None);
    // Change 3 is in group 3; fold it.
    let group = state.grouping().and_then(|g| g.group_of(3)).expect("group");
    state.toggle_fold(group);
    assert_eq!(row_of_change(&state.rows(), 3), None);

    state.note_current(Some(3));
    assert!(!state.is_folded(group), "unfolded");
    let rows = state.rows();
    let row = row_of_change(&rows, 3).expect("visible now");
    assert_eq!(state.pending_scroll(), Some(3));
    // The list is 3 rows high and scrolled to the top: the row must be scrolled to.
    state.view_height = 60.0;
    let target = state.take_scroll(&rows, 20.0, false).expect("scrolls");
    assert_eq!(target, (row as f32 * 20.0 - 20.0).max(0.0));
    assert_eq!(state.pending_scroll(), None, "used up");

    // The same current change again asks for nothing.
    state.note_current(Some(3));
    assert_eq!(state.pending_scroll(), None);
    // Moving on to another one asks again, but the pointer over the list wins.
    state.note_current(Some(4));
    assert_eq!(state.pending_scroll(), Some(4));
    assert_eq!(state.take_scroll(&rows, 20.0, true), None);
    assert_eq!(state.pending_scroll(), None);
    // A row that is in view needs no scrolling.
    state.view_height = 10_000.0;
    state.note_current(Some(1));
    assert_eq!(state.take_scroll(&rows, 20.0, false), None);
}

// --------------------------------------------------------------------------------------------
// Strips
// --------------------------------------------------------------------------------------------

fn pages(n: usize) -> Vec<Size> {
    vec![Size::new(600.0, 800.0); n]
}

#[test]
fn the_extent_maps_places_to_fractions_and_back() {
    let e = Extent::new(&pages(4));
    assert_eq!(e.pages(), 4);
    assert_eq!(e.total(), 3200.0);
    assert_eq!(e.fraction(loc(0, 0.0)), 0.0);
    assert_eq!(e.fraction(loc(2, 0.0)), 0.5);
    assert!((e.fraction(loc(1, 400.0)) - 0.375).abs() < 1e-6);
    // Past the end and beyond a page are limited.
    assert_eq!(e.fraction(loc(9, 100.0)), (2400.0 + 100.0) / 3200.0);
    assert_eq!(e.fraction(loc(0, -50.0)), 0.0);
    assert_eq!(e.fraction(loc(0, 5000.0)), 0.25);
    assert_eq!(Extent::new(&[]).fraction(loc(0, 10.0)), 0.0);

    let back = e.location_at(0.375);
    assert_eq!(back.page, 1);
    assert!((back.y - 400.0).abs() < 0.01);
    assert_eq!(e.location_at(0.0), loc(0, 0.0));
    let end = e.location_at(1.0);
    assert_eq!(end.page, 3);
    assert!((end.y - 800.0).abs() < 0.01);
    assert_eq!(e.location_at(2.0), end, "limited");
    assert_eq!(
        e.location_at(0.5).page,
        2,
        "a page boundary belongs to the page below"
    );
    assert_eq!(Extent::new(&[]).location_at(0.5), Location::default());
}

#[test]
fn changes_at_the_start_middle_and_end_are_marked_in_proportion() {
    let e = Extent::new(&pages(10));
    let changes = vec![
        change(ChangeKind::Modified, loc(0, 0.0), loc(0, 0.0), "start"),
        change(ChangeKind::Modified, loc(5, 0.0), loc(5, 0.0), "middle"),
        change(ChangeKind::Modified, loc(9, 800.0), loc(9, 800.0), "end"),
    ];
    let points = strip_points(&changes, Side::Right, &e);
    let ticks = strip_ticks(&points, 100);
    let rows: Vec<u32> = ticks.iter().map(|t| t.row).collect();
    assert_eq!(rows, vec![0, 50, 99]);
    assert!(ticks.iter().all(|t| t.kind == ChangeKind::Modified));
    // A taller strip scales.
    let rows: Vec<u32> = strip_ticks(&points, 400).iter().map(|t| t.row).collect();
    assert_eq!(rows, vec![0, 200, 399]);
    assert!(strip_ticks(&points, 0).is_empty());
}

#[test]
fn each_strip_has_the_changes_that_are_in_its_document() {
    let e = Extent::new(&pages(4));
    let changes = vec![
        change(ChangeKind::Added, loc(0, 0.0), loc(1, 0.0), "a"),
        change(ChangeKind::Removed, loc(2, 0.0), loc(3, 0.0), "r"),
        change(ChangeKind::Modified, loc(1, 0.0), loc(2, 0.0), "m"),
    ];
    let left = strip_points(&changes, Side::Left, &e);
    let right = strip_points(&changes, Side::Right, &e);
    assert_eq!(
        left.iter()
            .map(|p| (p.kind, p.fraction))
            .collect::<Vec<_>>(),
        vec![(ChangeKind::Removed, 0.5), (ChangeKind::Modified, 0.25)]
    );
    assert_eq!(
        right
            .iter()
            .map(|p| (p.kind, p.fraction))
            .collect::<Vec<_>>(),
        vec![(ChangeKind::Added, 0.25), (ChangeKind::Modified, 0.5)]
    );
}

#[test]
fn changes_on_one_pixel_make_one_tick_with_the_stronger_color() {
    let point = |fraction, kind| StripPoint { fraction, kind };
    let ticks = strip_ticks(
        &[
            point(0.301, ChangeKind::Modified),
            point(0.302, ChangeKind::Added),
            point(0.303, ChangeKind::Modified),
            point(0.7, ChangeKind::Modified),
            point(0.701, ChangeKind::Modified),
            point(0.9, ChangeKind::Added),
            point(0.9, ChangeKind::Removed),
        ],
        100,
    );
    assert_eq!(
        ticks,
        vec![
            Tick {
                row: 30,
                kind: ChangeKind::Added
            },
            Tick {
                row: 70,
                kind: ChangeKind::Modified
            },
            Tick {
                row: 90,
                kind: ChangeKind::Removed
            },
        ]
    );
    assert_eq!(
        stronger(ChangeKind::Modified, ChangeKind::Added),
        ChangeKind::Added
    );
    assert_eq!(
        stronger(ChangeKind::Added, ChangeKind::Removed),
        ChangeKind::Removed
    );
    assert_eq!(
        stronger(ChangeKind::Removed, ChangeKind::Modified),
        ChangeKind::Removed
    );
    assert_eq!(
        stronger(ChangeKind::Modified, ChangeKind::Modified),
        ChangeKind::Modified
    );
}

#[test]
fn thousands_of_changes_give_no_more_ticks_than_pixels() {
    let e = Extent::new(&pages(500));
    let changes: Vec<Change> = (0..5000u32)
        .map(|i| {
            let at = loc(i / 10, (i % 10) as f32 * 70.0);
            let kind = match i % 3 {
                0 => ChangeKind::Added,
                1 => ChangeKind::Removed,
                _ => ChangeKind::Modified,
            };
            change(kind, at, at, "x")
        })
        .collect();
    for height in [1u32, 37, 400, 900] {
        for side in [Side::Left, Side::Right] {
            let ticks = strip_ticks(&strip_points(&changes, side, &e), height);
            assert!(
                ticks.len() as u32 <= height,
                "{} ticks for {height}",
                ticks.len()
            );
            assert!(!ticks.is_empty());
            assert!(ticks.windows(2).all(|w| w[0].row < w[1].row));
        }
    }
}

#[test]
fn a_click_on_the_strip_is_a_place_in_the_document() {
    assert_eq!(fraction_at(150.0, 100.0, 200.0), 0.25);
    assert_eq!(fraction_at(50.0, 100.0, 200.0), 0.0);
    assert_eq!(fraction_at(900.0, 100.0, 200.0), 1.0);
    assert_eq!(fraction_at(10.0, 0.0, 0.0), 0.0);
    let e = Extent::new(&pages(4));
    let at = e.location_at(fraction_at(250.0, 100.0, 300.0));
    // Halfway down the strip is the top of the third page.
    assert_eq!(at.page, 2);
    assert!(at.y.abs() < 0.01);
    let at = e.location_at(fraction_at(100.0 + 206.25, 100.0, 300.0));
    assert_eq!(at.page, 2);
    assert!((at.y - 600.0).abs() < 0.01, "{at:?}");
}

#[test]
fn the_visible_span_runs_from_the_top_to_the_bottom_of_the_viewport() {
    let e = Extent::new(&pages(4));
    let (a, b) = visible_span(&e, loc(1, 0.0), loc(2, 400.0));
    assert_eq!((a, b), (0.25, 0.5 + 0.125));
    let (a, b) = visible_span(&e, loc(0, -30.0), loc(9, 0.0));
    assert_eq!((a, b), (0.0, 0.75));
}

#[test]
fn the_overview_holds_both_strips() {
    let result = DiffResult {
        changes: vec![
            change(ChangeKind::Added, loc(0, 0.0), loc(1, 0.0), "a"),
            change(ChangeKind::Removed, loc(1, 0.0), loc(2, 0.0), "r"),
        ],
        left_page_sizes: pages(2),
        right_page_sizes: pages(4),
        ..DiffResult::default()
    };
    let o = Overview::new(&result);
    assert_eq!(o.extent(Side::Left).pages(), 2);
    assert_eq!(o.extent(Side::Right).pages(), 4);
    assert_eq!(o.points(Side::Left).len(), 1);
    assert_eq!(o.points(Side::Right).len(), 1);
    assert_eq!(o.points(Side::Right)[0].fraction, 0.25);
}

// --------------------------------------------------------------------------------------------
// Speed
// --------------------------------------------------------------------------------------------

#[test]
fn grouping_and_rows_of_five_thousand_changes_are_fast() {
    let new = Outline::from_tree(
        (0..300u32)
            .map(|s| OutlineNode {
                title: format!("{s} Section"),
                target: Some(loc(s, 0.0)),
                uri: None,
                children: (0..3u32)
                    .map(|k| OutlineNode {
                        title: format!("{s}.{k} Part"),
                        target: Some(loc(s, 100.0 + 200.0 * k as f32)),
                        uri: None,
                        children: vec![],
                    })
                    .collect(),
            })
            .collect(),
    );
    let changes: Vec<Change> = (0..5000u32)
        .map(|i| {
            let at = loc(i / 17, (i % 17) as f32 * 40.0);
            let kind =
                [ChangeKind::Added, ChangeKind::Removed, ChangeKind::Modified][(i % 3) as usize];
            change(kind, at, at, &format!("change number {i} with some text"))
        })
        .collect();
    let started = Instant::now();
    let grouping = group_changes(&changes, &new, &new);
    let grouped = started.elapsed();
    let started = Instant::now();
    let rows = visible_rows(&grouping, &changes, KindFilter::default(), &BTreeSet::new());
    let listed = started.elapsed();
    let started = Instant::now();
    let filter = KindFilter {
        removed: false,
        ..KindFilter::default()
    };
    let filtered = visible_rows(&grouping, &changes, filter, &BTreeSet::new());
    let filtered_in = started.elapsed();
    eprintln!(
        "5000 changes: grouping {grouped:?}, rows {listed:?}, filtered rows {filtered_in:?} ({} groups, {} rows)",
        grouping.groups.len(),
        rows.len()
    );
    assert_eq!(rows.len(), 5000 + grouping.groups.len());
    assert!(filtered.len() < rows.len());
    // A generous bound: these take a few milliseconds.
    assert!(grouped.as_millis() < 2000 && listed.as_millis() < 2000);
    let started = Instant::now();
    let e = Extent::new(&pages(300));
    let ticks = strip_ticks(&strip_points(&changes, Side::Right, &e), 800);
    eprintln!(
        "5000 changes: strip {:?} ({} ticks)",
        started.elapsed(),
        ticks.len()
    );
    assert!(started.elapsed().as_millis() < 2000);
}
