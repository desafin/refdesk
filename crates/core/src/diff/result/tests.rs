#![allow(clippy::unwrap_used)]

use super::*;
use crate::diff::test_pages::{PAGE_H, PAGE_W, block_page, source};
use crate::text::PageText;

const KEEP: ExtractOptions = ExtractOptions {
    skip_repeated_lines: false,
    ignore_case: false,
    margins: Margins {
        top: 0.0,
        bottom: 0.0,
        left: 0.0,
        right: 0.0,
    },
};

/// One document from pages of blocks; each block is a list of lines.
fn input(pages: &[&[&[&str]]]) -> DiffInput {
    let sources: Vec<PageSource> = pages
        .iter()
        .map(|blocks| {
            let list: Vec<(f32, &[&str])> = blocks
                .iter()
                .enumerate()
                .map(|(i, b)| (60.0 + i as f32 * 100.0, *b))
                .collect();
            source(block_page(&list))
        })
        .collect();
    DiffInput::from_pages(&sources, &KEEP)
}

fn run(l: &DiffInput, r: &DiffInput) -> DiffResult {
    let res = diff_tokens(l, r, &DiffLimits::default());
    check_invariants(&res);
    res
}

fn kinds(res: &DiffResult) -> Vec<ChangeKind> {
    res.changes.iter().map(|c| c.kind).collect()
}

fn all_marks(res: &DiffResult) -> Vec<(Side, u32, Mark)> {
    let mut out = Vec::new();
    for (side, pages) in [
        (Side::Left, &res.left_marks),
        (Side::Right, &res.right_marks),
    ] {
        for (p, list) in pages.iter().enumerate() {
            out.extend(list.iter().map(|m| (side, p as u32, *m)));
        }
    }
    out
}

/// The properties every result must have.
fn check_invariants(res: &DiffResult) {
    let sizes = |s: Side| match s {
        Side::Left => &res.left_page_sizes,
        Side::Right => &res.right_page_sizes,
    };
    for (side, page, m) in all_marks(res) {
        let s = sizes(side)[page as usize];
        let r = m.rect;
        assert!(r.width() > 0.0 && r.height() > 0.0, "{m:?}");
        assert!(
            r.x0 >= 0.0 && r.y0 >= 0.0 && r.x1 <= s.w && r.y1 <= s.h,
            "{m:?}"
        );
        assert!((m.change as usize) < res.changes.len());
    }
    for (i, c) in res.changes.iter().enumerate() {
        assert!(
            all_marks(res)
                .iter()
                .any(|(_, _, m)| m.change as usize == i),
            "change {i} has no mark"
        );
        assert!(c.left_text.chars().count() <= EXCERPT_CHARS);
        assert!(c.right_text.chars().count() <= EXCERPT_CHARS);
        match c.kind {
            ChangeKind::Added => assert!(c.left.is_none() && c.right.is_some()),
            ChangeKind::Removed => assert!(c.left.is_some() && c.right.is_none()),
            ChangeKind::Modified => assert!(c.left.is_some() && c.right.is_some()),
        }
    }
    let n = |k| res.changes.iter().filter(|c| c.kind == k).count() as u32;
    assert_eq!(res.added, n(ChangeKind::Added));
    assert_eq!(res.removed, n(ChangeKind::Removed));
    assert_eq!(res.modified, n(ChangeKind::Modified));
    let (ls, rs) = (
        Stack::new(&res.left_page_sizes),
        Stack::new(&res.right_page_sizes),
    );
    for w in res.sync.windows(2) {
        assert!(ls.y(w[1].0) > ls.y(w[0].0), "{w:?}");
        assert!(rs.y(w[1].1) > rs.y(w[0].1), "{w:?}");
    }
    assert_eq!(
        res.sync.first(),
        Some(&(Location::new(0, 0.0, 0.0), Location::new(0, 0.0, 0.0)))
    );
    if !res.left_page_sizes.is_empty() && !res.right_page_sizes.is_empty() {
        assert_eq!(res.sync.last(), Some(&(ls.end(), rs.end())));
    }
}

#[test]
fn identical_documents_have_no_changes_and_map_to_themselves() {
    let d = input(&[
        &[&["Intro text of the page."], &["Second paragraph here."]],
        &[&["Third one on page two."]],
    ]);
    let res = run(&d, &d);
    assert!(res.changes.is_empty());
    assert!(all_marks(&res).is_empty());
    assert!(res.sync.len() > 2);
    for loc in [
        Location::new(0, 10.0, 0.0),
        Location::new(0, 72.0, 333.3),
        Location::new(1, 5.0, PAGE_H),
    ] {
        assert_eq!(res.map_location(Side::Left, loc), loc);
        assert_eq!(res.map_location(Side::Right, loc), loc);
    }
}

#[test]
fn added_paragraph_is_one_added_change_with_marks_on_the_right() {
    let l = input(&[&[&["alpha beta gamma."], &["delta epsilon zeta."]]]);
    let r = input(&[&[
        &["alpha beta gamma."],
        &["new words in a new paragraph."],
        &["delta epsilon zeta."],
    ]]);
    let res = run(&l, &r);
    assert_eq!(kinds(&res), [ChangeKind::Added]);
    let c = &res.changes[0];
    assert_eq!(c.right_text, "new words in a new paragraph.");
    assert!(res.left_marks[0].is_empty());
    // One line: one merged rectangle over the whole line, at the block's place (top 160).
    assert_eq!(res.right_marks[0].len(), 1);
    let m = res.right_marks[0][0];
    assert_eq!(m.kind, MarkKind::Added);
    assert_eq!(m.rect, Rect::new(72.0, 160.0, 72.0 + 29.0 * 6.0, 172.0));
    // The left anchor is the end of the paragraph before; the right one the new paragraph.
    assert_eq!(c.anchor.0, Location::new(0, 72.0 + 17.0 * 6.0, 72.0));
    assert_eq!(c.anchor.1, Location::new(0, 72.0, 160.0));
}

#[test]
fn removed_paragraph_is_one_removed_change() {
    let l = input(&[&[&["a b c."], &["gone gone gone."], &["d e f."]]]);
    let r = input(&[&[&["a b c."], &["d e f."]]]);
    let res = run(&l, &r);
    assert_eq!(kinds(&res), [ChangeKind::Removed]);
    assert_eq!(res.left_marks[0].len(), 1);
    assert_eq!(res.left_marks[0][0].kind, MarkKind::Removed);
    assert!(res.right_marks[0].is_empty());
    assert_eq!(res.changes[0].left_text, "gone gone gone.");
}

#[test]
fn changed_word_marks_that_word_on_both_sides_and_the_block() {
    let l = input(&[&[
        &["first para."],
        &["the quick brown fox jumps over", "the lazy dog."],
    ]]);
    let r = input(&[&[
        &["first para."],
        &["the quick red fox jumps over", "the lazy dog."],
    ]]);
    let res = run(&l, &r);
    assert_eq!(kinds(&res), [ChangeKind::Modified]);
    for (side, word_x0, word_len) in [(Side::Left, 10.0, 5.0), (Side::Right, 10.0, 3.0)] {
        let marks = res.marks(side, 0);
        let blocks: Vec<_> = marks
            .iter()
            .filter(|m| m.kind == MarkKind::ModifiedBlock)
            .collect();
        let words: Vec<_> = marks
            .iter()
            .filter(|m| m.kind == MarkKind::ModifiedWord)
            .collect();
        // Two lines of the second block.
        assert_eq!(blocks.len(), 2, "{side:?}");
        assert!(blocks.iter().all(|m| m.rect.y0 >= 160.0));
        assert_eq!(words.len(), 1);
        let x0 = 72.0 + word_x0 * 6.0;
        assert_eq!(
            words[0].rect,
            Rect::new(x0, 160.0, x0 + word_len * 6.0, 172.0)
        );
    }
    let c = &res.changes[0];
    assert!(c.left_text.starts_with("the quick brown"));
    assert!(c.right_text.starts_with("the quick red"));
}

#[test]
fn inserted_word_has_no_word_mark_on_the_left() {
    let l = input(&[&[&["one two three four five six."]]]);
    let r = input(&[&[&["one two three extra four five six."]]]);
    let res = run(&l, &r);
    assert_eq!(kinds(&res), [ChangeKind::Modified]);
    assert!(
        res.left_marks[0]
            .iter()
            .all(|m| m.kind == MarkKind::ModifiedBlock)
    );
    let words: Vec<_> = res.right_marks[0]
        .iter()
        .filter(|m| m.kind == MarkKind::ModifiedWord)
        .collect();
    assert_eq!(words.len(), 1);
}

#[test]
fn three_consecutive_added_paragraphs_are_one_change() {
    let l = input(&[&[&["keep one."], &["keep two."]]]);
    let r = input(&[&[
        &["keep one."],
        &["new a."],
        &["new b."],
        &["new c."],
        &["keep two."],
    ]]);
    let res = run(&l, &r);
    assert_eq!(kinds(&res), [ChangeKind::Added]);
    assert_eq!(res.right_marks[0].len(), 3);
}

#[test]
fn paragraph_split_differently_is_no_change() {
    let l = input(&[&[
        &["start."],
        &["alpha beta gamma", "delta epsilon."],
        &["end."],
    ]]);
    let r = input(&[&[
        &["start."],
        &["alpha beta"],
        &["gamma delta epsilon."],
        &["end."],
    ]]);
    let res = run(&l, &r);
    assert!(res.changes.is_empty(), "{:?}", res.changes);
}

#[test]
fn word_broken_over_a_page_is_marked_on_both_pages() {
    let l = input(&[&[&["intro."]], &[&["outro."]]]);
    let r = input(&[
        &[&["intro."], &["the new speci-"]],
        &[&["fication text."], &["outro."]],
    ]);
    let res = run(&l, &r);
    assert_eq!(kinds(&res), [ChangeKind::Added]);
    assert_eq!(res.right_marks[0].len(), 1);
    assert_eq!(res.right_marks[1].len(), 1);
    assert_eq!(
        res.changes[0].right.unwrap().end,
        TextPos { page: 1, ch: 14 }
    );
}

#[test]
fn empty_documents() {
    let empty = input(&[&[]]);
    let full = input(&[&[&["some text."], &["more text."]]]);
    let res = run(&empty, &empty);
    assert!(res.changes.is_empty());
    assert_eq!(res.sync.len(), 2);

    let res = run(&empty, &full);
    assert_eq!(kinds(&res), [ChangeKind::Added]);
    assert_eq!(res.changes[0].anchor.0, Location::new(0, 0.0, 0.0));
    let res = run(&full, &empty);
    assert_eq!(kinds(&res), [ChangeKind::Removed]);

    // No pages at all.
    let none = DiffInput::default();
    let res = run(&none, &none);
    assert!(res.changes.is_empty());
    assert_eq!(res.sync.len(), 1);
    assert_eq!(
        res.map_location(Side::Left, Location::new(3, 1.0, 2.0)),
        Location::new(3, 1.0, 2.0)
    );
}

#[test]
fn mapping_interpolates_between_sync_points() {
    // Right has an extra paragraph near the top: everything after moves down by 100 pt.
    let l = input(&[&[&["a a a."], &["b b b."], &["c c c."]]]);
    let r = input(&[&[&["a a a."], &["new new."], &["b b b."], &["c c c."]]]);
    let res = run(&l, &r);
    // Start of "b" (left top 160) → start of "b" on the right (top 260).
    let m = res.map_location(Side::Left, Location::new(0, 72.0, 160.0));
    assert_eq!(m, Location::new(0, 72.0, 260.0));
    let back = res.map_location(Side::Right, Location::new(0, 72.0, 260.0));
    assert_eq!(back, Location::new(0, 72.0, 160.0));
    // Half-way inside "c" (a sync pair from its start to its end) keeps the offset.
    let m = res.map_location(Side::Left, Location::new(0, 72.0, 266.0));
    assert!((m.y - 366.0).abs() < 1e-3, "{m:?}");
    // Past the last paragraph, towards the page end.
    let m = res.map_location(Side::Left, Location::new(0, 0.0, PAGE_H));
    assert_eq!(m, Location::new(0, 0.0, PAGE_H));
}

#[test]
fn sync_drops_points_that_break_the_order() {
    let ls = Stack::new(&[Size::new(PAGE_W, PAGE_H); 2]);
    let rs = Stack::new(&[Size::new(PAGE_W, PAGE_H); 2]);
    let p = |a: f32, b: f32| (Location::new(0, 0.0, a), Location::new(0, 0.0, b));
    let out = monotone_sync(
        vec![
            p(10.0, 10.0),
            p(20.0, 500.0),
            p(30.0, 30.0),
            p(40.0, 40.0),
            p(40.0, 45.0),
        ],
        &ls,
        &rs,
    );
    let ys: Vec<(f32, f32)> = out[1..out.len() - 1]
        .iter()
        .map(|(a, b)| (a.y, b.y))
        .collect();
    // One of the two points at left 40 is kept, not both.
    assert_eq!(ys.len(), 3);
    assert_eq!(ys[..2], [(10.0, 10.0), (30.0, 30.0)]);
    assert_eq!(ys[2].0, 40.0);
    assert_eq!(out[out.len() - 1], (ls.end(), rs.end()));
}

#[test]
fn stack_round_trips_locations() {
    let s = Stack::new(&[Size::new(100.0, 200.0), Size::new(100.0, 300.0)]);
    for loc in [
        Location::new(0, 1.0, 0.0),
        Location::new(0, 1.0, 199.5),
        Location::new(1, 1.0, 0.0),
        Location::new(1, 1.0, 300.0),
    ] {
        assert_eq!(s.location(s.y(loc), 1.0), loc);
    }
    assert_eq!(s.location(-5.0, 0.0), Location::new(0, 0.0, 0.0));
    assert_eq!(s.location(1e9, 0.0), Location::new(1, 0.0, 300.0));
}

#[test]
fn excerpts_are_cut_at_200_characters() {
    let long: String = (0..100)
        .map(|i| format!("w{i:03}"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut pt = PageText::default();
    crate::diff::test_pages::add_block(&mut pt, 100.0, &[&long]);
    let d = DiffInput::from_pages(&[source(pt)], &KEEP);
    let e = excerpt(&d.tokens, 0);
    assert_eq!(e.chars().count(), EXCERPT_CHARS);
    assert!(e.ends_with('…'));
    assert!(e.starts_with("w000 w001"));
}

#[test]
fn neighbouring_rects_merge_only_on_one_line() {
    let a = Rect::new(72.0, 100.0, 100.0, 112.0);
    assert!(same_line_neighbours(
        &a,
        &Rect::new(106.0, 100.0, 130.0, 112.0)
    ));
    assert!(!same_line_neighbours(
        &a,
        &Rect::new(72.0, 116.0, 100.0, 128.0)
    ));
    assert!(!same_line_neighbours(
        &a,
        &Rect::new(300.0, 100.0, 330.0, 112.0)
    ));
    assert!(!same_line_neighbours(
        &a,
        &Rect::new(10.0, 100.0, 30.0, 112.0)
    ));
}
