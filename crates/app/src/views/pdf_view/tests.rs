use super::*;
use std::path::PathBuf;

const A4: Size = Size { w: 595.0, h: 842.0 };

fn pixels() -> PixelInfo {
    PixelInfo {
        pixels_per_point: 1.0,
        max_texture_side: 8192,
    }
}

fn view() -> ViewState {
    ViewState::new(PathBuf::from(test_path!("/a.pdf")))
}

#[test]
fn markdown_pages_touch_and_have_no_frame() {
    let sizes = vec![A4; 3];
    let v = view();
    let mut s = PdfViewUiState::default();
    s.sync(&v, &sizes, DocKind::Markdown, 0, Size::new(800.0, 600.0));
    assert_eq!(s.doc_kind(), DocKind::Markdown);
    let l = s.layout().expect("layout");
    assert_eq!(l.page_rect(1).y0, l.page_rect(0).y1);
    assert_eq!(l.page_rect(2).y0, l.page_rect(1).y1);
    // The same pages as a PDF keep their gap: a new kind is a new layout.
    s.sync(&v, &sizes, DocKind::Pdf, 0, Size::new(800.0, 600.0));
    let l = s.layout().expect("layout");
    assert_eq!(l.page_rect(1).y0 - l.page_rect(0).y1, PAGE_GAP);
    assert_eq!(page_gap(DocKind::Markdown), 0.0);
    assert!(page_frame(DocKind::Pdf));
    assert!(!page_frame(DocKind::Markdown));
}

fn pages(n: usize) -> Vec<Size> {
    vec![A4; n]
}

/// A synced state for `n` A4 pages in an 800x600 viewport at the given zoom.
fn synced(n: usize, zoom: ZoomMode) -> (PdfViewUiState, ViewState, Vec<Size>) {
    let sizes = pages(n);
    let mut v = view();
    v.zoom = zoom;
    let mut s = PdfViewUiState::default();
    s.sync(&v, &sizes, DocKind::Pdf, 0, Size::new(800.0, 600.0));
    s.commit(&mut v);
    (s, v, sizes)
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

fn prefetched(plan: &[(u32, Priority)]) -> Vec<u32> {
    plan.iter()
        .filter(|(_, p)| *p == Priority::Prefetch)
        .map(|(page, _)| *page)
        .collect()
}

fn visible(plan: &[(u32, Priority)]) -> Vec<u32> {
    plan.iter()
        .filter(|(_, p)| *p == Priority::Visible)
        .map(|(page, _)| *page)
        .collect()
}

#[test]
fn standing_still_prefetches_six_pages_each_side_nearest_first() {
    let plan = plan_pages(50..52, 100, ScrollMotion::Still);
    assert_eq!(visible(&plan), vec![50, 51]);
    assert_eq!(
        prefetched(&plan),
        vec![52, 49, 53, 48, 54, 47, 55, 46, 56, 45, 57, 44]
    );
    // Visible pages come first in the list.
    assert!(plan[..2].iter().all(|(_, p)| *p == Priority::Visible));
}

#[test]
fn scrolling_down_prefetches_ten_ahead_and_three_behind() {
    let plan = plan_pages(50..52, 100, ScrollMotion::Down);
    assert_eq!(visible(&plan), vec![50, 51]);
    assert_eq!(
        prefetched(&plan),
        vec![52, 49, 53, 48, 54, 47, 55, 56, 57, 58, 59, 60, 61]
    );
}

#[test]
fn scrolling_up_prefetches_ten_above_and_three_below() {
    let plan = plan_pages(50..52, 100, ScrollMotion::Up);
    assert_eq!(
        prefetched(&plan),
        vec![49, 52, 48, 53, 47, 54, 46, 45, 44, 43, 42, 41, 40]
    );
}

#[test]
fn plan_requests_stay_inside_the_document() {
    assert_eq!(
        plan_pages(0..1, 3, ScrollMotion::Still),
        vec![
            (0, Priority::Visible),
            (1, Priority::Prefetch),
            (2, Priority::Prefetch)
        ]
    );
    let at_end = plan_pages(9..10, 10, ScrollMotion::Down);
    assert_eq!(visible(&at_end), vec![9]);
    assert_eq!(prefetched(&at_end), vec![8, 7, 6]);
    let at_start = plan_pages(0..2, 100, ScrollMotion::Up);
    assert_eq!(prefetched(&at_start), vec![2, 3, 4]);
    assert!(plan_pages(0..0, 0, ScrollMotion::Still).is_empty());
    // Only a gap visible: the neighbors are still prefetched.
    let gap = plan_pages(3..3, 10, ScrollMotion::Still);
    assert!(visible(&gap).is_empty());
    assert_eq!(prefetched(&gap), vec![3, 2, 4, 1, 5, 0, 6, 7, 8]);
    // A visible range past the end is cut to the document.
    assert_eq!(
        visible(&plan_pages(8..20, 10, ScrollMotion::Still)),
        vec![8, 9]
    );
}

#[test]
fn scroll_tracker_reports_the_direction_until_scrolling_settles() {
    let mut t = ScrollTracker::default();
    t.note(100.0, 1.0);
    assert_eq!(
        t.motion(1.0),
        ScrollMotion::Still,
        "a first value is no motion"
    );
    t.note(150.0, 1.1);
    assert_eq!(t.motion(1.1), ScrollMotion::Down);
    assert_eq!(t.motion(1.39), ScrollMotion::Down);
    assert!(t.remaining(1.39).is_some());
    // Standing still for the settle time.
    t.note(150.0, 1.2);
    assert_eq!(t.motion(1.41), ScrollMotion::Still);
    assert_eq!(t.remaining(1.41), None);
    t.note(120.0, 2.0);
    assert_eq!(t.motion(2.0), ScrollMotion::Up);
}

#[test]
fn frame_requests_skip_pages_with_an_exact_texture() {
    let (s, _, _) = synced(10, ZoomMode::Custom(1.0));
    let all = s.frame_requests(0, pixels(), 10.0, |_| false);
    let pages: Vec<(u32, Priority)> = all.iter().map(|(k, p)| (k.page, *p)).collect();
    assert_eq!(visible(&pages), vec![0]);
    assert_eq!(prefetched(&pages), vec![1, 2, 3, 4, 5, 6]);
    assert!(all.iter().all(|(k, _)| k.scale_milli == 1333));

    let without_first = s.frame_requests(0, pixels(), 10.0, |k| k.page == 0);
    assert!(without_first.iter().all(|(k, _)| k.page != 0));
    assert_eq!(without_first.len(), 6);
}

#[test]
fn render_scale_follows_layout_and_pixel_density_and_texture_limit() {
    let p = pixels();
    assert_eq!(render_scale_milli(1.0, A4, p), 1000);
    let hidpi = PixelInfo {
        pixels_per_point: 2.0,
        ..p
    };
    assert_eq!(render_scale_milli(1.0, A4, hidpi), 2000);
    let small = PixelInfo {
        pixels_per_point: 1.0,
        max_texture_side: 2048,
    };
    let s = render_scale_milli(10.0, A4, small);
    assert!(s < 10_000);
    assert!(
        (A4.h * s as f32 / 1000.0) <= 2048.0,
        "the long side fits: {s}"
    );
}

#[test]
fn sync_puts_the_anchor_at_the_top_left_and_commit_round_trips() {
    let sizes = pages(10);
    let mut v = view();
    v.zoom = ZoomMode::Custom(1.0);
    v.anchor = Location::new(3, 0.0, 100.0);
    let mut s = PdfViewUiState::default();
    s.sync(&v, &sizes, DocKind::Pdf, 0, Size::new(800.0, 600.0));
    let layout = s.layout().expect("layout").clone();
    let p = layout.content_pos(v.anchor);
    assert!(close(s.scroll().y, p.y));
    s.commit(&mut v);
    assert_eq!(v.anchor.page, 3);
    assert!(close(v.anchor.y, 100.0));
}

#[test]
fn scrolling_moves_the_anchor() {
    let (mut s, mut v, sizes) = synced(10, ZoomMode::Custom(1.0));
    let before = v.anchor;
    s.sync(&v, &sizes, DocKind::Pdf, 0, Size::new(800.0, 600.0));
    s.scroll_by(Point::new(0.0, 2000.0));
    s.commit(&mut v);
    assert_ne!(v.anchor, before);
    let layout = s.layout().expect("layout");
    assert!(close(layout.content_pos(v.anchor).y, s.scroll().y));
    assert!(v.anchor.page >= 1);
}

#[test]
fn the_scroll_offset_is_kept_between_frames() {
    let (mut s, mut v, sizes) = synced(10, ZoomMode::Custom(1.0));
    s.scroll_by(Point::new(0.0, 1234.5));
    s.commit(&mut v);
    let scroll = s.scroll();
    for _ in 0..3 {
        s.sync(&v, &sizes, DocKind::Pdf, 0, Size::new(800.0, 600.0));
        s.commit(&mut v);
    }
    assert_eq!(s.scroll(), scroll);
}

#[test]
fn resizing_the_viewport_keeps_the_anchor() {
    let (mut s, mut v, sizes) = synced(10, ZoomMode::FitWidth);
    s.scroll_by(Point::new(0.0, 3000.0));
    s.commit(&mut v);
    let anchor = v.anchor;

    // Fit width: the scale changes with the width, the document point stays at the top.
    s.sync(&v, &sizes, DocKind::Pdf, 0, Size::new(500.0, 900.0));
    s.commit(&mut v);
    assert_eq!(v.anchor.page, anchor.page);
    assert!(close(v.anchor.y, anchor.y), "{v:?} vs {anchor:?}");

    // Even the margin above the first page survives.
    let (mut s, mut v, sizes) = synced(10, ZoomMode::FitWidth);
    s.scroll_to(Point::new(0.0, 0.0));
    s.commit(&mut v);
    assert!(
        v.anchor.y < 0.0,
        "the anchor lies in the margin above page 0"
    );
    s.sync(&v, &sizes, DocKind::Pdf, 0, Size::new(640.0, 480.0));
    s.commit(&mut v);
    // The margin is kept in points, so it shrinks with the fit scale, but the top of the
    // first page stays visible.
    let top = s.layout().expect("layout").page_rect(0).y0;
    assert!(s.scroll().y < top, "{} < {top}", s.scroll().y);
}

#[test]
fn an_anchor_set_from_outside_moves_the_view() {
    let (mut s, mut v, sizes) = synced(10, ZoomMode::Custom(1.0));
    // What `GoToPage` does.
    v.anchor = Location::new(4, 0.0, 0.0);
    s.sync(&v, &sizes, DocKind::Pdf, 0, Size::new(800.0, 600.0));
    s.commit(&mut v);
    assert_eq!(v.anchor.page, 4);
    assert!(close(v.anchor.y, 0.0));
    let layout = s.layout().expect("layout");
    assert!(close(s.scroll().y, layout.page_rect(4).y0));
}

#[test]
fn ctrl_wheel_zoom_keeps_the_point_under_the_pointer() {
    let (mut s, mut v, sizes) = synced(10, ZoomMode::Custom(1.0));
    s.scroll_by(Point::new(0.0, 1500.0));
    s.commit(&mut v);
    let pointer = Point::new(300.0, 250.0);
    let layout = s.layout().expect("layout").clone();
    let under = anchor_at(
        &layout,
        Point::new(s.scroll().x + pointer.x, s.scroll().y + pointer.y),
    );

    assert!(s.zoom_at(&mut v, &sizes, 1.5, pointer, 1.0));
    assert_eq!(v.zoom, ZoomMode::Custom(1.5));
    let layout = s.layout().expect("layout");
    let p = layout.content_pos(under);
    assert!(close(p.x - s.scroll().x, pointer.x), "x");
    assert!(close(p.y - s.scroll().y, pointer.y), "y");

    // The next frame does not move anything: the zoom is the view's own.
    s.commit(&mut v);
    let scroll = s.scroll();
    s.sync(&v, &sizes, DocKind::Pdf, 0, Size::new(800.0, 600.0));
    assert_eq!(s.scroll(), scroll);
}

#[test]
fn zoom_is_limited() {
    let (mut s, mut v, sizes) = synced(3, ZoomMode::Custom(MAX_ZOOM));
    assert!(!s.zoom_at(&mut v, &sizes, 2.0, Point::new(10.0, 10.0), 0.0));
    assert_eq!(v.zoom, ZoomMode::Custom(MAX_ZOOM));
    assert!(!s.zoom_at(&mut v, &sizes, 1000.0, Point::new(10.0, 10.0), 0.0));
    assert!(s.zoom_at(&mut v, &sizes, 0.0001, Point::new(10.0, 10.0), 0.0));
    assert_eq!(v.zoom, ZoomMode::Custom(MIN_ZOOM));
}

#[test]
fn no_new_scale_is_requested_while_zooming_and_it_is_after() {
    let (mut s, mut v, sizes) = synced(10, ZoomMode::Custom(1.0));
    assert!(s.zoom_at(&mut v, &sizes, 1.25, Point::new(100.0, 100.0), 5.0));
    s.commit(&mut v);
    assert!(s.frame_requests(0, pixels(), 5.0, |_| false).is_empty());
    assert!(s.frame_requests(0, pixels(), 5.07, |_| false).is_empty());
    assert!(s.zoom_gesture.remaining(5.07).is_some());
    // A further change restarts the wait.
    assert!(s.zoom_at(&mut v, &sizes, 1.1, Point::new(100.0, 100.0), 5.07));
    assert!(s.frame_requests(0, pixels(), 5.12, |_| false).is_empty());
    // Settled: the new scale is requested.
    let after = s.frame_requests(0, pixels(), 5.16, |_| false);
    assert!(!after.is_empty());
    let expected = render_scale_milli(1.375 * PIXELS_PER_POINT_AT_100, A4, pixels());
    assert!(after.iter().all(|(k, _)| k.scale_milli == expected));
    assert_eq!(s.zoom_gesture.remaining(5.16), None);
}

#[test]
fn a_zoom_set_from_outside_keeps_the_middle_of_the_viewport() {
    let (mut s, mut v, sizes) = synced(10, ZoomMode::Custom(1.0));
    let viewport = Size::new(800.0, 600.0);
    s.scroll_by(Point::new(0.0, 2500.0));
    s.commit(&mut v);
    let layout = s.layout().expect("layout").clone();
    let middle = anchor_at(
        &layout,
        Point::new(s.scroll().x + 400.0, s.scroll().y + 300.0),
    );

    // What `SetZoom` does.
    v.zoom = ZoomMode::Custom(2.0);
    s.sync(&v, &sizes, DocKind::Pdf, 0, viewport);
    s.commit(&mut v);
    let layout = s.layout().expect("layout");
    let p = layout.content_pos(middle);
    assert!(close(p.y - s.scroll().y, 300.0));
    assert!(close(p.x - s.scroll().x, 400.0));
    assert_eq!(s.effective_zoom.map(|z| (z * 100.0).round()), Some(200.0));
}

#[test]
fn effective_zoom_reports_the_fit_scale() {
    let (s, _, _) = synced(3, ZoomMode::FitWidth);
    let expected = (800.0 - 2.0 * MARGIN) / A4.w / PIXELS_PER_POINT_AT_100;
    assert!(close(s.effective_zoom.expect("zoom"), expected));
}

#[test]
fn current_page_is_the_one_across_the_middle() {
    let (mut s, mut v, sizes) = synced(10, ZoomMode::Custom(1.0));
    assert_eq!(s.current_page, Some(0));
    let layout = s.layout().expect("layout").clone();
    // Page 2's top sits just above the middle of the viewport.
    let y = layout.page_rect(2).y0 - 290.0;
    s.scroll_to(Point::new(0.0, y));
    s.commit(&mut v);
    assert_eq!(s.current_page, Some(2));
    assert_eq!(
        current_page(&layout, Point::new(0.0, y - 20.0), Size::new(800.0, 600.0)),
        1
    );
    let _ = sizes;
}

#[test]
fn keys_move_by_their_steps() {
    let vp = Size::new(800.0, 600.0);
    let max = Point::new(100.0, 9000.0);
    let at = Point::new(10.0, 1000.0);
    assert_eq!(key_scroll(NavKey::PageDown, at, vp, max, 1.0).y, 1540.0);
    assert_eq!(key_scroll(NavKey::PageUp, at, vp, max, 1.0).y, 460.0);
    assert_eq!(key_scroll(NavKey::Down, at, vp, max, 1.0).y, 1048.0);
    assert_eq!(key_scroll(NavKey::Up, at, vp, max, 1.0).y, 952.0);
    assert_eq!(key_scroll(NavKey::Left, at, vp, max, 1.0).x, -38.0);
    assert_eq!(key_scroll(NavKey::Right, at, vp, max, 1.0).x, 58.0);
    assert_eq!(
        key_scroll(NavKey::Home, at, vp, max, 1.0),
        Point::new(10.0, 0.0)
    );
    assert_eq!(
        key_scroll(NavKey::End, at, vp, max, 1.0),
        Point::new(10.0, 9000.0)
    );
}

#[test]
fn scroll_bar_thumb_geometry() {
    // Content fits: the thumb fills the track.
    assert_eq!(thumb(500.0, 600.0, 400.0, 0.0), (0.0, 500.0));
    // Half of the content visible: half the track.
    assert_eq!(thumb(500.0, 600.0, 1200.0, 0.0), (0.0, 250.0));
    assert_eq!(thumb(500.0, 600.0, 1200.0, 600.0), (250.0, 250.0));
    // A huge document still gets a usable thumb.
    assert_eq!(thumb(500.0, 600.0, 1.0e7, 0.0).1, MIN_THUMB);
    // Inverse.
    assert_eq!(scroll_for_thumb(500.0, 600.0, 1200.0, 125.0), 300.0);
    assert_eq!(scroll_for_thumb(500.0, 600.0, 1200.0, -5.0), 0.0);
    assert_eq!(scroll_for_thumb(500.0, 600.0, 1200.0, 900.0), 600.0);
    assert_eq!(scroll_for_thumb(500.0, 600.0, 400.0, 10.0), 0.0);
}

#[test]
fn fit_page_fits_the_page_chosen_when_the_mode_is_set() {
    let mut sizes = pages(5);
    sizes[3] = Size::new(300.0, 300.0);
    let mut v = view();
    v.zoom = ZoomMode::Custom(1.0);
    v.anchor = Location::new(3, 0.0, 0.0);
    let mut s = PdfViewUiState::default();
    let vp = Size::new(800.0, 600.0);
    s.sync(&v, &sizes, DocKind::Pdf, 0, vp);
    s.commit(&mut v);
    v.zoom = ZoomMode::FitPage;
    s.sync(&v, &sizes, DocKind::Pdf, 0, vp);
    s.commit(&mut v);
    let fit = s.layout().expect("layout").scale();
    assert!(close(fit, (600.0 - 2.0 * MARGIN) / 300.0));
    // Scrolling to another page does not change the scale.
    s.scroll_to(Point::new(0.0, 0.0));
    s.commit(&mut v);
    s.sync(&v, &sizes, DocKind::Pdf, 0, vp);
    assert!(close(s.layout().expect("layout").scale(), fit));
}

#[test]
fn zoom_gesture_timing() {
    let mut g = ZoomGesture::default();
    assert!(!g.in_progress(0.0));
    g.note(1.0);
    assert!(g.in_progress(1.0));
    assert!(g.in_progress(1.079));
    assert!(!g.in_progress(1.081));
}
