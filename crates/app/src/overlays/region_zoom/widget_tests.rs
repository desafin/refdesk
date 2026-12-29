use super::*;
use egui::{Event, Modifiers, Pos2, pos2};
use refdesk_core::testutil::TempPdf;

use crate::action::{Action, dispatch};
use crate::overlays::link_preview::tests::{Harness, LINK, opened_document};
use crate::state::KeyGrab;

fn rig(stem: &str) -> (Harness, TabId, TempPdf) {
    let (mut h, tab, pdf) = opened_document(stem);
    h.shortcuts = true;
    // The text of the first page, so that a primary drag would select something.
    let doc = h.state.docs.get(h.tab(tab).doc).cloned().expect("doc");
    h.frames_until("the text", |_| doc.page_text(0).is_some());
    h.frame_at(10.0, Vec::new());
    (h, tab, pdf)
}

fn button(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// A primary drag from `a` to `b` in three frames from the time `at`.
fn drag(h: &mut Harness, at: f64, a: Pos2, b: Pos2) {
    h.frame_at(
        at,
        vec![
            Event::PointerMoved(a),
            button(a, PointerButton::Primary, true),
        ],
    );
    h.frame_at(at + 0.02, vec![Event::PointerMoved(b)]);
    h.frame_at(at + 0.04, vec![button(b, PointerButton::Primary, false)]);
    h.frame_at(at + 0.06, Vec::new());
}

fn zoom_of(h: &Harness, tab: TabId) -> ZoomMode {
    h.tab(tab).view.zoom
}

fn effective(h: &Harness, tab: TabId) -> f32 {
    h.tab(tab).ui.effective_zoom.expect("laid out")
}

#[test]
fn z_arms_the_view_and_a_drag_zooms_so_the_area_fills_it() {
    let (mut h, tab, _pdf) = rig("rzoom-drag");
    assert_eq!(zoom_of(&h, tab), ZoomMode::FitWidth);
    let before = effective(&h, tab);
    let start_anchor = h.tab(tab).view.anchor;
    h.key_at(10.1, Key::Z, Modifiers::NONE);
    assert_eq!(h.tab(tab).ui.region_zoom.mode(), Mode::Armed);
    assert_eq!(
        h.state.status_notice.as_ref().map(|n| n.text.as_str()),
        Some(tr("zoom_region.hint"))
    );
    // The crosshair over the view.
    h.frame_at(10.15, vec![Event::PointerMoved(pos2(300.0, 300.0))]);
    assert_eq!(h.cursor, CursorIcon::Crosshair);

    // 200 x 150 in a 788 x 588 view: 3.92 times.
    drag(&mut h, 10.2, pos2(100.0, 100.0), pos2(300.0, 250.0));
    let after = effective(&h, tab);
    let factor = (788.0_f32 / 200.0).min(588.0 / 150.0);
    assert!(
        (after / before - factor).abs() < 0.01,
        "{before} -> {after}"
    );
    assert!(matches!(zoom_of(&h, tab), ZoomMode::Custom(_)));
    assert!(!h.tab(tab).ui.region_zoom.is_active());
    assert!(!h.tab(tab).ui.has_selection(), "the drag selected nothing");
    assert!(
        h.state.status_notice.is_none(),
        "the hint went with the mode"
    );
    assert_eq!(
        h.tab(tab).ui.region_zoom.previous,
        Some(Remembered {
            zoom: ZoomMode::FitWidth,
            anchor: start_anchor
        })
    );
}

#[test]
fn shift_z_goes_back_to_the_zoom_and_place_before_the_first_region_zoom() {
    let (mut h, tab, _pdf) = rig("rzoom-back");
    let back = crate::commands::command("view.zoom_back").expect("command");
    assert!(back.run(&h.state).is_none(), "nothing remembered yet");
    let start = h.tab(tab).view.anchor;
    h.key_at(10.1, Key::Z, Modifiers::NONE);
    drag(&mut h, 10.2, pos2(100.0, 100.0), pos2(400.0, 300.0));
    let first = effective(&h, tab);
    // A second region zoom, and another zoom command in between: still the first one's.
    h.key_at(10.5, Key::Equals, Modifiers::CTRL);
    h.key_at(10.6, Key::Z, Modifiers::NONE);
    drag(&mut h, 10.7, pos2(200.0, 200.0), pos2(400.0, 400.0));
    assert!(effective(&h, tab) > first);
    assert_eq!(back.run(&h.state), Some(Action::ZoomBack(tab)));

    h.key_at(11.0, Key::Z, Modifiers::SHIFT);
    h.frame_at(11.1, Vec::new());
    assert_eq!(zoom_of(&h, tab), ZoomMode::FitWidth);
    let at = h.tab(tab).view.anchor;
    assert_eq!(at.page, start.page);
    assert!(
        (at.y - start.y).abs() < 0.05 && (at.x - start.x).abs() < 0.05,
        "{at:?} vs {start:?}"
    );
    assert!(h.tab(tab).ui.region_zoom.previous.is_none());
    assert!(back.run(&h.state).is_none(), "forgotten");
}

#[test]
fn esc_a_tiny_rectangle_and_another_tab_end_the_mode_without_zooming() {
    let (mut h, tab, _pdf) = rig("rzoom-cancel");
    let before = zoom_of(&h, tab);
    h.key_at(10.1, Key::Z, Modifiers::NONE);
    h.key_at(10.2, Key::Escape, Modifiers::NONE);
    assert!(!h.tab(tab).ui.region_zoom.is_active());
    assert!(h.state.status_notice.is_none());

    h.key_at(10.3, Key::Z, Modifiers::NONE);
    drag(&mut h, 10.4, pos2(100.0, 100.0), pos2(105.0, 300.0));
    assert!(!h.tab(tab).ui.region_zoom.is_active());
    assert_eq!(zoom_of(&h, tab), before);
    assert!(!h.tab(tab).ui.has_selection());

    // Z twice: off again.
    h.key_at(10.6, Key::Z, Modifiers::NONE);
    h.key_at(10.7, Key::Z, Modifiers::NONE);
    assert!(!h.tab(tab).ui.region_zoom.is_active());
    // The capture mode takes over from it.
    h.key_at(10.8, Key::Z, Modifiers::NONE);
    dispatch(&mut h.state, Action::StartCapture(tab), &h.ctx);
    h.frame_at(10.9, Vec::new());
    assert!(!h.tab(tab).ui.region_zoom.is_active());
    assert_eq!(h.state.key_grab, None::<KeyGrab>);
}

#[test]
fn dragging_with_the_middle_button_moves_the_view_without_a_click() {
    let (mut h, tab, _pdf) = rig("pan-drag");
    let at = pos2(400.0, 300.0);
    h.frame_at(
        10.1,
        vec![
            Event::PointerMoved(at),
            button(at, PointerButton::Middle, true),
        ],
    );
    // The view is scrolled a little first so it can move both ways.
    let s0 = h.tab(tab).ui.scroll();
    h.frame_at(10.12, vec![Event::PointerMoved(pos2(400.0, 250.0))]);
    assert!(h.tab(tab).ui.region_zoom.panning());
    assert_eq!(h.cursor, CursorIcon::Grabbing);
    let s1 = h.tab(tab).ui.scroll();
    assert!((s1.y - (s0.y + 50.0)).abs() < 0.01, "{s0:?} -> {s1:?}");
    h.frame_at(10.14, vec![Event::PointerMoved(pos2(400.0, 200.0))]);
    assert!((h.tab(tab).ui.scroll().y - (s0.y + 100.0)).abs() < 0.01);
    h.frame_at(
        10.16,
        vec![button(pos2(400.0, 200.0), PointerButton::Middle, false)],
    );
    h.frame_at(10.2, Vec::new());
    assert!(!h.tab(tab).ui.region_zoom.panning());
    assert_eq!(h.state.tabs.len(), 1, "no click");
    assert!(!h.tab(tab).ui.has_selection());
}

#[test]
fn panning_over_a_link_neither_hovers_it_nor_opens_it() {
    let (mut h, tab, _pdf) = rig("pan-link");
    let link = h.link_pos(tab, 0, LINK);
    // Press below the link, drag up over it and release there.
    let from = link + egui::vec2(0.0, 60.0);
    h.frame_at(
        10.1,
        vec![
            Event::PointerMoved(from),
            button(from, PointerButton::Middle, true),
        ],
    );
    h.frame_at(10.12, vec![Event::PointerMoved(link)]);
    for t in [10.2, 10.5, 11.0] {
        h.frame_at(t, Vec::new());
        assert_eq!(h.tab(tab).ui.links.hover_text, None, "at {t}");
        assert!(!h.is_open(tab), "at {t}");
    }
    h.frame_at(11.1, vec![button(link, PointerButton::Middle, false)]);
    h.frame_at(11.2, Vec::new());
    assert_eq!(
        h.state.tabs.len(),
        1,
        "the release over the link is no click"
    );
}

#[test]
fn a_middle_click_that_wobbles_less_than_four_pixels_opens_the_link_in_a_new_tab() {
    let (mut h, tab, _pdf) = rig("pan-click");
    let link = h.link_pos(tab, 0, LINK);
    h.frame_at(
        10.1,
        vec![
            Event::PointerMoved(link),
            button(link, PointerButton::Middle, true),
        ],
    );
    let wobble = link + egui::vec2(2.0, 1.0);
    h.frame_at(10.12, vec![Event::PointerMoved(wobble)]);
    assert!(!h.tab(tab).ui.region_zoom.panning());
    h.frame_at(10.14, vec![button(wobble, PointerButton::Middle, false)]);
    h.frame_at(10.2, Vec::new());
    assert_eq!(h.state.tabs.len(), 2);
    let new = h.state.focus.expect("focus");
    assert_ne!(new, tab);
    assert_eq!(h.tab(new).view.anchor.page, 2);
}
