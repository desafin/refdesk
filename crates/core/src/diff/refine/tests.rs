#![allow(clippy::unwrap_used)]

use std::time::Duration;

use super::*;
use crate::diff::extract::{ExtractOptions, PageSource, extract};
use crate::diff::test_pages::{block_page, source};

fn seg(eq: bool, old: usize, new: usize) -> Seg {
    Seg { eq, old, new }
}

/// A one-page document with one block per paragraph (each block one line per string).
fn doc(paras: &[&[&str]]) -> DocTokens {
    let blocks: Vec<(f32, &[&str])> = paras
        .iter()
        .enumerate()
        .map(|(i, p)| (60.0 + i as f32 * 90.0, *p))
        .collect();
    let pages: Vec<PageSource> = vec![source(block_page(&blocks))];
    extract(
        &pages,
        &ExtractOptions {
            skip_repeated_lines: false,
            ..ExtractOptions::default()
        },
    )
}

fn all(d: &DocTokens) -> Range<usize> {
    0..d.paragraphs.len()
}

fn keys_of(d: &DocTokens, words: &[usize]) -> Vec<String> {
    words.iter().map(|&w| d.words[w].key.clone()).collect()
}

#[test]
fn short_equalities_between_edits_are_folded() {
    // del 3, eq 1, ins 2 → one edit.
    let s = absorb_short_equalities(vec![seg(false, 3, 0), seg(true, 1, 1), seg(false, 0, 2)]);
    assert_eq!(s, [seg(false, 4, 3)]);
    // A long equality stays; so do the equalities at the ends.
    let s = vec![
        seg(true, 1, 1),
        seg(false, 1, 1),
        seg(true, 5, 5),
        seg(false, 2, 0),
        seg(true, 1, 1),
    ];
    assert_eq!(absorb_short_equalities(s.clone()), s);
    // Folding cascades backwards once an edit has grown.
    let s = absorb_short_equalities(vec![
        seg(false, 3, 3),
        seg(true, 2, 2),
        seg(false, 1, 1),
        seg(true, 1, 1),
        seg(false, 2, 2),
    ]);
    assert_eq!(s, [seg(false, 9, 9)]);
    // An equality longer than the edit on one side stays.
    let s = vec![seg(false, 2, 2), seg(true, 3, 3), seg(false, 1, 1)];
    assert_eq!(absorb_short_equalities(s.clone()), s);
}

#[test]
fn same_words_with_other_paragraph_boundaries_are_not_a_change() {
    let l = doc(&[&["alpha beta gamma delta", "epsilon zeta eta theta."]]);
    let r = doc(&[&["alpha beta gamma delta"], &["epsilon zeta eta theta."]]);
    let (items, late) = refine_region(&l, &r, all(&l), all(&r), None);
    assert!(!late);
    assert_eq!(
        items,
        [Item::Same {
            left: 0..1,
            right: 0..2
        }]
    );
}

#[test]
fn one_word_changed_gives_one_modified_with_that_word() {
    let l = doc(&[&["the parser reads the configuration file first."]]);
    let r = doc(&[&["the parser reads the settings file first."]]);
    let (items, _) = refine_region(&l, &r, all(&l), all(&r), None);
    let [
        Item::Modified {
            left,
            right,
            left_words,
            right_words,
        },
    ] = items.as_slice()
    else {
        panic!("{items:?}");
    };
    assert_eq!((left.clone(), right.clone()), (0..1, 0..1));
    assert_eq!(keys_of(&l, left_words), ["configuration"]);
    assert_eq!(keys_of(&r, right_words), ["settings"]);
}

#[test]
fn unrelated_paragraphs_are_removed_and_added() {
    let l = doc(&[&["the colour of the sky depends on the scattering of light in air."]]);
    let r = doc(&[&["a worker thread owns each document and answers requests of the viewer."]]);
    let (items, _) = refine_region(&l, &r, all(&l), all(&r), None);
    assert_eq!(
        items,
        [Item::Removed { left: 0..1 }, Item::Added { right: 0..1 }]
    );
}

#[test]
fn inserted_paragraph_between_modified_ones_is_added() {
    let l = doc(&[
        &["one two three four five six seven."],
        &["eight nine ten eleven twelve thirteen."],
    ]);
    let r = doc(&[
        &["one two three four FIVE six seven."],
        &["completely new words appear right here now."],
        &["eight nine ten eleven twelve fourteen."],
    ]);
    let (items, _) = refine_region(&l, &r, all(&l), all(&r), None);
    assert_eq!(items.len(), 3, "{items:?}");
    assert!(
        matches!(&items[0], Item::Modified { left, right, .. } if *left == (0..1) && *right == (0..1))
    );
    assert_eq!(items[1], Item::Added { right: 1..2 });
    assert!(
        matches!(&items[2], Item::Modified { left, right, .. } if *left == (1..2) && *right == (2..3))
    );
}

#[test]
fn a_removed_paragraph_inside_a_merged_one_becomes_part_of_the_modification() {
    // Right joins the first and the third paragraph and drops the second.
    let l = doc(&[
        &["alpha beta gamma delta"],
        &["removed words in between here"],
        &["epsilon zeta eta theta."],
    ]);
    let r = doc(&[&["alpha beta gamma delta epsilon zeta eta theta."]]);
    let (items, _) = refine_region(&l, &r, all(&l), all(&r), None);
    let [
        Item::Modified {
            left,
            right,
            left_words,
            right_words,
        },
    ] = items.as_slice()
    else {
        panic!("{items:?}");
    };
    assert_eq!((left.clone(), right.clone()), (0..3, 0..1));
    assert_eq!(
        keys_of(&l, left_words),
        ["removed", "words", "in", "between", "here"]
    );
    assert!(right_words.is_empty());
}

#[test]
fn a_compound_joined_at_a_line_end_matches_the_whole_one() {
    let l = doc(&[&["a well-", "known rule."]]);
    let r = doc(&[&["a well-known rule."]]);
    assert_eq!(l.words[1].key, "wellknown");
    let (items, _) = refine_region(&l, &r, all(&l), all(&r), None);
    assert_eq!(
        items,
        [Item::Same {
            left: 0..1,
            right: 0..1
        }]
    );
    assert_eq!(compare_key("-"), "-");
    assert_eq!(compare_key("a\u{2010}b-c"), "abc");
}

#[test]
fn one_sided_regions() {
    let l = doc(&[&["a b c."], &["d e f."]]);
    let r = doc(&[&["x"]]);
    assert_eq!(
        refine_region(&l, &r, 0..2, 0..0, None).0,
        [Item::Removed { left: 0..2 }]
    );
    assert_eq!(
        refine_region(&l, &r, 1..1, 0..1, None).0,
        [Item::Added { right: 0..1 }]
    );
    assert!(refine_region(&l, &r, 0..0, 0..0, None).0.is_empty());
}

#[test]
fn a_passed_deadline_reports_the_whole_region() {
    let l = doc(&[&["a b c d."]]);
    let r = doc(&[&["a b x d."]]);
    let past = Instant::now().checked_sub(Duration::from_secs(1));
    let (items, late) = refine_region(&l, &r, all(&l), all(&r), past);
    assert!(late);
    assert_eq!(
        items,
        [Item::Removed { left: 0..1 }, Item::Added { right: 0..1 }]
    );
}
