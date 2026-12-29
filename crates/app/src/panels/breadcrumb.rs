//! The section path above a PDF view (TOC-6): a thin line that says where in the document the
//! reader is, "7 Functional specification › 7.3 State management › 7.3.2 Transitions". Each step
//! is a button that goes to the start of that section.
//!
//! The section is the one the table of contents panel marks: the outline item at the quarter
//! height line of the viewport ([`reading_location`] and `Outline::current`). The line is not
//! drawn, and takes no room, for a document without a table of contents and before its first
//! section.
//!
//! What is decided is plain code, tested without egui (rule R-10): the path ([`path_at`]) and how
//! it is shortened for a narrow line ([`fit`], [`ellipsize`]). [`show`] measures and paints.

use egui::{Color32, CursorIcon, Id, Rect, Sense, TextStyle, Ui, pos2, vec2};
use refdesk_core::{DocumentInfo, Location, Outline};

use crate::action::{Action, OpenHow};
use crate::panels::toc::reading_location;
use crate::state::{PdfTab, TabId};
use crate::views::pdf_view::SCROLLBAR;

/// The separator between steps.
pub const SEPARATOR: &str = "›";
/// Stands for the steps that do not fit, and ends a title that is cut.
pub const ELLIPSIS: &str = "…";
/// Space left and right of the path.
const PAD: f32 = 8.0;
/// Space left and right of a separator.
const SEPARATOR_PAD: f32 = 5.0;
/// Space above and below the text.
const ROW_PAD: f32 = 3.0;

// ------------------------------------------------------------------------------------------------
// What the path is
// ------------------------------------------------------------------------------------------------

/// One step of the path.
#[derive(Clone, Debug, PartialEq)]
pub struct Crumb {
    /// Index into `Outline::items`.
    pub idx: u32,
    /// The title of the section.
    pub title: String,
    /// Where the section starts; `None` for a section that does not lead anywhere in the
    /// document.
    pub go: Option<Location>,
}

/// The index of the section that contains `at`, if the document has a table of contents that
/// reaches that far.
pub fn current_section(outline: &Outline, at: Location) -> Option<u32> {
    outline.current(at)
}

/// The path from the top level to the section `idx`. The place a click goes to has x = 0: the x
/// of a heading is the margin of the page, and going there must not scroll a zoomed view
/// sideways.
pub fn path_to(outline: &Outline, idx: u32) -> Vec<Crumb> {
    let mut chain = outline.ancestors(idx);
    chain.reverse();
    chain.push(idx);
    chain
        .into_iter()
        .filter_map(|i| outline.items.get(i as usize).map(|item| (i, item)))
        .map(|(idx, item)| Crumb {
            idx,
            title: item.title.trim().to_owned(),
            go: item.target.map(|t| Location::new(t.page, 0.0, t.y)),
        })
        .collect()
}

// ------------------------------------------------------------------------------------------------
// Fitting it into the line
// ------------------------------------------------------------------------------------------------

/// A piece of the line as drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// A step: the index into the path and the text shown (the title, or a cut one).
    Step {
        /// Index into the path.
        index: usize,
        /// The text.
        text: String,
    },
    /// The steps that were left out, from the first one on.
    Hidden,
}

/// The text of `text` cut to at most `max` wide, ending with [`ELLIPSIS`]; unchanged when it
/// fits. `measure` gives the width of a text.
pub fn ellipsize(text: &str, max: f32, measure: &dyn Fn(&str) -> f32) -> String {
    if measure(text) <= max {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let with_ellipsis = |n: usize| {
        let mut s: String = chars[..n].iter().collect();
        s.push_str(ELLIPSIS);
        s
    };
    // The most characters that still fit: widths grow with the length.
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if measure(&with_ellipsis(mid)) <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    with_ellipsis(lo)
}

/// The steps of a path as they fit in a line `available` wide, `separator` being the width of
/// a separator with its space. Steps are left out from the front, replaced by one
/// [`Part::Hidden`]; the last step is always there. When the last step alone is too wide it is
/// cut with [`ELLIPSIS`] (keeping the [`Part::Hidden`] before it only if there is room for it).
pub fn fit(
    titles: &[&str],
    available: f32,
    separator: f32,
    measure: &dyn Fn(&str) -> f32,
) -> Vec<Part> {
    let n = titles.len();
    let Some(last) = titles.last() else {
        return Vec::new();
    };
    let width: Vec<f32> = titles.iter().map(|t| measure(t)).collect();
    let step = |index: usize| Part::Step {
        index,
        text: titles[index].to_owned(),
    };
    let hidden = measure(ELLIPSIS) + separator;
    // The most steps, counted from the end, that fit.
    for first in 0..n {
        let steps = &width[first..];
        let total: f32 = steps.iter().sum::<f32>() + separator * (steps.len() - 1) as f32;
        let lead = if first > 0 { hidden } else { 0.0 };
        if lead + total <= available {
            let mut parts = Vec::new();
            if first > 0 {
                parts.push(Part::Hidden);
            }
            parts.extend((first..n).map(step));
            return parts;
        }
    }
    // Only the last step is left, and it is too wide.
    let mut parts = Vec::new();
    let mut room = available;
    if n > 1 && available - hidden > measure(ELLIPSIS) * 2.0 {
        parts.push(Part::Hidden);
        room -= hidden;
    }
    parts.push(Part::Step {
        index: n - 1,
        text: ellipsize(last, room, measure),
    });
    parts
}

// ------------------------------------------------------------------------------------------------
// Drawing
// ------------------------------------------------------------------------------------------------

/// The height of the viewport of the view below, as if the line were not there. The decision to
/// draw the line must not depend on whether it was drawn (its height moves the quarter line, and
/// the line would flicker at a section boundary).
pub fn view_height_without_line(ui: &Ui) -> f32 {
    (ui.available_height() - SCROLLBAR).max(0.0)
}

/// The section the view is in, judged as the table of contents panel does, at `viewport_h`.
pub fn section_of(tab: &PdfTab, info: &DocumentInfo, viewport_h: f32) -> Option<u32> {
    if info.outline.items.is_empty() {
        return None;
    }
    let at = reading_location(tab.view.anchor, tab.ui.layout(), viewport_h);
    current_section(&info.outline, at)
}

/// Draws the line for the section the view is in, and queues the jump when a step is clicked.
/// Draws nothing, and takes no room, when there is no section. `viewport_h` comes from
/// [`view_height_without_line`]. Returns the section that was drawn.
pub fn show(
    ui: &mut Ui,
    tab: &PdfTab,
    info: &DocumentInfo,
    tab_id: TabId,
    viewport_h: f32,
    queue: &mut Vec<Action>,
) -> Option<u32> {
    let current = section_of(tab, info, viewport_h)?;
    let path = path_to(&info.outline, current);
    if path.is_empty() {
        return None;
    }

    let font = TextStyle::Body.resolve(ui.style());
    let row_h = ui.text_style_height(&TextStyle::Body) + ROW_PAD * 2.0;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::hover());
    let visuals = ui.visuals().clone();
    let painter = ui.painter_at(row);
    painter.rect_filled(row, 0.0, visuals.faint_bg_color);
    painter.line_segment(
        [row.left_bottom(), row.right_bottom()],
        visuals.widgets.noninteractive.bg_stroke,
    );

    let measure = |text: &str| {
        painter
            .layout_no_wrap(text.to_owned(), font.clone(), Color32::PLACEHOLDER)
            .size()
            .x
    };
    let separator = measure(SEPARATOR) + SEPARATOR_PAD * 2.0;
    let titles: Vec<&str> = path.iter().map(|c| c.title.as_str()).collect();
    let parts = fit(&titles, row.width() - PAD * 2.0, separator, &measure);

    let mut x = row.min.x + PAD;
    let last = path.len() - 1;
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            let at = pos2(x + SEPARATOR_PAD, row.center().y);
            painter.text(
                at,
                egui::Align2::LEFT_CENTER,
                SEPARATOR,
                font.clone(),
                visuals.weak_text_color(),
            );
            x += separator;
        }
        let (text, index) = match part {
            Part::Step { index, text } => (text.as_str(), Some(*index)),
            Part::Hidden => (ELLIPSIS, None),
        };
        let w = measure(text);
        let rect = Rect::from_min_size(pos2(x, row.min.y), vec2(w, row_h));
        x += w;

        let id = Id::unique(("section_path", tab_id, i));
        let response = ui.interact(rect.expand2(vec2(2.0, 0.0)), id, Sense::click());
        let go = index.and_then(|i| path[i].go);
        let color = match (index, response.hovered() && go.is_some()) {
            (_, true) => visuals.hyperlink_color,
            (Some(i), _) if i == last => visuals.strong_text_color(),
            _ => visuals.text_color(),
        };
        painter.text(
            pos2(rect.min.x, row.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            font.clone(),
            color,
        );
        if response.hovered() && go.is_some() {
            painter.line_segment(
                [
                    pos2(rect.min.x, row.center().y + row_h / 2.0 - ROW_PAD),
                    pos2(rect.max.x, row.center().y + row_h / 2.0 - ROW_PAD),
                ],
                egui::Stroke::new(1.0, color),
            );
        }
        // The whole title on hover; for the hidden steps, their titles.
        let full = match index {
            Some(i) => path[i].title.clone(),
            None => {
                let hidden_until = match parts.get(1) {
                    Some(Part::Step { index, .. }) => *index,
                    _ => last,
                };
                titles[..hidden_until].join(&format!(" {SEPARATOR} "))
            }
        };
        let response = response.on_hover_text(full);
        if go.is_some() {
            response.clone().on_hover_cursor(CursorIcon::PointingHand);
        }
        if response.clicked()
            && let Some(to) = go
        {
            queue.push(Action::Navigate {
                tab: tab_id,
                to,
                how: OpenHow::Here,
            });
        }
    }
    Some(current)
}

#[cfg(test)]
mod tests;
