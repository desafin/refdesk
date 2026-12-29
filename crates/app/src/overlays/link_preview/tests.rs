use super::*;
use std::time::Instant;

use egui::Modifiers;
use refdesk_core::testutil::{PdfBuilder, TempPdf};
use refdesk_core::{DestKind, Destination};

use crate::action::{OpenTarget, dispatch, dispatch_queued};
use crate::state::{AppState, PdfTab, Tab};
use crate::views::preload;
use crate::views::test_support::{Repaints, TIMEOUT, watch_repaints};
use crate::views::textures::collect_rendered;

// ---- the timer ----

fn key(page: u32, index: usize) -> LinkKey {
    LinkKey { page, index }
}

fn over(now: f64, k: Option<LinkKey>) -> Frame {
    Frame {
        now,
        over: k,
        over_popup: false,
        interrupted: false,
        blocked: false,
    }
}

#[test]
fn the_popup_opens_after_350_ms_on_a_link_and_not_before() {
    let a = key(0, 0);
    let mut t = PreviewTimer::default();
    assert_eq!(t.step(over(10.0, Some(a))), None);
    assert_eq!(t.step(over(10.2, Some(a))), None);
    assert_eq!(t.step(over(10.349, Some(a))), None);
    assert_eq!(t.step(over(10.351, Some(a))), Some(a));
    assert_eq!(t.open_key(), Some(a));
}

#[test]
fn moving_to_another_link_starts_the_delay_again() {
    let (a, b) = (key(0, 0), key(0, 1));
    let mut t = PreviewTimer::default();
    t.step(over(1.0, Some(a)));
    t.step(over(1.3, Some(a)));
    // B at 1.3: the 350 ms count from here, not from A.
    assert_eq!(t.step(over(1.31, Some(b))), None);
    assert_eq!(t.step(over(1.6, Some(b))), None);
    assert_eq!(t.step(over(1.67, Some(b))), Some(b));
    // Leaving the link before the delay is over cancels it.
    let mut t = PreviewTimer::default();
    t.step(over(1.0, Some(a)));
    t.step(over(1.2, None));
    assert_eq!(t.step(over(1.4, Some(a))), None);
    assert_eq!(t.step(over(1.7, Some(a))), None);
    assert_eq!(t.step(over(1.76, Some(a))), Some(a));
}

fn opened(a: LinkKey) -> PreviewTimer {
    let mut t = PreviewTimer::default();
    t.step(over(1.0, Some(a)));
    assert_eq!(t.step(over(1.4, Some(a))), Some(a));
    t
}

#[test]
fn leaving_the_link_closes_the_popup_after_200_ms() {
    let a = key(0, 0);
    let mut t = opened(a);
    assert_eq!(t.step(over(2.0, None)), Some(a));
    assert_eq!(t.step(over(2.19, None)), Some(a));
    assert_eq!(t.step(over(2.21, None)), None);
    // And it does not come back by itself.
    assert_eq!(t.step(over(2.5, None)), None);
}

#[test]
fn the_pointer_can_move_from_the_link_to_the_popup() {
    let a = key(0, 0);
    let mut t = opened(a);
    assert_eq!(t.step(over(2.0, None)), Some(a));
    let on_popup = Frame {
        over_popup: true,
        ..over(2.15, None)
    };
    assert_eq!(t.step(on_popup), Some(a));
    // It stays as long as the pointer is on it, however long.
    for i in 0..20 {
        let f = Frame {
            over_popup: true,
            ..over(2.2 + f64::from(i), None)
        };
        assert_eq!(t.step(f), Some(a));
    }
    // The 200 ms count from the moment it left the popup, not from the link.
    assert_eq!(t.step(over(30.0, None)), Some(a));
    assert_eq!(t.step(over(30.1, None)), Some(a));
    assert_eq!(t.step(over(30.21, None)), None);
}

#[test]
fn coming_back_to_the_link_keeps_the_popup() {
    let a = key(0, 0);
    let mut t = opened(a);
    assert_eq!(t.step(over(2.0, None)), Some(a));
    assert_eq!(t.step(over(2.15, Some(a))), Some(a));
    // The count was reset: 2.15 + 0.15 is not 200 ms away.
    assert_eq!(t.step(over(2.3, None)), Some(a));
    assert_eq!(t.step(over(2.49, None)), Some(a));
    assert_eq!(t.step(over(2.51, None)), None);
}

#[test]
fn another_link_replaces_the_open_popup_after_its_own_delay() {
    let (a, b) = (key(0, 0), key(1, 0));
    let mut t = opened(a);
    assert_eq!(t.step(over(2.0, Some(b))), None);
    assert_eq!(t.step(over(2.3, Some(b))), None);
    assert_eq!(t.step(over(2.36, Some(b))), Some(b));
}

#[test]
fn scrolling_clicking_and_keys_close_it_at_once_and_it_stays_closed_on_that_link() {
    let a = key(0, 0);
    let mut t = opened(a);
    let hit = Frame {
        interrupted: true,
        ..over(1.5, Some(a))
    };
    assert_eq!(t.step(hit), None);
    // Still on the same link: no new popup however long.
    assert_eq!(t.step(over(2.0, Some(a))), None);
    assert_eq!(t.step(over(5.0, Some(a))), None);
    // After leaving the link, it works again.
    assert_eq!(t.step(over(5.1, None)), None);
    assert_eq!(t.step(over(6.0, Some(a))), None);
    assert_eq!(t.step(over(6.4, Some(a))), Some(a));
    // An interruption while still waiting also holds it back.
    let mut t = PreviewTimer::default();
    t.step(over(1.0, Some(a)));
    t.step(Frame {
        interrupted: true,
        ..over(1.1, Some(a))
    });
    assert_eq!(t.step(over(2.0, Some(a))), None);
}

#[test]
fn a_popup_that_was_open_over_the_popup_closes_when_interrupted_there() {
    let a = key(0, 0);
    let mut t = opened(a);
    let f = Frame {
        over_popup: true,
        interrupted: true,
        ..over(2.0, None)
    };
    assert_eq!(t.step(f), None);
    assert_eq!(t.open_key(), None);
}

#[test]
fn nothing_opens_while_blocked_and_blocking_closes_at_once() {
    let a = key(0, 0);
    let mut t = PreviewTimer::default();
    let blocked = |now| Frame {
        blocked: true,
        ..over(now, Some(a))
    };
    assert_eq!(t.step(blocked(1.0)), None);
    assert_eq!(t.step(blocked(2.0)), None);
    // The delay starts when the block is gone.
    assert_eq!(t.step(over(2.1, Some(a))), None);
    assert_eq!(t.step(over(2.4, Some(a))), None);
    assert_eq!(t.step(over(2.46, Some(a))), Some(a));
    assert_eq!(t.step(blocked(2.5)), None);
}

#[test]
fn a_frame_is_wanted_only_while_a_delay_runs() {
    let a = key(0, 0);
    let mut t = PreviewTimer::default();
    assert_eq!(t.remaining(1.0), None);
    t.step(over(1.0, Some(a)));
    let left = t.remaining(1.1).expect("waiting");
    assert!((left.as_secs_f64() - 0.25).abs() < 1e-9);
    t.step(over(1.4, Some(a)));
    // Open and still on the link: nothing is pending.
    assert_eq!(t.remaining(1.5), None);
    t.step(over(2.0, None));
    let left = t.remaining(2.05).expect("closing");
    assert!((left.as_secs_f64() - 0.15).abs() < 1e-9);
    t.step(over(2.3, None));
    assert_eq!(t.remaining(2.4), None);
}

fn press(button_pos: egui::Pos2) -> egui::Event {
    egui::Event::PointerButton {
        pos: button_pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }
}

fn key_down(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

fn wheel() -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -10.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn events_that_interrupt() {
    let popup = Some(egui::Rect::from_min_size(
        pos2(100.0, 100.0),
        vec2(200.0, 100.0),
    ));
    assert!(!interrupted_by(&[], popup));
    assert!(!interrupted_by(
        &[egui::Event::PointerMoved(pos2(1.0, 1.0))],
        popup
    ));
    assert!(interrupted_by(&[wheel()], popup));
    assert!(interrupted_by(&[key_down(egui::Key::A)], popup));
    // A press outside the popup, but not one on it (that is the start of a click on it).
    assert!(interrupted_by(&[press(pos2(10.0, 10.0))], popup));
    assert!(!interrupted_by(&[press(pos2(150.0, 150.0))], popup));
    assert!(interrupted_by(&[press(pos2(150.0, 150.0))], None));
    // A key that went up does not.
    let up = egui::Event::Key {
        key: egui::Key::A,
        physical_key: Some(egui::Key::A),
        pressed: false,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    assert!(!interrupted_by(&[up], popup));
}

// ---- which links, how big, where, what ----

fn dest(page: u32) -> Destination {
    Destination {
        page,
        kind: DestKind::Xyz {
            left: Some(72.0),
            top: Some(300.0),
        },
    }
}

#[test]
fn only_links_inside_the_document_have_a_preview() {
    let sizes = [Size::new(612.0, 792.0); 3];
    let at = preview_target(&LinkTarget::Internal(dest(2)), &sizes).expect("internal");
    assert_eq!((at.page, at.y), (2, 300.0));
    // Past the last page: the last page.
    let at = preview_target(&LinkTarget::Internal(dest(9)), &sizes).expect("internal");
    assert_eq!(at.page, 2);
    assert_eq!(
        preview_target(&LinkTarget::External("https://example.com/".into()), &sizes),
        None
    );
    let other = LinkTarget::OtherDocument {
        path: "other.pdf".into(),
        dest: Some(dest(0)),
        fragment: None,
    };
    assert_eq!(preview_target(&other, &sizes), None);
    assert_eq!(preview_target(&LinkTarget::Internal(dest(0)), &[]), None);
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn the_popup_is_60_percent_of_the_view_within_360_and_720_and_0_6_as_high() {
    let s = popup_size(Size::new(1000.0, 900.0));
    assert!(close(s.w, 600.0) && close(s.h, 360.0), "{s:?}");
    // A narrow view: the lower limit.
    let s = popup_size(Size::new(500.0, 900.0));
    assert!(close(s.w, 360.0) && close(s.h, 216.0), "{s:?}");
    // A wide view: the upper limit.
    let s = popup_size(Size::new(3000.0, 2000.0));
    assert!(close(s.w, 720.0) && close(s.h, 432.0), "{s:?}");
    // Exactly at the limits.
    assert!(close(popup_size(Size::new(600.0, 900.0)).w, 360.0));
    assert!(close(popup_size(Size::new(1200.0, 900.0)).w, 720.0));
}

#[test]
fn the_popup_never_exceeds_a_small_view() {
    let s = popup_size(Size::new(300.0, 900.0));
    assert!(close(s.w, 300.0) && close(s.h, 180.0), "{s:?}");
    let s = popup_size(Size::new(1000.0, 200.0));
    assert!(
        s.h <= 200.0 + 1e-3 && close(s.h / s.w, HEIGHT_RATIO),
        "{s:?}"
    );
}

const VIEW: Size = Size {
    w: 1000.0,
    h: 800.0,
};

#[test]
fn the_popup_is_just_below_the_link_when_there_is_room() {
    let link = Rect::new(300.0, 100.0, 500.0, 114.0);
    let size = popup_size(VIEW);
    let (r, side) = place(link, VIEW, size);
    assert_eq!(side, Side::Below);
    assert!(close(r.y0, 114.0 + GAP));
    assert!(close(r.width(), size.w) && close(r.height(), size.h));
    // Centered on the link.
    assert!(close((r.x0 + r.x1) / 2.0, 400.0));
    // The link line is not covered.
    assert!(!r.intersects(&link));
}

#[test]
fn the_popup_goes_above_the_link_when_there_is_no_room_below() {
    let link = Rect::new(300.0, 700.0, 500.0, 714.0);
    let size = popup_size(VIEW);
    let (r, side) = place(link, VIEW, size);
    assert_eq!(side, Side::Above);
    assert!(close(r.y1, 700.0 - GAP));
    assert!(close(r.height(), size.h));
    assert!(r.y0 >= 0.0 && !r.intersects(&link));
}

#[test]
fn with_no_room_on_either_side_the_larger_side_is_used_with_less_height() {
    let view = Size::new(1000.0, 400.0);
    let size = popup_size(view);
    assert!(close(size.h, 360.0));
    // Just below the middle: more room above than below.
    let link = Rect::new(300.0, 220.0, 500.0, 234.0);
    let (r, side) = place(link, view, size);
    assert_eq!(side, Side::Above);
    assert!(close(r.y1, 220.0 - GAP) && r.y0 >= 0.0);
    assert!(r.height() < size.h);
    assert!(!r.intersects(&link));
    // Above the middle: more room below.
    let link = Rect::new(300.0, 100.0, 500.0, 114.0);
    let (r, side) = place(link, view, size);
    assert_eq!(side, Side::Below);
    assert!(close(r.y0, 114.0 + GAP) && r.y1 <= 400.0 + 1e-3);
    assert!(!r.intersects(&link));
}

#[test]
fn a_link_near_the_left_or_right_edge_keeps_the_popup_in_the_view() {
    let size = popup_size(VIEW);
    let left = Rect::new(0.0, 100.0, 40.0, 114.0);
    let (r, _) = place(left, VIEW, size);
    assert!(close(r.x0, 0.0) && close(r.width(), size.w));
    let right = Rect::new(960.0, 100.0, 1000.0, 114.0);
    let (r, _) = place(right, VIEW, size);
    assert!(close(r.x1, 1000.0) && close(r.width(), size.w));
    // A link in the middle is centered.
    let (r, _) = place(Rect::new(450.0, 100.0, 550.0, 114.0), VIEW, size);
    assert!(close((r.x0 + r.x1) / 2.0, 500.0));
}

#[test]
fn a_link_of_several_lines_is_cleared_as_a_whole() {
    let lines = [
        Rect::new(600.0, 100.0, 900.0, 114.0),
        Rect::new(100.0, 116.0, 300.0, 130.0),
    ];
    let bounds = visible_bounds(&lines, VIEW).expect("in view");
    let (r, _) = place(bounds, VIEW, popup_size(VIEW));
    for line in &lines {
        assert!(!r.intersects(line));
    }
    // Lines out of the view do not count.
    let lines = [
        Rect::new(100.0, -50.0, 300.0, -36.0),
        Rect::new(100.0, 10.0, 300.0, 24.0),
    ];
    assert_eq!(
        visible_bounds(&lines, VIEW),
        Some(Rect::new(100.0, 10.0, 300.0, 24.0))
    );
    assert_eq!(visible_bounds(&lines[..1], VIEW), None);
}

const PAGE: Size = Size { w: 612.0, h: 792.0 };

#[test]
fn the_picture_starts_a_little_above_the_destination() {
    let image = Size::new(600.0, 336.0);
    let s = shot(300.0, PAGE, image);
    // 2% of the page height above the destination.
    assert!(close(s.region.y0, 300.0 - 792.0 * 0.02));
    // The whole width of the page, so that nothing is cut off at the sides.
    assert!(close(s.region.x0, 0.0) && close(s.region.x1, 612.0));
    // As high as the area shows at this scale.
    let scale = 600.0 / 612.0;
    assert!(close(s.region.height(), 336.0 / scale));
    assert!(close(s.height, 336.0));
    assert!(close(s.uv.x0, 0.0) && close(s.uv.x1, 1.0));
    assert!(close(s.uv.y0, s.region.y0 / 792.0) && close(s.uv.y1, s.region.y1 / 792.0));
}

#[test]
fn near_the_bottom_of_the_page_the_picture_is_pulled_up_to_stay_on_it() {
    let image = Size::new(600.0, 336.0);
    let s = shot(780.0, PAGE, image);
    assert!(close(s.region.y1, 792.0));
    assert!(close(s.region.height(), 336.0 / (600.0 / 612.0)));
    assert!(s.region.y0 < 780.0 - 792.0 * 0.02);
    assert!(s.uv.y1 <= 1.0 && close(s.uv.y1, 1.0));
    assert!(close(s.height, 336.0));
}

#[test]
fn near_the_top_of_the_page_the_picture_starts_at_the_top() {
    let s = shot(5.0, PAGE, Size::new(600.0, 336.0));
    assert!(close(s.region.y0, 0.0) && close(s.uv.y0, 0.0));
    let s = shot(-30.0, PAGE, Size::new(600.0, 336.0));
    assert!(close(s.region.y0, 0.0));
}

#[test]
fn the_uv_range_is_inside_the_texture_and_matches_the_region() {
    for dest_y in [-20.0, 0.0, 14.0, 300.0, 700.0, 791.0, 792.0, 5000.0] {
        for image in [
            Size::new(360.0, 190.0),
            Size::new(600.0, 336.0),
            Size::new(720.0, 408.0),
            Size::new(300.0, 2000.0),
        ] {
            let s = shot(dest_y, PAGE, image);
            assert!(s.uv.x0 >= 0.0 && s.uv.x1 <= 1.0, "{dest_y} {image:?}");
            assert!(s.uv.y0 >= 0.0 && s.uv.y1 <= 1.0, "{dest_y} {image:?}");
            assert!(s.uv.y0 <= s.uv.y1);
            assert!(close(s.uv.y0 * PAGE.h, s.region.y0), "{dest_y} {image:?}");
            assert!(close(s.uv.y1 * PAGE.h, s.region.y1), "{dest_y} {image:?}");
            assert!(s.height <= image.h + 1e-3);
            // The picture is as wide as the area: the same scale in both directions.
            let scale = image.w / PAGE.w;
            assert!(close(s.height, s.region.height() * scale));
        }
    }
}

#[test]
fn a_page_shorter_than_the_area_is_drawn_whole_and_not_stretched() {
    let short = Size::new(612.0, 200.0);
    let s = shot(50.0, short, Size::new(600.0, 336.0));
    assert!(close(s.region.y0, 0.0) && close(s.region.y1, 200.0));
    assert!(close(s.uv.y1, 1.0));
    assert!(close(s.height, 200.0 * 600.0 / 612.0));
    assert!(s.height < 336.0);
    // A page with no size gives nothing to draw.
    assert_eq!(
        shot(0.0, Size::new(0.0, 0.0), Size::new(600.0, 336.0)).height,
        0.0
    );
}

#[test]
fn the_geometry_puts_the_title_line_above_the_picture_inside_the_popup() {
    let link = Rect::new(300.0, 100.0, 500.0, 114.0);
    let at = Location::new(2, 72.0, 300.0);
    let g = popup_geometry(link, VIEW, at, PAGE);
    assert_eq!(g.side, Side::Below);
    assert!(close(g.header.height(), HEADER_HEIGHT));
    assert!(close(g.header.y0, g.rect.y0) && close(g.image.y0, g.header.y1));
    assert!(g.image.y1 <= g.rect.y1 + 1e-3);
    assert!(close(g.image.width(), g.rect.width()));
    // The page is as wide as the popup.
    assert!(close(g.scale, g.rect.width() / PAGE.w));
    assert!(close(g.shot.region.y0, 300.0 - 792.0 * 0.02));
}

// ---- the texture ----

fn key_at(page: u32, scale_milli: u32) -> RenderKey {
    RenderKey {
        page,
        scale_milli,
        generation: 0,
    }
}

#[test]
fn the_texture_closest_in_scale_is_drawn_and_a_sharp_one_is_asked_for() {
    let doc = DocId::for_test(1);
    let mut cache: Cache<u32> = Cache::default();
    cache.set_preview_scale(doc, 0, 300);
    cache.insert_handle(doc, key_at(2, 300), 1, [10, 10]);
    // Only the preview: it is used, and it is not sharp.
    let c = choose_texture(&mut cache, doc, key_at(2, 800));
    assert_eq!((c.texture, c.sharp), (Some(&1), false));

    // A sharp one that is closer in scale wins over the preview.
    cache.insert_handle(doc, key_at(2, 1000), 2, [10, 10]);
    let c = choose_texture(&mut cache, doc, key_at(2, 800));
    assert_eq!((c.texture, c.sharp), (Some(&2), false));
    // The closest by ratio, not by difference: 300 is nearer to 450 than 1000 is.
    let c = choose_texture(&mut cache, doc, key_at(2, 450));
    assert_eq!((c.texture, c.sharp), (Some(&1), false));

    // The exact one.
    cache.insert_handle(doc, key_at(2, 800), 3, [10, 10]);
    let c = choose_texture(&mut cache, doc, key_at(2, 800));
    assert_eq!((c.texture, c.sharp), (Some(&3), true));

    // Another page has nothing yet: a white page, and a request.
    let c = choose_texture(&mut cache, doc, key_at(3, 800));
    assert_eq!((c.texture, c.sharp), (None, false));
}

// ---- on real documents, frame by frame ----

const SCREEN: egui::Vec2 = egui::vec2(800.0, 600.0);

/// A test app that draws the tab like a window does: the section path line, the view and its
/// popup, on a screen with nothing else, with a clock the test sets.
pub(crate) struct Harness {
    pub ctx: egui::Context,
    repaints: Repaints,
    pub state: AppState,
    pub time: f64,
    /// The texts the last frame drew, with where.
    pub drawn: Vec<(String, egui::Pos2)>,
    /// Run the shortcut table in each frame, like a window does.
    pub shortcuts: bool,
    /// Collect the accessibility tree of each frame into `nodes`.
    pub accesskit: bool,
    /// The role and name (label, or value for a label node) of each accessible node of the
    /// last frame.
    pub nodes: Vec<(egui::accesskit::Role, String)>,
    /// The addresses the frames asked the platform to open, oldest first.
    pub opened: Vec<String>,
    /// The cursor the last frame asked for.
    pub cursor: CursorIcon,
}

fn collect_texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
    match shape {
        egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.pos)),
        egui::Shape::Vec(v) => v.iter().for_each(|s| collect_texts(s, out)),
        _ => {}
    }
}

impl Harness {
    pub fn new() -> Harness {
        let ctx = egui::Context::default();
        let repaints = watch_repaints(&ctx);
        Harness {
            ctx,
            repaints,
            state: AppState::new(),
            time: 0.0,
            drawn: Vec::new(),
            shortcuts: false,
            accesskit: false,
            nodes: Vec::new(),
            opened: Vec::new(),
            cursor: CursorIcon::Default,
        }
    }

    pub fn open(&mut self, path: &std::path::Path) -> TabId {
        let target = OpenTarget {
            path: path.to_path_buf(),
            page: None,
        };
        dispatch(&mut self.state, Action::OpenFiles(vec![target]), &self.ctx);
        self.state.focus.expect("the new tab has the focus")
    }

    /// A frame at the time `at` (seconds) with these events.
    pub fn frame_at(&mut self, at: f64, events: Vec<egui::Event>) {
        self.time = at;
        if self.accesskit {
            self.ctx.enable_accesskit();
        }
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, SCREEN)),
            time: Some(at),
            events,
            ..Default::default()
        };
        collect_rendered(&self.ctx, &self.state.docs, &mut self.state.textures);
        preload::step(&self.ctx, &mut self.state);
        let state = &mut self.state;
        let mut queue = Vec::new();
        let shortcuts = self.shortcuts;
        let output = self.ctx.run_ui(input, |ui| {
            if shortcuts {
                queue.extend(crate::commands::handle_shortcuts(ui.ctx(), state));
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| draw_active(ui, state, &mut queue));
        });
        self.drawn.clear();
        for clipped in &output.shapes {
            collect_texts(&clipped.shape, &mut self.drawn);
        }
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::OpenUrl(open) = command {
                self.opened.push(open.url.clone());
            }
        }
        self.cursor = output.platform_output.cursor_icon;
        self.nodes = output
            .platform_output
            .accesskit_update
            .clone()
            .map(|u| u.nodes)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(_, n)| Some((n.role(), n.label().or(n.value())?.to_owned())))
            .collect();
        output.drop_without_applying_deltas();
        self.state.actions.append(&mut queue);
        dispatch_queued(&mut self.state, &self.ctx);
    }

    /// A frame a little after the last one.
    pub fn frame(&mut self, events: Vec<egui::Event>) {
        self.frame_at(self.time + 1.0 / 60.0, events);
    }

    /// Runs frames until `check` holds, waiting for a repaint request between them.
    pub fn frames_until(&mut self, what: &str, mut check: impl FnMut(&Harness) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.frame(Vec::new());
            if check(self) {
                return;
            }
            self.repaints.wait_one(what, deadline);
        }
    }

    pub fn tab(&self, tab: TabId) -> &PdfTab {
        self.state.tabs.pdf(tab).expect("pdf tab")
    }

    pub fn is_open(&self, tab: TabId) -> bool {
        self.tab(tab).ui.links.preview.is_open()
    }

    /// Whether the last frame drew a text that is exactly `text`.
    pub fn drew(&self, text: &str) -> bool {
        self.drawn.iter().any(|(t, _)| t == text)
    }

    pub fn view_rect(&self) -> egui::Rect {
        egui::Rect::from_min_max(Pos2::ZERO, pos2(SCREEN.x, SCREEN.y) - vec2(12.0, 12.0))
    }

    /// The screen position of the middle of link `index` of `page`'s first line, with the
    /// view at its top-left corner.
    pub fn link_pos(&self, tab: TabId, page: u32, rect: Rect) -> egui::Pos2 {
        let ui = &self.tab(tab).ui;
        let layout = ui.layout().expect("laid out");
        let r = links::screen_rects(layout, ui.scroll(), page, &[rect])[0];
        pos2((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0)
    }

    pub fn pixels(&self) -> PixelInfo {
        PixelInfo {
            pixels_per_point: 1.0,
            max_texture_side: self.ctx.input(|i| i.max_texture_side),
        }
    }

    /// Whether the last frame's accessibility tree has a node with this role and name.
    pub fn has_node(&self, role: egui::accesskit::Role, name: &str) -> bool {
        self.nodes.iter().any(|(r, n)| *r == role && n == name)
    }

    /// A key press and release at the time `at`.
    pub fn key_at(&mut self, at: f64, key: egui::Key, modifiers: Modifiers) {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        };
        self.frame_at(at, vec![event(true), event(false)]);
    }

    /// A primary click (press and release in two frames) at `pos`, from the time `at`.
    pub fn click_at(&mut self, at: f64, pos: egui::Pos2) {
        let event = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame_at(at, vec![egui::Event::PointerMoved(pos), event(true)]);
        self.frame_at(at + 0.02, vec![event(false)]);
    }

    pub fn popup(&self, tab: TabId) -> Option<(egui::Rect, RenderKey)> {
        let generation = self
            .state
            .docs
            .get(self.tab(tab).doc)
            .and_then(|d| d.info())
            .map_or(0, |i| i.generation);
        current_popup(
            &self.tab(tab).ui,
            self.view_rect(),
            self.pixels(),
            generation,
        )
    }
}

fn draw_active(ui: &mut Ui, state: &mut AppState, queue: &mut Vec<Action>) {
    let Some(active) = state.main_window().dock.focused_tab() else {
        return;
    };
    let show_breadcrumb = state.show_breadcrumb;
    let overlay_open = state.palette.open.is_some();
    let AppState {
        docs,
        tabs,
        textures,
        focus,
        ..
    } = state;
    if let Some(Tab::Pdf(tab)) = tabs.get_mut(active)
        && let Some(doc) = docs.get(tab.doc)
    {
        let cx = crate::views::pdf_view::ViewContext {
            tab_id: active,
            focused: *focus == Some(active),
            textures,
            queue,
        };
        let history = refdesk_core::SearchHistory::default();
        crate::windows::draw_pdf_tab(ui, tab, doc, cx, show_breadcrumb, overlay_open, &history);
    }
}

/// The first link of page 1: to page 3, y = 300.
pub(crate) const LINK: Rect = Rect {
    x0: 72.0,
    y0: 90.0,
    x1: 250.0,
    y1: 104.0,
};
/// The second: an address.
const URL_LINK: Rect = Rect {
    x0: 72.0,
    y0: 150.0,
    x1: 250.0,
    y1: 164.0,
};

/// Four pages. The outline starts on page 2, so page 1 is before the first section.
pub(crate) fn document(stem: &str) -> TempPdf {
    PdfBuilder::new()
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, "see section 7.3.2 on page 3");
            p.link_to((72.0, 90.0, 250.0, 104.0), 3, Some((72.0, 300.0)));
            p.text(72.0, 160.0, 12.0, "https://example.com/");
            p.link_uri((72.0, 150.0, 250.0, 164.0), "https://example.com/");
        })
        .page(612.0, 792.0, |p| {
            p.text(72.0, 60.0, 16.0, "7 Functional specification");
            p.text(72.0, 210.0, 14.0, "7.3 State management");
        })
        .page(612.0, 792.0, |p| {
            p.text(72.0, 110.0, 12.0, "7.3.2 Transitions");
            p.text(72.0, 310.0, 12.0, "The destination of the link.");
        })
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, "the end");
        })
        .outline("7 Functional specification", 2, 40.0, |o| {
            o.child_with("7.3 State management", 2, 200.0, |o| {
                o.child("7.3.2 Transitions", 3, 100.0);
            });
        })
        .write_temp(stem)
}

/// A harness with the document open and laid out, the links of page 1 arrived and every page
/// of it drawn once.
pub(crate) fn opened_document(stem: &str) -> (Harness, TabId, TempPdf) {
    let pdf = document(stem);
    let mut h = Harness::new();
    let tab = h.open(pdf.path());
    h.frames_until("the links", |h| {
        let doc = h.state.docs.get(h.tab(tab).doc).expect("doc");
        h.tab(tab).ui.layout().is_some() && doc.page_links(0).is_some()
    });
    (h, tab, pdf)
}

/// Rests the pointer on `pos` from `at` on and runs the frames of a quarter second.
pub(crate) fn hover_from(h: &mut Harness, at: f64, pos: egui::Pos2) {
    h.frame_at(at, vec![egui::Event::PointerMoved(pos)]);
    h.frame_at(at + 0.001, Vec::new());
}

#[test]
fn resting_on_a_link_opens_the_popup_after_350_ms_with_the_title_line() {
    let (mut h, tab, _pdf) = opened_document("preview-open");
    let pos = h.link_pos(tab, 0, LINK);
    hover_from(&mut h, 100.0, pos);
    assert!(!h.is_open(tab));
    h.frame_at(100.2, Vec::new());
    assert!(!h.is_open(tab));
    h.frame_at(100.34, Vec::new());
    assert!(!h.is_open(tab));
    h.frame_at(100.36, Vec::new());
    assert!(h.is_open(tab));
    // (egui sizes a new area in its first frame without drawing it.)
    h.frame_at(100.37, Vec::new());

    // The same text as the tooltip: page, section.
    let shown = h.tab(tab).ui.links.preview.shown().expect("shown");
    let expected = crate::i18n::tr("link.page_title")
        .replace("{page}", "3")
        .replace("{title}", "7.3.2 Transitions");
    assert_eq!(shown.title(), expected);
    assert_eq!(shown.dest().page, 2);
    // It was drawn, with its title.
    assert!(h.drew(&expected), "{:?}", h.drawn);
    // Below the link, in the view.
    let (rect, _) = h.popup(tab).expect("popup");
    assert!(rect.min.y > pos.y && rect.max.y <= h.view_rect().max.y);
    assert!(rect.min.x >= 0.0 && rect.max.x <= h.view_rect().max.x);
}

#[test]
fn the_popup_asks_for_a_sharp_picture_and_swaps_it_in_when_it_arrives() {
    let (mut h, tab, _pdf) = opened_document("preview-sharp");
    let pos = h.link_pos(tab, 0, LINK);
    hover_from(&mut h, 100.0, pos);
    h.frame_at(100.4, Vec::new());
    assert!(h.is_open(tab));
    let (_, key) = h.popup(tab).expect("popup");
    assert_eq!(key.page, 2);
    let doc = h.tab(tab).doc;
    h.frames_until("the sharp picture", |h| h.state.textures.contains(doc, key));
    // Drawn without a panic with the exact texture.
    h.frame(Vec::new());
    assert!(h.is_open(tab));
}

#[test]
fn external_links_and_other_documents_have_no_popup() {
    let (mut h, tab, _pdf) = opened_document("preview-external");
    let pos = h.link_pos(tab, 0, URL_LINK);
    hover_from(&mut h, 100.0, pos);
    for t in [100.4, 101.0, 105.0] {
        h.frame_at(t, Vec::new());
        assert!(!h.is_open(tab));
    }
}

#[test]
fn leaving_the_link_closes_it_after_200_ms_but_the_popup_can_be_reached() {
    let (mut h, tab, _pdf) = opened_document("preview-leave");
    let pos = h.link_pos(tab, 0, LINK);
    hover_from(&mut h, 100.0, pos);
    h.frame_at(100.4, Vec::new());
    assert!(h.is_open(tab));
    let (popup, _) = h.popup(tab).expect("popup");
    let away = pos2(popup.max.x - 5.0, popup.max.y + 40.0);
    assert!(!popup.contains(away));

    h.frame_at(101.0, vec![egui::Event::PointerMoved(away)]);
    h.frame_at(101.1, Vec::new());
    assert!(h.is_open(tab));
    h.frame_at(101.19, Vec::new());
    assert!(h.is_open(tab));
    h.frame_at(101.21, Vec::new());
    assert!(!h.is_open(tab));

    // Again, but the pointer goes to the popup within 200 ms: it stays.
    hover_from(&mut h, 110.0, pos);
    h.frame_at(110.4, Vec::new());
    assert!(h.is_open(tab));
    h.frame_at(111.0, vec![egui::Event::PointerMoved(away)]);
    h.frame_at(111.1, vec![egui::Event::PointerMoved(popup.center())]);
    for t in [111.2, 111.5, 112.0, 120.0] {
        h.frame_at(t, Vec::new());
        assert!(h.is_open(tab), "at {t}");
    }
}

#[test]
fn scrolling_a_key_or_a_click_elsewhere_closes_it_at_once() {
    for (name, events) in [
        ("wheel", vec![wheel()]),
        ("key", vec![key_down(egui::Key::Escape)]),
        ("click", vec![press(pos2(700.0, 500.0))]),
    ] {
        let (mut h, tab, _pdf) = opened_document(&format!("preview-interrupt-{name}"));
        let pos = h.link_pos(tab, 0, LINK);
        hover_from(&mut h, 100.0, pos);
        h.frame_at(100.4, Vec::new());
        assert!(h.is_open(tab), "{name}");
        h.frame_at(100.41, events);
        assert!(!h.is_open(tab), "{name}");
        // It does not come back while the pointer rests on the same link.
        h.frame_at(101.0, Vec::new());
        h.frame_at(102.0, Vec::new());
        assert!(!h.is_open(tab), "{name}");
    }
}

#[test]
fn nothing_opens_while_selecting() {
    let (mut h, tab, _pdf) = opened_document("preview-drag");
    let pos = h.link_pos(tab, 0, LINK);
    h.frame_at(100.0, vec![egui::Event::PointerMoved(pos)]);
    // The text of the page has to be there for a press to start a selection.
    let doc = h.state.docs.get(h.tab(tab).doc).cloned().expect("doc");
    h.frames_until("the text", |_| doc.page_text(0).is_some());
    h.frame_at(100.1, vec![press(pos)]);
    assert!(h.tab(tab).ui.selection.is_dragging());
    for t in [100.5, 101.0, 103.0] {
        h.frame_at(t, Vec::new());
        assert!(!h.is_open(tab), "at {t}");
    }
}

#[test]
fn nothing_opens_while_the_search_bar_or_a_menu_is_open() {
    let (mut h, tab, _pdf) = opened_document("preview-blocked");
    let pos = h.link_pos(tab, 0, LINK);
    if let Some(Tab::Pdf(pdf)) = h.state.tabs.get_mut(tab) {
        pdf.ui.search.open = true;
    }
    hover_from(&mut h, 100.0, pos);
    h.frame_at(101.0, Vec::new());
    assert!(!h.is_open(tab));
    // The search bar adds a line above the view; the layout moved, find the link again.
    if let Some(Tab::Pdf(pdf)) = h.state.tabs.get_mut(tab) {
        pdf.ui.search.open = false;
    }
    h.frame_at(102.0, Vec::new());
    let pos = h.link_pos(tab, 0, LINK);
    hover_from(&mut h, 103.0, pos);
    h.frame_at(103.5, Vec::new());
    assert!(h.is_open(tab));
    // The palette opens: the popup closes at once.
    dispatch(
        &mut h.state,
        Action::ShowPalette(crate::overlays::palette::PaletteMode::Commands),
        &h.ctx,
    );
    h.frame_at(103.6, Vec::new());
    assert!(!h.is_open(tab));
}

#[test]
fn clicking_the_popup_goes_to_the_destination_and_back_returns() {
    let (mut h, tab, _pdf) = opened_document("preview-click");
    let pos = h.link_pos(tab, 0, LINK);
    hover_from(&mut h, 100.0, pos);
    h.frame_at(100.4, Vec::new());
    h.frame_at(100.45, Vec::new());
    let (popup, _) = h.popup(tab).expect("popup");
    let inside = popup.center();
    let release = egui::Event::PointerButton {
        pos: inside,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    };
    h.frame_at(
        100.5,
        vec![egui::Event::PointerMoved(inside), press(inside)],
    );
    // The press on the popup does not close it.
    assert!(h.is_open(tab));
    assert_eq!(h.tab(tab).view.anchor.page, 0);
    h.frame_at(100.55, vec![release]);
    h.frame_at(100.6, Vec::new());
    assert_eq!(h.tab(tab).view.anchor.page, 2);
    assert!(!h.is_open(tab));
    assert!(h.tab(tab).view.history.can_back());

    dispatch(&mut h.state, Action::Back(tab), &h.ctx);
    h.frame_at(101.0, Vec::new());
    assert_eq!(h.tab(tab).view.anchor.page, 0);
}

#[test]
fn the_tooltip_of_the_link_is_not_shown_over_the_popup() {
    // The hover text stays for the status bar; the popup replaces the tooltip only.
    let (mut h, tab, _pdf) = opened_document("preview-tooltip");
    let pos = h.link_pos(tab, 0, LINK);
    hover_from(&mut h, 100.0, pos);
    h.frame_at(100.4, Vec::new());
    assert!(h.is_open(tab));
    let title = h.tab(tab).ui.links.hover_text.clone().expect("hover text");
    // The title appears once, in the popup, and not a second time as a tooltip.
    h.frame_at(101.0, Vec::new());
    let count = h.drawn.iter().filter(|(t, _)| *t == title).count();
    assert_eq!(count, 1, "{:?}", h.drawn);
}
