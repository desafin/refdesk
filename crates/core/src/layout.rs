//! Continuous vertical page layout: where each page sits in content space, which pages are
//! visible, and the conversions between content space and page space.
//!
//! See `docs/ARCHITECTURE.md` §3 and §4.3. Everything here is pure arithmetic; there is no
//! MuPDF, file IO or threading.
//!
//! Terms: *content space* is the plane in logical pixels on which the whole document is laid out
//! top to bottom (origin at its top-left corner). *Page space* is per page, in points, with the
//! origin at the top-left corner of the page.

use std::ops::Range;

use crate::geom::{Point, Rect, Size};
use crate::model::{Location, ZoomMode};

/// Logical pixels per point at 100% zoom (96 dpi / 72 pt per inch).
pub const PIXELS_PER_POINT_AT_100: f32 = 96.0 / 72.0;

/// Smallest zoom factor (`Custom(z)`, 1.0 = 100%).
pub const MIN_ZOOM: f32 = 0.1;

/// Largest zoom factor (`Custom(z)`, 1.0 = 100%).
pub const MAX_ZOOM: f32 = 8.0;

/// Smallest `scale` (logical pixels per point) any zoom mode can produce.
pub const MIN_SCALE: f32 = MIN_ZOOM * PIXELS_PER_POINT_AT_100;

/// Largest `scale` (logical pixels per point) any zoom mode can produce.
pub const MAX_SCALE: f32 = MAX_ZOOM * PIXELS_PER_POINT_AT_100;

/// Inputs of a layout. All lengths are in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutParams {
    /// Size of the area the document is shown in.
    pub viewport: Size,
    /// How the scale is chosen.
    pub zoom: ZoomMode,
    /// Vertical space between two consecutive pages.
    pub gap: f32,
    /// Space above the first page, below the last page, and on both sides of the widest page
    /// (when fitting).
    pub margin: f32,
    /// The page `ZoomMode::FitPage` fits into the viewport. Ignored by the other modes.
    /// An index past the last page means the last page.
    pub fit_page: u32,
}

/// The layout of one document at one scale and viewport size.
///
/// Page positions are computed once in [`PageLayout::new`] and kept as running sums, so that
/// [`PageLayout::visible_pages`] and [`PageLayout::location_at`] are binary searches.
#[derive(Clone, Debug)]
pub struct PageLayout {
    scale: f32,
    /// Page sizes in points (sanitized: finite and non-negative).
    sizes: Vec<Size>,
    /// Top edge of every page in content space.
    tops: Vec<f32>,
    /// Bottom edge of every page in content space.
    bottoms: Vec<f32>,
    content: Size,
}

/// Maps non-finite and negative lengths to 0.
fn nonneg(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

fn clamp_scale(s: f32) -> f32 {
    if s.is_nan() {
        MIN_SCALE
    } else {
        s.clamp(MIN_SCALE, MAX_SCALE)
    }
}

/// Clamps `v` into `0..=max`; NaN becomes 0. `max` must be finite and non-negative.
fn clamp_axis(v: f32, max: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, max) }
}

impl PageLayout {
    /// Computes the layout of pages of the given sizes (in points).
    ///
    /// Never panics: negative or non-finite sizes, gaps, margins and viewport sizes count as 0,
    /// and the scale is always within [`MIN_SCALE`]..=[`MAX_SCALE`].
    pub fn new(page_sizes: &[Size], params: LayoutParams) -> PageLayout {
        let viewport = Size::new(nonneg(params.viewport.w), nonneg(params.viewport.h));
        let gap = nonneg(params.gap);
        let margin = nonneg(params.margin);
        let sizes: Vec<Size> = page_sizes
            .iter()
            .map(|s| Size::new(nonneg(s.w), nonneg(s.h)))
            .collect();

        let avail_w = nonneg(viewport.w - 2.0 * margin);
        let avail_h = nonneg(viewport.h - 2.0 * margin);
        let widest = sizes.iter().map(|s| s.w).fold(0.0_f32, f32::max);
        let scale = match params.zoom {
            ZoomMode::Custom(z) => clamp_scale(z * PIXELS_PER_POINT_AT_100),
            ZoomMode::FitWidth => {
                if widest > 0.0 {
                    clamp_scale(avail_w / widest)
                } else {
                    MIN_SCALE
                }
            }
            ZoomMode::FitPage => match sizes.len().checked_sub(1) {
                None => MIN_SCALE,
                Some(last) => {
                    let s = sizes[(params.fit_page as usize).min(last)];
                    let by_w = (s.w > 0.0).then(|| avail_w / s.w);
                    let by_h = (s.h > 0.0).then(|| avail_h / s.h);
                    match (by_w, by_h) {
                        (Some(a), Some(b)) => clamp_scale(a.min(b)),
                        (Some(a), None) | (None, Some(a)) => clamp_scale(a),
                        (None, None) => MIN_SCALE,
                    }
                }
            },
        };

        let mut tops = Vec::with_capacity(sizes.len());
        let mut bottoms = Vec::with_capacity(sizes.len());
        // Sum in f64 so that thousands of pages do not accumulate visible rounding error.
        let mut y = f64::from(margin);
        for s in &sizes {
            tops.push(y as f32);
            y += f64::from(s.h) * f64::from(scale);
            bottoms.push(y as f32);
            y += f64::from(gap);
        }

        let content = if sizes.is_empty() {
            viewport
        } else {
            let height = (y - f64::from(gap) + f64::from(margin)) as f32;
            let width = viewport.w.max(widest * scale + 2.0 * margin);
            Size::new(width, height)
        };

        PageLayout {
            scale,
            sizes,
            tops,
            bottoms,
            content,
        }
    }

    /// Logical pixels per point.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Number of pages.
    pub fn page_count(&self) -> u32 {
        self.sizes.len() as u32
    }

    /// Size of the whole laid-out document in content space. For a document without pages this
    /// is the viewport size the layout was made for.
    pub fn content_size(&self) -> Size {
        self.content
    }

    /// The rectangle of a page in content space. A page number past the last page means the
    /// last page. A document without pages gives an empty rectangle at the origin.
    pub fn page_rect(&self, page: u32) -> Rect {
        let Some(i) = self.page_index(page) else {
            return Rect::default();
        };
        let w = self.sizes[i].w * self.scale;
        let x0 = (self.content.w - w) / 2.0;
        Rect::new(x0, self.tops[i], x0 + w, self.bottoms[i])
    }

    /// The pages that overlap the viewport by more than a zero-width line, for a viewport whose
    /// top-left corner is at `scroll` in content space.
    ///
    /// When only the gap between two pages (or the margin) is visible the range is empty and
    /// starts and ends at the next page (or at the page count if there is none).
    pub fn visible_pages(&self, scroll: Point, viewport: Size) -> Range<u32> {
        let view_top = scroll.y;
        let view_bottom = scroll.y + nonneg(viewport.h);
        // First page that ends below the top of the viewport.
        let start = self.bottoms.partition_point(|&b| b <= view_top);
        // Pages that start above the bottom of the viewport.
        let end = self.tops.partition_point(|&t| t < view_bottom).max(start);
        start as u32..end as u32
    }

    /// The page at a point in content space and the position on it. A point between pages or
    /// outside the document belongs to the nearest page (the earlier one on a tie), and the
    /// position is clamped into that page. A document without pages gives page 0 at (0, 0).
    pub fn location_at(&self, content: Point) -> Location {
        let n = self.sizes.len();
        if n == 0 {
            return Location::new(0, 0.0, 0.0);
        }
        // First page that ends below the point.
        let mut i = self.bottoms.partition_point(|&b| b <= content.y).min(n - 1);
        if i > 0 && content.y < self.tops[i] {
            let from_prev = content.y - self.bottoms[i - 1];
            let from_next = self.tops[i] - content.y;
            if from_prev <= from_next {
                i -= 1;
            }
        }
        let rect = self.page_rect(i as u32);
        let size = self.sizes[i];
        let x = clamp_axis((content.x - rect.x0) / self.scale, size.w);
        let y = clamp_axis((content.y - rect.y0) / self.scale, size.h);
        Location::new(i as u32, x, y)
    }

    /// The point in content space of a document location; the inverse of
    /// [`PageLayout::location_at`] for points inside a page. A page past the last page means the
    /// last one; the position is not clamped to the page. A document without pages gives the
    /// origin.
    pub fn content_pos(&self, loc: Location) -> Point {
        if self.sizes.is_empty() {
            return Point::default();
        }
        let rect = self.page_rect(loc.page);
        Point::new(rect.x0 + loc.x * self.scale, rect.y0 + loc.y * self.scale)
    }

    /// The largest scroll offset for a viewport of the given size. Zero on an axis where the
    /// content is not larger than the viewport.
    pub fn max_scroll(&self, viewport: Size) -> Point {
        Point::new(
            nonneg(self.content.w - nonneg(viewport.w)),
            nonneg(self.content.h - nonneg(viewport.h)),
        )
    }

    /// Limits a scroll offset to the range of valid offsets.
    pub fn clamp_scroll(&self, scroll: Point, viewport: Size) -> Point {
        let max = self.max_scroll(viewport);
        Point::new(clamp_axis(scroll.x, max.x), clamp_axis(scroll.y, max.y))
    }

    /// The scroll offset that puts the document location `loc` at `viewport_pos` inside the
    /// viewport, limited to the valid range. After a zoom change, calling this on the new
    /// layout with the location that was under the cursor keeps that spot under the cursor.
    pub fn scroll_to_keep(&self, loc: Location, viewport_pos: Point, viewport: Size) -> Point {
        let p = self.content_pos(loc);
        self.clamp_scroll(
            Point::new(p.x - viewport_pos.x, p.y - viewport_pos.y),
            viewport,
        )
    }

    /// Index into the page vectors for a page number, or `None` if there are no pages.
    fn page_index(&self, page: u32) -> Option<usize> {
        self.sizes
            .len()
            .checked_sub(1)
            .map(|last| (page as usize).min(last))
    }
}

#[cfg(test)]
mod tests;
