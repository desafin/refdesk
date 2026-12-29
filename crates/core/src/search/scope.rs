//! Narrowing a search to a part of the document (SPEC FIND-16, SEL-5).
//!
//! A [`SearchScope`] is a pair of places: where the part starts (included) and where it ends
//! (not included). The parts people pick are the sections of the table of contents, so
//! [`section_scope`] turns an outline item into a scope and [`scope_choices`] lists the scopes
//! that contain a given place: the whole document, then each step of the section path from the
//! top-level chapter down to the deepest section.
//!
//! A match belongs to the scope when it *starts* in it. Where a match starts is judged by the
//! bottom edge of the first rectangle of the match: the heading of a section is then inside the
//! section whether the table of contents points at the top of the heading or at its baseline,
//! and the heading of the next section is outside.

use std::ops::Range;

use super::SearchMatch;
use crate::model::Location;
use crate::outline::Outline;

/// A part of a document: from `start` (included) to `end` (not included), in page space.
///
/// `end` may lie past the last page (`page == page_count`, `y == 0`): the rest of the document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchScope {
    /// Where the part starts. The x coordinate is not used.
    pub start: Location,
    /// Where the part ends. The x coordinate is not used.
    pub end: Location,
}

/// Orders places by page, then by height. Negative zero counts as zero.
fn cmp_place(page: u32, y: f32, to: &Location) -> std::cmp::Ordering {
    page.cmp(&to.page).then((y + 0.0).total_cmp(&(to.y + 0.0)))
}

impl SearchScope {
    /// The pages that can hold something of the scope, clamped to a document of `page_count`
    /// pages. A scope that ends at the very top of a page does not include that page. Empty when
    /// the scope starts past the end of the document or ends before it starts.
    pub fn pages(&self, page_count: u32) -> Range<u32> {
        let first = self.start.page.min(page_count);
        let past_last = self.end.page.saturating_add(u32::from(self.end.y > 0.0));
        let past_last = past_last.min(page_count);
        if first >= past_last {
            return 0..0;
        }
        first..past_last
    }

    /// Whether a thing on `page` whose bottom edge is at height `y` starts inside the scope.
    pub fn contains(&self, page: u32, y: f32) -> bool {
        cmp_place(page, y, &self.start).is_ge() && cmp_place(page, y, &self.end).is_lt()
    }

    /// Whether the match starts inside the scope.
    pub fn contains_match(&self, m: &SearchMatch) -> bool {
        let y = m.rects.first().map_or(0.0, |r| r.y1);
        self.contains(m.page, y)
    }
}

/// One thing the user can pick as the scope of a search.
#[derive(Clone, Debug, PartialEq)]
pub struct ScopeChoice {
    /// The index of the outline item the scope is the section of; `None` for the whole document.
    pub item: Option<u32>,
    /// The title of the section (trimmed). Empty for the whole document.
    pub title: String,
    /// The titles from the top level down to this section. Empty for the whole document.
    pub path: Vec<String>,
    /// The scope; `None` for the whole document.
    pub scope: Option<SearchScope>,
}

impl ScopeChoice {
    /// The whole document.
    pub fn whole_document() -> ScopeChoice {
        ScopeChoice {
            item: None,
            title: String::new(),
            path: Vec::new(),
            scope: None,
        }
    }

    /// The section `idx` of `outline` in a document of `page_count` pages. `None` when the item
    /// does not lead anywhere in the document.
    pub fn section(outline: &Outline, idx: u32, page_count: u32) -> Option<ScopeChoice> {
        let scope = section_scope(outline, idx, page_count)?;
        let item = outline.items.get(idx as usize)?;
        Some(ScopeChoice {
            item: Some(idx),
            title: item.title.trim().to_owned(),
            path: outline
                .path_titles(idx)
                .into_iter()
                .map(|t| t.trim().to_owned())
                .collect(),
            scope: Some(scope),
        })
    }
}

/// The place where the document ends, as the end of a [`SearchScope`].
pub fn document_end(page_count: u32) -> Location {
    Location::new(page_count, 0.0, 0.0)
}

/// The scope of the section `idx`: from the place its entry points to up to the start of the next
/// entry that is as deep or less deep (the end of the document when there is none). Entries that
/// lead nowhere in the document, or that lie before the start (a table of contents that is out of
/// order), are passed over when looking for the end. `None` when the item has no place.
pub fn section_scope(outline: &Outline, idx: u32, page_count: u32) -> Option<SearchScope> {
    let item = outline.items.get(idx as usize)?;
    let start = item.target?;
    let end = outline
        .items
        .iter()
        .skip(idx as usize + 1)
        .filter(|next| next.depth <= item.depth)
        .filter_map(|next| next.target)
        .find(|t| cmp_place(t.page, t.y, &start).is_gt())
        .unwrap_or_else(|| document_end(page_count));
    Some(SearchScope { start, end })
}

/// What can be picked as the scope at `at`: the whole document first, then the section `at` is in
/// and each section above it, the top-level chapter first and the deepest section last. Sections
/// that lead nowhere are left out. Without a table of contents, or before its first entry, only
/// the whole document is there.
pub fn scope_choices(outline: &Outline, at: Location, page_count: u32) -> Vec<ScopeChoice> {
    let mut out = vec![ScopeChoice::whole_document()];
    let Some(current) = outline.current(at) else {
        return out;
    };
    let mut chain = outline.ancestors(current);
    chain.reverse();
    chain.push(current);
    out.extend(
        chain
            .into_iter()
            .filter_map(|idx| ScopeChoice::section(outline, idx, page_count)),
    );
    out
}

#[cfg(test)]
mod tests;
