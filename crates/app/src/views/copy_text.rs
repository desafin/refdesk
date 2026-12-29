//! Copying places and sections as text (LINK-15, SEL-5).
//!
//! * The place a reader is at, as `path#page=N` — the form `refdesk file.pdf#page=N` opens
//!   ([`location_text`]) — and as a citation line, "file.pdf, p. 87 — 7 Functional specification
//!   › 7.3 State management" ([`citation_text`]).
//! * The text of a section or of a whole chapter: the range comes from the table of contents
//!   (`refdesk_core::scope_choices`, the same ranges the search bar offers), the text is made
//!   with the rules of a selection copy ([`COPY_OPTIONS`]). The pages may not have their text
//!   extracted yet, so a background thread makes it ([`start_range_copy`]); the next frame puts
//!   it on the clipboard and tells the user how much was copied ([`finish_pending`]).
//! * The selected text of a view ([`copy_selection`], SEL-2), at once or, when the text of a page
//!   is not there yet, in the same way.
//!
//! What is decided is plain code, tested without a window (rule R-10); the functions that take
//! the application state only look things up and call those.

use std::path::Path;
use std::sync::Arc;

use refdesk_core::{
    DocumentHandle, Location, Outline, PageText, ScopeChoice, SearchScope, Selection, Side,
    TextPos, scope_choices, selection_text,
};

use crate::action::{Action, dispatch};
use crate::i18n::tr;
use crate::panels::breadcrumb::SEPARATOR;
use crate::panels::toc::reading_location;
use crate::state::{AppState, PdfTab, Tab, TabId};
use crate::task::{Background, Poll, take_finished};
use crate::views::links::page_label;
use crate::views::selection::{COPY_OPTIONS, CopyText, start_copy};

/// A range of more than this many pages is copied all the same, and the notice says how many
/// pages it was.
pub const LONG_RANGE_PAGES: u32 = 200;

// ------------------------------------------------------------------------------------------------
// The place as text
// ------------------------------------------------------------------------------------------------

/// The place the section path line shows: the quarter-height line of the viewport of `pdf`
/// ([`reading_location`]), the one the table of contents panel marks as the current section.
pub fn reading_place(pdf: &PdfTab) -> Location {
    reading_location(pdf.view.anchor, pdf.ui.layout(), pdf.ui.viewport().h)
}

/// The place a copy of "where I am" refers to: where the selection starts when there is one
/// (`text_of` gives the text of a page if it is there already, to find the height of the first
/// selected character), else [`reading_place`].
pub fn place_of(pdf: &PdfTab, text_of: impl Fn(u32) -> Option<Arc<PageText>>) -> Location {
    let Some(sel) = pdf.ui.selection.active() else {
        return reading_place(pdf);
    };
    let (start, _) = sel.ordered();
    // The bottom edge of the character, like the places of search matches and sections.
    let (x, y) = text_of(start.page)
        .and_then(|text| {
            text.chars
                .get(start.ch as usize)
                .or_else(|| text.chars.last())
                .map(|c| c.quad.bounds())
        })
        .map_or((0.0, 0.0), |b| (b.x0, b.y1));
    Location::new(start.page, x, y)
}

/// `path#page=N` for the zero-based `page`: the argument that opens the document at that page
/// (`cli::parse` reads it back). The path is written as it is, without quoting, so it may hold
/// blanks, `#` and any text. A path that is not valid UTF-8 cannot be written; its invalid
/// bytes become U+FFFD and the text does not open that file.
pub fn location_text(path: &Path, page: u32) -> String {
    format!("{}#page={}", path.to_string_lossy(), u64::from(page) + 1)
}

/// The words of a title on one line.
fn one_line(title: &str) -> String {
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `file name, p. label — section › section`. The section path is left out when it is empty.
pub fn citation_text(file_name: &str, page_label: &str, section_path: &[&str]) -> String {
    let mut out = format!("{file_name}, p. {page_label}");
    let path: Vec<String> = section_path.iter().map(|t| one_line(t)).collect();
    if !path.is_empty() {
        out.push_str(" — ");
        out.push_str(&path.join(&format!(" {SEPARATOR} ")));
    }
    out
}

// ------------------------------------------------------------------------------------------------
// The text of a range
// ------------------------------------------------------------------------------------------------

/// Which part of the section path a range copy takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The deepest section the place is in.
    Section,
    /// The top-level chapter the place is in.
    Chapter,
}

/// The range of the section or the chapter at `at`: the last, or the first, step of
/// `scope_choices` after "whole document". `None` before the first section and without an outline.
pub fn choice_at(
    outline: &Outline,
    at: Location,
    page_count: u32,
    part: Part,
) -> Option<ScopeChoice> {
    let mut steps = scope_choices(outline, at, page_count).into_iter().skip(1);
    match part {
        Part::Chapter => steps.next(),
        Part::Section => steps.last(),
    }
}

/// Where in the text of a page the height `y` falls: the first character of the first line (in
/// reading order) whose bottom edge is at `y` or below, or the end of the text when there is no
/// such line.
fn char_at_height(text: &PageText, y: f32) -> u32 {
    text.lines
        .iter()
        .find(|line| line.bounds.y1 >= y)
        .map_or(text.chars.len() as u32, |line| line.chars.start)
}

/// The selection that covers `scope` in a document of `page_count` pages, with the ends cut where
/// the first and the last page of the scope reach the heights of its places. `texts` gives the
/// text of a page. `None` when the scope holds no page.
///
/// The cut is made along the reading order, so on a page of several columns the text of the
/// columns that come before a heading in reading order but lie below it is cut as well.
pub fn scope_selection(
    scope: &SearchScope,
    page_count: u32,
    texts: impl Fn(u32) -> Option<Arc<PageText>>,
) -> Option<Selection> {
    let pages = scope.pages(page_count);
    if pages.is_empty() {
        return None;
    }
    let (first, last) = (pages.start, pages.end - 1);
    let start_ch = texts(first).map_or(0, |t| char_at_height(&t, scope.start.y));
    // An end past the last page of the scope (the end of the document, or the top of the page
    // after it) takes the last page whole.
    let end_ch = if scope.end.page > last {
        u32::MAX
    } else {
        texts(last).map_or(u32::MAX, |t| char_at_height(&t, scope.end.y))
    };
    let end_ch = if first == last {
        end_ch.max(start_ch)
    } else {
        end_ch
    };
    Some(Selection {
        anchor: TextPos {
            page: first,
            ch: start_ch,
        },
        focus: TextPos {
            page: last,
            ch: end_ch,
        },
    })
}

/// The text of `scope`, made like a selection copy.
pub fn scope_text(
    scope: &SearchScope,
    page_count: u32,
    texts: impl Fn(u32) -> Option<Arc<PageText>>,
) -> String {
    match scope_selection(scope, page_count, &texts) {
        Some(sel) => selection_text(&sel, &texts, COPY_OPTIONS),
        None => String::new(),
    }
}

/// A number with a comma between the thousands: 12345 → "12,345".
pub fn group_digits(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The notice after a range copy: "title — 12,345 characters copied", with the number of pages
/// when the range was longer than [`LONG_RANGE_PAGES`].
pub fn copied_notice(title: &str, chars: usize, pages: u32) -> String {
    let key = if pages > LONG_RANGE_PAGES {
        "status.range_copied_pages"
    } else {
        "status.range_copied"
    };
    tr(key)
        .replace("{title}", &one_line(title))
        .replace("{chars}", &group_digits(chars))
        .replace("{pages}", &pages.to_string())
}

// ------------------------------------------------------------------------------------------------
// The background copy
// ------------------------------------------------------------------------------------------------

/// A range copy that the background thread has finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finished {
    /// The title of the section.
    pub title: String,
    /// The text; empty when the range holds no text.
    pub text: String,
    /// How many pages the range covers.
    pub pages: u32,
}

/// A range copy: `None` when the document was reloaded in the meantime (R-7).
pub type RangeCopy = Background<Option<Finished>>;

/// Makes the text of the range in `choice` on a background thread (the pages whose text is not
/// extracted yet are waited for there, rule R-1), for [`finish_pending`] to take. A document
/// that was reloaded meanwhile makes nothing (R-7). `None` when there is nothing to start: the
/// document is not open, or the choice has no range.
pub fn start_range_copy(
    doc: &DocumentHandle,
    choice: &ScopeChoice,
    ctx: &egui::Context,
) -> Option<RangeCopy> {
    let (scope, info) = (choice.scope?, doc.info()?);
    let page_count = u32::try_from(info.page_sizes.len()).unwrap_or(u32::MAX);
    let generation = info.generation;
    let title = choice.title.clone();
    let doc = doc.clone();
    Some(Background::spawn("copy-range", ctx, move || {
        let pages = scope.pages(page_count);
        let mut have: Vec<(u32, Option<Arc<PageText>>)> = Vec::new();
        for page in pages.clone() {
            match doc.page_text_wait(page) {
                Ok(text) => have.push((page, Some(text))),
                Err(e) => log::warn!("copy: no text for page {page}: {e}"),
            }
        }
        if doc.info().map(|i| i.generation) != Some(generation) {
            log::debug!("copy: the document was reloaded, text dropped");
            return None;
        }
        let text = scope_text(&scope, page_count, |p| {
            have.iter()
                .find(|(n, _)| *n == p)
                .and_then(|(_, t)| t.clone())
        });
        Some(Finished {
            title,
            text,
            pages: pages.end - pages.start,
        })
    }))
}

/// Puts what the copy threads finished on the clipboard and tells the user, once per frame
/// (called by `dispatch_queued`).
pub fn finish_pending(state: &mut AppState, ctx: &egui::Context) {
    finish_selection_copies(state, ctx);
    for done in take_finished(&mut state.range_copies).into_iter().flatten() {
        let chars = done.text.chars().count();
        let notice = if chars == 0 {
            tr("status.range_empty").replace("{title}", &one_line(&done.title))
        } else {
            ctx.copy_text(done.text);
            copied_notice(&done.title, chars, done.pages)
        };
        dispatch(state, Action::ShowNotice(notice), ctx);
    }
}

// ------------------------------------------------------------------------------------------------
// The selected text
// ------------------------------------------------------------------------------------------------

/// A selection copy whose text a background thread makes. The application keeps it, not the
/// view: the text goes to the clipboard even when the view is closed or hidden by then.
#[derive(Debug)]
pub struct SelectionCopy {
    /// The tab that announces the copy.
    tab: TabId,
    /// Its side, for a comparison tab.
    side: Option<Side>,
    task: Background<Option<String>>,
}

/// The view `tab` shows, or the one on `side` of a comparison tab.
fn view_mut(state: &mut AppState, tab: TabId, side: Option<Side>) -> Option<&mut PdfTab> {
    match (state.tabs.get_mut(tab)?, side) {
        (Tab::Pdf(pdf), None) => Some(pdf),
        (Tab::Diff(diff), Some(side)) => Some(diff.side_mut(side)),
        _ => None,
    }
}

/// `CopySelection`: copies the selected text of a PDF tab (of the side in use for a comparison
/// tab) to the clipboard and announces how much was copied. Does nothing without a selection. A
/// selection that spans pages whose text is not there yet is copied once a background thread has
/// it (R-1).
pub fn copy_selection(state: &mut AppState, tab: TabId, ctx: &egui::Context) {
    // A comparison tab copies from the side in use.
    let side = match state.tabs.get(tab) {
        Some(Tab::Diff(diff)) => Some(diff.active),
        _ => None,
    };
    let Some((sel, doc)) =
        view_mut(state, tab, side).and_then(|pdf| Some((pdf.ui.selection.active()?, pdf.doc)))
    else {
        return;
    };
    let Some(doc) = state.docs.get(doc) else {
        return;
    };
    match start_copy(doc, sel, ctx) {
        CopyText::Now(text) => selection_copied(state, tab, side, text, ctx),
        CopyText::Later(task) => state
            .selection_copies
            .push(SelectionCopy { tab, side, task }),
    }
}

/// Puts the text of a selection on the clipboard; its view, when it is still there, says so.
fn selection_copied(
    state: &mut AppState,
    tab: TabId,
    side: Option<Side>,
    text: String,
    ctx: &egui::Context,
) {
    let chars = text.chars().count();
    if chars > 0 {
        ctx.copy_text(text);
        if let Some(pdf) = view_mut(state, tab, side) {
            pdf.ui.selection.announce_copy(chars);
        }
    }
    ctx.request_repaint();
}

fn finish_selection_copies(state: &mut AppState, ctx: &egui::Context) {
    let mut done = Vec::new();
    state.selection_copies.retain_mut(|copy| {
        match copy.task.poll() {
            Poll::Running => return true,
            Poll::Done(text) => done.extend(text.map(|text| (copy.tab, copy.side, text))),
            Poll::Gone => {}
        }
        false
    });
    for (tab, side, text) in done {
        selection_copied(state, tab, side, text, ctx);
    }
}

// ------------------------------------------------------------------------------------------------
// The commands
// ------------------------------------------------------------------------------------------------

/// The focused view has a table of contents that leads somewhere: what "copy section text" and
/// "find in chapter" need.
pub fn has_sections(state: &AppState, tab: TabId) -> bool {
    state
        .tabs
        .pdf(tab)
        .and_then(|pdf| state.docs.get(pdf.doc))
        .and_then(|doc| doc.info())
        .is_some_and(|info| info.outline.items.iter().any(|i| i.target.is_some()))
}

/// Copies `text` and says so in the status bar.
fn copy_and_tell(state: &mut AppState, ctx: &egui::Context, text: String) {
    ctx.copy_text(text.clone());
    let notice = tr("status.copied_text").replace("{}", &text);
    dispatch(state, Action::ShowNotice(notice), ctx);
}

/// "Copy Location": `path#page=N` of the place of the view `tab` ([`place_of`]).
pub fn copy_location(state: &mut AppState, tab: TabId, ctx: &egui::Context) {
    let Some(pdf) = state.tabs.pdf(tab) else {
        return;
    };
    let Some(doc) = state.docs.get(pdf.doc) else {
        return;
    };
    let place = place_of(pdf, |p| doc.page_text(p));
    let text = location_text(doc.path(), place.page);
    copy_and_tell(state, ctx, text);
}

/// "Copy Citation": `file, p. label — section path` of the place of the view `tab`.
pub fn copy_citation(state: &mut AppState, tab: TabId, ctx: &egui::Context) {
    let Some(pdf) = state.tabs.pdf(tab) else {
        return;
    };
    let Some(doc) = state.docs.get(pdf.doc) else {
        return;
    };
    let Some(info) = doc.info() else {
        return;
    };
    let place = place_of(pdf, |p| doc.page_text(p));
    let label = page_label(place.page, &info.page_labels);
    let path = info
        .outline
        .current(place)
        .map(|idx| info.outline.path_titles(idx))
        .unwrap_or_default();
    let file = doc
        .path()
        .file_name()
        .map_or_else(|| doc.path().to_string_lossy(), |n| n.to_string_lossy());
    let text = citation_text(&file, &label, &path);
    copy_and_tell(state, ctx, text);
}

/// Starts the copy of a range and says so when there is nothing to copy.
fn copy_range(
    state: &mut AppState,
    ctx: &egui::Context,
    doc: &DocumentHandle,
    choice: Option<ScopeChoice>,
) {
    let copy = choice.and_then(|choice| start_range_copy(doc, &choice, ctx));
    match copy.filter(|copy| copy.start_error().is_none()) {
        Some(copy) => state.range_copies.push(copy),
        None => dispatch(
            state,
            Action::ShowNotice(tr("status.no_section").into()),
            ctx,
        ),
    }
}

/// "Copy Section Text" and "Copy Chapter Text": the text of the section or the chapter the view
/// `tab` is in.
pub fn copy_section_text(state: &mut AppState, tab: TabId, part: Part, ctx: &egui::Context) {
    let Some(pdf) = state.tabs.pdf(tab) else {
        return;
    };
    let Some(doc) = state.docs.get(pdf.doc).cloned() else {
        return;
    };
    let Some(info) = doc.info() else {
        return;
    };
    let page_count = u32::try_from(info.page_sizes.len()).unwrap_or(u32::MAX);
    let choice = choice_at(&info.outline, reading_place(pdf), page_count, part);
    copy_range(state, ctx, &doc, choice);
}

/// "Copy Text of This Section" in the table of contents: the text of outline item `item`.
pub fn copy_outline_item_text(state: &mut AppState, tab: TabId, item: u32, ctx: &egui::Context) {
    let Some(pdf) = state.tabs.pdf(tab) else {
        return;
    };
    let Some(doc) = state.docs.get(pdf.doc).cloned() else {
        return;
    };
    let Some(info) = doc.info() else {
        return;
    };
    let page_count = u32::try_from(info.page_sizes.len()).unwrap_or(u32::MAX);
    let choice = ScopeChoice::section(&info.outline, item, page_count);
    copy_range(state, ctx, &doc, choice);
}

#[cfg(test)]
mod tests;
