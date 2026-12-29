//! The hover preview of links inside the document (LINK-8).
//!
//! Resting the pointer on a link to another place in the same document opens a small popup with
//! the title line of the link ("12쪽 — 7.3.2 제목") and a picture of the destination, so that a
//! reference like "see 7.3.2" can be checked without leaving the place being read.
//!
//! Every decision is a plain function or plain data, tested without egui (rule R-10):
//! when the popup opens and closes ([`PreviewTimer`], with the time passed in), its size and
//! place ([`popup_size`], [`place`], [`popup_geometry`]), the part of the page it shows
//! ([`shot`]) and the texture it draws ([`choose_texture`]). [`update`] and [`show`] are the
//! egui part: they read the pointer and the keys, and paint the popup in the tooltip layer.
//!
//! The pin at the right end of the title line turns the popup into a pinned preview that stays
//! (LINK-14, `pinned_preview.rs`), which reuses the drawing helpers [`page_texture`] and
//! [`paint_title`].
//!
//! The popup draws a part of a texture that is in the cache already (the preview layer holds
//! every page). When there is no picture at the scale the popup needs, the preview is stretched
//! and a render is requested; the sharp one replaces it when it arrives (R-1: nothing blocks).

use std::time::Duration;

use egui::{
    Color32, CursorIcon, FontId, Id, Order, Pos2, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use refdesk_core::nav::dest::resolve;
use refdesk_core::{
    DocumentHandle, DocumentInfo, LinkTarget, Location, Priority, Rect, RenderKey, Size,
};

use crate::action::{Action, OpenHow};
use crate::i18n::tr;
use crate::overlays::pinned_preview::PinRequest;
use crate::state::{DocId, TabId};
use crate::views::links::{self, LinkHit};
use crate::views::pdf_view::{PdfViewUiState, PixelInfo, render_scale_milli};
use crate::views::textures::{Cache, Pick, TextureCache};

/// The pointer has to rest on a link this long (seconds) before the popup opens.
pub const SHOW_DELAY: f64 = 0.35;
/// The popup closes this long (seconds) after the pointer left both the link and the popup.
pub const CLOSE_DELAY: f64 = 0.2;
/// The picture starts this fraction of the page height above the destination, so that the
/// heading line is not at the very edge.
pub const REGION_ABOVE: f32 = 0.02;
/// The popup is this fraction of the view width wide...
pub const WIDTH_FRACTION: f32 = 0.6;
/// ...but at least this many logical pixels...
pub const MIN_WIDTH: f32 = 360.0;
/// ...and at most this many.
pub const MAX_WIDTH: f32 = 720.0;
/// The height of the popup is this times its width.
pub const HEIGHT_RATIO: f32 = 0.6;
/// Height of the title line at the top of the popup.
pub const HEADER_HEIGHT: f32 = 24.0;
/// Space between the link and the popup.
pub const GAP: f32 = 4.0;
/// The popup is never shorter than this, even where there is no room.
const MIN_HEIGHT: f32 = HEADER_HEIGHT + 24.0;

// ------------------------------------------------------------------------------------------------
// When it opens and closes
// ------------------------------------------------------------------------------------------------

/// Which link of which page the pointer is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LinkKey {
    /// The page the link is on (zero-based).
    pub page: u32,
    /// The index of the link in the list of its page.
    pub index: usize,
}

impl LinkKey {
    /// The key of a link found under the pointer.
    pub fn of(hit: &LinkHit) -> LinkKey {
        LinkKey {
            page: hit.page,
            index: hit.index,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Phase {
    /// No popup, and the pointer is not on a link that would open one.
    #[default]
    Idle,
    /// The pointer is on a link since `since`.
    Waiting { key: LinkKey, since: f64 },
    /// The popup is open. `away_since` is when the pointer left both the link and the popup.
    Open {
        key: LinkKey,
        away_since: Option<f64>,
    },
}

/// What one frame says about the pointer, for [`PreviewTimer::step`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// The time of the frame, in seconds.
    pub now: f64,
    /// The link under the pointer that would open a popup: an in-document link, with no
    /// selection being dragged. `None` otherwise.
    pub over: Option<LinkKey>,
    /// The pointer is over the popup.
    pub over_popup: bool,
    /// The view scrolled, a button was pressed (outside the popup) or a key was pressed.
    pub interrupted: bool,
    /// Something else has the user's attention: a menu, the search bar, the palette.
    pub blocked: bool,
}

/// The timing of the popup: [`SHOW_DELAY`] to open, [`CLOSE_DELAY`] to close.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PreviewTimer {
    phase: Phase,
    /// A link whose popup was closed by scrolling, a click or a key. It does not open again
    /// until the pointer has left that link.
    suppressed: Option<LinkKey>,
}

impl PreviewTimer {
    /// Advances to the frame `f`. Returns the link whose popup is open after it.
    pub fn step(&mut self, f: Frame) -> Option<LinkKey> {
        if f.blocked {
            self.phase = Phase::Idle;
            return None;
        }
        if f.interrupted {
            self.suppressed = f.over.or(self.open_key());
            self.phase = Phase::Idle;
            return None;
        }
        if self.suppressed.is_some() && self.suppressed != f.over {
            self.suppressed = None;
        }
        let over = f.over.filter(|k| Some(*k) != self.suppressed);
        self.phase = match self.phase {
            Phase::Idle => match over {
                Some(key) => Phase::Waiting { key, since: f.now },
                None => Phase::Idle,
            },
            Phase::Waiting { key, since } => match over {
                Some(k) if k == key && f.now - since >= SHOW_DELAY => Phase::Open {
                    key,
                    away_since: None,
                },
                Some(k) if k == key => Phase::Waiting { key, since },
                // Another link: the delay starts again.
                Some(k) => Phase::Waiting {
                    key: k,
                    since: f.now,
                },
                None => Phase::Idle,
            },
            Phase::Open { key, away_since } => match over {
                Some(k) if k == key => Phase::Open {
                    key,
                    away_since: None,
                },
                Some(k) => Phase::Waiting {
                    key: k,
                    since: f.now,
                },
                None if f.over_popup => Phase::Open {
                    key,
                    away_since: None,
                },
                None => {
                    let away = away_since.unwrap_or(f.now);
                    if f.now - away >= CLOSE_DELAY {
                        Phase::Idle
                    } else {
                        Phase::Open {
                            key,
                            away_since: Some(away),
                        }
                    }
                }
            },
        };
        self.open_key()
    }

    /// The link whose popup is open.
    pub fn open_key(&self) -> Option<LinkKey> {
        match self.phase {
            Phase::Open { key, .. } => Some(key),
            _ => None,
        }
    }

    /// Closes the popup now, and keeps it closed while the pointer stays on `key`.
    pub fn close(&mut self) {
        self.suppressed = self.open_key().or(self.suppressed);
        self.phase = Phase::Idle;
    }

    /// Time until something changes by itself (the popup opens or closes); `None` when nothing
    /// is pending. A frame is wanted then, and only then.
    pub fn remaining(&self, now: f64) -> Option<Duration> {
        let left = match self.phase {
            Phase::Waiting { since, .. } => SHOW_DELAY - (now - since),
            Phase::Open {
                away_since: Some(away),
                ..
            } => CLOSE_DELAY - (now - away),
            _ => return None,
        };
        Some(Duration::from_secs_f64(left.max(0.0)))
    }
}

/// Whether this frame's events close the popup at once: scrolling, any key, and a button
/// pressed anywhere but on the popup (a press on it is the start of a click on it).
pub fn interrupted_by(events: &[egui::Event], popup: Option<egui::Rect>) -> bool {
    events.iter().any(|event| match event {
        egui::Event::MouseWheel { .. } => true,
        egui::Event::Key { pressed: true, .. } => true,
        egui::Event::PointerButton {
            pressed: true, pos, ..
        } => !popup.is_some_and(|r| r.contains(*pos)),
        _ => false,
    })
}

/// Where a link leads when it may open a popup: the place in this document, limited to its
/// pages. Links to addresses and to other documents have none.
pub fn preview_target(target: &LinkTarget, page_sizes: &[Size]) -> Option<Location> {
    let LinkTarget::Internal(dest) = target else {
        return None;
    };
    let last = page_sizes.len().checked_sub(1)? as u32;
    let size = page_sizes
        .get(dest.page as usize)
        .copied()
        .unwrap_or_default();
    let mut at = resolve(dest, size);
    at.page = at.page.min(last);
    Some(at)
}

// ------------------------------------------------------------------------------------------------
// How big it is, where it is, what it shows
// ------------------------------------------------------------------------------------------------

/// The size of the popup in a view of this size: [`WIDTH_FRACTION`] of its width limited to
/// [`MIN_WIDTH`] ..= [`MAX_WIDTH`], [`HEIGHT_RATIO`] times that high. Never larger than the
/// view (then both sides shrink alike).
pub fn popup_size(view: Size) -> Size {
    let w = (view.w * WIDTH_FRACTION).clamp(MIN_WIDTH, MAX_WIDTH);
    let h = w * HEIGHT_RATIO;
    let fit = (view.w / w).min(view.h / h).clamp(0.0, 1.0);
    Size::new(w * fit, h * fit)
}

/// Which side of the link the popup is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Below the link.
    Below,
    /// Above the link.
    Above,
}

/// The place of a popup of `size` for a link whose visible part is `link`, in a view of size
/// `view` (all relative to the top-left corner of the view). Just below the link; when that
/// does not fit, above it; when neither fits, on the side with more room, with less height.
/// It does not cover the link, and does not leave the view sideways.
pub fn place(link: Rect, view: Size, size: Size) -> (Rect, Side) {
    let below = view.h - link.y1 - GAP;
    let above = link.y0 - GAP;
    let (side, height) = if below >= size.h {
        (Side::Below, size.h)
    } else if above >= size.h {
        (Side::Above, size.h)
    } else if below >= above {
        (Side::Below, below.max(MIN_HEIGHT).min(size.h))
    } else {
        (Side::Above, above.max(MIN_HEIGHT).min(size.h))
    };
    let top = match side {
        Side::Below => link.y1 + GAP,
        Side::Above => link.y0 - GAP - height,
    };
    let center = (link.x0 + link.x1) / 2.0;
    let left = (center - size.w / 2.0).min(view.w - size.w).max(0.0);
    (Rect::new(left, top, left + size.w, top + height), side)
}

/// The part of the destination page the popup shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    /// The region in page space: the whole width of the page.
    pub region: Rect,
    /// The same region as a fraction of the page, for drawing a part of its texture.
    pub uv: Rect,
    /// The height of the picture on screen, at most the height of the picture area (less when
    /// the page is shorter than the area).
    pub height: f32,
}

/// The region of a page of size `page` that fills a picture area of size `image` with the page
/// as wide as the area, starting [`REGION_ABOVE`] of the page height above `dest_y` and moved up
/// where it would run past the bottom of the page.
pub fn shot(dest_y: f32, page: Size, image: Size) -> Shot {
    if !(page.w > 0.0 && page.h > 0.0 && image.w > 0.0 && image.h > 0.0) {
        return Shot {
            region: Rect::new(0.0, 0.0, page.w.max(0.0), page.h.max(0.0)),
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            height: 0.0,
        };
    }
    // Logical pixels per pt: the page is as wide as the area.
    let scale = image.w / page.w;
    let height_pt = (image.h / scale).min(page.h);
    let top = (dest_y - page.h * REGION_ABOVE)
        .min(page.h - height_pt)
        .max(0.0);
    Shot {
        region: Rect::new(0.0, top, page.w, top + height_pt),
        uv: Rect::new(
            0.0,
            top / page.h,
            1.0,
            ((top + height_pt) / page.h).min(1.0),
        ),
        height: height_pt * scale,
    }
}

/// Everything about how the popup looks, in the view's coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// The whole popup.
    pub rect: Rect,
    /// Where the picture is drawn: under the title line, as high as [`Shot::height`].
    pub image: Rect,
    /// The title line.
    pub header: Rect,
    /// Which part of the page is shown.
    pub shot: Shot,
    /// Logical pixels per pt of the picture (for the render that would be sharp).
    pub scale: f32,
    /// Which side of the link it is on.
    pub side: Side,
}

/// The popup for a link whose visible part is `link` leading to `dest` on a page of size
/// `page`, in a view of size `view`.
pub fn popup_geometry(link: Rect, view: Size, dest: Location, page: Size) -> Geometry {
    let (rect, side) = place(link, view, popup_size(view));
    let header = Rect::new(
        rect.x0,
        rect.y0,
        rect.x1,
        (rect.y0 + HEADER_HEIGHT).min(rect.y1),
    );
    let area = Size::new(rect.width(), (rect.y1 - header.y1).max(0.0));
    let shot = shot(dest.y, page, area);
    let image = Rect::new(rect.x0, header.y1, rect.x1, header.y1 + shot.height);
    let scale = if page.w > 0.0 { area.w / page.w } else { 1.0 };
    Geometry {
        rect,
        image,
        header,
        shot,
        scale,
        side,
    }
}

/// The texture chosen for the popup.
#[derive(Debug, PartialEq, Eq)]
pub struct Chosen<'a, H> {
    /// The texture to draw; `None` when the page has none at all (a white page is drawn).
    pub texture: Option<&'a H>,
    /// It is the one at the scale the popup wants. When it is not, a render has to be asked
    /// for and this one is drawn stretched until it arrives.
    pub sharp: bool,
}

/// The texture to draw for a popup that wants `key`: the one at exactly that scale, else the
/// one of the same page whose scale is closest (the preview layer guarantees there is one once
/// the document has been preloaded).
pub fn choose_texture<H>(cache: &mut Cache<H>, doc: DocId, key: RenderKey) -> Chosen<'_, H> {
    match cache.pick(doc, key) {
        Pick::Exact(texture) => Chosen {
            texture: Some(texture),
            sharp: true,
        },
        Pick::Stretched(texture) => Chosen {
            texture: Some(texture),
            sharp: false,
        },
        Pick::Blank => Chosen {
            texture: None,
            sharp: false,
        },
    }
}

/// The part of a link the popup stays clear of: the union of its lines that are in the view.
pub fn visible_bounds(rects: &[Rect], view: Size) -> Option<Rect> {
    let view_rect = Rect::new(0.0, 0.0, view.w, view.h);
    rects
        .iter()
        .filter(|r| r.intersects(&view_rect))
        .copied()
        .reduce(|a, b| a.union(&b))
}

// ------------------------------------------------------------------------------------------------
// The state of one view
// ------------------------------------------------------------------------------------------------

/// What is shown by the open popup: kept while it is open, because the pointer may be on the
/// popup and no longer on the link. Page space only (R-5).
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    key: LinkKey,
    generation: u32,
    /// The place the link leads to.
    dest: Location,
    /// The size of the page there.
    page: Size,
    /// The title line.
    title: String,
    /// The lines of the link, in page space, on page `key.page`.
    rects: Vec<Rect>,
}

/// What a view remembers about the popup. Not saved.
#[derive(Clone, Debug, Default)]
pub struct PreviewState {
    timer: PreviewTimer,
    shown: Option<Shown>,
    /// The command palette (or another overlay of the window) is open: no popup.
    pub overlay_open: bool,
}

impl PreviewState {
    /// Whether a popup is open.
    pub fn is_open(&self) -> bool {
        self.shown.is_some() && self.timer.open_key().is_some()
    }

    /// What is shown.
    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref().filter(|_| self.is_open())
    }

    fn close(&mut self) {
        self.timer.close();
        self.shown = None;
    }
}

#[cfg(test)]
impl Shown {
    /// The place the popup shows.
    pub(crate) fn dest(&self) -> Location {
        self.dest
    }

    /// The title line of the popup.
    pub(crate) fn title(&self) -> &str {
        &self.title
    }
}

// ------------------------------------------------------------------------------------------------
// egui
// ------------------------------------------------------------------------------------------------

/// What [`update`] needs from the view for one frame.
pub struct UpdateEnv<'a> {
    /// The view on screen.
    pub view_rect: egui::Rect,
    /// The time of the frame, in seconds.
    pub now: f64,
    /// The link under the pointer.
    pub hover: Option<&'a LinkHit>,
    /// The document.
    pub info: &'a DocumentInfo,
    /// Something else has the attention (menu, search bar, selecting).
    pub blocked: bool,
}

fn to_egui(view_rect: egui::Rect, r: Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        view_rect.min + vec2(r.x0, r.y0),
        view_rect.min + vec2(r.x1, r.y1),
    )
}

/// The geometry of the open popup in the view as it is now.
fn geometry(shown: &Shown, state: &PdfViewUiState, view_rect: egui::Rect) -> Option<Geometry> {
    let layout = state.layout()?;
    if shown.key.page >= layout.page_count() {
        return None;
    }
    let screen = links::screen_rects(layout, state.scroll(), shown.key.page, &shown.rects);
    let view = Size::new(view_rect.width(), view_rect.height());
    let link = visible_bounds(&screen, view)?;
    Some(popup_geometry(link, view, shown.dest, shown.page))
}

/// Decides, at the start of the frame, whether a popup is open: runs the timer on what the
/// pointer, the keys and the wheel did, and keeps what the popup shows. Returns whether it is
/// open. Asks for a frame when something is going to open or close by itself.
pub fn update(ui: &Ui, state: &mut PdfViewUiState, env: &UpdateEnv) -> bool {
    let target = env
        .hover
        .and_then(|h| preview_target(&h.link.target, &env.info.page_sizes).map(|dest| (h, dest)));
    let over = target.map(|(h, _)| LinkKey::of(h));

    let popup = state
        .links
        .preview
        .shown
        .as_ref()
        .and_then(|s| geometry(s, state, env.view_rect))
        .map(|g| to_egui(env.view_rect, g.rect));
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let over_popup = popup
        .zip(pointer)
        .is_some_and(|(rect, pos)| rect.contains(pos));
    let interrupted = ui.input(|i| interrupted_by(&i.events, popup));

    let preview = &mut state.links.preview;
    let blocked = env.blocked || preview.overlay_open;
    let open = preview.timer.step(Frame {
        now: env.now,
        over,
        over_popup,
        interrupted,
        blocked,
    });
    let stale = preview
        .shown
        .as_ref()
        .is_some_and(|s| Some(s.key) != open || s.generation != env.info.generation);
    if open.is_none() || stale {
        preview.shown = None;
    }
    if let (Some(key), None) = (open, &preview.shown) {
        match target.filter(|(h, _)| LinkKey::of(h) == key) {
            Some((hit, dest)) => {
                let info = links::describe(
                    &hit.link.target,
                    &env.info.page_sizes,
                    &env.info.page_labels,
                    &env.info.outline,
                );
                preview.shown = Some(Shown {
                    key,
                    generation: env.info.generation,
                    dest,
                    page: env
                        .info
                        .page_sizes
                        .get(dest.page as usize)
                        .copied()
                        .unwrap_or_default(),
                    title: info.text(),
                    rects: hit.link.rects.clone(),
                });
            }
            // Open without the link in sight: cannot happen, but then there is nothing to show.
            None => preview.close(),
        }
    }
    if let Some(left) = preview.timer.remaining(env.now) {
        ui.ctx().request_repaint_after(left);
    }
    preview.is_open()
}

/// The texture the popup wants: its page at the scale the picture is drawn at.
fn wanted_key(shown: &Shown, g: &Geometry, pixels: PixelInfo, generation: u32) -> RenderKey {
    RenderKey {
        page: shown.dest.page,
        scale_milli: render_scale_milli(g.scale, shown.page, pixels),
        generation,
    }
}

/// The open popup as it is now: its geometry, and its texture key and place on screen (tests).
#[cfg(test)]
pub(crate) fn current_popup(
    state: &PdfViewUiState,
    view_rect: egui::Rect,
    pixels: PixelInfo,
    generation: u32,
) -> Option<(egui::Rect, RenderKey)> {
    let shown = state.links.preview.shown()?;
    let g = geometry(shown, state, view_rect)?;
    Some((
        to_egui(view_rect, g.rect),
        wanted_key(shown, &g, pixels, generation),
    ))
}

/// What [`show`] needs besides the state.
pub struct ShowEnv<'a> {
    /// The tab, for the id of the popup and for the jump a click on it makes.
    pub tab: TabId,
    /// The view on screen.
    pub view_rect: egui::Rect,
    /// The document in the texture cache.
    pub doc_id: DocId,
    /// The document.
    pub doc: &'a DocumentHandle,
    /// Its generation.
    pub generation: u32,
    /// Device facts for the scale of the render.
    pub pixels: PixelInfo,
}

/// Paints the popup when one is open, above everything, and queues the jump when it is clicked.
/// The picture is a part of a texture of the page; a sharp one is asked for when there is none.
pub fn show(
    ui: &Ui,
    state: &mut PdfViewUiState,
    textures: &mut TextureCache,
    queue: &mut Vec<Action>,
    env: &ShowEnv,
) {
    let Some(shown) = state.links.preview.shown().cloned() else {
        return;
    };
    let Some(g) = geometry(&shown, state, env.view_rect) else {
        state.links.preview.close();
        return;
    };
    let key = wanted_key(&shown, &g, env.pixels, env.generation);
    let texture = page_texture(textures, env.doc_id, env.doc, key);
    let blank = crate::theme::blank_page(textures.page_colors());

    let rect = to_egui(env.view_rect, g.rect);
    let image = to_egui(env.view_rect, g.image);
    let header = to_egui(env.view_rect, g.header);
    let pin = pin_rect(header);
    let uv = egui::Rect::from_min_max(
        pos2(g.shot.uv.x0, g.shot.uv.y0),
        pos2(g.shot.uv.x1, g.shot.uv.y1),
    );
    let visuals = ui.visuals().clone();
    let mut clicked = false;
    let mut pinned = false;
    egui::Area::new(Id::unique(("link_preview", env.tab)))
        .order(Order::Tooltip)
        .fixed_pos(rect.min)
        .constrain(false)
        .show(ui.ctx(), |ui| {
            let (_, response) = ui.allocate_exact_size(rect.size(), Sense::click());
            let painter = ui.painter().with_clip_rect(rect);
            painter.rect_filled(rect, 0.0, visuals.window_fill);
            match texture {
                Some(id) => {
                    painter.image(id, image, uv, Color32::WHITE);
                }
                None => {
                    painter.rect_filled(image, 0.0, blank);
                }
            }
            painter.rect_filled(header, 0.0, visuals.widgets.noninteractive.weak_bg_fill);
            let title = egui::Rect::from_min_max(header.min, pos2(pin.min.x, header.max.y));
            paint_title(&painter, title, &shown.title, visuals.text_color());
            painter.rect_stroke(
                rect,
                0.0,
                Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color),
                StrokeKind::Inside,
            );
            // The pin (LINK-14): turns the popup into a pinned preview that stays.
            let pin_response = ui.interact(
                pin,
                Id::unique(("link_preview_pin", env.tab)),
                Sense::click(),
            );
            pin_response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, tr("pin.button"))
            });
            if pin_response.hovered() {
                painter.rect_filled(pin.shrink(2.0), 3.0, visuals.widgets.hovered.weak_bg_fill);
            }
            paint_pin(&painter, pin, visuals.text_color());
            if response.hovered() || pin_response.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            clicked = response.clicked();
            pinned = pin_response.clicked();
        });
    if pinned {
        state.links.pinned.pin(PinRequest {
            title: shown.title.clone(),
            dest: shown.dest,
            top: g.shot.region.y0,
            rect: g.rect,
            view: Size::new(env.view_rect.width(), env.view_rect.height()),
        });
        state.links.preview.close();
    } else if clicked {
        queue.push(Action::Navigate {
            tab: env.tab,
            to: shown.dest,
            how: OpenHow::Here,
        });
        state.links.preview.close();
    }
}

/// The texture of a page to draw for `key`: the exact one, else the one closest in scale (a
/// render at `key` is asked for then), `None` when the page has none yet. Shared with the pinned
/// previews.
pub(crate) fn page_texture(
    textures: &mut TextureCache,
    doc_id: DocId,
    doc: &DocumentHandle,
    key: RenderKey,
) -> Option<egui::TextureId> {
    let chosen = choose_texture(textures, doc_id, key);
    if !chosen.sharp {
        doc.request_render(key, Priority::Preview);
    }
    chosen.texture.map(|t| t.id())
}

/// Paints a title line into `rect`: one line, cut with "…" where it is too long. Shared with the
/// pinned previews.
pub(crate) fn paint_title(painter: &egui::Painter, rect: egui::Rect, title: &str, color: Color32) {
    let font = FontId::proportional(13.0);
    let mut job = egui::text::LayoutJob::simple_singleline(title.to_owned(), font, color);
    job.wrap.max_width = (rect.width() - 16.0).max(0.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let galley = painter.layout_job(job);
    let at = Pos2::new(rect.min.x + 8.0, rect.center().y - galley.size().y / 2.0);
    painter.galley(at, galley, color);
}

/// The pin button at the right end of the title line.
pub fn pin_rect(header: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        pos2(header.max.x - header.height(), header.min.y),
        header.max,
    )
}

/// A pin drawn with shapes (no glyph needed): a round head and a needle.
fn paint_pin(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let c = rect.center();
    painter.circle_filled(c - vec2(0.0, 3.0), 3.5, color);
    painter.line_segment(
        [c - vec2(0.0, 1.0), c + vec2(0.0, 6.0)],
        Stroke::new(1.5, color),
    );
    painter.line_segment(
        [c + vec2(-4.0, 1.0), c + vec2(4.0, 1.0)],
        Stroke::new(1.5, color),
    );
}

#[cfg(test)]
pub(crate) mod tests;
