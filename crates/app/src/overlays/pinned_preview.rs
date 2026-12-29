//! Pinned link previews (LINK-14): the pin button of a link preview popup turns it into a small
//! window over the view that stays until it is closed.
//!
//! A pinned preview has a title line (the text of the link), a "Go there" button, a close button,
//! and the destination pages below. Dragging the title line moves it, dragging the bottom-right
//! corner resizes it (never smaller than [`MIN_W`] × [`MIN_H`], never out of the view). The wheel
//! over it scrolls its own content through the pages of the document; Ctrl+wheel zooms it. A tab
//! keeps up to [`MAX_PINNED`] of them (the oldest goes) as long as it lives; they are not saved.
//! Place and size are kept as fractions of the view, so they follow when the window is resized.
//!
//! The content is drawn like the link preview: parts of the textures in the cache, with a sharp
//! render asked for when there is none at the scale shown (R-1: nothing blocks). Positions are in
//! page space (R-5).
//!
//! The decisions are plain functions, tested without egui (rule R-10): moving and resizing
//! ([`moved`], [`resized`], [`fit`]), fractions and view rectangles ([`to_frac`], [`from_frac`]),
//! the content's layout and scrolling ([`content_layout`], [`scrolled`], [`zoomed`]) and the
//! limit on their number ([`PinnedPreviews::pin`]).

use egui::{Color32, CursorIcon, FontId, Id, Order, Sense, Stroke, StrokeKind, Ui, WidgetInfo};
use refdesk_core::layout::PIXELS_PER_POINT_AT_100;
use refdesk_core::{
    DocumentHandle, DocumentInfo, LayoutParams, Location, PageLayout, Point, Rect, RenderKey, Size,
    ZoomMode,
};

use crate::action::{Action, OpenHow};
use crate::i18n::tr;
use crate::overlays::link_preview::{self, HEADER_HEIGHT};
use crate::state::{AppState, DocId, Tab, TabId};
use crate::views::pdf_view::{PdfViewUiState, PixelInfo, anchor_at, render_scale_milli};
use crate::views::textures::TextureCache;

/// A tab keeps at most this many pinned previews.
pub const MAX_PINNED: usize = 4;
/// The smallest width of a pinned preview (logical pixels).
pub const MIN_W: f32 = 240.0;
/// The smallest height of a pinned preview (logical pixels).
pub const MIN_H: f32 = 160.0;
/// The side of the resize grip at the bottom-right corner.
pub const GRIP: f32 = 14.0;
/// The zoom of the content, relative to "the widest page fills the width", stays in this range.
pub const MIN_ZOOM: f32 = 0.5;
/// See [`MIN_ZOOM`].
pub const MAX_ZOOM: f32 = 4.0;
/// Space between pages in the content.
pub const PAGE_GAP: f32 = 6.0;

/// The space between pages in a preview of a document of `kind`: none for Markdown, like the
/// view (MD-3).
pub fn preview_gap(kind: refdesk_core::DocKind) -> f32 {
    match kind {
        refdesk_core::DocKind::Pdf => PAGE_GAP,
        refdesk_core::DocKind::Markdown => 0.0,
    }
}

// ------------------------------------------------------------------------------------------------
// Place and size
// ------------------------------------------------------------------------------------------------

/// A rectangle of a view of size `view` as fractions of it.
pub fn to_frac(rect: Rect, view: Size) -> Rect {
    let (w, h) = (view.w.max(1.0), view.h.max(1.0));
    Rect::new(rect.x0 / w, rect.y0 / h, rect.x1 / w, rect.y1 / h)
}

/// The rectangle that fractions stand for in a view of size `view`, made to fit it ([`fit`]).
pub fn from_frac(frac: Rect, view: Size) -> Rect {
    fit(
        Rect::new(
            frac.x0 * view.w,
            frac.y0 * view.h,
            frac.x1 * view.w,
            frac.y1 * view.h,
        ),
        view,
    )
}

/// A rectangle made to fit a view of size `view`: at least [`MIN_W`] × [`MIN_H`] (unless the view
/// is smaller), at most the view, and moved inside it.
pub fn fit(rect: Rect, view: Size) -> Rect {
    let w = rect.width().max(MIN_W).min(view.w.max(0.0));
    let h = rect.height().max(MIN_H).min(view.h.max(0.0));
    let x0 = rect.x0.min(view.w - w).max(0.0);
    let y0 = rect.y0.min(view.h - h).max(0.0);
    Rect::new(x0, y0, x0 + w, y0 + h)
}

/// The rectangle moved by `(dx, dy)`, kept inside the view.
pub fn moved(rect: Rect, dx: f32, dy: f32, view: Size) -> Rect {
    fit(
        Rect::new(rect.x0 + dx, rect.y0 + dy, rect.x1 + dx, rect.y1 + dy),
        view,
    )
}

/// The rectangle with its bottom-right corner moved by `(dx, dy)`: the top-left corner stays,
/// the size stays within [`MIN_W`] × [`MIN_H`] and the view's edge.
pub fn resized(rect: Rect, dx: f32, dy: f32, view: Size) -> Rect {
    let w = (rect.width() + dx).min(view.w - rect.x0).max(MIN_W);
    let h = (rect.height() + dy).min(view.h - rect.y0).max(MIN_H);
    fit(Rect::new(rect.x0, rect.y0, rect.x0 + w, rect.y0 + h), view)
}

// ------------------------------------------------------------------------------------------------
// The content
// ------------------------------------------------------------------------------------------------

/// The layout of the content of a pinned preview whose page area is `area`: the pages one under
/// the other `gap` apart (see [`preview_gap`]), the widest as wide as the area times `zoom`.
pub fn content_layout(page_sizes: &[Size], gap: f32, area: Size, zoom: f32) -> PageLayout {
    let widest = page_sizes.iter().map(|s| s.w).fold(0.0_f32, f32::max);
    let scale = if widest > 0.0 {
        area.w / widest * zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        PIXELS_PER_POINT_AT_100
    };
    PageLayout::new(
        page_sizes,
        LayoutParams {
            viewport: area,
            zoom: ZoomMode::Custom(scale / PIXELS_PER_POINT_AT_100),
            gap,
            margin: 0.0,
            fit_page: 0,
        },
    )
}

/// The scroll offset of the content for the place `anchor` at its top-left corner, within the
/// document (no further up than its start, no further down than its end).
pub fn content_scroll(layout: &PageLayout, anchor: Location, area: Size) -> Point {
    layout.clamp_scroll(layout.content_pos(anchor), area)
}

/// The place at the top-left corner after scrolling the content by `delta` content pixels
/// (positive y moves towards the end of the document), stopping at the start and the end.
pub fn scrolled(layout: &PageLayout, anchor: Location, delta: Point, area: Size) -> Location {
    let s = content_scroll(layout, anchor, area);
    let to = layout.clamp_scroll(Point::new(s.x + delta.x, s.y + delta.y), area);
    anchor_at(layout, to)
}

/// The zoom and the place at the top-left corner after zooming the content by `factor` around
/// `pointer` (relative to the page area): the document point under the pointer stays there.
pub fn zoomed(
    page_sizes: &[Size],
    gap: f32,
    area: Size,
    anchor: Location,
    zoom: f32,
    factor: f32,
    pointer: Point,
) -> (Location, f32) {
    let new_zoom = (zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    let old = content_layout(page_sizes, gap, area, zoom);
    let s = content_scroll(&old, anchor, area);
    let under = anchor_at(&old, Point::new(s.x + pointer.x, s.y + pointer.y));
    let new = content_layout(page_sizes, gap, area, new_zoom);
    let to = new.scroll_to_keep(under, pointer, area);
    (anchor_at(&new, to), new_zoom)
}

// ------------------------------------------------------------------------------------------------
// The state of one view
// ------------------------------------------------------------------------------------------------

/// One pinned preview. Page space and fractions only (R-5).
#[derive(Clone, Debug, PartialEq)]
pub struct Pinned {
    id: u64,
    /// The text of the link: "Page 12 — 7.3 State management".
    pub title: String,
    /// Where the link leads.
    pub dest: Location,
    /// The place at the top-left corner of the content when it was pinned.
    start: Location,
    /// The place at the top-left corner of the content.
    pub anchor: Location,
    /// The zoom of the content (1 = the widest page fills the width).
    pub zoom: f32,
    /// Place and size as fractions of the view.
    pub frac: Rect,
}

impl Pinned {
    /// Where "Go there" goes: the destination, or the place the content was scrolled to.
    pub fn go_target(&self) -> Location {
        if self.anchor == self.start {
            self.dest
        } else {
            Location::new(self.anchor.page, 0.0, self.anchor.y.max(0.0))
        }
    }
}

/// What the link preview hands over when its pin is pressed.
#[derive(Clone, Debug, PartialEq)]
pub struct PinRequest {
    /// The title line.
    pub title: String,
    /// Where the link leads.
    pub dest: Location,
    /// The page space y at the top of the picture.
    pub top: f32,
    /// The popup, relative to the view.
    pub rect: Rect,
    /// The size of the view.
    pub view: Size,
}

/// The pinned previews of one PDF view, oldest first. Not saved; a copy of a view starts without
/// them.
#[derive(Debug, Default)]
pub struct PinnedPreviews {
    items: Vec<Pinned>,
    next_id: u64,
}

impl Clone for PinnedPreviews {
    fn clone(&self) -> PinnedPreviews {
        PinnedPreviews::default()
    }
}

impl PinnedPreviews {
    /// Pins a preview; beyond [`MAX_PINNED`] the oldest is closed.
    pub fn pin(&mut self, req: PinRequest) {
        let id = self.next_id;
        self.next_id += 1;
        let start = Location::new(req.dest.page, 0.0, req.top);
        self.items.push(Pinned {
            id,
            title: req.title,
            dest: req.dest,
            start,
            anchor: start,
            zoom: 1.0,
            frac: to_frac(req.rect, req.view),
        });
        if self.items.len() > MAX_PINNED {
            let excess = self.items.len() - MAX_PINNED;
            self.items.drain(..excess);
        }
    }

    /// The pinned previews, oldest first.
    #[cfg(test)]
    pub fn items(&self) -> &[Pinned] {
        &self.items
    }

    /// How many there are.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Closes all of them.
    pub fn close_all(&mut self) {
        self.items.clear();
    }

    fn close(&mut self, id: u64) {
        self.items.retain(|p| p.id != id);
    }
}

// ------------------------------------------------------------------------------------------------
// Commands (called by `dispatch`)
// ------------------------------------------------------------------------------------------------

/// "Close All Pinned Previews" of a PDF tab.
pub fn close_all(state: &mut AppState, tab: TabId) {
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) {
        pdf.ui.links.pinned.close_all();
    }
}

/// Whether the focused PDF view has pinned previews.
pub fn has_pinned(state: &AppState) -> bool {
    state
        .focused_pdf()
        .is_some_and(|(_, pdf)| !pdf.ui.links.pinned.is_empty())
}

// ------------------------------------------------------------------------------------------------
// egui
// ------------------------------------------------------------------------------------------------

/// What [`show`] needs besides the state.
pub struct Env<'a> {
    /// The tab, for ids and for the jump of "Go there".
    pub tab: TabId,
    /// The view on screen.
    pub view_rect: egui::Rect,
    /// The document in the texture cache.
    pub doc_id: DocId,
    /// The document.
    pub doc: &'a DocumentHandle,
    /// Its pages.
    pub info: &'a DocumentInfo,
    /// Device facts for the scale of the renders.
    pub pixels: PixelInfo,
}

fn to_egui(view_rect: egui::Rect, r: Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        view_rect.min + egui::vec2(r.x0, r.y0),
        view_rect.min + egui::vec2(r.x1, r.y1),
    )
}

/// The parts of a pinned preview on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parts {
    /// The whole window.
    pub rect: egui::Rect,
    /// The title line.
    pub header: egui::Rect,
    /// The part of the title line that moves the window.
    pub handle: egui::Rect,
    /// The "Go there" button.
    pub go: egui::Rect,
    /// The close button.
    pub close: egui::Rect,
    /// The pages.
    pub content: egui::Rect,
    /// The resize grip.
    pub grip: egui::Rect,
}

/// Where the parts of a pinned preview are, for a window at `rect` whose "Go there" button is
/// `go_w` wide.
pub fn parts(rect: egui::Rect, go_w: f32) -> Parts {
    let header = egui::Rect::from_min_max(
        rect.min,
        egui::pos2(rect.max.x, (rect.min.y + HEADER_HEIGHT).min(rect.max.y)),
    );
    let close = egui::Rect::from_min_max(
        egui::pos2(header.max.x - HEADER_HEIGHT, header.min.y),
        header.max,
    );
    let go = egui::Rect::from_min_max(
        egui::pos2(close.min.x - go_w, header.min.y),
        egui::pos2(close.min.x, header.max.y),
    );
    let handle = egui::Rect::from_min_max(header.min, egui::pos2(go.min.x, header.max.y));
    let content = egui::Rect::from_min_max(egui::pos2(rect.min.x, header.max.y), rect.max);
    let grip = egui::Rect::from_min_max(rect.max - egui::vec2(GRIP, GRIP), rect.max);
    Parts {
        rect,
        header,
        handle,
        go,
        close,
        content,
        grip,
    }
}

/// The width of the "Go there" button.
fn go_width(ui: &Ui) -> f32 {
    let galley = ui.painter().layout_no_wrap(
        tr("pin.go").to_owned(),
        FontId::proportional(12.0),
        Color32::WHITE,
    );
    galley.size().x + 14.0
}

/// The parts of the pinned previews of a view on screen, oldest first (tests).
#[cfg(test)]
pub(crate) fn screen_parts(
    ui_ctx: &egui::Context,
    state: &PdfViewUiState,
    view_rect: egui::Rect,
) -> Vec<Parts> {
    let view = Size::new(view_rect.width(), view_rect.height());
    let go_w = ui_ctx.fonts_mut(|f| {
        f.layout_no_wrap(
            tr("pin.go").to_owned(),
            FontId::proportional(12.0),
            Color32::WHITE,
        )
        .size()
        .x
    }) + 14.0;
    state
        .links
        .pinned
        .items()
        .iter()
        .map(|p| parts(to_egui(view_rect, from_frac(p.frac, view)), go_w))
        .collect()
}

/// A button drawn by hand: a hover background, the text in the middle, an accessible name.
fn header_button(ui: &Ui, rect: egui::Rect, id: Id, text: &str, name: &str) -> bool {
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::accesskit::Role::Button, true, name));
    let visuals = ui.visuals();
    if response.hovered() {
        ui.painter()
            .rect_filled(rect.shrink(2.0), 3.0, visuals.widgets.hovered.weak_bg_fill);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        FontId::proportional(12.0),
        visuals.text_color(),
    );
    response.clicked()
}

/// Draws the pinned previews of a view and applies what is done to them: moving, resizing,
/// scrolling and zooming the content, "Go there" (an action) and closing.
pub fn show(
    ui: &Ui,
    state: &mut PdfViewUiState,
    textures: &mut TextureCache,
    queue: &mut Vec<Action>,
    env: &Env,
) {
    if state.links.pinned.is_empty() {
        return;
    }
    let view = Size::new(env.view_rect.width(), env.view_rect.height());
    let go_w = go_width(ui);
    let blank = crate::theme::blank_page(textures.page_colors());
    let visuals = ui.visuals().clone();
    let sizes = &env.info.page_sizes;
    let gap = preview_gap(env.info.kind);
    let mut closed = None;
    for p in &mut state.links.pinned.items {
        let rect = from_frac(p.frac, view);
        let screen = to_egui(env.view_rect, rect);
        let parts = parts(screen, go_w);
        let base = Id::unique(("pinned_preview", env.tab, p.id));
        let area = Size::new(parts.content.width(), parts.content.height());
        let mut drag = egui::Vec2::ZERO;
        let mut grow = egui::Vec2::ZERO;
        let mut go = false;
        let mut close = false;
        egui::Area::new(base)
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .constrain(false)
            .show(ui.ctx(), |ui| {
                let (_, bg) = ui.allocate_exact_size(screen.size(), Sense::click());
                let painter = ui.painter().with_clip_rect(screen);
                painter.rect_filled(screen, 4.0, visuals.window_fill);

                // The pages.
                let layout = content_layout(sizes, gap, area, p.zoom);
                let scroll = content_scroll(&layout, p.anchor, area);
                let content_painter = painter.with_clip_rect(parts.content);
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                for page in layout.visible_pages(scroll, area) {
                    let r = layout.page_rect(page);
                    let at = parts.content.min + egui::vec2(r.x0 - scroll.x, r.y0 - scroll.y);
                    let page_rect =
                        egui::Rect::from_min_size(at, egui::vec2(r.width(), r.height()));
                    let page_pt = sizes.get(page as usize).copied().unwrap_or_default();
                    let key = RenderKey {
                        page,
                        scale_milli: render_scale_milli(layout.scale(), page_pt, env.pixels),
                        generation: env.info.generation,
                    };
                    match link_preview::page_texture(textures, env.doc_id, env.doc, key) {
                        Some(id) => {
                            content_painter.image(id, page_rect, uv, Color32::WHITE);
                        }
                        None => {
                            content_painter.rect_filled(page_rect, 0.0, blank);
                        }
                    }
                }

                // The title line.
                painter.rect_filled(
                    parts.header,
                    0.0,
                    visuals.widgets.noninteractive.weak_bg_fill,
                );
                link_preview::paint_title(&painter, parts.handle, &p.title, visuals.text_color());
                let handle = ui.interact(parts.handle, base.with("handle"), Sense::drag());
                handle.widget_info(|| {
                    WidgetInfo::labeled(
                        egui::accesskit::Role::Label,
                        true,
                        tr("pin.window").replace("{title}", &p.title),
                    )
                });
                if handle.hovered() || handle.dragged() {
                    ui.ctx().set_cursor_icon(CursorIcon::Grab);
                }
                if handle.dragged() {
                    drag = handle.drag_delta();
                }
                go = header_button(ui, parts.go, base.with("go"), tr("pin.go"), tr("pin.go"));
                close = header_button(ui, parts.close, base.with("close"), "×", tr("pin.close"));

                // The resize grip: three short diagonal lines.
                let grip = ui.interact(parts.grip, base.with("grip"), Sense::drag());
                grip.widget_info(|| {
                    WidgetInfo::labeled(egui::accesskit::Role::Button, true, tr("pin.resize"))
                });
                if grip.hovered() || grip.dragged() {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
                }
                if grip.dragged() {
                    grow = grip.drag_delta();
                }
                let stroke = Stroke::new(1.0, visuals.weak_text_color());
                for k in [4.0, 8.0, 12.0] {
                    painter.line_segment(
                        [
                            egui::pos2(parts.grip.max.x - k, parts.grip.max.y - 2.0),
                            egui::pos2(parts.grip.max.x - 2.0, parts.grip.max.y - k),
                        ],
                        stroke,
                    );
                }
                painter.rect_stroke(
                    screen,
                    4.0,
                    Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color),
                    StrokeKind::Inside,
                );

                // The wheel over it scrolls its own content; Ctrl+wheel zooms it.
                if bg.contains_pointer() || handle.contains_pointer() {
                    let (delta, factor, pointer) = ui.input_mut(|i| {
                        let d = i.smooth_scroll_delta;
                        i.smooth_scroll_delta = egui::Vec2::ZERO;
                        (d, i.zoom_delta(), i.pointer.hover_pos())
                    });
                    if factor != 1.0
                        && let Some(pos) = pointer
                    {
                        let at = pos - parts.content.min;
                        let (anchor, zoom) = zoomed(
                            sizes,
                            gap,
                            area,
                            p.anchor,
                            p.zoom,
                            factor,
                            Point::new(at.x, at.y),
                        );
                        p.anchor = anchor;
                        p.zoom = zoom;
                    }
                    if delta != egui::Vec2::ZERO {
                        let layout = content_layout(sizes, gap, area, p.zoom);
                        p.anchor =
                            scrolled(&layout, p.anchor, Point::new(-delta.x, -delta.y), area);
                    }
                }
            });
        if drag != egui::Vec2::ZERO {
            p.frac = to_frac(moved(rect, drag.x, drag.y, view), view);
        }
        if grow != egui::Vec2::ZERO {
            p.frac = to_frac(resized(rect, grow.x, grow.y, view), view);
        }
        if go {
            queue.push(Action::Navigate {
                tab: env.tab,
                to: p.go_target(),
                how: OpenHow::Here,
            });
        }
        if close {
            closed = Some(p.id);
        }
    }
    if let Some(id) = closed {
        state.links.pinned.close(id);
    }
}

#[cfg(test)]
mod tests;

/// Pinned previews in the drawn view, frame by frame.
#[cfg(test)]
mod widget_tests;
