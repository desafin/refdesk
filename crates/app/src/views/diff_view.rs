//! The comparison view (WP-62; `docs/SPEC.md` DIFF-1, DIFF-3, DIFF-4, part of DIFF-5;
//! `docs/ARCHITECTURE.md` §4.9).
//!
//! A comparison tab holds two ordinary PDF views (each a [`PdfTab`] with its own `ViewState`
//! and `PdfViewUiState`) side by side: the older document on the left, the newer on the right.
//! Both are drawn with [`pdf_view::show`] unchanged; the marks of the [`DiffResult`] are painted
//! on top, placed with the view's layout and scroll offset.
//!
//! The comparison itself runs in a [`DiffJob`] on its own thread (rule R-1). A finished result
//! carries the document generations it was computed from; once a document is reloaded the marks
//! are hidden and the view offers to compare again (rule R-7).
//!
//! The decisions are plain functions tested without egui (rule R-10): where a mark lands on the
//! screen ([`mark_rects`], [`change_bar`]), its colors ([`mark_fill`]), which change is the next
//! or previous one ([`pick_change`], [`reading_pos`]) and where the other side scrolls to
//! ([`place_scroll`], [`DiffTab::follow`]). The egui part draws and reads the pointer.
//!
//! WP-63 adds the change list on the right of the tab (DIFF-5) and a position strip beside the
//! scroll bar of each view (DIFF-7). Both are built in `panels::changes`; this file only gives
//! them their place: the panel is a right-hand side panel of the tab, and each side reserves a
//! strip of [`STRIP_WIDTH`] next to its view, so `pdf_view` is not touched.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::{Color32, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use refdesk_core::diff::{MAX_MARGIN, MarginSide, Margins};
use refdesk_core::{
    DiffJob, DiffOptions, DiffResult, DocStatus, DocumentHandle, DocumentInfo, Location, Mark,
    MarkKind, Notifier, Outline, PageLayout, Point, Rect, SessionTab, Side, Size, ViewState,
};

use crate::action::Action;
use crate::commands;
use crate::i18n::tr;
use crate::panels::changes::{self, ChangesState, Overview, PanelContent, STRIP_WIDTH};
use crate::state::{AppState, DocId, DocStore, PdfTab, TabId};
use crate::views::pdf_view::{self, PdfViewUiState, ViewContext, anchor_at};

/// The reference line of synchronized scrolling, as a fraction of the viewport height from its
/// top: the two documents are aligned at this line (DIFF-4).
pub const SYNC_LINE: f32 = 0.25;

/// Where a change is placed when moving to it, as a fraction of the viewport height (DIFF-5).
pub const CHANGE_LINE: f32 = 1.0 / 3.0;

/// Where a click on a position strip puts the clicked place, as a fraction of the viewport
/// height from its top: the middle.
const STRIP_LINE: f32 = 0.5;

/// Two positions closer than this (pt) count as the same place when looking for the next change.
const NAV_TOLERANCE: f64 = 1.0;

/// Width of the bar beside removed and added marks, and its distance from the mark (logical
/// pixels).
const BAR_WIDTH: f32 = 3.0;
const BAR_GAP: f32 = 2.0;

/// The space between the two views (logical pixels).
const SPLIT_GAP: f32 = 4.0;

/// What a finished comparison gave: the differences, or why there are none.
pub type Outcome = Result<Arc<DiffResult>, String>;

/// The other side.
pub fn other(side: Side) -> Side {
    match side {
        Side::Left => Side::Right,
        Side::Right => Side::Left,
    }
}

/// The part of a pair that belongs to `side`.
pub fn pick<T: Copy>(pair: (T, T), side: Side) -> T {
    match side {
        Side::Left => pair.0,
        Side::Right => pair.1,
    }
}

// ------------------------------------------------------------------------------------------------
// The tab
// ------------------------------------------------------------------------------------------------

/// A comparison tab (`Tab::Diff`).
#[derive(Clone, Debug)]
pub struct DiffTab {
    /// The older document and its view.
    pub left: PdfTab,
    /// The newer document and its view.
    pub right: PdfTab,
    /// What the comparison ignores.
    pub options: DiffOptions,
    /// The running comparison. Shared only so the tab stays `Clone`; dropping the last
    /// reference cancels it.
    pub job: Option<Arc<DiffJob>>,
    /// The finished comparison. `None` while one runs, and after a cancel.
    pub outcome: Option<Outcome>,
    /// Scrolling one side moves the other to the corresponding place (DIFF-4).
    pub sync_scroll: bool,
    /// The change moved to last (index into `DiffResult::changes`).
    pub current: Option<usize>,
    /// The side the pointer was over last; it drives synchronized scrolling and takes the keys.
    pub active: Side,
    /// A short message for the band (an i18n key), such as "this is the last change".
    pub notice: Option<&'static str>,
    /// The change list on the right of the tab (DIFF-5) and what the position strips draw from.
    pub changes: ChangesState,
    /// The excluded margins as the controls show them, which may be ahead of
    /// `options.margins` while one is being dragged (DIFF-11).
    pub margins: MarginEdit,
    /// Keep a thin line at the edge of the excluded margins while the options are closed.
    pub margin_guides: bool,
    /// The reference locations ([`SYNC_LINE`]) of both sides as of the last frame, to see which
    /// side moved. `None` until both views are laid out.
    last_ref: Option<(Location, Location)>,
    /// The view anchors right after the last move to a change: while the views are still there,
    /// next/previous continue from that change instead of from the position.
    nav_anchor: Option<(Location, Location)>,
}

/// Where a comparison tab is, as shown in its band.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// Comparing; the progress from 0.0 to 1.0.
    Running(f32),
    /// The user cancelled the comparison.
    Cancelled,
    /// The documents could not be compared.
    Failed(String),
    /// A document changed since the result was computed (rule R-7).
    Stale,
    /// The result, valid for the documents as they are.
    Done(Arc<DiffResult>),
}

/// What moving to the next or previous change did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavOutcome {
    /// Both views moved to this change.
    Moved(usize),
    /// There is no change further in that direction; nothing moved.
    AtEnd,
    /// The documents have no differences.
    NoChanges,
}

/// A view of a document for one side of a comparison, at the top of the document.
pub fn side_tab(doc: DocId, path: PathBuf) -> PdfTab {
    PdfTab {
        doc,
        view: ViewState::new(path),
        ui: PdfViewUiState::default(),
        toc: Box::default(),
        preview: false,
    }
}

impl DiffTab {
    /// A comparison of two views that has not started yet (see [`DiffTab::start`]).
    pub fn new(left: PdfTab, right: PdfTab) -> DiffTab {
        DiffTab {
            left,
            right,
            options: DiffOptions::default(),
            job: None,
            outcome: None,
            sync_scroll: true,
            current: None,
            active: Side::Left,
            notice: None,
            changes: ChangesState::default(),
            margins: MarginEdit::new(Margins::default()),
            margin_guides: true,
            last_ref: None,
            nav_anchor: None,
        }
    }

    /// The view of one side.
    pub fn side(&self, side: Side) -> &PdfTab {
        match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        }
    }

    /// The view of one side, for changing it.
    pub fn side_mut(&mut self, side: Side) -> &mut PdfTab {
        match side {
            Side::Left => &mut self.left,
            Side::Right => &mut self.right,
        }
    }

    /// The documents compared, left then right (the same id twice for a file compared with
    /// itself).
    pub fn docs(&self) -> [DocId; 2] {
        [self.left.doc, self.right.doc]
    }

    /// Starts (or restarts) comparing the two documents with the current options. A previous
    /// run is cancelled and its result dropped.
    pub fn start(&mut self, docs: &DocStore, notifier: Notifier) {
        self.job = None;
        self.outcome = None;
        self.current = None;
        self.nav_anchor = None;
        self.notice = None;
        match (docs.get(self.left.doc), docs.get(self.right.doc)) {
            (Some(left), Some(right)) => {
                let job = DiffJob::start(left.clone(), right.clone(), self.options, notifier);
                self.job = Some(Arc::new(job));
            }
            _ => self.outcome = Some(Err(tr("diff.no_document").to_owned())),
        }
    }

    /// Stops the running comparison. The band then offers to compare again.
    pub fn cancel(&mut self) {
        if self.job.take().is_some() {
            self.outcome = None;
        }
    }

    /// Takes the result of a finished comparison into the tab. Returns whether it arrived now.
    pub fn poll(&mut self) -> bool {
        let Some(outcome) = self.job.as_ref().and_then(|job| job.result()) else {
            return false;
        };
        self.job = None;
        self.outcome = Some(outcome);
        true
    }

    /// The result, if there is one (it may be stale; see [`DiffTab::fresh_result`]).
    pub fn result(&self) -> Option<&Arc<DiffResult>> {
        self.outcome.as_ref().and_then(|o| o.as_ref().ok())
    }

    /// Where the comparison is.
    pub fn phase(&self, docs: &DocStore) -> Phase {
        if let Some(job) = &self.job {
            return Phase::Running(job.progress());
        }
        match &self.outcome {
            None => Phase::Cancelled,
            Some(Err(message)) => Phase::Failed(message.clone()),
            Some(Ok(result)) => {
                if current_generations(self, docs) == Some(result.generations) {
                    Phase::Done(Arc::clone(result))
                } else {
                    Phase::Stale
                }
            }
        }
    }

    /// The result when it still describes the documents as they are now.
    pub fn fresh_result(&self, docs: &DocStore) -> Option<Arc<DiffResult>> {
        match self.phase(docs) {
            Phase::Done(result) => Some(result),
            _ => None,
        }
    }

    /// Changes the options and compares again when they differ from the current ones.
    pub fn set_options(&mut self, options: DiffOptions, docs: &DocStore, notifier: Notifier) {
        let mut options = options;
        options.margins = options.margins.clamped();
        if options != self.options {
            self.options = options;
            self.margins.follow(options.margins);
            self.start(docs, notifier);
        }
    }

    /// Makes `margins` the excluded margins before the first comparison (a new tab starts with
    /// the ones used last). They are limited to the allowed range.
    pub fn start_with_margins(&mut self, margins: Margins) {
        let margins = margins.snapped();
        self.options.margins = margins;
        self.margins = MarginEdit::new(margins);
    }

    /// The excluded margins to compare with now, if the controls moved on from the ones in use:
    /// see [`MarginEdit::due`]. `now` is the time of the frame in seconds.
    pub fn margins_due(&self, now: f64) -> Option<Margins> {
        self.margins.due(self.options.margins, now)
    }

    /// Exchanges the two sides (older becomes newer) and compares again.
    pub fn swap(&mut self, docs: &DocStore, notifier: Notifier) {
        std::mem::swap(&mut self.left, &mut self.right);
        self.active = other(self.active);
        self.last_ref = None;
        self.start(docs, notifier);
    }

    /// Turns synchronized scrolling on or off. Turning it on aligns the other side with the
    /// active one at once.
    pub fn set_sync(&mut self, on: bool, result: Option<&DiffResult>) {
        self.sync_scroll = on;
        if on {
            self.follow(self.active, result, true);
        }
    }

    /// The reference locations ([`SYNC_LINE`]) of both views; `None` until both are laid out.
    pub fn reference_points(&self) -> Option<(Location, Location)> {
        let at = |tab: &PdfTab| {
            tab.ui
                .layout()
                .map(|layout| ref_location(layout, tab.ui.scroll(), tab.ui.viewport(), SYNC_LINE))
        };
        Some((at(&self.left)?, at(&self.right)?))
    }

    /// Synchronized scrolling for one frame, after the `driver` side has taken its input: when
    /// the driver's reference location moved since the last frame (or `force`), the other side
    /// scrolls so that the corresponding location ([`DiffResult::map_location`]) is at the same
    /// height. Only the driver moves the other side, so the two never push each other back and
    /// forth. Returns whether the other side moved. Does nothing (but remember the positions)
    /// while synchronized scrolling is off or there is no valid result.
    pub fn follow(&mut self, driver: Side, result: Option<&DiffResult>, force: bool) -> bool {
        let now = self.reference_points();
        let mut moved = false;
        if let (true, Some(result), Some(now)) = (self.sync_scroll, result, now) {
            let driver_moved = self
                .last_ref
                .is_some_and(|last| pick(last, driver) != pick(now, driver));
            if driver_moved || force {
                let target = result.map_location(driver, pick(now, driver));
                let follower = self.side_mut(other(driver));
                if let Some(layout) = follower.ui.layout() {
                    let viewport = follower.ui.viewport();
                    let to =
                        place_scroll(layout, target, viewport, SYNC_LINE, follower.ui.scroll().x);
                    let before = follower.ui.scroll();
                    follower.ui.scroll_to(to);
                    follower.ui.commit(&mut follower.view);
                    moved = follower.ui.scroll() != before;
                }
            }
        }
        self.last_ref = self.reference_points();
        moved
    }

    /// With synchronized scrolling, gives the other side the zoom the `driver` has (DIFF-4) and
    /// lays it out again at once. `info` is the other side's document. Returns whether the zoom
    /// changed.
    pub fn sync_zoom(&mut self, driver: Side, info: Option<&DocumentInfo>) -> bool {
        let zoom = self.side(driver).view.zoom;
        let follower = self.side_mut(other(driver));
        if follower.view.zoom == zoom {
            return false;
        }
        follower.view.zoom = zoom;
        if let Some(info) = info {
            let viewport = follower.ui.viewport();
            follower.ui.sync(
                &follower.view,
                &info.page_sizes,
                info.kind,
                info.generation,
                viewport,
            );
            follower.ui.commit(&mut follower.view);
        }
        true
    }

    /// Moves both views to the next (`forward`) or previous change, counted from where the
    /// active view is now, or from the change moved to last while the views are still there.
    /// At either end nothing moves and a notice says so.
    pub fn go_to_change(&mut self, result: &DiffResult, forward: bool) -> NavOutcome {
        if result.changes.is_empty() {
            self.notice = Some("diff.no_changes");
            return NavOutcome::NoChanges;
        }
        let side = self.active;
        let sizes = page_sizes(result, side);
        let anchors: Vec<f64> = result
            .changes
            .iter()
            .map(|c| stacked_y(sizes, pick(c.anchor, side)))
            .collect();
        let at_current = self.nav_anchor.is_some()
            && self.nav_anchor == Some((self.left.view.anchor, self.right.view.anchor));
        let tab = self.side(side);
        let pos = match tab.ui.layout() {
            Some(layout) => reading_pos(
                layout,
                tab.ui.scroll(),
                tab.ui.viewport(),
                CHANGE_LINE,
                sizes,
            ),
            // Not drawn yet: it shows its anchor at the top.
            None if tab.view.anchor == Location::default() => f64::NEG_INFINITY,
            None => stacked_y(sizes, tab.view.anchor),
        };
        let at = if at_current { self.current } else { None };
        match pick_change(&anchors, pos, at, forward) {
            Some(i) => {
                self.move_to_change(result, i);
                NavOutcome::Moved(i)
            }
            None => {
                self.notice = Some(if forward {
                    "diff.last_change"
                } else {
                    "diff.first_change"
                });
                NavOutcome::AtEnd
            }
        }
    }

    /// Moves both views so that change `index` sits at [`CHANGE_LINE`] on each side (as far as
    /// the document can scroll).
    pub fn move_to_change(&mut self, result: &DiffResult, index: usize) {
        let Some(change) = result.changes.get(index) else {
            return;
        };
        let mut laid_out = true;
        for side in [Side::Left, Side::Right] {
            let loc = pick(change.anchor, side);
            let tab = self.side_mut(side);
            match tab.ui.layout() {
                Some(layout) => {
                    let to = place_scroll(
                        layout,
                        loc,
                        tab.ui.viewport(),
                        CHANGE_LINE,
                        tab.ui.scroll().x,
                    );
                    tab.ui.scroll_to(to);
                    tab.ui.commit(&mut tab.view);
                }
                None => {
                    // Not laid out yet: show the place at the top; the view scrolls there when
                    // it is first drawn.
                    tab.view.anchor = Location::new(loc.page, 0.0, loc.y);
                    laid_out = false;
                }
            }
        }
        self.current = Some(index);
        self.notice = None;
        self.nav_anchor = laid_out.then_some((self.left.view.anchor, self.right.view.anchor));
        // Both sides were placed on purpose: the next frame must not re-align them.
        self.last_ref = self.reference_points();
    }

    /// The tab as stored in the session (`SessionTab::Diff`). `None` when a document is gone.
    #[allow(dead_code)] // used by session saving (a later work package)
    pub fn to_session(&self, docs: &DocStore) -> Option<SessionTab> {
        Some(SessionTab::Diff {
            left: docs.get(self.left.doc)?.path().to_path_buf(),
            right: docs.get(self.right.doc)?.path().to_path_buf(),
        })
    }
}

/// Scrolls a view so that `loc` is on the line [`STRIP_LINE`] of its viewport. Returns whether it
/// moved; a view that is not laid out yet does not.
fn center_on(pdf: &mut PdfTab, loc: Location) -> bool {
    let Some(layout) = pdf.ui.layout() else {
        return false;
    };
    let to = place_scroll(
        layout,
        loc,
        pdf.ui.viewport(),
        STRIP_LINE,
        pdf.ui.scroll().x,
    );
    let before = pdf.ui.scroll();
    pdf.ui.scroll_to(to);
    pdf.ui.commit(&mut pdf.view);
    pdf.ui.scroll() != before
}

/// The current generations of both documents, if both are open.
fn current_generations(tab: &DiffTab, docs: &DocStore) -> Option<(u32, u32)> {
    let generation = |id: DocId| docs.get(id)?.info().map(|i| i.generation);
    Some((generation(tab.left.doc)?, generation(tab.right.doc)?))
}

/// The page sizes of one side of a result.
fn page_sizes(result: &DiffResult, side: Side) -> &[Size] {
    match side {
        Side::Left => &result.left_page_sizes,
        Side::Right => &result.right_page_sizes,
    }
}

// ------------------------------------------------------------------------------------------------
// Decisions (pure)
// ------------------------------------------------------------------------------------------------

/// The pages stacked one below the other without gaps: the y in pt of `loc` from the top of the
/// document. A page past the end counts as the last; `y` is not clamped.
pub fn stacked_y(sizes: &[Size], loc: Location) -> f64 {
    let page = (loc.page as usize).min(sizes.len().saturating_sub(1));
    let above: f64 = sizes
        .iter()
        .take(page)
        .map(|s| f64::from(s.h.max(0.0)))
        .sum();
    above + f64::from(loc.y)
}

/// The document location on the line `line` (a fraction of the viewport height from its top)
/// of a view.
pub fn ref_location(layout: &PageLayout, scroll: Point, viewport: Size, line: f32) -> Location {
    anchor_at(layout, Point::new(scroll.x, scroll.y + viewport.h * line))
}

/// The scroll offset that puts `loc` on the line `line` of the viewport, keeping the horizontal
/// offset `x`; limited to the valid range.
pub fn place_scroll(
    layout: &PageLayout,
    loc: Location,
    viewport: Size,
    line: f32,
    x: f32,
) -> Point {
    let p = layout.content_pos(loc);
    layout.clamp_scroll(Point::new(x, p.y - viewport.h * line), viewport)
}

/// The position (stacked y, see [`stacked_y`]) next/previous change counts from: the location on
/// the line `line` of the view. A view that cannot scroll further up counts as before everything,
/// one that cannot scroll further down as after everything, so the changes on the first and the
/// last screen are reachable.
pub fn reading_pos(
    layout: &PageLayout,
    scroll: Point,
    viewport: Size,
    line: f32,
    sizes: &[Size],
) -> f64 {
    let max = layout.max_scroll(viewport);
    if scroll.y <= 0.5 {
        f64::NEG_INFINITY
    } else if scroll.y >= max.y - 0.5 {
        f64::INFINITY
    } else {
        stacked_y(sizes, ref_location(layout, scroll, viewport, line))
    }
}

/// The change to move to. `anchors` are the stacked y of every change on the side counted on, in
/// document order; `pos` is the current position on that side. `at` is the change the views
/// still show from the last move: then it is simply the neighbor in the list (several changes may
/// share a place). Otherwise the first change after `pos` (or the last before it). `None` at the
/// end.
pub fn pick_change(anchors: &[f64], pos: f64, at: Option<usize>, forward: bool) -> Option<usize> {
    if let Some(i) = at.filter(|i| *i < anchors.len()) {
        return if forward {
            (i + 1 < anchors.len()).then_some(i + 1)
        } else {
            i.checked_sub(1)
        };
    }
    if forward {
        anchors.iter().position(|y| *y > pos + NAV_TOLERANCE)
    } else {
        anchors.iter().rposition(|y| *y < pos - NAV_TOLERANCE)
    }
}

/// A mark placed on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenMark {
    /// Relative to the top-left corner of the view, in logical pixels.
    pub rect: Rect,
    /// How it is drawn.
    pub kind: MarkKind,
    /// The change it belongs to.
    pub change: u32,
}

/// The marks of the visible pages of a view, placed relative to its top-left corner. Marks of
/// pages outside the viewport, and marks scrolled out of it, are left out. Order is kept, so a
/// page's word marks come after its paragraph marks.
pub fn mark_rects<'m>(
    layout: &PageLayout,
    scroll: Point,
    viewport: Size,
    marks: impl Fn(u32) -> &'m [Mark],
) -> Vec<ScreenMark> {
    let s = layout.scale();
    let mut out = Vec::new();
    for page in layout.visible_pages(scroll, viewport) {
        let page_rect = layout.page_rect(page);
        let (ox, oy) = (page_rect.x0 - scroll.x, page_rect.y0 - scroll.y);
        for mark in marks(page) {
            let rect = Rect::new(
                ox + mark.rect.x0 * s,
                oy + mark.rect.y0 * s,
                ox + mark.rect.x1 * s,
                oy + mark.rect.y1 * s,
            );
            let outside =
                rect.x1 < 0.0 || rect.y1 < 0.0 || rect.x0 > viewport.w || rect.y0 > viewport.h;
            if !outside {
                out.push(ScreenMark {
                    rect,
                    kind: mark.kind,
                    change: mark.change,
                });
            }
        }
    }
    out
}

/// The bar drawn beside a mark so that the kind does not rest on color alone: on the left edge
/// for removed text, on the right edge for added text, none for modifications.
pub fn change_bar(kind: MarkKind, rect: Rect) -> Option<Rect> {
    match kind {
        MarkKind::Removed => Some(Rect::new(
            rect.x0 - BAR_GAP - BAR_WIDTH,
            rect.y0,
            rect.x0 - BAR_GAP,
            rect.y1,
        )),
        MarkKind::Added => Some(Rect::new(
            rect.x1 + BAR_GAP,
            rect.y0,
            rect.x1 + BAR_GAP + BAR_WIDTH,
            rect.y1,
        )),
        MarkKind::ModifiedBlock | MarkKind::ModifiedWord => None,
    }
}

/// The translucent fill of a mark, as unmultiplied RGBA. Pages are drawn on white in both
/// themes (the PDF view paints rendered pages, or white while they render), so one palette
/// serves both: the alpha is low enough that black text under a mark stays readable.
pub fn mark_fill(kind: MarkKind) -> [u8; 4] {
    match kind {
        MarkKind::Removed => [230, 40, 40, 70],
        MarkKind::Added => [30, 170, 60, 70],
        MarkKind::ModifiedBlock => [255, 215, 0, 55],
        MarkKind::ModifiedWord => [245, 120, 0, 110],
    }
}

/// The opaque color of the bar beside a removed or added mark.
pub fn bar_color(kind: MarkKind) -> [u8; 4] {
    match kind {
        MarkKind::Removed => [200, 20, 20, 255],
        MarkKind::Added => [20, 140, 40, 255],
        MarkKind::ModifiedBlock | MarkKind::ModifiedWord => [200, 110, 0, 255],
    }
}

/// The outline of the marks of the current change.
const CURRENT_OUTLINE: [u8; 4] = [30, 90, 220, 255];

/// "3 added · 1 removed · 2 changed".
pub fn counts_text(result: &DiffResult) -> String {
    tr("diff.counts")
        .replace("{added}", &result.added.to_string())
        .replace("{removed}", &result.removed.to_string())
        .replace("{modified}", &result.modified.to_string())
}

/// "2 / 7", or "– / 7" before moving to a change.
pub fn position_text(current: Option<usize>, total: usize) -> String {
    match current.filter(|c| *c < total) {
        Some(c) => format!("{} / {total}", c + 1),
        None => format!("– / {total}"),
    }
}

/// The file name of a path, or the whole path when it has none.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The title of a comparison tab: "Compare: old.pdf ↔ new.pdf".
pub fn tab_title(tab: &DiffTab, docs: &DocStore) -> String {
    let name = |id: DocId| {
        docs.get(id)
            .map(|d| file_name(d.path()))
            .unwrap_or_else(|| tr("tab.unknown").to_owned())
    };
    tr("diff.tab_title")
        .replace("{left}", &name(tab.left.doc))
        .replace("{right}", &name(tab.right.doc))
}

/// The tooltip of a comparison tab: both full paths.
pub fn tab_tooltip(tab: &DiffTab, docs: &DocStore) -> Option<String> {
    let left = docs.get(tab.left.doc)?.path().display().to_string();
    let right = docs.get(tab.right.doc)?.path().display().to_string();
    Some(format!("{left}\n{right}"))
}

/// What the status bar shows for a comparison tab: the phase and the counts.
pub fn status_text(tab: &DiffTab, docs: &DocStore) -> String {
    match tab.phase(docs) {
        Phase::Running(p) => format!("{} {}%", tr("diff.running"), (p * 100.0).round() as u32),
        Phase::Cancelled => tr("diff.cancelled").to_owned(),
        Phase::Failed(message) => tr("diff.failed").replace("{}", &message),
        Phase::Stale => tr("diff.stale").to_owned(),
        Phase::Done(result) => counts_text(&result),
    }
}

// ------------------------------------------------------------------------------------------------
// Excluded margins (DIFF-11)
// ------------------------------------------------------------------------------------------------

/// How long a value dragged in the margin controls must stay as it is before the comparison runs
/// without waiting for the button to be let go (seconds).
pub const MARGIN_SETTLE: f64 = 0.4;

/// The excluded margins as the controls show them. While one is dragged the comparison is not
/// run again: the bands that would be left out are painted on the pages instead, and the
/// comparison runs when the drag ends or the value has stayed put for [`MARGIN_SETTLE`].
#[derive(Clone, Debug, PartialEq)]
pub struct MarginEdit {
    shown: Margins,
    /// When `shown` last changed (seconds).
    changed_at: f64,
    /// A control is being dragged right now (set by the drawing each frame).
    pub dragging: bool,
    /// The options menu with the controls is open (set by the drawing each frame).
    pub open: bool,
}

impl MarginEdit {
    /// Controls showing `margins`, which are the ones in use.
    pub fn new(margins: Margins) -> MarginEdit {
        MarginEdit {
            shown: margins,
            changed_at: 0.0,
            dragging: false,
            open: false,
        }
    }

    /// The margins the controls show.
    pub fn shown(&self) -> Margins {
        self.shown
    }

    /// Sets one side to `ratio` (a fraction of the page, snapped to the control step and
    /// limited to the allowed range). Returns whether the value changed.
    pub fn set(&mut self, side: MarginSide, ratio: f32, now: f64) -> bool {
        let mut next = self.shown;
        next.set(side, ratio);
        self.replace(next.snapped(), now)
    }

    /// Sets every side to 0. Returns whether anything changed.
    pub fn reset(&mut self, now: f64) -> bool {
        self.replace(Margins::default(), now)
    }

    fn replace(&mut self, next: Margins, now: f64) -> bool {
        if next == self.shown {
            return false;
        }
        self.shown = next;
        self.changed_at = now;
        true
    }

    /// The options changed from outside: show the margins now in use.
    pub fn follow(&mut self, applied: Margins) {
        self.shown = applied;
    }

    /// Whether the controls are ahead of the margins `applied` by the comparison.
    pub fn is_pending(&self, applied: Margins) -> bool {
        self.shown != applied
    }

    /// The margins to compare with now: `None` while they are the ones in use (the same values
    /// never compare again) or while a drag is going on and the value moved less than
    /// [`MARGIN_SETTLE`] ago.
    pub fn due(&self, applied: Margins, now: f64) -> Option<Margins> {
        if !self.is_pending(applied) {
            return None;
        }
        (!self.dragging || now - self.changed_at >= MARGIN_SETTLE).then_some(self.shown)
    }

    /// Seconds until a drag that stands still makes [`MarginEdit::due`] answer, when one is
    /// waiting for that.
    pub fn wait(&self, applied: Margins, now: f64) -> Option<f64> {
        (self.is_pending(applied) && self.dragging)
            .then(|| (self.changed_at + MARGIN_SETTLE - now).max(0.0))
    }
}

/// What is painted of the excluded margins on the pages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarginPaint {
    /// The margins to show.
    pub margins: Margins,
    /// Paint the bands pale as well as their edges: the margins are being set.
    pub fill: bool,
}

/// What to paint for a tab: while the controls are ahead of the comparison or the options menu is
/// open, the bands and their edges; otherwise only a thin line at their edges when the guides
/// are on. Nothing when no margin is set.
pub fn margin_paint(edit: &MarginEdit, applied: Margins, guides: bool) -> Option<MarginPaint> {
    let margins = edit.shown();
    if margins.is_zero() {
        return None;
    }
    let fill = edit.is_pending(applied) || edit.open;
    (fill || guides).then_some(MarginPaint { margins, fill })
}

/// A band of an excluded margin placed on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenBand {
    /// Which edge of the page.
    pub side: MarginSide,
    /// Relative to the top-left corner of the view, in logical pixels.
    pub rect: Rect,
}

/// The bands of `margins` on the visible pages of a view, relative to its top-left corner. The
/// fractions apply to each page's own size, so pages of different sizes get proportional bands.
pub fn margin_bands(
    layout: &PageLayout,
    scroll: Point,
    viewport: Size,
    margins: &Margins,
) -> Vec<ScreenBand> {
    let mut out = Vec::new();
    for page in layout.visible_pages(scroll, viewport) {
        let page_rect = layout.page_rect(page);
        let (ox, oy) = (page_rect.x0 - scroll.x, page_rect.y0 - scroll.y);
        let size = Size::new(page_rect.width(), page_rect.height());
        for (side, r) in margins.bands(size) {
            out.push(ScreenBand {
                side,
                rect: Rect::new(ox + r.x0, oy + r.y0, ox + r.x1, oy + r.y1),
            });
        }
    }
    out
}

/// The edge of a band that faces the text: the line that is kept when the controls are closed.
pub fn band_edge(side: MarginSide, rect: Rect) -> (Point, Point) {
    match side {
        MarginSide::Top => (Point::new(rect.x0, rect.y1), Point::new(rect.x1, rect.y1)),
        MarginSide::Bottom => (Point::new(rect.x0, rect.y0), Point::new(rect.x1, rect.y0)),
        MarginSide::Left => (Point::new(rect.x1, rect.y0), Point::new(rect.x1, rect.y1)),
        MarginSide::Right => (Point::new(rect.x0, rect.y0), Point::new(rect.x0, rect.y1)),
    }
}

/// The translucent fill of an excluded band: a pale gray-blue over white pages.
pub const MARGIN_FILL: [u8; 4] = [90, 110, 150, 45];

/// The line along the inner edge of an excluded band.
pub const MARGIN_LINE: [u8; 4] = [70, 100, 190, 190];

/// Keeps `margins` as the ones new comparisons start with (`prefs.json`). A failed save is only
/// logged: the margins still apply until the app ends.
pub fn remember_margins(state: &mut AppState, margins: Margins) {
    if state.prefs.diff_margins == margins {
        return;
    }
    state.prefs.diff_margins = margins;
    if let Some(paths) = &state.paths
        && let Err(err) = state.prefs.save(&paths.prefs_file())
    {
        log::warn!("could not save {}: {err}", paths.prefs_file().display());
    }
}

// ------------------------------------------------------------------------------------------------
// Drawing
// ------------------------------------------------------------------------------------------------

fn color(rgba: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3])
}

fn to_screen(rect: Rect, origin: egui::Pos2) -> egui::Rect {
    egui::Rect::from_min_max(
        origin + vec2(rect.x0, rect.y0),
        origin + vec2(rect.x1, rect.y1),
    )
}

/// Draws a comparison tab: the band, then both views with their marks.
pub fn show(ui: &mut Ui, tab: &mut DiffTab, docs: &DocStore, cx: ViewContext<'_>) {
    let ViewContext {
        tab_id,
        focused,
        textures,
        queue,
    } = cx;
    tab.poll();
    band(ui, tab, docs, tab_id, queue);
    let result = tab.fresh_result(docs);
    prepare_changes(tab, docs, result.as_ref());
    show_changes_panel(ui, tab, docs, tab_id, queue);
    let overview = result.as_ref().and_then(|_| tab.changes.overview());

    let rest = ui.available_rect_before_wrap();
    if rest.width() < 2.0 * SPLIT_GAP || rest.height() < 1.0 {
        return;
    }
    ui.allocate_rect(rest, Sense::hover());
    let mid = rest.center().x;
    let rect_of = |side: Side| match side {
        Side::Left => egui::Rect::from_min_max(rest.min, pos2(mid - SPLIT_GAP / 2.0, rest.max.y)),
        Side::Right => egui::Rect::from_min_max(pos2(mid + SPLIT_GAP / 2.0, rest.min.y), rest.max),
    };
    if let Some(side) = [Side::Left, Side::Right]
        .into_iter()
        .find(|s| ui.rect_contains_pointer(rect_of(*s)))
    {
        tab.active = side;
    }
    let driver = tab.active;
    let follower = other(driver);
    let overlay = Overlay {
        marks: result.as_deref().map(|r| (r, tab.current)),
        overview: overview.as_deref(),
        margins: margin_paint(&tab.margins, tab.options.margins, tab.margin_guides),
    };

    // The driver takes its input first; the follower is then placed and drawn in the same frame.
    let doc = docs.get(tab.side(driver).doc).cloned();
    let side_cx = ViewContext {
        tab_id,
        focused,
        textures: &mut *textures,
        queue: &mut *queue,
    };
    draw_side(
        ui,
        rect_of(driver),
        driver,
        tab,
        doc.as_ref(),
        side_cx,
        overlay,
    );

    if tab.sync_scroll && result.is_some() {
        let info = docs.get(tab.side(follower).doc).and_then(|d| d.info());
        let zoomed = tab.sync_zoom(driver, info.as_deref());
        tab.follow(driver, result.as_deref(), zoomed);
    } else {
        tab.follow(driver, None, false);
    }

    let doc = docs.get(tab.side(follower).doc).cloned();
    let side_cx = ViewContext {
        tab_id,
        focused,
        textures,
        queue,
    };
    draw_side(
        ui,
        rect_of(follower),
        follower,
        tab,
        doc.as_ref(),
        side_cx,
        overlay,
    );

    ui.painter().vline(
        mid,
        rest.y_range(),
        Stroke::new(
            SPLIT_GAP,
            ui.visuals().widgets.noninteractive.bg_stroke.color,
        ),
    );
}

/// The outline of a document (empty while it is not open).
fn outline_of(info: &Option<Arc<DocumentInfo>>) -> &Outline {
    static EMPTY: std::sync::OnceLock<Outline> = std::sync::OnceLock::new();
    match info {
        Some(info) => &info.outline,
        None => EMPTY.get_or_init(Outline::new),
    }
}

/// Makes the change list and the strips ready for a result that is valid now. Nothing is
/// recomputed for a result that was prepared already.
fn prepare_changes(tab: &mut DiffTab, docs: &DocStore, result: Option<&Arc<DiffResult>>) {
    let Some(result) = result else {
        return;
    };
    let left = docs.get(tab.left.doc).and_then(|d| d.info());
    let right = docs.get(tab.right.doc).and_then(|d| d.info());
    tab.changes
        .prepare(result, outline_of(&left), outline_of(&right));
}

/// The change list, on the right of the tab under the band (DIFF-5). Its width is the user's to
/// drag; egui remembers it per tab.
fn show_changes_panel(
    ui: &mut Ui,
    tab: &mut DiffTab,
    docs: &DocStore,
    tab_id: TabId,
    queue: &mut Vec<Action>,
) {
    if !tab.changes.open {
        return;
    }
    let phase = tab.phase(docs);
    let left = docs.get(tab.left.doc).and_then(|d| d.info());
    let right = docs.get(tab.right.doc).and_then(|d| d.info());
    let stale = match &phase {
        Phase::Stale => tab.result().cloned(),
        _ => None,
    };
    let content = match &phase {
        Phase::Running(progress) => PanelContent::Running(*progress),
        Phase::Done(result) => PanelContent::Result {
            result,
            left: outline_of(&left),
            right: outline_of(&right),
            stale: false,
            margins: tab.options.margins,
        },
        Phase::Stale => match &stale {
            Some(result) => PanelContent::Result {
                result,
                left: outline_of(&left),
                right: outline_of(&right),
                stale: true,
                margins: tab.options.margins,
            },
            None => PanelContent::Unavailable,
        },
        Phase::Cancelled | Phase::Failed(_) => PanelContent::Unavailable,
    };
    let current = tab.current;
    egui::Panel::right(egui::Id::unique(("diff-changes", tab_id)))
        .resizable(true)
        .default_size(changes::DEFAULT_PANEL_WIDTH)
        .size_range(changes::PANEL_WIDTH_RANGE.0..=changes::PANEL_WIDTH_RANGE.1)
        .show(ui, |ui| {
            changes::show(ui, &mut tab.changes, content, current, tab_id, queue);
        });
}

/// What is drawn over the views of a valid result: the marks of the changes (with the current
/// one) and the position strips.
#[derive(Clone, Copy)]
struct Overlay<'a> {
    marks: Option<(&'a DiffResult, Option<usize>)>,
    overview: Option<&'a Overview>,
    margins: Option<MarginPaint>,
}

/// Draws one side: the PDF view, then the marks over it, then the position strip beside its
/// scroll bar. `rect` holds all of it. Only the active side of a focused tab takes the keys.
fn draw_side(
    ui: &mut Ui,
    rect: egui::Rect,
    side: Side,
    tab: &mut DiffTab,
    doc: Option<&DocumentHandle>,
    cx: ViewContext<'_>,
    overlay: Overlay<'_>,
) {
    let Overlay {
        marks,
        overview,
        margins,
    } = overlay;
    let salt = match side {
        Side::Left => "diff-left",
        Side::Right => "diff-right",
    };
    let tab_id = cx.tab_id;
    // The strip takes the right edge, next to the vertical scroll bar of the view.
    let strip_x = (rect.max.x - STRIP_WIDTH).max(rect.min.x);
    let view_area = egui::Rect::from_min_max(rect.min, pos2(strip_x, rect.max.y));
    let mut child = ui.new_child(UiBuilder::new().id_salt(salt).max_rect(view_area));
    let cx = ViewContext {
        focused: cx.focused && tab.active == side,
        ..cx
    };
    let pdf = tab.side_mut(side);
    let Some(doc) = doc else {
        child.label(tr("tab.unknown"));
        return;
    };
    pdf_view::show(&mut child, pdf, doc, cx);

    if !matches!(doc.status(), DocStatus::Ready) {
        return;
    }
    let Some(layout) = pdf.ui.layout() else {
        return;
    };
    let viewport = pdf.ui.viewport();
    let view_rect = egui::Rect::from_min_size(rect.min, vec2(viewport.w, viewport.h));
    let painter = child.painter_at(view_rect);
    if let Some(paint) = margins {
        paint_margins(
            &painter,
            view_rect.min,
            layout,
            pdf.ui.scroll(),
            viewport,
            paint,
        );
    }
    let Some((result, current)) = marks else {
        return;
    };
    let outline = Stroke::new(2.0, color(CURRENT_OUTLINE));
    for mark in mark_rects(layout, pdf.ui.scroll(), viewport, |p| result.marks(side, p)) {
        let r = to_screen(mark.rect, view_rect.min);
        painter.rect_filled(r, 0.0, color(mark_fill(mark.kind)));
        if let Some(bar) = change_bar(mark.kind, mark.rect) {
            painter.rect_filled(
                to_screen(bar, view_rect.min),
                0.0,
                color(bar_color(mark.kind)),
            );
        }
        if current == Some(mark.change as usize) {
            painter.rect_stroke(r.expand(1.0), 0.0, outline, StrokeKind::Outside);
        }
    }

    if let Some(overview) = overview {
        // As high as the vertical scroll bar of the view.
        let strip = egui::Rect::from_min_size(
            pos2(strip_x, rect.min.y),
            vec2(rect.max.x - strip_x, viewport.h),
        );
        let id = ui.scope_id().with(("diff-strip", tab_id, salt));
        draw_strip(ui, id, strip, side, overview, pdf);
    }
}

/// Paints the excluded margins over the visible pages of a view: the pale bands while they are
/// being set, and a thin line along the inner edge of each band.
fn paint_margins(
    painter: &egui::Painter,
    origin: egui::Pos2,
    layout: &PageLayout,
    scroll: Point,
    viewport: Size,
    paint: MarginPaint,
) {
    let line = Stroke::new(1.0, color(MARGIN_LINE));
    for band in margin_bands(layout, scroll, viewport, &paint.margins) {
        if paint.fill {
            painter.rect_filled(to_screen(band.rect, origin), 0.0, color(MARGIN_FILL));
        }
        let (a, b) = band_edge(band.side, band.rect);
        painter.line_segment([origin + vec2(a.x, a.y), origin + vec2(b.x, b.y)], line);
    }
}

/// The position strip of one side: the changes of its document as ticks, the part the view shows
/// as a pale band. A press or drag on it scrolls the view to that place.
fn draw_strip(
    ui: &mut Ui,
    id: egui::Id,
    strip: egui::Rect,
    side: Side,
    overview: &Overview,
    pdf: &mut PdfTab,
) {
    let extent = overview.extent(side);
    let (ticks, span) = {
        let Some(layout) = pdf.ui.layout() else {
            return;
        };
        let (scroll, viewport) = (pdf.ui.scroll(), pdf.ui.viewport());
        let top = ref_location(layout, scroll, viewport, 0.0);
        let bottom = ref_location(layout, scroll, viewport, 1.0);
        (
            changes::strip_ticks(
                overview.points(side),
                strip.height().floor().max(0.0) as u32,
            ),
            changes::visible_span(extent, top, bottom),
        )
    };
    if let Some(fraction) = changes::show_strip(ui, id, strip, &ticks, Some(span)) {
        center_on(pdf, extent.location_at(fraction));
    }
}

/// A button that runs a command of the table for this tab; its name and shortcut show on hover.
fn nav_button(ui: &mut Ui, enabled: bool, symbol: &str, command_id: &str) -> bool {
    let name = commands::command(command_id).map_or("", |c| tr(c.name_key));
    let hint = match commands::shortcut_text(command_id) {
        Some(keys) => format!("{name} ({keys})"),
        None => name.to_owned(),
    };
    ui.add_enabled(enabled, egui::Button::new(symbol))
        .on_hover_text(hint.clone())
        .on_disabled_hover_text(hint)
        .clicked()
}

/// The "excluded margins" section of the options menu: one control per page edge, in percent of
/// the page height (top, bottom) or width (left, right), and a button that clears them all.
fn margin_controls(ui: &mut Ui, edit: &mut MarginEdit, now: f64) {
    ui.separator();
    ui.strong(tr("diff.margins"));
    ui.weak(tr("diff.margins_hint"));
    for side in MarginSide::ALL {
        let mut percent = edit.shown().get(side) * 100.0;
        let response = ui.add(
            egui::DragValue::new(&mut percent)
                .range(0.0..=(MAX_MARGIN * 100.0))
                .speed(0.25)
                .max_decimals(1)
                .prefix(format!("{} ", tr(margin_side_key(side))))
                .suffix("%"),
        );
        // The accessible name is the edge alone; its value reads "Top 6.0%".
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_label(tr(margin_side_key(side)));
        });
        if response.dragged() {
            edit.dragging = true;
        }
        if response.changed() {
            edit.set(side, percent / 100.0, now);
        }
    }
    let any = !edit.shown().is_zero();
    if ui
        .add_enabled(any, egui::Button::new(tr("diff.margin_reset")))
        .clicked()
    {
        edit.reset(now);
    }
}

/// The i18n key of the name of a page edge.
pub fn margin_side_key(side: MarginSide) -> &'static str {
    match side {
        MarginSide::Top => "diff.margin_top",
        MarginSide::Bottom => "diff.margin_bottom",
        MarginSide::Left => "diff.margin_left",
        MarginSide::Right => "diff.margin_right",
    }
}

/// The band above the views: names, counts, navigation, switches, and a line about the state of
/// the comparison.
fn band(ui: &mut Ui, tab: &mut DiffTab, docs: &DocStore, tab_id: TabId, queue: &mut Vec<Action>) {
    let phase = tab.phase(docs);
    let path = |id: DocId| docs.get(id).map(|d| d.path().to_path_buf());
    let (left_path, right_path) = (path(tab.left.doc), path(tab.right.doc));
    let name = |p: &Option<PathBuf>| {
        p.as_deref()
            .map_or_else(|| tr("tab.unknown").to_owned(), file_name)
    };
    let full = |p: &Option<PathBuf>| {
        p.as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    };

    ui.horizontal_wrapped(|ui| {
        ui.strong(name(&left_path)).on_hover_text(full(&left_path));
        ui.label("↔");
        ui.strong(name(&right_path))
            .on_hover_text(full(&right_path));
        ui.separator();
        let total = match &phase {
            Phase::Done(result) => {
                ui.label(counts_text(result));
                ui.separator();
                result.changes.len()
            }
            _ => 0,
        };
        let can_move = total > 0;
        if nav_button(ui, can_move, "◀", "diff.prev_change") {
            queue.push(Action::PrevChange(tab_id));
        }
        ui.label(position_text(tab.current, total));
        if nav_button(ui, can_move, "▶", "diff.next_change") {
            queue.push(Action::NextChange(tab_id));
        }
        ui.separator();
        let mut sync = tab.sync_scroll;
        if ui.checkbox(&mut sync, tr("diff.sync")).changed() {
            let result = match &phase {
                Phase::Done(result) => Some(Arc::clone(result)),
                _ => None,
            };
            tab.set_sync(sync, result.as_deref());
        }
        let name = commands::command("diff.toggle_changes").map_or("", |c| tr(c.name_key));
        let hint = match commands::shortcut_text("diff.toggle_changes") {
            Some(keys) => format!("{name} ({keys})"),
            None => name.to_owned(),
        };
        if ui
            .selectable_label(tab.changes.open, tr("changes.title"))
            .on_hover_text(hint)
            .clicked()
        {
            queue.push(Action::ToggleChangesPanel(tab_id));
        }
        let now = ui.input(|i| i.time);
        tab.margins.dragging = false;
        let menu = ui.menu_button(tr("diff.options"), |ui| {
            let mut options = tab.options;
            let a = ui
                .checkbox(
                    &mut options.skip_repeated_lines,
                    tr("diff.opt_skip_repeated"),
                )
                .changed();
            let b = ui
                .checkbox(&mut options.ignore_case, tr("diff.opt_ignore_case"))
                .changed();
            if a || b {
                queue.push(Action::SetDiffOptions {
                    tab: tab_id,
                    options,
                });
            }
            margin_controls(ui, &mut tab.margins, now);
        });
        tab.margins.open = menu.inner.is_some();
        if let Some(margins) = tab.margins_due(now) {
            queue.push(Action::SetDiffOptions {
                tab: tab_id,
                options: DiffOptions {
                    margins,
                    ..tab.options
                },
            });
        } else if let Some(wait) = tab.margins.wait(tab.options.margins, now) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
        if ui.button(tr("diff.swap")).clicked() {
            queue.push(Action::SwapDiffSides(tab_id));
        }
    });

    ui.horizontal_wrapped(|ui| {
        let rerun = |ui: &mut Ui, queue: &mut Vec<Action>| {
            if ui.button(tr("diff.rerun")).clicked() {
                queue.push(Action::RerunDiff(tab_id));
            }
        };
        match &phase {
            Phase::Running(progress) => {
                ui.add(
                    egui::ProgressBar::new(*progress)
                        .desired_width(200.0)
                        .show_percentage(),
                );
                ui.label(tr("diff.running"));
                if ui.button(tr("diff.cancel")).clicked() {
                    queue.push(Action::CancelDiff(tab_id));
                }
            }
            Phase::Cancelled => {
                ui.label(tr("diff.cancelled"));
                rerun(ui, queue);
            }
            Phase::Failed(message) => {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    tr("diff.failed").replace("{}", message),
                );
                rerun(ui, queue);
            }
            Phase::Stale => {
                ui.colored_label(ui.visuals().warn_fg_color, tr("diff.stale"));
                rerun(ui, queue);
            }
            Phase::Done(result) => {
                if result.changes.is_empty() {
                    ui.strong(tr("diff.no_changes"));
                }
                if result.approximate {
                    ui.colored_label(ui.visuals().warn_fg_color, tr("diff.approximate"));
                }
            }
        }
        if let Some(key) = tab.notice {
            ui.weak(tr(key));
        }
    });
    ui.add_space(2.0);
}

// ------------------------------------------------------------------------------------------------
// Choosing two documents
// ------------------------------------------------------------------------------------------------

/// The small window of the command "Compare Documents…": an older and a newer document, each
/// chosen from the open documents or from a file.
#[derive(Debug, Default)]
pub struct DiffDialog {
    /// The older document.
    pub left: Option<PathBuf>,
    /// The newer document.
    pub right: Option<PathBuf>,
    /// The file chooser that is open, for which side.
    picking: Option<(Side, Receiver<Option<PathBuf>>)>,
}

impl DiffDialog {
    /// A dialog with these documents chosen already.
    pub fn new(left: Option<PathBuf>, right: Option<PathBuf>) -> DiffDialog {
        DiffDialog {
            left,
            right,
            picking: None,
        }
    }

    /// The document chosen for a side.
    pub fn path(&self, side: Side) -> Option<&PathBuf> {
        match side {
            Side::Left => self.left.as_ref(),
            Side::Right => self.right.as_ref(),
        }
    }

    /// Chooses the document of a side.
    pub fn set(&mut self, side: Side, path: PathBuf) {
        match side {
            Side::Left => self.left = Some(path),
            Side::Right => self.right = Some(path),
        }
    }

    /// Both documents are chosen (they may be the same file).
    pub fn can_compare(&self) -> bool {
        self.left.is_some() && self.right.is_some()
    }

    /// The action that starts the comparison, once both are chosen.
    pub fn action(&self) -> Option<Action> {
        Some(Action::StartDiff {
            left: self.left.clone()?,
            right: self.right.clone()?,
        })
    }

    /// A file chooser is open.
    pub fn picking(&self) -> bool {
        self.picking.is_some()
    }

    /// Opens the file chooser for a side on its own thread (rule R-1).
    fn pick_file(&mut self, side: Side, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("diff-file-dialog".into())
            .spawn(move || {
                let picked = rfd::FileDialog::new()
                    .set_title(tr("diff.dialog_file_title"))
                    .add_filter(tr("dialog.filter"), crate::app::DOCUMENT_EXTENSIONS)
                    .pick_file();
                // The receiver is gone only when the dialog was closed meanwhile.
                let _ = tx.send(picked);
                ctx.request_repaint();
            });
        match spawned {
            Ok(_) => self.picking = Some((side, rx)),
            Err(err) => log::error!("could not start the file dialog thread: {err}"),
        }
    }

    /// Takes the file chosen in the file chooser, without waiting.
    pub fn poll(&mut self) {
        let Some((side, rx)) = &self.picking else {
            return;
        };
        let side = *side;
        match rx.try_recv() {
            Ok(picked) => {
                self.picking = None;
                if let Some(path) = picked {
                    self.set(side, path);
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.picking = None,
        }
    }
}

/// The documents the dialog offers: the open ones and the chosen ones, sorted, without repeats.
pub fn dialog_choices(dialog: &DiffDialog, open: &[PathBuf]) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = open
        .iter()
        .cloned()
        .chain(dialog.left.clone())
        .chain(dialog.right.clone())
        .collect();
    all.sort();
    all.dedup();
    all
}

/// Draws the dialog. `open` lists the paths of the open documents. Returns false when it is to
/// be closed (closed by the user, or the comparison was started).
pub fn show_dialog(
    ctx: &egui::Context,
    dialog: &mut DiffDialog,
    open: &[PathBuf],
    queue: &mut Vec<Action>,
) -> bool {
    dialog.poll();
    let choices = dialog_choices(dialog, open);
    let mut window_open = true;
    let mut done = false;
    egui::Window::new(tr("diff.dialog_title"))
        .open(&mut window_open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            egui::Grid::new("diff-dialog-grid")
                .num_columns(3)
                .show(ui, |ui| {
                    for (side, label) in [
                        (Side::Left, "diff.dialog_left"),
                        (Side::Right, "diff.dialog_right"),
                    ] {
                        ui.label(tr(label));
                        let chosen = dialog.path(side).cloned();
                        let shown = chosen
                            .as_deref()
                            .map_or_else(|| tr("diff.dialog_pick").to_owned(), file_name);
                        egui::ComboBox::from_id_salt(("diff-dialog", label))
                            .selected_text(shown)
                            .width(260.0)
                            .show_ui(ui, |ui| {
                                for path in &choices {
                                    let selected = chosen.as_ref() == Some(path);
                                    if ui
                                        .selectable_label(selected, file_name(path))
                                        .on_hover_text(path.display().to_string())
                                        .clicked()
                                    {
                                        dialog.set(side, path.clone());
                                    }
                                }
                            });
                        let button = egui::Button::new(tr("diff.dialog_from_file"));
                        if ui.add_enabled(!dialog.picking(), button).clicked() {
                            dialog.pick_file(side, ui.ctx());
                        }
                        ui.end_row();
                    }
                });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let compare = egui::Button::new(tr("diff.dialog_compare"));
                if ui.add_enabled(dialog.can_compare(), compare).clicked() {
                    queue.extend(dialog.action());
                    done = true;
                }
                if ui.button(tr("diff.dialog_close")).clicked() {
                    done = true;
                }
            });
        });
    window_open && !done
}

#[cfg(test)]
mod tests;
