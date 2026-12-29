//! The text model of a page and text selection. See `docs/ARCHITECTURE.md` §4.7.
//!
//! A selection is a range of character indices, not a screen rectangle, so that dragging inside a
//! two-column page selects one column only. Search and document comparison use the same model.

use std::ops::{Range, RangeInclusive};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::geom::{Point, Quad, Rect};

/// One character with its position on the page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextChar {
    /// The character.
    pub ch: char,
    /// Its glyph area in page space.
    pub quad: Quad,
    /// Font size in points.
    pub size: f32,
}

/// A line of text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextLine {
    /// Indices into [`PageText::chars`].
    pub chars: Range<u32>,
    /// Bounding rectangle in page space.
    pub bounds: Rect,
}

/// A block (paragraph or column piece) of text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextBlock {
    /// Indices into [`PageText::lines`].
    pub lines: Range<u32>,
    /// Bounding rectangle in page space.
    pub bounds: Rect,
}

/// All text of one page, in the reading order the engine produced.
///
/// The characters include the spaces between words, but no line-break characters: the border
/// between two lines is the line break. All coordinates are in page space.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PageText {
    /// Characters in reading order.
    pub chars: Vec<TextChar>,
    /// Lines, each covering a range of `chars`.
    pub lines: Vec<TextLine>,
    /// Blocks, each covering a range of `lines`.
    pub blocks: Vec<TextBlock>,
}

/// A character position in a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TextPos {
    /// Zero-based page index.
    pub page: u32,
    /// Index into that page's [`PageText::chars`].
    pub ch: u32,
}

/// A text selection. It may span pages, and `focus` may come before `anchor`.
///
/// `TextPos::ch` is read as a boundary position (`0 ..= char count`): the selection contains the
/// characters from the earlier position up to, but not including, the later one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    /// Where the selection started.
    pub anchor: TextPos,
    /// Where the pointer is now.
    pub focus: TextPos,
}

/// How selected text is turned into a string.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyOptions {
    /// Join the lines of a paragraph into one line.
    pub join_lines: bool,
    /// Remove hyphens at line ends and join the word.
    pub dehyphenate: bool,
}

/// How far (in line heights) a point may be from a line and still count as "on" a character.
const CHAR_AT_MAX_LINE_HEIGHTS: f32 = 2.0;

/// Hyphen characters that may be removed when a word is broken at a line end.
fn is_hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{00AD}')
}

/// Horizontal distance from `x` to the span of `r` (0 inside).
fn dx_to(r: &Rect, x: f32) -> f32 {
    (r.x0 - x).max(0.0).max(x - r.x1)
}

/// Vertical distance from `y` to the span of `r` (0 inside).
fn dy_to(r: &Rect, y: f32) -> f32 {
    (r.y0 - y).max(0.0).max(y - r.y1)
}

impl PageText {
    /// The characters of `line`, clamped to what exists.
    fn line_chars(&self, line: &TextLine) -> Range<usize> {
        self.clamp(&line.chars)
    }

    /// Clamps a range of character indices to `0 ..= chars.len()` and makes it well-formed.
    fn clamp(&self, r: &Range<u32>) -> Range<usize> {
        let len = self.chars.len();
        let end = (r.end as usize).min(len);
        let start = (r.start as usize).min(end);
        start..end
    }

    fn char_value(&self, i: usize) -> char {
        self.chars.get(i).map_or('\0', |c| c.ch)
    }

    fn char_bounds(&self, i: usize) -> Option<Rect> {
        self.chars.get(i).map(|c| c.quad.bounds())
    }

    /// The character of `range` whose box is horizontally closest to `x`, with that distance.
    /// The first one wins on ties.
    fn closest_in(&self, range: Range<usize>, x: f32) -> Option<(usize, f32)> {
        let mut best: Option<(usize, f32)> = None;
        for i in range {
            let Some(b) = self.char_bounds(i) else {
                continue;
            };
            let d = dx_to(&b, x);
            if best.is_none_or(|(_, bd)| d.total_cmp(&bd).is_lt()) {
                best = Some((i, d));
            }
        }
        best
    }

    /// The character that contains `p`. Failing that, the horizontally closest character of a line
    /// that overlaps `p` vertically, including the left and right margins of the line, unless it
    /// is farther than twice the line height. `None` between lines, over figures, and on a page
    /// without text.
    ///
    /// Use this to ask "is the pointer over text?" (links, double click).
    pub fn char_at(&self, p: Point) -> Option<u32> {
        // A character box that contains the point wins outright.
        for line in &self.lines {
            for i in self.line_chars(line) {
                if self.char_bounds(i).is_some_and(|b| b.contains(p)) {
                    return Some(i as u32);
                }
            }
        }
        // Otherwise the closest character on a line the point shares a row with.
        let mut best: Option<(usize, f32)> = None;
        for line in &self.lines {
            let b = &line.bounds;
            if p.y < b.y0 || p.y > b.y1 {
                continue;
            }
            let Some((i, d)) = self.closest_in(self.line_chars(line), p.x) else {
                continue;
            };
            if d > CHAR_AT_MAX_LINE_HEIGHTS * b.height() {
                continue;
            }
            if best.is_none_or(|(_, bd)| d.total_cmp(&bd).is_lt()) {
                best = Some((i, d));
            }
        }
        best.map(|(i, _)| i as u32)
    }

    /// The closest character to `p`, always, if the page has any text. The vertically closest
    /// line is chosen first (ties go to the horizontally closer line, so a two-column page works),
    /// then the horizontally closest character in it. Use this for the end points of a drag.
    pub fn nearest_char(&self, p: Point) -> Option<u32> {
        let mut best: Option<(&TextLine, f32, f32)> = None;
        for line in &self.lines {
            if self.line_chars(line).is_empty() {
                continue;
            }
            let dy = dy_to(&line.bounds, p.y);
            let dx = dx_to(&line.bounds, p.x);
            let better =
                best.is_none_or(|(_, by, bx)| dy.total_cmp(&by).then(dx.total_cmp(&bx)).is_lt());
            if better {
                best = Some((line, dy, dx));
            }
        }
        let (line, _, _) = best?;
        self.closest_in(self.line_chars(line), p.x)
            .map(|(i, _)| i as u32)
    }

    /// The boundary position (`0 ..= chars.len()`) a drag at `p` selects up to. It is the index
    /// of [`PageText::nearest_char`], plus one when `p` is right of the middle of that character.
    pub fn caret_at(&self, p: Point) -> Option<u32> {
        let i = self.nearest_char(p)?;
        let mid = self
            .char_bounds(i as usize)
            .map_or(p.x, |b| (b.x0 + b.x1) / 2.0);
        Some(if p.x > mid { i + 1 } else { i })
    }

    /// Whether character `i` belongs to a word, given the line `start..end` it is in. Word
    /// characters are letters, digits and `_`; a dot between two digits ("7.3.2") also counts.
    fn in_word(&self, i: usize, start: usize, end: usize) -> bool {
        let c = self.char_value(i);
        if c.is_alphanumeric() || c == '_' {
            return true;
        }
        c == '.'
            && i > start
            && i + 1 < end
            && self.char_value(i - 1).is_numeric()
            && self.char_value(i + 1).is_numeric()
    }

    /// The word around character `ch`. A word never crosses a line. On punctuation and spaces the
    /// result is that single character; an index past the end gives an empty range at the end.
    pub fn word_at(&self, ch: u32) -> Range<u32> {
        let len = self.chars.len() as u32;
        if ch >= len {
            return len..len;
        }
        let line = self.line_of(ch);
        let (start, end) = (line.start as usize, line.end as usize);
        let i = ch as usize;
        if !self.in_word(i, start, end) {
            return ch..ch + 1;
        }
        let mut a = i;
        while a > start && self.in_word(a - 1, start, end) {
            a -= 1;
        }
        let mut b = i + 1;
        while b < end && self.in_word(b, start, end) {
            b += 1;
        }
        a as u32..b as u32
    }

    /// Index of the line that contains character `ch`.
    fn line_index_of(&self, ch: u32) -> Option<usize> {
        let ch = ch as usize;
        self.lines
            .iter()
            .position(|l| self.line_chars(l).contains(&ch))
    }

    /// The characters of the line that contains `ch`. If no line contains it (inconsistent data)
    /// the result is the character alone; an index past the end gives an empty range at the end.
    pub fn line_of(&self, ch: u32) -> Range<u32> {
        let len = self.chars.len() as u32;
        if ch >= len {
            return len..len;
        }
        match self.line_index_of(ch).and_then(|i| self.lines.get(i)) {
            Some(l) => {
                let r = self.line_chars(l);
                r.start as u32..r.end as u32
            }
            None => ch..ch + 1,
        }
    }

    /// The characters of the whole block (paragraph) that contains `ch`. Falls back to
    /// [`PageText::line_of`] if no block contains the line.
    pub fn block_of(&self, ch: u32) -> Range<u32> {
        let Some(li) = self.line_index_of(ch) else {
            return self.line_of(ch);
        };
        let block = self
            .blocks
            .iter()
            .find(|b| (b.lines.start as usize..b.lines.end as usize).contains(&li));
        let Some(block) = block else {
            return self.line_of(ch);
        };
        let first = (block.lines.start as usize).min(self.lines.len());
        let last = (block.lines.end as usize).min(self.lines.len());
        let lines = self.lines.get(first..last).unwrap_or(&[]);
        let start = lines.iter().map(|l| self.line_chars(l).start).min();
        let end = lines.iter().map(|l| self.line_chars(l).end).max();
        match (start, end) {
            (Some(s), Some(e)) => s as u32..e as u32,
            _ => self.line_of(ch),
        }
    }

    /// One rectangle per line the range touches: the union of the boxes of the characters of that
    /// line that are in the range. An empty range gives an empty list; indices past the end are
    /// cut off.
    pub fn rects(&self, range: Range<u32>) -> Vec<Rect> {
        let range = self.clamp(&range);
        let mut out = Vec::new();
        for line in &self.lines {
            let lr = self.line_chars(line);
            let sub = lr.start.max(range.start)..lr.end.min(range.end);
            let mut acc: Option<Rect> = None;
            for i in sub {
                if let Some(b) = self.char_bounds(i) {
                    acc = Some(acc.map_or(b, |a| a.union(&b)));
                }
            }
            out.extend(acc);
        }
        out
    }

    /// The text of the characters in `range` (cut to what exists).
    ///
    /// Without `join_lines` every line end becomes `\n`. With it, a line end inside a block
    /// becomes one space (none if the line already ends with a space) and a block end becomes
    /// `\n`; lines that belong to no block are never joined. With `dehyphenate` as well, a line
    /// that ends in a letter and a hyphen, followed by a line that starts with a lowercase
    /// letter, loses the hyphen and is joined without a space. Trailing whitespace of the result
    /// is removed.
    pub fn text(&self, range: Range<u32>, opts: CopyOptions) -> String {
        let range = self.clamp(&range);
        let mut line_block: Vec<Option<usize>> = vec![None; self.lines.len()];
        for (bi, b) in self.blocks.iter().enumerate() {
            let first = (b.lines.start as usize).min(line_block.len());
            let last = (b.lines.end as usize).min(line_block.len());
            if let Some(slots) = line_block.get_mut(first..last) {
                slots.fill(Some(bi));
            }
        }

        let mut out = String::new();
        let mut prev_block: Option<Option<usize>> = None;
        for (li, line) in self.lines.iter().enumerate() {
            let lr = self.line_chars(line);
            let sub = lr.start.max(range.start)..lr.end.min(range.end);
            if sub.is_empty() {
                continue;
            }
            let piece: String = sub.map(|i| self.char_value(i)).collect();
            let block = line_block.get(li).copied().flatten();
            if let Some(pb) = prev_block {
                let same = block.is_some() && pb == block;
                if !opts.join_lines {
                    out.push('\n');
                } else if !same {
                    let kept = out.trim_end_matches([' ', '\t']).len();
                    out.truncate(kept);
                    out.push('\n');
                } else if opts.dehyphenate && Self::hyphen_break(&out, &piece) {
                    out.pop();
                } else if !out.ends_with(char::is_whitespace) {
                    out.push(' ');
                }
            }
            out.push_str(&piece);
            prev_block = Some(block);
        }
        out.truncate(out.trim_end().len());
        out
    }

    /// The number (from 1) of the line a capture of `rect` (page space) is named after (SHOT-9),
    /// 0 when there is none.
    ///
    /// Lines are counted as the eye sees them, not in the engine's reading order: the text at the
    /// same height is one row (the cells of a table row, a label and its value, the lines of two
    /// columns that stand side by side), and the rows are numbered from the top of the page
    /// (`visual_rows`). So a page number at the bottom is the last row even when the
    /// engine reads it first.
    ///
    /// The number is the topmost row with a line the rectangle covers: they overlap horizontally
    /// by more than nothing, and vertically by at least half the height of the line. When no line
    /// is covered (only a figure was picked), the row of the nearest line above: of the lines
    /// whose bottom is at or above the top of `rect`, the lowest one, looked for first among the
    /// lines that overlap `rect` horizontally and then among all lines. A whole page gives 1 when
    /// it has text.
    pub fn line_number_in(&self, rect: Rect) -> u32 {
        let overlap = |a0: f32, a1: f32, b0: f32, b1: f32| a1.min(b1) - a0.max(b0);
        let across = |b: &Rect| overlap(b.x0, b.x1, rect.x0, rect.x1) > 0.0;
        let rows = self.visual_rows();
        let lines = || self.lines.iter().zip(rows.iter().copied());
        let covered = lines()
            .filter(|(line, _)| {
                let b = &line.bounds;
                across(b) && overlap(b.y0, b.y1, rect.y0, rect.y1) >= b.height() / 2.0
            })
            .map(|(_, row)| row)
            .min();
        if let Some(row) = covered {
            return row;
        }
        let lowest_above = |only_across: bool| {
            let mut best: Option<(u32, f32)> = None;
            for (line, row) in lines() {
                let b = &line.bounds;
                if b.y1 > rect.y0 || (only_across && !across(b)) {
                    continue;
                }
                if best.is_none_or(|(_, y)| b.y1 > y) {
                    best = Some((row, b.y1));
                }
            }
            best.map(|(row, _)| row)
        };
        lowest_above(true)
            .or_else(|| lowest_above(false))
            .unwrap_or(0)
    }

    /// The row of each of [`PageText::lines`] as the eye sees it, from 1 at the top of the page,
    /// for [`PageText::line_number_in`].
    ///
    /// The lines are taken from the top by their vertical centres. A line is in the same row as
    /// the line that started the row when the centre of one lies within the height of the other
    /// (a superscript, a taller heading beside small text, cells of a table row); otherwise it
    /// starts the next row. Only the first line of a row is compared, so lines that step down
    /// a little at a time do not chain into one row.
    fn visual_rows(&self) -> Vec<u32> {
        let centre = |b: &Rect| (b.y0 + b.y1) / 2.0;
        let mut order: Vec<usize> = (0..self.lines.len()).collect();
        order.sort_by(|&a, &b| {
            centre(&self.lines[a].bounds).total_cmp(&centre(&self.lines[b].bounds))
        });
        let mut rows = vec![0; self.lines.len()];
        let mut row = 0;
        let mut first: Option<Rect> = None;
        for i in order {
            let b = self.lines[i].bounds;
            let same_row = first.is_some_and(|f| {
                (f.y0..=f.y1).contains(&centre(&b)) || (b.y0..=b.y1).contains(&centre(&f))
            });
            if !same_row {
                row += 1;
                first = Some(b);
            }
            rows[i] = row;
        }
        rows
    }

    /// Whether `before` ends in "letter-" and `next` starts with a lowercase letter.
    fn hyphen_break(before: &str, next: &str) -> bool {
        let mut rev = before.chars().rev();
        let hyphen = rev.next().is_some_and(is_hyphen);
        let letter = rev.next().is_some_and(char::is_alphabetic);
        hyphen && letter && next.chars().next().is_some_and(char::is_lowercase)
    }
}

impl Selection {
    /// The two ends in document order (page, then character index).
    pub fn ordered(&self) -> (TextPos, TextPos) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }

    /// Whether the selection contains nothing (both ends are the same position).
    pub fn is_empty(&self) -> bool {
        self.anchor == self.focus
    }

    /// The pages the selection touches, first to last.
    pub fn pages(&self) -> RangeInclusive<u32> {
        let (a, b) = self.ordered();
        a.page..=b.page
    }

    /// The part of the selection on `page`, as a range of character indices of a page that has
    /// `page_chars` characters. Pages between the ends are covered completely. `None` for pages
    /// outside the selection and when nothing on the page is selected (an empty range).
    pub fn range_on(&self, page: u32, page_chars: u32) -> Option<Range<u32>> {
        let (a, b) = self.ordered();
        if page < a.page || page > b.page {
            return None;
        }
        let start = if page == a.page {
            a.ch.min(page_chars)
        } else {
            0
        };
        let end = if page == b.page {
            b.ch.min(page_chars)
        } else {
            page_chars
        };
        (start < end).then_some(start..end)
    }
}

/// The text of a selection that may span pages. `page` gives the text of a page, or `None` if it
/// is not available yet (that page is skipped). The texts of different pages are separated by
/// `\n`.
pub fn selection_text(
    sel: &Selection,
    page: impl Fn(u32) -> Option<Arc<PageText>>,
    opts: CopyOptions,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    for n in sel.pages() {
        let Some(pt) = page(n) else {
            continue;
        };
        let Some(range) = sel.range_on(n, pt.chars.len() as u32) else {
            continue;
        };
        let t = pt.text(range, opts);
        if !t.is_empty() {
            parts.push(t);
        }
    }
    parts.join("\n")
}

#[cfg(test)]
mod tests;
