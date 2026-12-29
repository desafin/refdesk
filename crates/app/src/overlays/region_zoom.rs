//! Zooming and panning with the pointer in the PDF view: the region zoom (VIEW-14) and dragging
//! the view with the middle button (VIEW-6).
//!
//! Region zoom: the "Zoom to Area" command arms the focused view. A drag then draws a rectangle,
//! and on release the view zooms so that the rectangle fills it (the smaller of the two factors,
//! stopping at the largest zoom) with the rectangle in the middle. The zoom mode and the place
//! before the first region zoom are remembered; "Previous Zoom" goes back to them.
//!
//! Middle-button pan: pressing the wheel button on a page and moving more than [`PAN_SLOP`]
//! drags the view along. A press and release without that movement stays a middle click (a link
//! under it opens in a new tab, LINK-6).
//!
//! The decisions are plain functions on plain data, tested without egui (rule R-10): the new
//! zoom and the place kept in the middle ([`plan`]), the drag rectangle ([`drag_rect`]) and the
//! pan offset ([`Pan`]). [`input`] and [`paint`] are the egui part.

use egui::{Color32, CursorIcon, Key, Modifiers, PointerButton, Stroke, StrokeKind, Ui};
use refdesk_core::layout::{MAX_ZOOM, MIN_ZOOM, PIXELS_PER_POINT_AT_100};
use refdesk_core::{DocumentInfo, Location, PageLayout, Point, Rect, Size, ViewState, ZoomMode};

use crate::i18n::tr;
use crate::state::{AppState, StatusNotice, Tab, TabId};
use crate::views::pdf_view::{PdfViewUiState, anchor_at};

/// A rectangle with a side shorter than this (logical pixels) is ignored.
pub const MIN_SIDE: f32 = 8.0;
/// The middle button has to move this far (logical pixels) before a press becomes a pan.
pub const PAN_SLOP: f32 = 4.0;
/// How long the status bar keeps the hint of an armed view (seconds). The hint goes earlier
/// when the mode ends.
pub const HINT_SECS: f64 = 60.0;

// ------------------------------------------------------------------------------------------------
// Decisions
// ------------------------------------------------------------------------------------------------

/// The zoom factor (1.0 = 100%) that makes a rectangle of the viewport fill the viewport, from
/// the factor `current`: the smaller of the horizontal and vertical ratio, limited to the zoom
/// range. `None` for a rectangle with a side shorter than [`MIN_SIDE`].
pub fn fit_zoom(rect: Rect, viewport: Size, current: f32) -> Option<f32> {
    if !(rect.width() >= MIN_SIDE && rect.height() >= MIN_SIDE) {
        return None;
    }
    let factor = (viewport.w / rect.width()).min(viewport.h / rect.height());
    if !(factor.is_finite() && factor > 0.0 && current.is_finite() && current > 0.0) {
        return None;
    }
    Some((current * factor).clamp(MIN_ZOOM, MAX_ZOOM))
}

/// What a region zoom does: the new zoom factor and the document place that goes to the middle
/// of the viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// The new zoom factor (1.0 = 100%).
    pub zoom: f32,
    /// The middle of the rectangle, in page space.
    pub keep: Location,
}

/// The region zoom for `rect` (relative to the top-left corner of the viewport) in a view laid
/// out as `layout`, scrolled to `scroll`, of size `viewport`.
pub fn plan(layout: &PageLayout, scroll: Point, rect: Rect, viewport: Size) -> Option<Plan> {
    let current = layout.scale() / PIXELS_PER_POINT_AT_100;
    let zoom = fit_zoom(rect, viewport, current)?;
    let middle = Point::new(
        scroll.x + (rect.x0 + rect.x1) / 2.0,
        scroll.y + (rect.y0 + rect.y1) / 2.0,
    );
    Some(Plan {
        zoom,
        keep: anchor_at(layout, middle),
    })
}

/// The scroll offset after a region zoom, in the new layout: the kept place in the middle of the
/// viewport, as far as the document allows.
pub fn scroll_after(layout: &PageLayout, plan: &Plan, viewport: Size) -> Point {
    layout.scroll_to_keep(
        plan.keep,
        Point::new(viewport.w / 2.0, viewport.h / 2.0),
        viewport,
    )
}

/// The rectangle of a drag that started at the document place `start` and is at `pointer`
/// (relative to the viewport), limited to the viewport.
pub fn drag_rect(
    layout: &PageLayout,
    scroll: Point,
    start: Location,
    pointer: Point,
    viewport: Size,
) -> Rect {
    let p = layout.content_pos(start);
    let a = Point::new(p.x - scroll.x, p.y - scroll.y);
    let r = Rect::from_points(a, pointer);
    Rect::new(
        r.x0.clamp(0.0, viewport.w),
        r.y0.clamp(0.0, viewport.h),
        r.x1.clamp(0.0, viewport.w),
        r.y1.clamp(0.0, viewport.h),
    )
}

/// A pan in progress or about to start: where the middle button went down (relative to the
/// viewport) and the scroll offset then. Not saved; only held while the button is down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pan {
    press: Option<(Point, Point)>,
    active: bool,
}

impl Pan {
    /// The middle button went down at `at` with the view scrolled to `scroll`.
    pub fn press(&mut self, at: Point, scroll: Point) {
        self.press = Some((at, scroll));
        self.active = false;
    }

    /// The pointer is at `at`. Returns the scroll offset the view moves to once the pointer
    /// went [`PAN_SLOP`] away from the press (and from then on), else `None`.
    pub fn moved(&mut self, at: Point) -> Option<Point> {
        let (from, scroll) = self.press?;
        let (dx, dy) = (at.x - from.x, at.y - from.y);
        if !self.active && dx.hypot(dy) < PAN_SLOP {
            return None;
        }
        self.active = true;
        Some(Point::new(scroll.x - dx, scroll.y - dy))
    }

    /// The button went up. Returns whether it was a pan (else it is a click).
    pub fn release(&mut self) -> bool {
        let was = self.active;
        *self = Pan::default();
        was
    }

    /// Whether the view is being dragged.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Whether the middle button is down after a press in the view.
    pub fn is_pressed(&self) -> bool {
        self.press.is_some()
    }
}

// ------------------------------------------------------------------------------------------------
// The state of one view
// ------------------------------------------------------------------------------------------------

/// What the region zoom is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mode {
    /// Not zooming.
    #[default]
    Off,
    /// Waiting for a drag.
    Armed,
    /// A drag is going on.
    Dragging {
        /// Where the button went down, in page space.
        start: Location,
        /// The pointer relative to the top-left corner of the view.
        pointer: Point,
    },
}

/// The zoom and place before the first region zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Remembered {
    /// The zoom mode (fit width, fit page or a factor).
    pub zoom: ZoomMode,
    /// The top-left corner of the view.
    pub anchor: Location,
}

/// The region zoom and the middle-button pan of one PDF view. Not saved; a copy of a view keeps
/// only the remembered zoom.
#[derive(Debug, Default)]
pub struct RegionZoom {
    mode: Mode,
    /// What "Previous Zoom" goes back to.
    pub previous: Option<Remembered>,
    pan: Pan,
}

impl Clone for RegionZoom {
    fn clone(&self) -> RegionZoom {
        RegionZoom {
            previous: self.previous,
            ..RegionZoom::default()
        }
    }
}

impl RegionZoom {
    /// The mode.
    #[cfg(test)]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Whether the view waits for or draws a rectangle.
    pub fn is_active(&self) -> bool {
        self.mode != Mode::Off
    }

    /// Whether the view is being dragged with the middle button.
    pub fn panning(&self) -> bool {
        self.pan.is_active()
    }

    /// Arms the view, or disarms it when it is armed.
    pub fn toggle(&mut self) {
        self.mode = if self.is_active() {
            Mode::Off
        } else {
            Mode::Armed
        };
    }

    /// Leaves the mode, abandoning a drag.
    pub fn cancel(&mut self) {
        self.mode = Mode::Off;
    }

    /// Records the zoom before a region zoom, unless one is remembered already (repeated region
    /// zooms go back to the first one's).
    pub fn remember(&mut self, view: &ViewState) {
        if self.previous.is_none() {
            self.previous = Some(Remembered {
                zoom: view.zoom,
                anchor: view.anchor,
            });
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Commands (called by `dispatch`)
// ------------------------------------------------------------------------------------------------

/// "Zoom to Area": arms the region zoom of a PDF view (or disarms it), and tells how in the
/// status bar. The capture mode and the selection are left, since the drag now draws the area.
pub fn start(state: &mut AppState, tab: TabId, ctx: &egui::Context) {
    let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) else {
        return;
    };
    pdf.ui.selection.clear();
    pdf.ui.capture.cancel();
    pdf.ui.region_zoom.toggle();
    if pdf.ui.region_zoom.is_active() {
        state.status_notice = Some(StatusNotice {
            text: tr("zoom_region.hint").to_owned(),
            until: ctx.input(|i| i.time) + HINT_SECS,
        });
    }
    ctx.request_repaint();
}

/// "Previous Zoom": the zoom mode and place before the first region zoom, which is forgotten.
pub fn back(state: &mut AppState, tab: TabId) {
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab)
        && let Some(prev) = pdf.ui.region_zoom.previous.take()
    {
        pdf.view.zoom = prev.zoom;
        pdf.view.anchor = prev.anchor;
    }
}

/// Whether the focused PDF view remembers a zoom to go back to.
pub fn can_go_back(state: &AppState) -> bool {
    state
        .focused_pdf()
        .is_some_and(|(_, pdf)| pdf.ui.region_zoom.previous.is_some())
}

/// Called after each frame's actions: the hint goes from the status bar once no view is armed.
pub fn settle(state: &mut AppState) {
    let hint = tr("zoom_region.hint");
    if state.status_notice.as_ref().is_none_or(|n| n.text != hint) {
        return;
    }
    let armed = state
        .tabs
        .iter()
        .any(|(_, tab)| matches!(tab, Tab::Pdf(p) if p.ui.region_zoom.is_active()));
    if !armed {
        state.status_notice = None;
    }
}

// ------------------------------------------------------------------------------------------------
// egui
// ------------------------------------------------------------------------------------------------

fn viewport_pos(view_rect: egui::Rect, pos: egui::Pos2) -> Point {
    let v = pos - view_rect.min;
    Point::new(v.x, v.y)
}

/// Reads this frame's input for the middle-button pan and the region zoom. Returns true while
/// either is going on: the pointer is then not for hovering links or words.
///
/// Called right after the capture mode's input. While the region zoom is armed the primary
/// button's events are taken away from the rest of the view (no selection, no link is followed);
/// a middle release that ends a pan is taken away too, so it does not count as a click.
pub fn input(
    ui: &Ui,
    response: &egui::Response,
    view_rect: egui::Rect,
    focused: bool,
    view: &mut ViewState,
    state: &mut PdfViewUiState,
    info: &DocumentInfo,
) -> bool {
    let panning = pan_input(ui, response, view_rect, state);
    if !state.region_zoom.is_active() {
        return panning;
    }
    if !focused || state.capture.is_active() {
        state.region_zoom.cancel();
        return panning;
    }
    if !ui.ctx().text_edit_focused()
        && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
    {
        state.region_zoom.cancel();
        return panning;
    }
    let Some(layout) = state.layout().cloned() else {
        return panning;
    };
    let viewport = state.viewport();
    let events = ui.input(|i| i.events.clone());
    for event in events {
        let scroll = state.scroll();
        match (event, state.region_zoom.mode) {
            (
                egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    ..
                },
                Mode::Armed,
            ) if response.hovered() && view_rect.contains(pos) => {
                let vp = viewport_pos(view_rect, pos);
                state.region_zoom.mode = Mode::Dragging {
                    start: anchor_at(&layout, Point::new(scroll.x + vp.x, scroll.y + vp.y)),
                    pointer: vp,
                };
            }
            (egui::Event::PointerMoved(pos), Mode::Dragging { start, .. }) => {
                state.region_zoom.mode = Mode::Dragging {
                    start,
                    pointer: viewport_pos(view_rect, pos),
                };
            }
            (
                egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    ..
                },
                Mode::Dragging { start, .. },
            ) => {
                state.region_zoom.mode = Mode::Off;
                let rect = drag_rect(
                    &layout,
                    scroll,
                    start,
                    viewport_pos(view_rect, pos),
                    viewport,
                );
                if let Some(plan) = plan(&layout, scroll, rect, viewport) {
                    apply(view, state, info, &plan);
                }
            }
            (
                egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Secondary,
                    pressed: true,
                    ..
                },
                _,
            ) if view_rect.contains(pos) => state.region_zoom.cancel(),
            _ => {}
        }
        if !state.region_zoom.is_active() {
            break;
        }
    }
    if let Mode::Dragging { start, .. } = state.region_zoom.mode {
        // The pointer may be still while the view scrolls under it.
        if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
            state.region_zoom.mode = Mode::Dragging {
                start,
                pointer: viewport_pos(view_rect, pos),
            };
        }
        // The release happened where this view saw no event.
        if !ui.input(|i| i.pointer.primary_down()) {
            state.region_zoom.cancel();
        }
    }
    ui.input_mut(|i| {
        i.events.retain(|e| {
            !matches!(
                e,
                egui::Event::PointerButton {
                    button: PointerButton::Primary | PointerButton::Secondary,
                    ..
                } | egui::Event::PointerMoved(_)
            )
        });
    });
    true
}

/// Zooms the view as planned: remembers the zoom before, sets the new factor and scrolls the kept
/// place to the middle.
fn apply(view: &mut ViewState, state: &mut PdfViewUiState, info: &DocumentInfo, plan: &Plan) {
    let viewport = state.viewport();
    state.region_zoom.remember(view);
    view.zoom = ZoomMode::Custom(plan.zoom);
    state.sync(view, &info.page_sizes, info.kind, info.generation, viewport);
    if let Some(layout) = state.layout() {
        let to = scroll_after(layout, plan, viewport);
        state.scroll_to(to);
    }
}

/// The middle-button pan: a press in the view starts it, moving past [`PAN_SLOP`] drags the
/// view, the release ends it. Returns whether the view is being dragged.
fn pan_input(
    ui: &Ui,
    response: &egui::Response,
    view_rect: egui::Rect,
    state: &mut PdfViewUiState,
) -> bool {
    let events = ui.input(|i| i.events.clone());
    let mut drop_release = false;
    for event in events {
        match event {
            egui::Event::PointerButton {
                pos,
                button: PointerButton::Middle,
                pressed: true,
                ..
            } if response.hovered() && view_rect.contains(pos) => {
                let scroll = state.scroll();
                state
                    .region_zoom
                    .pan
                    .press(viewport_pos(view_rect, pos), scroll);
            }
            egui::Event::PointerMoved(pos) => {
                if let Some(to) = state.region_zoom.pan.moved(viewport_pos(view_rect, pos)) {
                    state.scroll_to(to);
                    // The release that ends the drag is no click on a link.
                    state.links.middle_down = false;
                }
            }
            egui::Event::PointerButton {
                button: PointerButton::Middle,
                pressed: false,
                ..
            } => {
                drop_release |= state.region_zoom.pan.release();
            }
            _ => {}
        }
    }
    // The release happened where this view saw no event.
    if state.region_zoom.pan.is_pressed() && !ui.input(|i| i.pointer.middle_down()) {
        state.region_zoom.pan.release();
    }
    if drop_release {
        ui.input_mut(|i| {
            i.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::PointerButton {
                        button: PointerButton::Middle,
                        pressed: false,
                        ..
                    }
                )
            });
        });
    }
    state.region_zoom.panning()
}

/// Draws the region zoom (the translucent rectangle being dragged) and sets the cursor: the
/// crosshair while armed, the grabbing hand while panning.
pub fn paint(ui: &Ui, view_rect: egui::Rect, state: &PdfViewUiState, hovered: bool) {
    if state.region_zoom.panning() {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        return;
    }
    if !state.region_zoom.is_active() {
        return;
    }
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
    }
    let (Mode::Dragging { start, pointer }, Some(layout)) =
        (state.region_zoom.mode, state.layout())
    else {
        return;
    };
    let r = drag_rect(layout, state.scroll(), start, pointer, state.viewport());
    let rect = egui::Rect::from_min_max(
        view_rect.min + egui::vec2(r.x0, r.y0),
        view_rect.min + egui::vec2(r.x1, r.y1),
    );
    let blue = Color32::from_rgb(90, 170, 255);
    let painter = ui.painter_at(view_rect);
    painter.rect_filled(rect, 0.0, blue.gamma_multiply(0.2));
    painter.rect_stroke(rect, 0.0, Stroke::new(1.5, blue), StrokeKind::Outside);
}

#[cfg(test)]
mod tests;

/// The region zoom and the pan in the drawn view, frame by frame, with the shortcut table running.
#[cfg(test)]
mod widget_tests;
