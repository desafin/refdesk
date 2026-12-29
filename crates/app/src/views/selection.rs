//! Text selection in the PDF view (SEL-1, SEL-2, SEL-3; `docs/ARCHITECTURE.md` §4.7, §5.5).
//!
//! A selection is a range of character indices (`refdesk_core::Selection`), never a screen
//! rectangle, so that dragging inside one column of a two-column page selects that column only.
//!
//! Everything that decides something lives here as plain functions and plain data and is tested
//! without egui (rule R-10): turning a viewport position into a page and a page-space point,
//! the click and drag state machine, the highlight rectangles, the auto-scroll speed and the
//! copy. The widget (`pdf_view.rs`) only reads the pointer and paints.
//!
//! Page texts come in through a function (`PageTexts`) because the engine delivers them
//! asynchronously. A page whose text is not there yet is "pending": the request has been queued
//! by the function and the state machine tries again on the next frame.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use refdesk_core::{
    CopyOptions, DocumentHandle, Location, PageLayout, PageText, Point, Rect, Selection, Size,
    TextPos, selection_text,
};

/// How selected text is turned into a string (SEL-2). A constant for now; a setting later.
pub const COPY_OPTIONS: CopyOptions = CopyOptions {
    join_lines: true,
    dehyphenate: true,
};

/// A press that moved less than this many logical pixels is a click, not a drag.
pub const DRAG_START_DISTANCE: f32 = 4.0;
/// Two presses at most this far apart (logical pixels) and this close in time (seconds) are a
/// double click; three in a row are a triple click.
pub const MULTI_CLICK_DISTANCE: f32 = 6.0;
/// See [`MULTI_CLICK_DISTANCE`].
pub const MULTI_CLICK_SECS: f64 = 0.4;
/// While dragging, a pointer closer than this to the top or bottom edge of the view (or outside
/// of it) scrolls the view.
pub const AUTOSCROLL_EDGE: f32 = 36.0;
/// Auto-scroll speed in logical pixels per second for a pointer exactly at the edge of the view.
pub const AUTOSCROLL_SPEED: f32 = 600.0;
/// The speed grows with the distance past the inner border of the edge zone, up to this many
/// times [`AUTOSCROLL_SPEED`] (reached one and a half edge widths outside the view).
pub const AUTOSCROLL_MAX_FACTOR: f32 = 3.0;

/// The text of a page, or `None` while it is not available. The function queues the request.
pub type PageTexts<'a> = &'a dyn Fn(u32) -> Option<Arc<PageText>>;

// ------------------------------------------------------------------------------------------------
// Positions
// ------------------------------------------------------------------------------------------------

/// Where a viewport position lies on the document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// The page (the nearest one for a position between pages) and the point on it in page space
    /// (pt). The point is not clamped: in the margin it lies outside the page.
    pub loc: Location,
    /// Whether the position is on the page itself and not in a gap or margin.
    pub on_page: bool,
}

/// The page and page-space point under `viewport_pos`, a position relative to the top-left corner
/// of the view. `scroll` is the scroll offset in content space. `None` for a document without
/// pages.
pub fn locate(layout: &PageLayout, scroll: Point, viewport_pos: Point) -> Option<Hit> {
    if layout.page_count() == 0 {
        return None;
    }
    let content = Point::new(scroll.x + viewport_pos.x, scroll.y + viewport_pos.y);
    let page = layout.location_at(content).page;
    let rect = layout.page_rect(page);
    let scale = layout.scale();
    if scale <= 0.0 {
        return None;
    }
    Some(Hit {
        loc: Location::new(
            page,
            (content.x - rect.x0) / scale,
            (content.y - rect.y0) / scale,
        ),
        on_page: rect.contains(content),
    })
}

fn page_point(loc: Location) -> Point {
    Point::new(loc.x, loc.y)
}

/// Where a boundary position lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caret {
    /// The boundary position.
    Ready(TextPos),
    /// The text of the page has not arrived yet.
    Pending,
    /// The page has no text.
    NoText,
}

/// The boundary position a drag at `loc` selects up to (`PageText::caret_at`).
pub fn caret_at(texts: PageTexts, loc: Location) -> Caret {
    let Some(text) = texts(loc.page) else {
        return Caret::Pending;
    };
    match text.caret_at(page_point(loc)) {
        Some(ch) => Caret::Ready(TextPos { page: loc.page, ch }),
        None => Caret::NoText,
    }
}

/// What a double or triple click selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picked {
    /// This selection.
    Range(Selection),
    /// Nothing is under the pointer: the selection is cleared.
    Clear,
    /// The text of the page has not arrived yet.
    Pending,
}

/// The word (two clicks) or the line (three or more) under the pointer. Nothing is picked where
/// there is no character (`PageText::char_at`) or off the page.
pub fn pick_range(texts: PageTexts, hit: &Hit, clicks: u32) -> Picked {
    if !hit.on_page {
        return Picked::Clear;
    }
    let Some(text) = texts(hit.loc.page) else {
        return Picked::Pending;
    };
    let Some(ch) = text.char_at(page_point(hit.loc)) else {
        return Picked::Clear;
    };
    let range = if clicks >= 3 {
        text.line_of(ch)
    } else {
        text.word_at(ch)
    };
    if range.is_empty() {
        return Picked::Clear;
    }
    let page = hit.loc.page;
    Picked::Range(Selection {
        anchor: TextPos {
            page,
            ch: range.start,
        },
        focus: TextPos {
            page,
            ch: range.end,
        },
    })
}

/// Whether the pointer is over a character, for the I-beam cursor.
pub fn over_text(texts: PageTexts, hit: &Hit) -> bool {
    texts(hit.loc.page).is_some_and(|t| t.char_at(page_point(hit.loc)).is_some())
}

// ------------------------------------------------------------------------------------------------
// Clicks and drags
// ------------------------------------------------------------------------------------------------

/// Counts successive presses: 1, 2 (double click), 3 (triple click), then 1 again.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClickTracker {
    last: Option<(f64, Point, u32)>,
}

impl ClickTracker {
    /// Records a press at `time` (seconds) at `pos` (viewport position) and returns its count.
    pub fn press(&mut self, time: f64, pos: Point) -> u32 {
        let count = match self.last {
            Some((t, p, n))
                if n < 3
                    && time - t <= MULTI_CLICK_SECS
                    && distance(p, pos) <= MULTI_CLICK_DISTANCE =>
            {
                n + 1
            }
            _ => 1,
        };
        self.last = Some((time, pos, count));
        count
    }
}

fn distance(a: Point, b: Point) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

/// What a finished press turned out to be. This is the place where "click" and "drag" are told
/// apart; the link work package follows a link on [`Released::Click`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Released {
    /// A single click that did not move: where it was, and whether Shift was held. The selection
    /// has been cleared.
    Click {
        /// The position of the press.
        hit: Hit,
        /// Shift was held.
        shift: bool,
    },
    /// Anything else: a drag, a double or triple click, a Shift+click that extended the
    /// selection.
    Selected,
}

/// One press in progress.
#[derive(Clone, Debug)]
struct Drag {
    press: Hit,
    press_pos: Point,
    clicks: u32,
    /// Shift+click on an existing selection: the anchor stays and the focus follows the pointer.
    extend: bool,
    shift: bool,
    /// The anchor of a drag. Unknown while the text of the pressed page is pending.
    anchor: Option<TextPos>,
    /// The pointer moved far enough to count as a drag.
    started: bool,
    /// The press has been interpreted (its page text was there).
    resolved: bool,
    /// The latest pointer position.
    last: Hit,
    /// The viewport position of `last`.
    last_pos: Point,
}

impl Drag {
    /// Whether the focus follows the pointer: a single click or a Shift+click, once moved.
    fn follows(&self) -> bool {
        self.extend || self.clicks == 1
    }
}

/// The selection of one view and the press that is changing it.
#[derive(Clone, Debug, Default)]
pub struct SelectionState {
    selection: Option<Selection>,
    generation: Option<u32>,
    drag: Option<Drag>,
    clicks: ClickTracker,
    /// Where a finished copy leaves its character count.
    copy_inbox: CopyInbox,
    /// The "copied" notice being shown: the character count and when it appeared (seconds).
    notice: Option<(usize, f64)>,
}

impl SelectionState {
    /// The selection as it is, possibly empty.
    pub fn selection(&self) -> Option<Selection> {
        self.selection
    }

    /// The selection if it contains something.
    pub fn active(&self) -> Option<Selection> {
        self.selection().filter(|s| !s.is_empty())
    }

    /// Whether something is selected.
    pub fn has_selection(&self) -> bool {
        self.active().is_some()
    }

    /// Whether a press is in progress.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Whether a press is in progress that moves the end of the selection with the pointer
    /// (a drag, or a Shift+click). A held press that has not moved yet is not.
    pub fn is_selecting(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.started && d.follows())
    }

    /// The viewport position of the pointer as of the last [`SelectionState::drag_to`], while a
    /// press is in progress.
    pub fn pointer(&self) -> Option<Point> {
        self.drag.as_ref().map(|d| d.last_pos)
    }

    /// Sets the selection, for tests of code that only reads it.
    #[cfg(test)]
    pub fn set_for_test(&mut self, selection: Selection) {
        self.selection = Some(selection);
    }

    /// The inbox a copy of this selection reports to; clones share it.
    pub fn copy_inbox(&self) -> CopyInbox {
        self.copy_inbox.clone()
    }

    /// The "copied" notice to show at time `now` (seconds): the number of characters copied and
    /// how long the notice stays. `None` when there is none or it has run out.
    pub fn copy_notice(&mut self, now: f64) -> Option<(usize, Duration)> {
        if let Some(chars) = self.copy_inbox.take() {
            self.notice = Some((chars, now));
        }
        let (chars, since) = self.notice?;
        let left = COPY_NOTICE_SECS - (now - since);
        if left <= 0.0 {
            self.notice = None;
            return None;
        }
        Some((chars, Duration::from_secs_f64(left)))
    }

    /// The character count of the notice that is up, for tests.
    #[cfg(test)]
    pub fn notice_chars(&self) -> Option<usize> {
        self.notice.map(|(chars, _)| chars)
    }

    /// Clears the selection and abandons the press in progress.
    pub fn clear(&mut self) {
        self.selection = None;
        self.drag = None;
    }

    /// Tells the state which document generation is shown. A different generation than before
    /// means the file was reloaded and character indices no longer mean the same thing: the
    /// selection goes (R-7).
    pub fn sync_generation(&mut self, generation: u32) {
        if self.generation.is_some_and(|g| g != generation) {
            self.clear();
        }
        self.generation = Some(generation);
    }

    /// The primary button went down at `pos` (viewport position, `hit` its document position),
    /// at `time` seconds. A plain press clears the selection and prepares a drag; a Shift press
    /// on an existing selection keeps its anchor and moves its end.
    pub fn press(&mut self, texts: PageTexts, pos: Point, hit: Hit, time: f64, shift: bool) {
        let clicks = self.clicks.press(time, pos);
        let base = self.selection.filter(|_| shift);
        let extend = base.is_some();
        self.drag = Some(Drag {
            press: hit,
            press_pos: pos,
            clicks: if extend { 1 } else { clicks },
            extend,
            shift,
            anchor: base.map(|s| s.anchor),
            started: extend,
            resolved: extend,
            last: hit,
            last_pos: pos,
        });
        if !extend {
            self.selection = None;
        }
        self.step(texts);
    }

    /// The pointer is at `pos` / `hit` while the button is down. Call it for every pointer move
    /// and once per frame (a stationary pointer over a scrolling view points at new text).
    pub fn drag_to(&mut self, texts: PageTexts, pos: Point, hit: Hit) {
        if let Some(d) = &mut self.drag {
            d.last = hit;
            d.last_pos = pos;
            if !d.started && distance(d.press_pos, pos) >= DRAG_START_DISTANCE {
                d.started = true;
            }
        }
        self.step(texts);
    }

    /// Per-frame upkeep without pointer news: retries a press whose page text was pending and
    /// requests the texts of every page the selection spans while a press is in progress.
    pub fn frame(&mut self, texts: PageTexts) {
        self.step(texts);
    }

    /// The button went up. `None` when no press was in progress.
    pub fn release(&mut self) -> Option<Released> {
        let d = self.drag.take()?;
        if !d.started && d.clicks == 1 && !d.extend {
            Some(Released::Click {
                hit: d.press,
                shift: d.shift,
            })
        } else {
            Some(Released::Selected)
        }
    }

    fn step(&mut self, texts: PageTexts) {
        let Some(d) = &mut self.drag else {
            return;
        };
        if !d.resolved {
            if d.clicks == 1 {
                match caret_at(texts, d.press.loc) {
                    Caret::Ready(p) => {
                        d.anchor = Some(p);
                        d.resolved = true;
                    }
                    Caret::NoText => d.resolved = true,
                    Caret::Pending => {}
                }
            } else {
                match pick_range(texts, &d.press, d.clicks) {
                    Picked::Range(sel) => {
                        self.selection = Some(sel);
                        d.resolved = true;
                    }
                    Picked::Clear => {
                        self.selection = None;
                        d.resolved = true;
                    }
                    Picked::Pending => {}
                }
            }
        }
        if d.resolved
            && d.started
            && d.follows()
            && let Some(anchor) = d.anchor
            && let Caret::Ready(focus) = caret_at(texts, d.last.loc)
        {
            self.selection = Some(Selection { anchor, focus });
        }
        // Everything between the ends is needed for the highlight and for copying.
        if let Some(sel) = self.selection {
            for page in sel.pages() {
                let _ = texts(page);
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Auto-scroll
// ------------------------------------------------------------------------------------------------

/// The vertical auto-scroll speed in logical pixels per second while dragging, for a pointer at
/// `pointer_y` (relative to the top of the view) in a view `viewport_h` high. Positive scrolls
/// down. Zero inside the view away from its top and bottom edges; grows with the distance into
/// the edge zone and beyond the view, up to [`AUTOSCROLL_MAX_FACTOR`] times [`AUTOSCROLL_SPEED`].
pub fn autoscroll_speed(pointer_y: f32, viewport_h: f32) -> f32 {
    let edge = AUTOSCROLL_EDGE.min(viewport_h / 2.0);
    if edge.is_nan() || edge <= 0.0 || !pointer_y.is_finite() {
        return 0.0;
    }
    let speed = |depth: f32| (depth / edge).min(AUTOSCROLL_MAX_FACTOR) * AUTOSCROLL_SPEED;
    let above = edge - pointer_y;
    let below = pointer_y - (viewport_h - edge);
    if above > 0.0 {
        -speed(above)
    } else if below > 0.0 {
        speed(below)
    } else {
        0.0
    }
}

// ------------------------------------------------------------------------------------------------
// Highlight
// ------------------------------------------------------------------------------------------------

/// One line of the selection on one page, in viewport coordinates (the top-left corner of the
/// view is the origin).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Highlight {
    /// The page it is on.
    pub page: u32,
    /// The area to tint, in logical pixels.
    pub rect: Rect,
}

/// The areas to tint for `sel`: one rectangle per selected line, for the visible pages only.
/// A page whose text is pending is skipped (and requested).
pub fn highlight_rects(
    sel: &Selection,
    layout: &PageLayout,
    scroll: Point,
    viewport: Size,
    texts: PageTexts,
) -> Vec<Highlight> {
    let mut out = Vec::new();
    if sel.is_empty() {
        return out;
    }
    let visible = layout.visible_pages(scroll, viewport);
    let scale = layout.scale();
    for page in sel.pages() {
        if !visible.contains(&page) {
            continue;
        }
        let Some(text) = texts(page) else {
            continue;
        };
        let Some(range) = sel.range_on(page, text.chars.len() as u32) else {
            continue;
        };
        let origin = layout.page_rect(page);
        for r in text.rects(range) {
            out.push(Highlight {
                page,
                rect: Rect::new(
                    origin.x0 + r.x0 * scale - scroll.x,
                    origin.y0 + r.y0 * scale - scroll.y,
                    origin.x0 + r.x1 * scale - scroll.x,
                    origin.y0 + r.y1 * scale - scroll.y,
                ),
            });
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------
// Copy
// ------------------------------------------------------------------------------------------------

/// The text of a selection from the pages that are available; missing pages are skipped.
pub fn selection_string(sel: &Selection, texts: PageTexts) -> String {
    selection_text(sel, texts, COPY_OPTIONS)
}

/// How [`start_copy`] delivered the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyMode {
    /// Every page text was there: `done` has already run.
    Immediate,
    /// Some page text had to be fetched: `done` runs on a background thread when it is complete.
    Background,
}

/// Builds the text of `sel` and hands it to `done`. It never blocks the caller (rule R-1): when
/// every page text is there it runs `done` right away, else a background thread waits for the
/// missing pages (`page_text_wait`) and runs `done` afterwards. If the document was reloaded in
/// the meantime the text is dropped (R-7).
pub fn start_copy(
    doc: &DocumentHandle,
    sel: Selection,
    done: impl FnOnce(String) + Send + 'static,
) -> CopyMode {
    let pages: Vec<u32> = sel.pages().collect();
    let mut have: Vec<(u32, Option<Arc<PageText>>)> =
        pages.iter().map(|p| (*p, doc.page_text(*p))).collect();
    if have.iter().all(|(_, t)| t.is_some()) {
        let text = selection_string(&sel, &|p| {
            have.iter()
                .find(|(n, _)| *n == p)
                .and_then(|(_, t)| t.clone())
        });
        done(text);
        return CopyMode::Immediate;
    }
    let generation = doc.info().map(|i| i.generation);
    let doc = doc.clone();
    let spawned = std::thread::Builder::new()
        .name("copy-selection".into())
        .spawn(move || {
            for (page, text) in &mut have {
                if text.is_none() {
                    match doc.page_text_wait(*page) {
                        Ok(t) => *text = Some(t),
                        Err(e) => log::warn!("copy: no text for page {page}: {e}"),
                    }
                }
            }
            // Without a generation at the start the document was still opening: nothing to compare.
            if generation.is_some() && doc.info().map(|i| i.generation) != generation {
                log::debug!("copy: the document was reloaded, text dropped");
                return;
            }
            let text = selection_string(&sel, &|p| {
                have.iter()
                    .find(|(n, _)| *n == p)
                    .and_then(|(_, t)| t.clone())
            });
            done(text);
        });
    if let Err(e) = spawned {
        log::error!("could not start the copy thread: {e}");
    }
    CopyMode::Background
}

/// Where a finished copy leaves the number of copied characters for the view to announce.
/// Shared between the copy (possibly on a background thread) and the view.
#[derive(Clone, Debug, Default)]
pub struct CopyInbox(Arc<Mutex<Option<usize>>>);

impl CopyInbox {
    /// Records that `chars` characters were copied.
    pub fn post(&self, chars: usize) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(chars);
        }
    }

    /// Takes the pending announcement, if any.
    pub fn take(&self) -> Option<usize> {
        self.0.lock().ok().and_then(|mut slot| slot.take())
    }
}

/// How long the "copied" notice stays visible, in seconds.
pub const COPY_NOTICE_SECS: f64 = 2.0;

#[cfg(test)]
mod tests;
