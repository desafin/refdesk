//! The PDF view widget (`docs/ARCHITECTURE.md` §5.5).
//!
//! The saved state of a view is `ViewState.anchor` (the document location at the top-left corner
//! of the viewport) and `zoom`. Between frames the view keeps its scroll offset in content-space
//! pixels in [`PdfViewUiState`] so that scrolling does not jitter through rounding. The offset is
//! recomputed from the anchor only when
//! (a) the layout changed (zoom, viewport size, document info), or
//! (b) someone else changed the anchor (a page jump, a history step).
//! Otherwise the offset is the source and the anchor is rewritten from it every frame.
//!
//! The decisions (layout and scroll bookkeeping, which pages to request at which priority, the
//! zoom gesture, scroll bar geometry, key steps) are plain functions on plain data, tested
//! without egui (rule R-10). The egui part reads input and paints.

use std::ops::Range;
use std::time::Duration;

use egui::{
    Color32, CursorIcon, Key, Modifiers, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};
use refdesk_core::layout::{MAX_ZOOM, MIN_ZOOM, PIXELS_PER_POINT_AT_100};
use refdesk_core::{
    DocKind, DocStatus, DocumentHandle, DocumentInfo, LayoutParams, Location, PageLayout, Place,
    Point, Priority, RenderKey, Size, ViewState, ZoomMode,
};

use crate::action::{Action, OpenHow, OpenTarget};
use crate::commands;
use crate::i18n::tr;
use crate::overlays::capture::CaptureState;
use crate::overlays::link_preview::{self, ShowEnv, UpdateEnv};
use crate::overlays::region_zoom::{self, RegionZoom};
use crate::overlays::translate_popup::{self, TranslateView};
use crate::overlays::{link_hints, pinned_preview};
use crate::panels::global_search::DocMarks;
use crate::panels::search::{self, SearchState};
use crate::panels::status_bar::GotoInput;
use crate::state::{DocId, PdfTab, TabId};
use crate::views::highlights::{self, HighlightView};
use crate::views::links::{self, ClickButton, ClickMods, LinkAction, LinkHit, LinkState};
use crate::views::selection::{self, Released, SelectionState};
use crate::views::textures::{Pick, TextureCache};

/// Vertical space between pages, in logical pixels.
pub const PAGE_GAP: f32 = 8.0;

/// The space between pages of a document of `kind`: none for Markdown, whose pages read as one
/// long sheet (MD-3).
pub fn page_gap(kind: DocKind) -> f32 {
    match kind {
        DocKind::Pdf => PAGE_GAP,
        DocKind::Markdown => 0.0,
    }
}

/// Whether pages of a document of `kind` get a frame line: not Markdown's (MD-3).
pub fn page_frame(kind: DocKind) -> bool {
    kind == DocKind::Pdf
}
/// Space around the document, in logical pixels.
pub const MARGIN: f32 = 12.0;
/// Pages before and after the visible ones that are rendered sharp ahead of time while the view
/// stands still.
pub const PREFETCH_STILL: u32 = 6;
/// While scrolling: pages rendered ahead in the direction of the scroll...
pub const PREFETCH_AHEAD: u32 = 10;
/// ...and behind it.
pub const PREFETCH_BEHIND: u32 = 3;
/// A zoom gesture counts as finished this long after its last change.
pub const ZOOM_SETTLE_SECS: f64 = 0.08;
/// The view counts as scrolling until this long after the scroll offset last changed.
pub const SCROLL_SETTLE_SECS: f64 = 0.3;
/// Thickness of the scroll bars.
pub(crate) const SCROLLBAR: f32 = 12.0;
/// Shortest scroll bar thumb.
const MIN_THUMB: f32 = 24.0;
/// Scroll distance of one arrow key press.
const ARROW_STEP: f32 = 48.0;
/// Fraction of the viewport height that Space and PgUp/PgDn move.
const PAGE_STEP: f32 = 0.9;

/// What a layout depends on. A different key means a new layout.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LayoutKey {
    kind: DocKind,
    generation: u32,
    pages: usize,
    zoom: ZoomMode,
    viewport: Size,
    fit_page: u32,
}

/// A layout and what it was made from.
#[derive(Clone, Debug)]
struct Geometry {
    key: LayoutKey,
    layout: PageLayout,
}

/// Tracks a continuous zoom gesture (Ctrl+wheel, pinch). While it lasts no new scale is
/// requested; existing textures are stretched instead.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ZoomGesture {
    last_change: Option<f64>,
}

impl ZoomGesture {
    /// Records a zoom change at time `now` (seconds).
    pub fn note(&mut self, now: f64) {
        self.last_change = Some(now);
    }

    /// True within [`ZOOM_SETTLE_SECS`] of the last change.
    pub fn in_progress(&self, now: f64) -> bool {
        self.remaining(now).is_some()
    }

    /// Time until the gesture counts as finished; `None` when it already has.
    pub fn remaining(&self, now: f64) -> Option<Duration> {
        let left = ZOOM_SETTLE_SECS - (now - self.last_change?);
        (left > 0.0).then(|| Duration::from_secs_f64(left))
    }
}

/// Which way the view is moving, for choosing the pages rendered ahead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollMotion {
    /// Not scrolling.
    #[default]
    Still,
    /// Scrolling towards the end of the document.
    Down,
    /// Scrolling towards the start of the document.
    Up,
}

/// Tracks vertical scrolling from one frame to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollTracker {
    last_y: Option<f32>,
    direction: ScrollMotion,
    last_change: Option<f64>,
}

impl ScrollTracker {
    /// Records the vertical scroll offset of a frame at time `now` (seconds).
    pub fn note(&mut self, y: f32, now: f64) {
        if let Some(last) = self.last_y
            && y != last
        {
            self.direction = if y > last {
                ScrollMotion::Down
            } else {
                ScrollMotion::Up
            };
            self.last_change = Some(now);
        }
        self.last_y = Some(y);
    }

    /// The motion at time `now`: the last direction within [`SCROLL_SETTLE_SECS`] of the last
    /// change, else still.
    pub fn motion(&self, now: f64) -> ScrollMotion {
        match self.remaining(now) {
            Some(_) => self.direction,
            None => ScrollMotion::Still,
        }
    }

    /// Time until the view counts as still; `None` when it already does.
    pub fn remaining(&self, now: f64) -> Option<Duration> {
        let left = SCROLL_SETTLE_SECS - (now - self.last_change?);
        (left > 0.0).then(|| Duration::from_secs_f64(left))
    }
}

/// The password field shown for an encrypted document.
#[derive(Clone, Debug, Default)]
pub struct PasswordInput {
    /// What has been typed.
    pub text: String,
    /// A password was submitted at least once.
    pub tried: bool,
}

/// The unsaved state of one PDF view.
#[derive(Clone, Debug, Default)]
pub struct PdfViewUiState {
    /// Boxed: tabs are moved around by value and a layout is large.
    geometry: Option<Box<Geometry>>,
    /// Scroll offset in content space (logical pixels).
    scroll: Point,
    /// The anchor this view wrote last; a different `ViewState.anchor` was set from outside.
    written_anchor: Option<Location>,
    /// The page `ZoomMode::FitPage` fits, fixed when that mode is chosen.
    fit_page: u32,
    /// The ongoing zoom gesture.
    pub zoom_gesture: ZoomGesture,
    /// Recent scrolling, for the pages rendered ahead. Boxed to keep tabs small.
    pub scroll_motion: Box<ScrollTracker>,
    /// The page across the vertical middle of the viewport, as of the last frame.
    pub current_page: Option<u32>,
    /// The actual zoom factor (1.0 = 100%) as of the last frame; it differs from the zoom mode
    /// for the fit modes.
    pub effective_zoom: Option<f32>,
    /// The password field of an encrypted document. Boxed: a `Tab` must stay small.
    pub password: Box<PasswordInput>,
    /// The page number field of the status bar, while it is open.
    pub goto: Option<GotoInput>,
    /// The selected text and the press that is changing it (SEL-1). Cleared when the document is
    /// reloaded. Boxed to keep tabs small.
    pub selection: Box<SelectionState>,
    /// The link under the pointer, the mark of the last landing place, and the scroll standstill
    /// timer of the history (LINK-5, LINK-9, LINK-3). Boxed to keep tabs small.
    pub links: Box<LinkState>,
    /// The search bar's query, what it found and the current match (FIND-1). Boxed to keep tabs
    /// small.
    pub search: Box<SearchState>,
    /// The capture mode and the notice of the last capture (SHOT-1). Boxed to keep tabs small.
    pub capture: Box<CaptureState>,
    /// The translation popup of this view (TR-2 .. TR-4). Boxed to keep tabs small.
    pub translate: Box<TranslateView>,
    /// The region zoom and the middle-button pan (VIEW-14, VIEW-6). Boxed to keep tabs small.
    pub region_zoom: Box<RegionZoom>,
    /// The highlights of the document and the mark letter's wait (ETC-3, ETC-5). Boxed to keep
    /// tabs small.
    pub highlights: Box<HighlightView>,
    /// A heading id (`other.md#id`) to go to once the document is open (MD-6).
    pub pending_anchor: Option<String>,
}

/// The unclamped document location at a content-space point: the nearest page, and the offset
/// from its top-left corner (negative in the margin above or left of it). Unlike
/// [`PageLayout::location_at`] it round-trips through [`PageLayout::content_pos`] exactly, so
/// the margin above the first page survives a resize.
pub fn anchor_at(layout: &PageLayout, content: Point) -> Location {
    let page = layout.location_at(content).page;
    let rect = layout.page_rect(page);
    let s = layout.scale();
    Location::new(page, (content.x - rect.x0) / s, (content.y - rect.y0) / s)
}

impl PdfViewUiState {
    /// The current layout, once [`PdfViewUiState::sync`] ran.
    pub fn layout(&self) -> Option<&PageLayout> {
        self.geometry.as_ref().map(|g| &g.layout)
    }

    /// The kind of the document the last layout was made for.
    pub fn doc_kind(&self) -> DocKind {
        self.geometry.as_ref().map_or(DocKind::Pdf, |g| g.key.kind)
    }

    /// The current scroll offset in content space.
    pub fn scroll(&self) -> Point {
        self.scroll
    }

    /// Capture mode input for a frame (see [`CaptureState::input`]). Returns true while the mode
    /// is on: the pointer is then not for selecting text or following links.
    fn capture_input(
        &mut self,
        ui: &Ui,
        response: &egui::Response,
        view_rect: Rect,
        focused: bool,
        tab: TabId,
        queue: &mut Vec<Action>,
    ) -> bool {
        let Some(g) = self.geometry.as_deref() else {
            return false;
        };
        self.capture.input(
            ui,
            response,
            view_rect,
            focused,
            &g.layout,
            self.scroll,
            tab,
            queue,
        )
    }

    /// Draws the capture mode and the capture notice.
    fn capture_paint(
        &mut self,
        ui: &Ui,
        view_rect: Rect,
        hovered: bool,
        now: f64,
        tab: TabId,
        queue: &mut Vec<Action>,
    ) {
        if let Some(g) = self.geometry.as_deref() {
            self.capture
                .paint(ui, view_rect, hovered, &g.layout, self.scroll);
        }
        self.capture.show_notice(ui, view_rect, now, tab, queue);
    }

    /// Whether some text is selected.
    pub fn has_selection(&self) -> bool {
        self.selection.has_selection()
    }

    /// The viewport size of the last laid-out frame; zero before the first one.
    pub fn viewport(&self) -> Size {
        self.geometry
            .as_ref()
            .map_or(Size::default(), |g| g.key.viewport)
    }

    /// Brings the layout and the scroll offset up to date for a frame: see the module comment
    /// for when the offset follows the anchor. A zoom change made outside the view (menu,
    /// shortcut) keeps the document point at the middle of the viewport in place.
    pub fn sync(
        &mut self,
        view: &ViewState,
        page_sizes: &[Size],
        kind: DocKind,
        generation: u32,
        viewport: Size,
    ) {
        let previous_zoom = self.geometry.as_ref().map(|g| g.key.zoom);
        if view.zoom == ZoomMode::FitPage && previous_zoom != Some(ZoomMode::FitPage) {
            self.fit_page = self.current_page.unwrap_or(view.anchor.page);
        }
        let key = LayoutKey {
            kind,
            generation,
            pages: page_sizes.len(),
            zoom: view.zoom,
            viewport,
            fit_page: if view.zoom == ZoomMode::FitPage {
                self.fit_page
            } else {
                0
            },
        };
        let anchor_moved = self.written_anchor != Some(view.anchor);
        match self.geometry.take() {
            Some(old) if old.key == key => {
                if anchor_moved {
                    self.scroll = old.layout.content_pos(view.anchor);
                }
                self.scroll = old.layout.clamp_scroll(self.scroll, viewport);
                self.geometry = Some(old);
            }
            Some(old) if old.key.zoom != key.zoom && !anchor_moved => {
                let old_view = old.key.viewport;
                let middle = Point::new(
                    self.scroll.x + old_view.w / 2.0,
                    self.scroll.y + old_view.h / 2.0,
                );
                let loc = anchor_at(&old.layout, middle);
                let layout = PageLayout::new(page_sizes, params(key));
                let keep_at = Point::new(viewport.w / 2.0, viewport.h / 2.0);
                self.scroll = layout.scroll_to_keep(loc, keep_at, viewport);
                self.geometry = Some(Box::new(Geometry { key, layout }));
            }
            _ => {
                let layout = PageLayout::new(page_sizes, params(key));
                self.scroll = layout.clamp_scroll(layout.content_pos(view.anchor), viewport);
                self.geometry = Some(Box::new(Geometry { key, layout }));
            }
        }
    }

    /// Moves the scroll offset by `delta` content pixels, within the valid range.
    pub fn scroll_by(&mut self, delta: Point) {
        self.scroll_to(Point::new(self.scroll.x + delta.x, self.scroll.y + delta.y));
    }

    /// Sets the scroll offset, limited to the valid range.
    pub fn scroll_to(&mut self, scroll: Point) {
        if let Some(g) = &self.geometry {
            self.scroll = g.layout.clamp_scroll(scroll, g.key.viewport);
        }
    }

    /// Zooms by `factor` around `pointer` (a position inside the viewport): the document point
    /// under it stays under it. The zoom becomes `Custom`. Returns false when nothing changed
    /// (at the zoom limits, or before the first layout).
    pub fn zoom_at(
        &mut self,
        view: &mut ViewState,
        page_sizes: &[Size],
        factor: f32,
        pointer: Point,
        now: f64,
    ) -> bool {
        let Some(old) = &self.geometry else {
            return false;
        };
        if !(factor.is_finite() && factor > 0.0) {
            return false;
        }
        let current = old.layout.scale() / PIXELS_PER_POINT_AT_100;
        let zoom = (current * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (zoom - current).abs() < 1e-5 {
            return false;
        }
        let under = anchor_at(
            &old.layout,
            Point::new(self.scroll.x + pointer.x, self.scroll.y + pointer.y),
        );
        let key = LayoutKey {
            zoom: ZoomMode::Custom(zoom),
            fit_page: 0,
            ..old.key
        };
        let layout = PageLayout::new(page_sizes, params(key));
        self.scroll = layout.scroll_to_keep(under, pointer, key.viewport);
        self.geometry = Some(Box::new(Geometry { key, layout }));
        view.zoom = key.zoom;
        self.zoom_gesture.note(now);
        true
    }

    /// Ends a frame's changes: writes the anchor from the scroll offset and updates what the
    /// status bar shows.
    pub fn commit(&mut self, view: &mut ViewState) {
        let Some(g) = &self.geometry else {
            return;
        };
        view.anchor = anchor_at(&g.layout, self.scroll);
        self.written_anchor = Some(view.anchor);
        self.current_page = (g.layout.page_count() > 0)
            .then(|| current_page(&g.layout, self.scroll, g.key.viewport));
        self.effective_zoom = Some(g.layout.scale() / PIXELS_PER_POINT_AT_100);
    }

    /// The render key a page is wanted at now.
    pub fn render_key(&self, page: u32, generation: u32, pixels: PixelInfo) -> Option<RenderKey> {
        let g = self.geometry.as_ref()?;
        let rect = g.layout.page_rect(page);
        let page_pt = Size::new(
            rect.width() / g.layout.scale(),
            rect.height() / g.layout.scale(),
        );
        Some(RenderKey {
            page,
            scale_milli: render_scale_milli(g.layout.scale(), page_pt, pixels),
            generation,
        })
    }

    /// The pages overlapping the viewport.
    pub fn visible_pages(&self) -> Range<u32> {
        match &self.geometry {
            Some(g) => g.layout.visible_pages(self.scroll, g.key.viewport),
            None => 0..0,
        }
    }

    /// The renders to request this frame, most important first: visible pages, then the
    /// neighbors (see [`plan_pages`]), skipping pages whose exact texture is there. Nothing while
    /// a zoom gesture lasts.
    pub fn frame_requests(
        &self,
        generation: u32,
        pixels: PixelInfo,
        now: f64,
        has_exact: impl Fn(RenderKey) -> bool,
    ) -> Vec<(RenderKey, Priority)> {
        let Some(g) = &self.geometry else {
            return Vec::new();
        };
        if self.zoom_gesture.in_progress(now) {
            return Vec::new();
        }
        let keys: Vec<(RenderKey, Priority)> = plan_pages(
            self.visible_pages(),
            g.layout.page_count(),
            self.scroll_motion.motion(now),
        )
        .into_iter()
        .filter_map(|(page, prio)| Some((self.render_key(page, generation, pixels)?, prio)))
        .collect();
        keys.into_iter().filter(|(k, _)| !has_exact(*k)).collect()
    }
}

/// The layout parameters for a key.
fn params(key: LayoutKey) -> LayoutParams {
    LayoutParams {
        viewport: key.viewport,
        zoom: key.zoom,
        gap: page_gap(key.kind),
        margin: MARGIN,
        fit_page: key.fit_page,
    }
}

/// The page across the vertical middle of the viewport (the nearest one in a gap).
pub fn current_page(layout: &PageLayout, scroll: Point, viewport: Size) -> u32 {
    layout
        .location_at(Point::new(
            scroll.x + viewport.w / 2.0,
            scroll.y + viewport.h / 2.0,
        ))
        .page
}

/// Device facts the render scale depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PixelInfo {
    /// Physical pixels per logical pixel.
    pub pixels_per_point: f32,
    /// Largest texture side the renderer accepts.
    pub max_texture_side: usize,
}

/// The rendering scale for a page, times 1000: layout scale × pixels per point, lowered so no
/// side of the texture exceeds `max_texture_side` (the texture is then stretched).
pub fn render_scale_milli(layout_scale: f32, page_pt: Size, pixels: PixelInfo) -> u32 {
    let mut scale = layout_scale * pixels.pixels_per_point;
    let longest = page_pt.w.max(page_pt.h);
    if longest > 0.0 && longest * scale > pixels.max_texture_side as f32 {
        // Round down so the rendered side stays within the limit.
        let limit = (pixels.max_texture_side as f32 / longest * 1000.0).floor() / 1000.0;
        scale = scale.min(limit);
    }
    ((scale * 1000.0).round() as u32).max(1)
}

/// Which pages to request, most important first: the visible ones at `Visible`, then their
/// neighbors at `Prefetch`, nearest first (on a tie the one ahead). Standing still that is
/// [`PREFETCH_STILL`] pages on each side; scrolling, [`PREFETCH_AHEAD`] in the direction of the
/// scroll and [`PREFETCH_BEHIND`] the other way. Never past the ends of the document.
pub fn plan_pages(
    visible: Range<u32>,
    page_count: u32,
    motion: ScrollMotion,
) -> Vec<(u32, Priority)> {
    let start = visible.start.min(page_count);
    let end = visible.end.min(page_count).max(start);
    let mut out: Vec<(u32, Priority)> = (start..end).map(|p| (p, Priority::Visible)).collect();
    let (after_n, before_n) = match motion {
        ScrollMotion::Still => (PREFETCH_STILL, PREFETCH_STILL),
        ScrollMotion::Down => (PREFETCH_AHEAD, PREFETCH_BEHIND),
        ScrollMotion::Up => (PREFETCH_BEHIND, PREFETCH_AHEAD),
    };
    let after = |d: u32| {
        (d <= after_n)
            .then(|| end + d - 1)
            .filter(|p| *p < page_count)
    };
    let before = |d: u32| (d <= before_n).then(|| start.checked_sub(d)).flatten();
    for d in 1..=after_n.max(before_n) {
        let pair = match motion {
            ScrollMotion::Up => [before(d), after(d)],
            _ => [after(d), before(d)],
        };
        out.extend(pair.into_iter().flatten().map(|p| (p, Priority::Prefetch)));
    }
    out
}

/// A keyboard movement of the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKey {
    /// PgDn, Space.
    PageDown,
    /// PgUp, Shift+Space.
    PageUp,
    /// Down arrow.
    Down,
    /// Up arrow.
    Up,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Home: start of the document.
    Home,
    /// End: end of the document.
    End,
}

/// The scroll offset after a key, before clamping (End uses the given maximum). The arrow keys
/// move `ARROW_STEP` times `speed`, the scroll speed multiplier; the other keys ignore it.
pub fn key_scroll(key: NavKey, scroll: Point, viewport: Size, max: Point, speed: f32) -> Point {
    let page = viewport.h * PAGE_STEP;
    let arrow = ARROW_STEP * speed;
    match key {
        NavKey::PageDown => Point::new(scroll.x, scroll.y + page),
        NavKey::PageUp => Point::new(scroll.x, scroll.y - page),
        NavKey::Down => Point::new(scroll.x, scroll.y + arrow),
        NavKey::Up => Point::new(scroll.x, scroll.y - arrow),
        NavKey::Left => Point::new(scroll.x - arrow, scroll.y),
        NavKey::Right => Point::new(scroll.x + arrow, scroll.y),
        NavKey::Home => Point::new(scroll.x, 0.0),
        NavKey::End => Point::new(scroll.x, max.y),
    }
}

/// The keys the view reacts to, most specific first (`consume_key` ignores extra Shift).
const KEYS: &[(Modifiers, Key, NavKey)] = &[
    (Modifiers::SHIFT, Key::Space, NavKey::PageUp),
    (Modifiers::NONE, Key::Space, NavKey::PageDown),
    (Modifiers::NONE, Key::PageDown, NavKey::PageDown),
    (Modifiers::NONE, Key::PageUp, NavKey::PageUp),
    (Modifiers::NONE, Key::ArrowDown, NavKey::Down),
    (Modifiers::NONE, Key::ArrowUp, NavKey::Up),
    (Modifiers::NONE, Key::ArrowLeft, NavKey::Left),
    (Modifiers::NONE, Key::ArrowRight, NavKey::Right),
    (Modifiers::NONE, Key::Home, NavKey::Home),
    (Modifiers::NONE, Key::End, NavKey::End),
];

/// A scroll bar thumb: offset from the start of the track and length.
pub fn thumb(track: f32, viewport: f32, content: f32, scroll: f32) -> (f32, f32) {
    if content <= viewport || track <= 0.0 {
        return (0.0, track.max(0.0));
    }
    let len = (track * viewport / content).clamp(MIN_THUMB.min(track), track);
    let max_scroll = content - viewport;
    let start = (track - len) * (scroll / max_scroll).clamp(0.0, 1.0);
    (start, len)
}

/// The scroll offset that puts the thumb's start at `thumb_start` on the track.
pub fn scroll_for_thumb(track: f32, viewport: f32, content: f32, thumb_start: f32) -> f32 {
    let (_, len) = thumb(track, viewport, content, 0.0);
    let free = track - len;
    if free <= 0.0 {
        return 0.0;
    }
    (thumb_start / free).clamp(0.0, 1.0) * (content - viewport).max(0.0)
}

// ------------------------------------------------------------------------------------------------
// Drawing
// ------------------------------------------------------------------------------------------------

/// What the view needs from its surroundings for one frame.
pub struct ViewContext<'a> {
    /// The tab being drawn.
    pub tab_id: TabId,
    /// Whether it is the tab commands apply to.
    pub focused: bool,
    /// Shared textures.
    pub textures: &'a mut TextureCache,
    /// Where widgets put their actions.
    pub queue: &'a mut Vec<Action>,
}

/// Draws a PDF tab: the document, or its loading, error or password state.
pub fn show(ui: &mut Ui, tab: &mut PdfTab, doc: &DocumentHandle, cx: ViewContext<'_>) {
    show_marked(ui, tab, doc, cx, None);
}

/// [`show`], tinting `marks`, the matches of the search in all documents, below the view's own
/// search (FIND-9).
pub fn show_marked(
    ui: &mut Ui,
    tab: &mut PdfTab,
    doc: &DocumentHandle,
    cx: ViewContext<'_>,
    marks: Option<DocMarks<'_>>,
) {
    match doc.status() {
        DocStatus::Ready => match doc.info() {
            Some(info) => show_document(ui, tab, doc, &info, cx, marks),
            None => show_loading(ui, doc),
        },
        DocStatus::Loading => show_loading(ui, doc),
        DocStatus::NeedsPassword => show_password(ui, tab, doc),
        DocStatus::Failed(message) => show_failed(ui, doc, &message),
    }
}

fn file_name(doc: &DocumentHandle) -> String {
    doc.path()
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| doc.path().display().to_string())
}

fn show_loading(ui: &mut Ui, doc: &DocumentHandle) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.3);
        ui.spinner();
        ui.label(tr("doc.loading"));
        ui.strong(file_name(doc));
    });
}

fn show_failed(ui: &mut Ui, doc: &DocumentHandle, message: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.3);
        ui.colored_label(
            ui.visuals().error_fg_color,
            tr("doc.failed").replace("{}", message),
        );
        ui.label(format!("{}: {}", tr("doc.path"), doc.path().display()));
    });
}

fn show_password(ui: &mut Ui, tab: &mut PdfTab, doc: &DocumentHandle) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.3);
        ui.strong(file_name(doc));
        ui.label(tr("doc.needs_password"));
        let field = ui.add(
            egui::TextEdit::singleline(&mut tab.ui.password.text)
                .password(true)
                .desired_width(240.0),
        );
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if (ui.button(tr("doc.password_submit")).clicked() || entered)
            && !tab.ui.password.text.is_empty()
        {
            doc.authenticate(&tab.ui.password.text);
            tab.ui.password.text.clear();
            tab.ui.password.tried = true;
        }
        if tab.ui.password.tried {
            ui.colored_label(ui.visuals().error_fg_color, tr("doc.password_wrong"));
        }
    });
}

/// The view background: a dark middle tone of the theme, dark on dark pages (VIEW-7).
fn background(visuals: &egui::Visuals, colors: refdesk_core::PageColors) -> Color32 {
    crate::theme::page_backdrop(colors, visuals.dark_mode)
}

fn to_vec(p: Point) -> Vec2 {
    vec2(p.x, p.y)
}

fn show_document(
    ui: &mut Ui,
    tab: &mut PdfTab,
    doc: &DocumentHandle,
    info: &DocumentInfo,
    cx: ViewContext<'_>,
    marks: Option<DocMarks<'_>>,
) {
    let outer = ui.available_rect_before_wrap();
    ui.allocate_rect(outer, Sense::hover());
    let view_rect = Rect::from_min_max(outer.min, outer.max - vec2(SCROLLBAR, SCROLLBAR));
    if view_rect.width() < 1.0 || view_rect.height() < 1.0 {
        return;
    }
    let id = ui.scope_id().with(("pdf_view", cx.tab_id));
    let response = ui.interact(view_rect, id, Sense::click_and_drag());
    if response.clicked() && !cx.focused {
        cx.queue.push(Action::FocusTab(cx.tab_id));
    }

    let viewport = Size::new(view_rect.width(), view_rect.height());
    let state = &mut tab.ui;
    state.sync(
        &tab.view,
        &info.page_sizes,
        info.kind,
        info.generation,
        viewport,
    );
    state.selection.sync_generation(info.generation);
    // A link to a heading of this document from another one (MD-6) lands once it is open.
    if let Some(anchor) = state.pending_anchor.take()
        && let Some(to) = info.anchors.get(&anchor)
    {
        cx.queue.push(Action::Navigate {
            tab: cx.tab_id,
            to: *to,
            how: OpenHow::Here,
        });
    }
    highlights::handle_keys(ui, &state.highlights, cx.tab_id, cx.queue);
    // In capture mode a drag draws a rectangle and a click follows no link.
    let capturing = state.capture_input(ui, &response, view_rect, cx.focused, cx.tab_id, cx.queue);
    let capturing = region_zoom::input(
        ui,
        &response,
        view_rect,
        cx.focused,
        &mut tab.view,
        state,
        info,
    ) || capturing;
    link_hints::input(ui, state, info, cx.tab_id, cx.focused, cx.queue);

    let now = ui.input(|i| i.time);
    let texts = |page: u32| doc.page_text(page);
    let links_of = |page: u32| doc.page_links(page);
    // Ask for the links of the pages on screen so that a click finds them.
    for page in state.visible_pages() {
        let _ = doc.page_links(page);
    }
    let env = PointerEnv {
        view_rect,
        texts: &texts,
        links_of: &links_of,
        now,
        over_link: false,
    };
    let hover = hovered_link(ui, &response, state, &env).filter(|_| !capturing);
    let hover_text = hover.as_ref().map(|h| {
        links::describe(
            &h.link.target,
            &info.page_sizes,
            &info.page_labels,
            &info.outline,
        )
        .text()
    });
    if state.links.set_hover_text(hover_text.clone()) {
        // The status bar was drawn before this frame's pointer was known.
        ui.ctx().request_repaint();
    }
    // The popup of a link (LINK-8) is open or about to open; menus, the search bar and a drag
    // in progress keep it away.
    let preview_blocked = state.selection.is_dragging()
        || state.search.open
        || state.goto.is_some()
        || ui.ctx().any_popup_open();
    let preview_open = link_preview::update(
        ui,
        state,
        &UpdateEnv {
            view_rect,
            now,
            hover: hover.as_ref(),
            info,
            blocked: preview_blocked,
        },
    );
    let env = PointerEnv {
        over_link: hover.is_some(),
        ..env
    };
    let mut link_events = Vec::new();
    if handle_pointer(ui, &response, state, &env, &mut link_events) && !cx.focused {
        cx.queue.push(Action::FocusTab(cx.tab_id));
    }
    for event in link_events {
        apply_link_event(ui, event, &info.page_sizes, cx.tab_id, cx.queue);
    }
    let hovered = response.contains_pointer();
    if hovered {
        let (zoom, pointer, delta) = ui.input_mut(|i| {
            let delta = i.smooth_scroll_delta;
            i.smooth_scroll_delta = Vec2::ZERO;
            (i.zoom_delta(), i.pointer.hover_pos(), delta)
        });
        if zoom != 1.0
            && let Some(p) = pointer
        {
            let at = p - view_rect.min;
            state.zoom_at(
                &mut tab.view,
                &info.page_sizes,
                zoom,
                Point::new(at.x, at.y),
                now,
            );
        }
        if delta != Vec2::ZERO {
            // The delta says how the content moves; the offset moves the other way.
            state.scroll_by(Point::new(-delta.x, -delta.y));
        }
    }
    if (hovered || cx.focused) && !ui.ctx().text_edit_focused() {
        let pressed: Vec<NavKey> = ui.input_mut(|i| {
            KEYS.iter()
                .filter(|(m, k, _)| i.consume_key(*m, *k))
                .map(|(_, _, nav)| *nav)
                .collect()
        });
        // The wheel speed lives in egui's options (set by `SetScrollSpeed`); the arrow keys use
        // the same multiplier.
        let speed = refdesk_core::multiplier_of_line_scroll_speed(
            ui.ctx().options(|o| o.input_options.line_scroll_speed),
        );
        for nav in pressed {
            if let Some(layout) = state.layout() {
                let max = layout.max_scroll(viewport);
                let to = key_scroll(nav, state.scroll(), viewport, max, speed);
                state.scroll_to(to);
            }
        }
    }
    autoscroll_and_follow(ui, view_rect, state, &texts);
    // The translation popup (TR-2, TR-3): after the pointer, so that a finished drag counts.
    let translate_blocked =
        capturing || state.search.open || state.goto.is_some() || ui.ctx().any_popup_open();
    translate_popup::update(
        ui,
        state,
        &translate_popup::UpdateEnv {
            view_rect,
            now,
            hovered: response.hovered(),
            over_link: hover.is_some(),
            blocked: translate_blocked,
            texts: &texts,
            doc_generation: info.generation,
        },
        cx.queue,
    );
    scroll_bars(ui, id, outer, view_rect, state);
    state.scroll_motion.note(state.scroll().y, now);
    state.commit(&mut tab.view);
    // Once the view has stood still, the history entry takes over where it is (LINK-3).
    if state.links.rest.note(tab.view.anchor, now) {
        let doc = tab.view.history.current().doc.clone();
        let loc = tab.view.anchor;
        tab.view.history.touch(Place { doc, loc });
    }

    let pixels = PixelInfo {
        pixels_per_point: ui.ctx().pixels_per_point(),
        max_texture_side: ui.input(|i| i.max_texture_side),
    };
    let requests = state.frame_requests(info.generation, pixels, now, |k| {
        cx.textures.contains(tab.doc, k)
    });
    // Within one priority the engine serves the most recent request first: the most important
    // page is requested last.
    for (key, prio) in requests.into_iter().rev() {
        doc.request_render(key, prio);
    }
    // Run a frame when the zoom gesture or the scrolling counts as finished, so the requests
    // for that state go out.
    for left in [
        state.zoom_gesture.remaining(now),
        state.scroll_motion.remaining(now),
        state.links.rest.remaining(now),
    ]
    .into_iter()
    .flatten()
    {
        ui.ctx().request_repaint_after(left);
    }

    paint_pages(
        ui,
        view_rect,
        state,
        tab.doc,
        info.generation,
        pixels,
        cx.textures,
    );
    highlights::paint(ui, &response, view_rect, state, hover.is_some());
    paint_global_search(ui, view_rect, state, marks.as_ref());
    paint_search(ui, view_rect, state);
    paint_selection(ui, view_rect, state, &texts, cx.textures.page_colors());
    paint_link_hover(ui, view_rect, state, hover.as_ref());
    paint_arrival(ui, view_rect, state, now);
    show_copy_notice(ui, view_rect, state, now);
    translate_popup::show(ui, state, view_rect, cx.tab_id);
    link_preview::show(
        ui,
        state,
        cx.textures,
        cx.queue,
        &ShowEnv {
            tab: cx.tab_id,
            view_rect,
            doc_id: tab.doc,
            doc,
            generation: info.generation,
            pixels,
        },
    );
    state.capture_paint(ui, view_rect, hovered, now, cx.tab_id, cx.queue);
    region_zoom::paint(ui, view_rect, state, hovered);
    link_hints::paint(ui, view_rect, state, cx.tab_id);
    let pinned_env = pinned_preview::Env {
        tab: cx.tab_id,
        view_rect,
        doc_id: tab.doc,
        doc,
        info,
        pixels,
    };
    pinned_preview::show(ui, state, cx.textures, cx.queue, &pinned_env);
    // The popup says the same as the tooltip, and more.
    if let Some(text) = hover_text
        && !preview_open
    {
        response.clone().on_hover_text_at_pointer(text);
    }

    // Right click: the menu of the selection, then the entries that need no selection, built
    // from the command module's tables.
    let has_selection_entries = commands::SELECTION_MENU.iter().any(|e| (e.enabled)(tab));
    response.context_menu(|ui| {
        if has_selection_entries {
            menu_entries(ui, commands::SELECTION_MENU, tab, cx.tab_id, cx.queue);
            ui.separator();
        }
        highlights::context_menu(ui, &tab.ui, cx.tab_id, cx.queue);
        menu_entries(ui, commands::VIEW_MENU, tab, cx.tab_id, cx.queue);
    });
}

/// The buttons of a right-click menu table, for the view `tab_id`.
fn menu_entries(
    ui: &mut Ui,
    table: &[commands::SelectionMenuEntry],
    tab: &PdfTab,
    tab_id: TabId,
    queue: &mut Vec<Action>,
) {
    for entry in table {
        let mut button = egui::Button::new(tr(entry.name_key));
        if let Some(keys) = entry.command_id.and_then(commands::shortcut_text) {
            button = button.shortcut_text(keys);
        }
        if ui.add_enabled((entry.enabled)(tab), button).clicked() {
            queue.push((entry.action)(tab_id));
            ui.close();
        }
    }
}

/// One pointer event the view reacts to, in the order it arrived.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PointerEvent {
    Press {
        pos: Pos2,
        shift: bool,
    },
    Move(Pos2),
    Release {
        pos: Pos2,
        mods: ClickMods,
    },
    /// The wheel button.
    MiddlePress(Pos2),
    MiddleRelease {
        pos: Pos2,
        mods: ClickMods,
    },
    /// The mouse's back button.
    Back(Pos2),
    /// The mouse's forward button.
    Forward(Pos2),
}

fn click_mods(m: &Modifiers) -> ClickMods {
    ClickMods {
        ctrl: m.ctrl || m.command,
        shift: m.shift,
    }
}

fn pointer_event(event: &egui::Event) -> Option<PointerEvent> {
    match event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        } => match (button, pressed) {
            (PointerButton::Primary, true) => Some(PointerEvent::Press {
                pos: *pos,
                shift: modifiers.shift,
            }),
            (PointerButton::Primary, false) => Some(PointerEvent::Release {
                pos: *pos,
                mods: click_mods(modifiers),
            }),
            (PointerButton::Middle, true) => Some(PointerEvent::MiddlePress(*pos)),
            (PointerButton::Middle, false) => Some(PointerEvent::MiddleRelease {
                pos: *pos,
                mods: click_mods(modifiers),
            }),
            (PointerButton::Extra1, true) => Some(PointerEvent::Back(*pos)),
            (PointerButton::Extra2, true) => Some(PointerEvent::Forward(*pos)),
            _ => None,
        },
        egui::Event::PointerMoved(pos) => Some(PointerEvent::Move(*pos)),
        _ => None,
    }
}

/// The document position under a position relative to the top-left corner of the view.
fn hit_at(state: &PdfViewUiState, viewport_pos: Point) -> Option<selection::Hit> {
    selection::locate(state.layout()?, state.scroll(), viewport_pos)
}

fn viewport_pos(view_rect: Rect, pos: Pos2) -> Point {
    let v = pos - view_rect.min;
    Point::new(v.x, v.y)
}

/// What the pointer handling reads besides the event list.
#[derive(Clone, Copy)]
struct PointerEnv<'a> {
    view_rect: Rect,
    texts: selection::PageTexts<'a>,
    links_of: links::PageLinks<'a>,
    now: f64,
    /// The pointer is over a link: the hand cursor, not the I-beam.
    over_link: bool,
}

/// What the pointer did that is about links or the history: found by [`handle_pointer`], carried
/// out by [`apply_link_event`].
#[derive(Clone, Debug, PartialEq)]
enum LinkEvent {
    /// A click on a link.
    Follow {
        hit: LinkHit,
        button: ClickButton,
        mods: ClickMods,
    },
    /// The mouse's back button over the view.
    Back,
    /// The mouse's forward button over the view.
    Forward,
}

/// The link under the pointer, when it is over the view and no selection is being dragged.
fn hovered_link(
    ui: &Ui,
    response: &egui::Response,
    state: &PdfViewUiState,
    env: &PointerEnv,
) -> Option<LinkHit> {
    if !response.hovered() || state.selection.is_dragging() {
        return None;
    }
    let pos = ui.input(|i| i.pointer.hover_pos())?;
    let layout = state.layout()?;
    links::link_at(
        layout,
        state.scroll(),
        viewport_pos(env.view_rect, pos),
        env.links_of,
    )
}

/// Applies this frame's pointer events to the selection (SEL-1) and sets the cursor. Clicks on
/// links and the mouse's back and forward buttons go to `out`. Returns true when the primary
/// button went down in the view.
///
/// The decision between a click and a drag is made by `SelectionState`: [`Released::Click`] is a
/// single press and release without movement, anything else is a selection gesture. Only a
/// click follows a link.
fn handle_pointer(
    ui: &Ui,
    response: &egui::Response,
    state: &mut PdfViewUiState,
    env: &PointerEnv,
    out: &mut Vec<LinkEvent>,
) -> bool {
    let PointerEnv {
        view_rect,
        texts,
        links_of,
        now,
        over_link,
    } = *env;
    let events: Vec<PointerEvent> =
        ui.input(|i| i.events.iter().filter_map(pointer_event).collect());
    let hovered = response.hovered();
    let inside = |pos: Pos2| hovered && view_rect.contains(pos);
    let mut pressed_here = false;
    for event in events {
        match event {
            PointerEvent::Press { pos, shift } => {
                if !inside(pos) {
                    continue;
                }
                pressed_here = true;
                let vp = viewport_pos(view_rect, pos);
                if let Some(hit) = hit_at(state, vp) {
                    state.selection.press(texts, vp, hit, now, shift);
                }
            }
            PointerEvent::Move(pos) => {
                if state.selection.is_dragging() {
                    let vp = viewport_pos(view_rect, pos);
                    if let Some(hit) = hit_at(state, vp) {
                        state.selection.drag_to(texts, vp, hit);
                    }
                }
            }
            PointerEvent::Release { pos, mods } => {
                if !state.selection.is_dragging() {
                    continue;
                }
                let vp = viewport_pos(view_rect, pos);
                if let Some(hit) = hit_at(state, vp) {
                    state.selection.drag_to(texts, vp, hit);
                }
                match state.selection.release() {
                    Some(Released::Click { hit, .. }) => {
                        // A click that did not drag follows the link under it (LINK-1).
                        if let Some(link) = links::link_at_hit(&hit, links_of) {
                            out.push(LinkEvent::Follow {
                                hit: link,
                                button: ClickButton::Primary,
                                mods,
                            });
                        }
                    }
                    Some(Released::Selected) | None => {}
                }
            }
            PointerEvent::MiddlePress(pos) => state.links.middle_down = inside(pos),
            PointerEvent::MiddleRelease { pos, mods } => {
                if !std::mem::take(&mut state.links.middle_down) {
                    continue;
                }
                let link = hit_at(state, viewport_pos(view_rect, pos))
                    .and_then(|hit| links::link_at_hit(&hit, links_of));
                if let Some(link) = link {
                    out.push(LinkEvent::Follow {
                        hit: link,
                        button: ClickButton::Middle,
                        mods,
                    });
                }
            }
            PointerEvent::Back(pos) => {
                if inside(pos) {
                    out.push(LinkEvent::Back);
                }
            }
            PointerEvent::Forward(pos) => {
                if inside(pos) {
                    out.push(LinkEvent::Forward);
                }
            }
        }
    }

    // The hand over a link (LINK-5); else the I-beam over text, and while selecting.
    if state.selection.is_dragging() {
        ui.ctx().set_cursor_icon(CursorIcon::Text);
    } else if over_link {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    } else {
        let over_text = hovered
            && ui
                .input(|i| i.pointer.hover_pos())
                .and_then(|p| hit_at(state, viewport_pos(view_rect, p)))
                .is_some_and(|hit| selection::over_text(texts, &hit));
        if over_text {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
    }
    pressed_here
}

/// Carries out what the pointer asked for: a jump or an open for a followed link, and a history
/// step for the mouse buttons. Jumps are actions (R-6).
fn apply_link_event(
    ui: &Ui,
    event: LinkEvent,
    page_sizes: &[Size],
    tab: TabId,
    queue: &mut Vec<Action>,
) {
    match event {
        LinkEvent::Back => queue.push(Action::Back(tab)),
        LinkEvent::Forward => queue.push(Action::Forward(tab)),
        LinkEvent::Follow { hit, button, mods } => {
            match links::follow(&hit.link.target, button, mods, page_sizes) {
                LinkAction::Navigate { to, how } => {
                    queue.push(Action::Navigate { tab, to, how });
                }
                other => queue_link_action(ui.ctx(), other, queue),
            }
        }
    }
}

/// Carries out what following a link to a file or an address does (everything but a jump
/// inside the document).
pub fn queue_link_action(ctx: &egui::Context, action: LinkAction, queue: &mut Vec<Action>) {
    match action {
        LinkAction::Navigate { .. } => {}
        LinkAction::OpenUrl(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
        LinkAction::OpenFile {
            path,
            page,
            anchor: Some(anchor),
        } if page.is_none() => queue.push(Action::OpenAtAnchor { path, anchor }),
        LinkAction::OpenFile { path, page, .. } => {
            queue.push(Action::OpenFiles(vec![OpenTarget { path, page }]));
        }
        LinkAction::OpenLocal(path) => queue.push(Action::OpenWithDefaultApp(path)),
        // The status bar already shows the address while the pointer is on the link.
        LinkAction::Blocked(url) => log::info!("not opening link {url}"),
    }
}

/// While a selection is being dragged: scrolls the view when the pointer is at its top or bottom
/// edge, and moves the end of the selection to the pointer (which points at other text after a
/// scroll even if it did not move).
fn autoscroll_and_follow(
    ui: &Ui,
    view_rect: Rect,
    state: &mut PdfViewUiState,
    texts: selection::PageTexts,
) {
    if !state.selection.is_dragging() {
        return;
    }
    let (down, latest, dt) = ui.input(|i| {
        (
            i.pointer.primary_down(),
            i.pointer.latest_pos(),
            i.stable_dt,
        )
    });
    if !down {
        // The release happened where this view saw no event.
        let _ = state.selection.release();
        return;
    }
    let pos = latest
        .map(|p| viewport_pos(view_rect, p))
        .or_else(|| state.selection.pointer());
    let Some(pos) = pos else {
        state.selection.frame(texts);
        return;
    };
    if state.selection.is_selecting() {
        let speed = selection::autoscroll_speed(pos.y, view_rect.height());
        if speed != 0.0 {
            // A long frame must not throw the view far.
            state.scroll_by(Point::new(0.0, speed * dt.min(0.05)));
            ui.ctx().request_repaint();
        }
    }
    match hit_at(state, pos) {
        Some(hit) => state.selection.drag_to(texts, pos, hit),
        None => state.selection.frame(texts),
    }
}

/// Tints the selected lines of the visible pages with the theme's selection color.
fn paint_selection(
    ui: &Ui,
    view_rect: Rect,
    state: &PdfViewUiState,
    texts: selection::PageTexts,
    colors: refdesk_core::PageColors,
) {
    let (Some(sel), Some(layout)) = (state.selection.active(), state.layout()) else {
        return;
    };
    let base = ui.visuals().selection.bg_fill;
    // Translucent, so the text stays readable; its own blue on dark pages (VIEW-7).
    let color = crate::theme::selection_tint(base, colors);
    let painter = ui.painter_at(view_rect);
    for h in selection::highlight_rects(&sel, layout, state.scroll(), state.viewport(), texts) {
        let rect = Rect::from_min_max(
            view_rect.min + vec2(h.rect.x0, h.rect.y0),
            view_rect.min + vec2(h.rect.x1, h.rect.y1),
        );
        painter.rect_filled(rect, 0.0, color);
    }
}

/// Tints the matches of the search in all documents on the visible pages, in its own colors; its
/// current result gets a border (FIND-9). Painted before (below) the view's own search.
fn paint_global_search(
    ui: &Ui,
    view_rect: Rect,
    state: &PdfViewUiState,
    marks: Option<&DocMarks<'_>>,
) {
    let (Some(marks), Some(layout)) = (marks, state.layout()) else {
        return;
    };
    let (all, current, border) = search::global_highlight_colors();
    let painter = ui.painter_at(view_rect);
    for h in marks.rects(layout, state.scroll(), state.viewport()) {
        let rect = Rect::from_min_max(
            view_rect.min + vec2(h.rect.x0, h.rect.y0),
            view_rect.min + vec2(h.rect.x1, h.rect.y1),
        );
        if h.current {
            painter.rect_filled(rect, 2.0, current);
            painter.rect_stroke(rect, 2.0, border, StrokeKind::Outside);
        } else {
            painter.rect_filled(rect, 2.0, all);
        }
    }
}

/// Tints the matches of the search on the visible pages; the current match gets a border (FIND-1).
fn paint_search(ui: &Ui, view_rect: Rect, state: &PdfViewUiState) {
    let Some(layout) = state.layout() else {
        return;
    };
    let (all, current, border) = search::highlight_colors();
    let painter = ui.painter_at(view_rect);
    for h in state
        .search
        .highlights(layout, state.scroll(), state.viewport())
    {
        let rect = Rect::from_min_max(
            view_rect.min + vec2(h.rect.x0, h.rect.y0),
            view_rect.min + vec2(h.rect.x1, h.rect.y1),
        );
        if h.current {
            painter.rect_filled(rect, 2.0, current);
            painter.rect_stroke(rect, 2.0, border, StrokeKind::Outside);
        } else {
            painter.rect_filled(rect, 2.0, all);
        }
    }
}

/// Copies the selected text of a view to the clipboard and announces how much was copied. Does
/// nothing without a selection. A selection that spans pages whose text is not there yet is
/// copied by a background thread once the text has been extracted (R-1).
pub fn copy_selection(ctx: &egui::Context, doc: &DocumentHandle, state: &mut PdfViewUiState) {
    let Some(sel) = state.selection.active() else {
        return;
    };
    let inbox = state.selection.copy_inbox();
    let ctx = ctx.clone();
    selection::start_copy(doc, sel, move |text| {
        let chars = text.chars().count();
        if chars > 0 {
            ctx.copy_text(text);
            inbox.post(chars);
        }
        ctx.request_repaint();
    });
}

/// Shows the "copied" notice for a moment at the bottom of the view.
fn show_copy_notice(ui: &Ui, view_rect: Rect, state: &mut PdfViewUiState, now: f64) {
    let Some((chars, left)) = state.selection.copy_notice(now) else {
        return;
    };
    ui.ctx().request_repaint_after(left);
    let painter = ui.painter_at(view_rect);
    let text = tr("sel.copied").replace("{}", &chars.to_string());
    let galley = painter.layout_no_wrap(text, egui::FontId::proportional(14.0), Color32::WHITE);
    let pad = vec2(12.0, 6.0);
    let size = galley.size() + pad * 2.0;
    let rect = Rect::from_min_size(
        pos2(
            view_rect.center().x - size.x / 2.0,
            view_rect.max.y - size.y - 16.0,
        ),
        size,
    );
    painter.rect_filled(rect, 6.0, Color32::from_black_alpha(210));
    painter.galley(rect.min + pad, galley, Color32::WHITE);
}

/// Tints the rectangles of the link under the pointer (LINK-5).
fn paint_link_hover(ui: &Ui, view_rect: Rect, state: &PdfViewUiState, hover: Option<&LinkHit>) {
    let (Some(hover), Some(layout)) = (hover, state.layout()) else {
        return;
    };
    let base = ui.visuals().hyperlink_color;
    let color = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 48);
    let painter = ui.painter_at(view_rect);
    for r in links::screen_rects(layout, state.scroll(), hover.page, &hover.link.rects) {
        let rect = Rect::from_min_max(
            view_rect.min + vec2(r.x0, r.y0),
            view_rect.min + vec2(r.x1, r.y1),
        );
        painter.rect_filled(rect, 2.0, color);
    }
}

/// Draws the fading band at the place a jump landed (LINK-9) and asks for frames only while it
/// is visible.
fn paint_arrival(ui: &Ui, view_rect: Rect, state: &mut PdfViewUiState, now: f64) {
    let Some(arrival) = &mut state.links.arrival else {
        return;
    };
    let loc = arrival.loc;
    let Some(strength) = arrival.strength(now) else {
        state.links.arrival = None;
        return;
    };
    ui.ctx().request_repaint();
    let Some(r) = state
        .layout()
        .and_then(|layout| links::arrival_band(layout, state.scroll(), loc))
    else {
        return;
    };
    let rect = Rect::from_min_max(
        view_rect.min + vec2(r.x0, r.y0),
        view_rect.min + vec2(r.x1, r.y1),
    );
    let alpha = (strength * 110.0).round() as u8;
    ui.painter_at(view_rect).rect_filled(
        rect,
        0.0,
        Color32::from_rgba_unmultiplied(255, 200, 40, alpha),
    );
}

fn paint_pages(
    ui: &Ui,
    view_rect: Rect,
    state: &PdfViewUiState,
    doc: DocId,
    generation: u32,
    pixels: PixelInfo,
    textures: &mut TextureCache,
) {
    let painter = ui.painter_at(view_rect);
    let colors = textures.page_colors();
    painter.rect_filled(view_rect, 0.0, background(ui.visuals(), colors));
    let Some(layout) = state.layout() else {
        return;
    };
    let origin = view_rect.min - to_vec(state.scroll());
    let border = Stroke::new(1.0, Color32::from_black_alpha(90));
    let framed = page_frame(state.doc_kind());
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    for page in state.visible_pages() {
        let r = layout.page_rect(page);
        let rect = Rect::from_min_max(origin + vec2(r.x0, r.y0), origin + vec2(r.x1, r.y1));
        let texture = state.render_key(page, generation, pixels).and_then(|key| {
            match textures.pick(doc, key) {
                Pick::Exact(t) | Pick::Stretched(t) => Some(t.id()),
                Pick::Blank => None,
            }
        });
        match texture {
            Some(id) => {
                painter.image(id, rect, uv, Color32::WHITE);
            }
            None => {
                painter.rect_filled(rect, 0.0, crate::theme::blank_page(colors));
            }
        }
        if framed {
            painter.rect_stroke(rect, 0.0, border, StrokeKind::Outside);
        }
    }
}

/// Draws both scroll bars and applies dragging and clicking on them.
fn scroll_bars(ui: &Ui, id: egui::Id, outer: Rect, view_rect: Rect, state: &mut PdfViewUiState) {
    let Some(layout) = state.layout() else {
        return;
    };
    let content = layout.content_size();
    let viewport = state.viewport();
    let vertical = Rect::from_min_max(
        pos2(view_rect.max.x, outer.min.y),
        pos2(outer.max.x, view_rect.max.y),
    );
    let horizontal = Rect::from_min_max(
        pos2(outer.min.x, view_rect.max.y),
        pos2(view_rect.max.x, outer.max.y),
    );
    let scroll = state.scroll();
    if let Some(y) = scroll_bar(
        ui,
        id.with("vbar"),
        vertical,
        true,
        viewport.h,
        content.h,
        scroll.y,
    ) {
        state.scroll_to(Point::new(scroll.x, y));
    }
    let scroll = state.scroll();
    if let Some(x) = scroll_bar(
        ui,
        id.with("hbar"),
        horizontal,
        false,
        viewport.w,
        content.w,
        scroll.x,
    ) {
        state.scroll_to(Point::new(x, scroll.y));
    }
}

/// One scroll bar. Returns the new scroll offset along its axis when the user moved it.
fn scroll_bar(
    ui: &Ui,
    id: egui::Id,
    track: Rect,
    vertical: bool,
    viewport: f32,
    content: f32,
    scroll: f32,
) -> Option<f32> {
    let along = |p: Pos2| {
        if vertical {
            p.y - track.min.y
        } else {
            p.x - track.min.x
        }
    };
    let track_len = if vertical {
        track.height()
    } else {
        track.width()
    };
    let response = ui.interact(track, id, Sense::click_and_drag());
    let (start, len) = thumb(track_len, viewport, content, scroll);

    let mut result = None;
    if content > viewport {
        if (response.drag_started() || response.clicked())
            && let Some(p) = response.interact_pointer_pos()
        {
            let at = along(p);
            if at < start || at > start + len {
                // Pressed beside the thumb: jump so the thumb is centered there.
                result = Some(scroll_for_thumb(
                    track_len,
                    viewport,
                    content,
                    at - len / 2.0,
                ));
            }
        } else if response.dragged() {
            let d = response.drag_delta();
            let moved = if vertical { d.y } else { d.x };
            result = Some(scroll_for_thumb(
                track_len,
                viewport,
                content,
                start + moved,
            ));
        }
    }

    let visuals = ui.visuals();
    let painter = ui.painter();
    painter.rect_filled(track, 0.0, visuals.extreme_bg_color);
    let (start, len) = match result {
        Some(s) => thumb(track_len, viewport, content, s),
        None => (start, len),
    };
    let thumb_rect = if vertical {
        Rect::from_min_size(track.min + vec2(2.0, start), vec2(track.width() - 4.0, len))
    } else {
        Rect::from_min_size(
            track.min + vec2(start, 2.0),
            vec2(len, track.height() - 4.0),
        )
    };
    let fill = if response.dragged() {
        visuals.widgets.active.bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.bg_fill
    } else {
        visuals.widgets.inactive.bg_fill
    };
    if content > viewport {
        painter.rect_filled(thumb_rect, 4.0, fill);
    }
    result
}

#[cfg(test)]
mod tests;

/// The widget driven frame by frame without a window, on real documents.
#[cfg(test)]
mod widget_tests;
