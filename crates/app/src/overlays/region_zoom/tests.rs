use super::*;
use refdesk_core::LayoutParams;

use crate::views::pdf_view::{MARGIN, PAGE_GAP};

const A4: Size = Size { w: 595.0, h: 842.0 };
const VIEW: Size = Size { w: 800.0, h: 600.0 };

fn layout(zoom: f32, pages: usize) -> PageLayout {
    PageLayout::new(
        &vec![A4; pages],
        LayoutParams {
            viewport: VIEW,
            zoom: ZoomMode::Custom(zoom),
            gap: PAGE_GAP,
            margin: MARGIN,
            fit_page: 0,
        },
    )
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn a_wide_rectangle_is_fitted_by_its_width() {
    // 400 x 100 in 800 x 600: twice as wide fits, six times as high does not matter.
    let z = fit_zoom(Rect::new(10.0, 10.0, 410.0, 110.0), VIEW, 1.0).expect("zoom");
    assert!(close(z, 2.0), "{z}");
}

#[test]
fn a_tall_rectangle_is_fitted_by_its_height() {
    let z = fit_zoom(Rect::new(10.0, 10.0, 110.0, 310.0), VIEW, 1.5).expect("zoom");
    // 600 / 300 = 2 beats 800 / 100 = 8.
    assert!(close(z, 3.0), "{z}");
}

#[test]
fn the_zoom_stops_at_the_largest_factor() {
    let z = fit_zoom(Rect::new(0.0, 0.0, 10.0, 10.0), VIEW, 4.0).expect("zoom");
    assert!(close(z, MAX_ZOOM));
}

#[test]
fn rectangles_with_a_side_under_eight_pixels_are_ignored() {
    assert_eq!(fit_zoom(Rect::new(0.0, 0.0, 7.9, 300.0), VIEW, 1.0), None);
    assert_eq!(fit_zoom(Rect::new(0.0, 0.0, 300.0, 7.0), VIEW, 1.0), None);
    assert_eq!(fit_zoom(Rect::new(5.0, 5.0, 5.0, 5.0), VIEW, 1.0), None);
    assert!(fit_zoom(Rect::new(0.0, 0.0, 8.0, 8.0), VIEW, 1.0).is_some());
}

#[test]
fn the_middle_of_the_rectangle_ends_in_the_middle_of_the_view() {
    let old = layout(1.0, 5);
    let scroll = Point::new(0.0, 900.0);
    let rect = Rect::new(200.0, 100.0, 400.0, 250.0);
    let p = plan(&old, scroll, rect, VIEW).expect("plan");
    // 800 / 200 = 4, 600 / 150 = 4.
    assert!(close(p.zoom, 4.0));
    let new = layout(p.zoom, 5);
    let s = scroll_after(&new, &p, VIEW);
    let mid = new.content_pos(p.keep);
    assert!(
        close(mid.x - s.x, 400.0) && close(mid.y - s.y, 300.0),
        "{s:?}"
    );
    // The same document point as the middle of the rectangle before.
    let before = old.content_pos(p.keep);
    assert!(close(before.x - scroll.x, 300.0) && close(before.y - scroll.y, 175.0));
}

#[test]
fn a_rectangle_at_the_top_left_of_the_first_page_stays_in_view() {
    let old = layout(1.0, 5);
    let page = old.page_rect(0);
    // The page corner, in the view (not scrolled).
    let rect = Rect::new(page.x0, page.y0, page.x0 + 100.0, page.y0 + 80.0);
    let p = plan(&old, Point::new(0.0, 0.0), rect, VIEW).expect("plan");
    let new = layout(p.zoom, 5);
    let s = scroll_after(&new, &p, VIEW);
    // The view cannot scroll above the document: the corner is still on screen.
    assert!(s.y >= 0.0 && s.x >= 0.0);
    let corner = new.content_pos(Location::new(0, 0.0, 0.0));
    let at = Point::new(corner.x - s.x, corner.y - s.y);
    assert!(
        at.x >= 0.0 && at.x < VIEW.w && at.y >= 0.0 && at.y < VIEW.h,
        "{at:?}"
    );
}

#[test]
fn the_drag_rectangle_follows_the_page_and_stays_in_the_view() {
    let l = layout(1.0, 3);
    let start = anchor_at(&l, Point::new(100.0, 150.0));
    let r = drag_rect(
        &l,
        Point::new(0.0, 0.0),
        start,
        Point::new(300.0, 50.0),
        VIEW,
    );
    assert!(close(r.x0, 100.0) && close(r.y0, 50.0) && close(r.x1, 300.0) && close(r.y1, 150.0));
    // Scrolled by 40: the start moved up with the page.
    let r = drag_rect(
        &l,
        Point::new(0.0, 40.0),
        start,
        Point::new(300.0, 300.0),
        VIEW,
    );
    assert!(close(r.y0, 110.0) && close(r.y1, 300.0));
    // Past the view edge: cut there.
    let r = drag_rect(
        &l,
        Point::new(0.0, 0.0),
        start,
        Point::new(900.0, 700.0),
        VIEW,
    );
    assert!(close(r.x1, VIEW.w) && close(r.y1, VIEW.h));
}

#[test]
fn a_middle_press_becomes_a_pan_after_four_pixels() {
    let mut pan = Pan::default();
    pan.press(Point::new(100.0, 100.0), Point::new(0.0, 500.0));
    assert_eq!(pan.moved(Point::new(102.0, 102.0)), None);
    assert!(!pan.is_active());
    assert!(!pan.release(), "a click");

    pan.press(Point::new(100.0, 100.0), Point::new(10.0, 500.0));
    assert_eq!(
        pan.moved(Point::new(100.0, 96.0)),
        Some(Point::new(10.0, 504.0))
    );
    assert!(pan.is_active());
    // Once panning, small moves count too, always from the press.
    assert_eq!(
        pan.moved(Point::new(99.0, 99.0)),
        Some(Point::new(11.0, 501.0))
    );
    assert!(pan.release(), "a pan");
    assert!(!pan.is_active() && !pan.is_pressed());
    // No press, no pan.
    assert_eq!(pan.moved(Point::new(0.0, 0.0)), None);
}

#[test]
fn the_first_region_zoom_is_remembered_and_a_copy_keeps_only_that() {
    let mut v = ViewState::new(test_path!("/a.pdf").into());
    v.zoom = ZoomMode::FitPage;
    v.anchor = Location::new(3, 0.0, 40.0);
    let mut rz = RegionZoom::default();
    rz.remember(&v);
    v.zoom = ZoomMode::Custom(3.0);
    v.anchor = Location::new(3, 100.0, 200.0);
    rz.remember(&v);
    assert_eq!(
        rz.previous,
        Some(Remembered {
            zoom: ZoomMode::FitPage,
            anchor: Location::new(3, 0.0, 40.0)
        })
    );
    rz.toggle();
    assert!(rz.is_active());
    let copy = rz.clone();
    assert!(!copy.is_active());
    assert_eq!(copy.previous, rz.previous);
    rz.toggle();
    assert!(!rz.is_active());
}
