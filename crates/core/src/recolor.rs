//! Page colours (VIEW-7): the "dark" rendering of a page and the choice between the colours.
//!
//! The dark rendering is not a plain inversion. Per pixel only the lightness is turned around and
//! hue and saturation are kept (the HSL lightness `L` becomes `1 - L`): a white background turns
//! black, black text turns white, and a red warning stays red. Then the range is pressed a little
//! so the background is `#1e1e1e` rather than pure black and the text `#e6e6e6` rather than pure
//! white. Pictures are left in their own colours: the caller passes the pixel rectangles of the
//! page's images ([`image_keep_rects`]) and [`recolor_dark`] skips them.
//!
//! Everything here is pure and works on plain pixel buffers, so it is tested without MuPDF.

use serde::{Deserialize, Serialize};

use crate::geom::{Rect, Size};

/// The colours a page is rendered in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PageColors {
    /// As the document is.
    #[default]
    Original,
    /// Lightness turned around, hues kept, pictures as they are.
    Dark,
}

/// The page colours setting (`prefs.json` item `page_colors`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageColorsPref {
    /// Always [`PageColors::Original`].
    #[default]
    Original,
    /// Always [`PageColors::Dark`].
    Dark,
    /// Dark pages while the interface is dark.
    FollowTheme,
}

impl PageColorsPref {
    /// Every value, in menu order.
    pub const ALL: [PageColorsPref; 3] = [
        PageColorsPref::Original,
        PageColorsPref::Dark,
        PageColorsPref::FollowTheme,
    ];
}

/// The page colours to render with for a setting, given whether the interface is dark now.
pub fn effective_page_colors(pref: PageColorsPref, ui_dark: bool) -> PageColors {
    match pref {
        PageColorsPref::Original => PageColors::Original,
        PageColorsPref::Dark => PageColors::Dark,
        PageColorsPref::FollowTheme if ui_dark => PageColors::Dark,
        PageColorsPref::FollowTheme => PageColors::Original,
    }
}

/// The setting after "toggle page colours": original and dark swap; "follow theme" is fixed to
/// the opposite of what is `shown` now.
pub fn toggled_page_colors(pref: PageColorsPref, shown: PageColors) -> PageColorsPref {
    match pref {
        PageColorsPref::Original => PageColorsPref::Dark,
        PageColorsPref::Dark => PageColorsPref::Original,
        PageColorsPref::FollowTheme => match shown {
            PageColors::Original => PageColorsPref::Dark,
            PageColors::Dark => PageColorsPref::Original,
        },
    }
}

/// The darkest value a dark page has: what a white background becomes.
pub const DARK_BACKGROUND: u8 = 0x1e;
/// The lightest value a dark page has: what black text becomes.
pub const DARK_FOREGROUND: u8 = 0xe6;

/// An image covering at least this share of the page's area is recoloured like the rest: it is a
/// scanned page, and keeping it would leave the page white.
pub const FULL_PAGE_IMAGE: f32 = 0.85;

/// Maps a turned-around channel value `0..=255` linearly onto
/// [`DARK_BACKGROUND`]..=[`DARK_FOREGROUND`], rounded.
const LEVELS: [u8; 256] = levels();

const fn levels() -> [u8; 256] {
    let mut out = [0u8; 256];
    let span = (DARK_FOREGROUND - DARK_BACKGROUND) as u32;
    let mut v = 0u32;
    while v < 256 {
        out[v as usize] = (DARK_BACKGROUND as u32 + (v * span + 127) / 255) as u8;
        v += 1;
    }
    out
}

/// One pixel in dark colours.
#[inline]
pub fn dark_pixel(rgb: [u8; 3]) -> [u8; 3] {
    let [r, g, b] = rgb.map(u16::from);
    let m = r.max(g).max(b) + r.min(g).min(b);
    // c + 255 - m stays in 0..=255: min <= c <= max and max <= 255.
    let f = |c: u16| LEVELS[usize::from(c + 255 - m)];
    [f(r), f(g), f(b)]
}

/// Recolours `pixels` (each `n` bytes; the first three are R, G, B, a fourth is alpha and kept).
/// Written as a plain index loop: it is the hot loop of a dark page, and this form is also
/// reasonably fast in unoptimized builds.
#[inline]
fn recolor_span(pixels: &mut [u8], n: usize) {
    let end = pixels.len() - pixels.len() % n;
    let mut i = 0;
    while i < end {
        let (r, g, b) = (pixels[i], pixels[i + 1], pixels[i + 2]);
        let (hi, lo) = if r > g { (r, g) } else { (g, r) };
        let (hi, lo) = (hi.max(b), lo.min(b));
        // (c + 255) - (hi + lo) stays in 0..=255: lo <= c <= hi <= 255.
        let m = u16::from(hi) + u16::from(lo);
        pixels[i] = LEVELS[usize::from(u16::from(r) + 255 - m)];
        pixels[i + 1] = LEVELS[usize::from(u16::from(g) + 255 - m)];
        pixels[i + 2] = LEVELS[usize::from(u16::from(b) + 255 - m)];
        i += n;
    }
}

/// A rectangle of pixels: columns `x0..x1`, rows `y0..y1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    /// First column.
    pub x0: u32,
    /// First row.
    pub y0: u32,
    /// One past the last column.
    pub x1: u32,
    /// One past the last row.
    pub y1: u32,
}

/// Turns `samples` into dark colours in place, except the pixels inside `keep`.
///
/// `samples` holds `height` rows of `width` pixels of `n` bytes each (`n >= 3`; R, G, B, and an
/// alpha byte that is left alone when `n == 4`), without padding. Rows past the end of the buffer
/// and parts of `keep` outside the image are ignored.
pub fn recolor_dark(samples: &mut [u8], width: u32, height: u32, n: usize, keep: &[PixelRect]) {
    if n < 3 || width == 0 {
        return;
    }
    let row_len = width as usize * n;
    let rows = (height as usize).min(samples.len() / row_len);
    let mut keep: Vec<PixelRect> = keep
        .iter()
        .map(|r| PixelRect {
            x0: r.x0.min(width),
            y0: r.y0,
            x1: r.x1.min(width),
            y1: r.y1,
        })
        .filter(|r| r.x0 < r.x1 && r.y0 < r.y1)
        .collect();
    keep.sort_by_key(|r| r.x0);
    for (y, row) in samples.chunks_exact_mut(row_len).take(rows).enumerate() {
        let y = y as u32;
        // The rectangles are sorted by their left edge: walk them once, recolouring the gaps.
        let mut x = 0u32;
        for r in keep.iter().filter(|r| r.y0 <= y && y < r.y1) {
            if r.x0 > x {
                recolor_span(&mut row[x as usize * n..r.x0 as usize * n], n);
            }
            x = x.max(r.x1);
        }
        if x < width {
            recolor_span(&mut row[x as usize * n..], n);
        }
    }
}

/// The pixel rectangles of a page's images that keep their colours, in a buffer of
/// `width` × `height` pixels whose top-left pixel is pixel `origin` of the whole page rendered at
/// `scale` pixels per point (`(0, 0)` for a whole page; the region's corner for a region).
///
/// `images` are the image rectangles in page space. An image that covers at least
/// [`FULL_PAGE_IMAGE`] of the page is left out: it is recoloured. Edges are rounded to the
/// nearest pixel and the rectangles are clipped to the buffer; empty ones are dropped.
pub fn image_keep_rects(
    images: &[Rect],
    page: Size,
    scale: f32,
    origin: (u32, u32),
    width: u32,
    height: u32,
) -> Vec<PixelRect> {
    let page_area = page.w * page.h;
    let to_px = |v: f32, offset: u32, max: u32| -> u32 {
        let p = (v * scale).round() - offset as f32;
        if p.is_nan() || p <= 0.0 {
            0
        } else {
            (p as u32).min(max)
        }
    };
    images
        .iter()
        .filter(|r| {
            let w = (r.x1.min(page.w) - r.x0.max(0.0)).max(0.0);
            let h = (r.y1.min(page.h) - r.y0.max(0.0)).max(0.0);
            !(page_area > 0.0 && w * h >= FULL_PAGE_IMAGE * page_area)
        })
        .map(|r| PixelRect {
            x0: to_px(r.x0, origin.0, width),
            y0: to_px(r.y0, origin.1, height),
            x1: to_px(r.x1, origin.0, width),
            y1: to_px(r.y1, origin.1, height),
        })
        .filter(|r| r.x0 < r.x1 && r.y0 < r.y1)
        .collect()
}

#[cfg(test)]
mod tests;
