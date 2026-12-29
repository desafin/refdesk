use super::*;
use crate::i18n::{Lang, lookup};

fn t(n: u64) -> TabId {
    TabId::for_test(n)
}

fn layout_of(tabs: &[u64]) -> DockLayout {
    let mut d = DockLayout::new();
    for n in tabs {
        d.add_tab(t(*n), None);
    }
    d
}

fn key(tab: TabId) -> String {
    format!("{tab:?}")
}

fn panes(d: &DockLayout) -> Vec<Vec<TabId>> {
    d.pane_rects().into_iter().map(|(_, tabs)| tabs).collect()
}

#[test]
fn a_new_layout_is_empty() {
    let d = DockLayout::new();
    assert!(d.is_empty());
    assert_eq!(d.tab_count(), 0);
    assert_eq!(d.pane_count(), 0);
    assert_eq!(d.focused_tab(), None);
    assert_eq!(d.cycle(true), None);
    assert!(d.tabs().is_empty());
}

#[test]
fn adding_to_an_empty_layout_makes_a_pane() {
    let mut d = DockLayout::new();
    d.add_tab(t(1), None);
    assert_eq!(d.pane_count(), 1);
    assert_eq!(d.tabs(), vec![t(1)]);
    assert_eq!(d.focused_tab(), Some(t(1)));
    assert!(d.contains(t(1)));
    assert!(!d.contains(t(2)));
}

#[test]
fn adding_without_near_appends_to_the_focused_pane() {
    let mut d = layout_of(&[1, 2]);
    assert_eq!(d.tabs(), vec![t(1), t(2)]);
    assert_eq!(d.focused_tab(), Some(t(2)));
    d.split(t(1), t(3), SplitDir::Right);
    // The new pane is focused: the next tab goes there.
    d.add_tab(t(4), None);
    assert_eq!(panes(&d), vec![vec![t(1), t(2)], vec![t(3), t(4)]]);
    assert_eq!(d.focused_tab(), Some(t(4)));
}

#[test]
fn adding_near_a_tab_puts_it_right_after_in_that_pane() {
    let mut d = layout_of(&[1, 2]);
    d.split(t(2), t(3), SplitDir::Down);
    d.add_tab(t(4), Some(t(1)));
    assert_eq!(panes(&d), vec![vec![t(1), t(4), t(2)], vec![t(3)]]);
    assert_eq!(d.focused_tab(), Some(t(4)));
    // A `near` that is not here falls back to the focused pane.
    d.add_tab(t(5), Some(t(99)));
    assert_eq!(panes(&d), vec![vec![t(1), t(4), t(2), t(5)], vec![t(3)]]);
    // A tab that is already here is not added twice.
    d.add_tab(t(5), None);
    assert_eq!(d.tab_count(), 5);
}

#[test]
fn removing_the_active_tab_activates_its_right_neighbor_then_the_left() {
    let mut d = layout_of(&[1, 2, 3]);
    d.activate(t(2));
    assert!(d.remove_tab(t(2)));
    assert_eq!(d.focused_tab(), Some(t(3)));
    assert!(d.remove_tab(t(3)));
    assert_eq!(d.focused_tab(), Some(t(1)));
    assert!(!d.remove_tab(t(3)));
    assert!(d.remove_tab(t(1)));
    assert!(d.is_empty());
    assert_eq!(d.pane_count(), 0);
    assert_eq!(d.focused_tab(), None);
    // The layout is usable again after becoming empty.
    d.add_tab(t(7), None);
    assert_eq!(d.focused_tab(), Some(t(7)));
}

#[test]
fn removing_another_tab_keeps_the_active_one() {
    let mut d = layout_of(&[1, 2, 3]);
    assert_eq!(d.focused_tab(), Some(t(3)));
    assert!(d.remove_tab(t(1)));
    assert_eq!(d.focused_tab(), Some(t(3)));
    assert_eq!(d.tabs(), vec![t(2), t(3)]);
}

#[test]
fn removing_the_last_tab_of_a_pane_removes_the_pane_and_moves_the_focus() {
    let mut d = layout_of(&[1, 2]);
    d.split(t(2), t(3), SplitDir::Right);
    assert_eq!(d.pane_count(), 2);
    assert_eq!(d.focused_tab(), Some(t(3)));
    assert!(d.remove_tab(t(3)));
    assert_eq!(d.pane_count(), 1);
    assert_eq!(d.focused_tab(), Some(t(2)));

    // An unfocused pane that empties leaves the focus where it was.
    d.split(t(1), t(4), SplitDir::Down);
    d.activate(t(2));
    assert!(d.remove_tab(t(4)));
    assert_eq!(d.focused_tab(), Some(t(2)));
    assert_eq!(panes(&d), vec![vec![t(1), t(2)]]);
}

#[test]
fn activate_focuses_the_pane_of_the_tab() {
    let mut d = layout_of(&[1, 2]);
    d.split(t(1), t(3), SplitDir::Right);
    assert_eq!(d.focused_tab(), Some(t(3)));
    assert!(d.activate(t(1)));
    assert_eq!(d.focused_tab(), Some(t(1)));
    assert!(d.activate(t(3)));
    assert_eq!(d.focused_tab(), Some(t(3)));
    // Activating an inactive tab of the other pane switches both.
    assert!(d.activate(t(2)));
    assert_eq!(d.focused_tab(), Some(t(2)));
    assert!(!d.activate(t(99)));
    assert_eq!(d.focused_tab(), Some(t(2)));
}

#[test]
fn cycle_wraps_inside_the_focused_pane() {
    let mut d = layout_of(&[1, 2, 3]);
    d.split(t(3), t(4), SplitDir::Right);
    // The focused pane has one tab: cycling stays on it.
    assert_eq!(d.cycle(true), Some(t(4)));
    d.activate(t(3));
    assert_eq!(d.cycle(true), Some(t(1)));
    assert_eq!(d.cycle(false), Some(t(2)));
    d.activate(t(1));
    assert_eq!(d.cycle(false), Some(t(3)));
    // Cycling does not change anything by itself.
    assert_eq!(d.focused_tab(), Some(t(1)));
}

#[test]
fn split_in_all_four_directions() {
    for (dir, vertical, new_first) in [
        (SplitDir::Left, false, true),
        (SplitDir::Right, false, false),
        (SplitDir::Up, true, true),
        (SplitDir::Down, true, false),
    ] {
        let mut d = layout_of(&[1, 2]);
        assert!(d.split(t(1), t(3), dir), "{dir:?}");
        assert_eq!(d.pane_count(), 2);
        assert_eq!(d.focused_tab(), Some(t(3)), "{dir:?}");
        let expected = if new_first {
            vec![vec![t(3)], vec![t(1), t(2)]]
        } else {
            vec![vec![t(1), t(2)], vec![t(3)]]
        };
        assert_eq!(panes(&d), expected, "{dir:?}");
        match d.to_layout(key) {
            LayoutNode::Split { vertical: v, .. } => assert_eq!(v, vertical, "{dir:?}"),
            other => panic!("{dir:?}: not a split: {other:?}"),
        }
    }
}

#[test]
fn split_refuses_unknown_and_duplicate_tabs() {
    let mut d = layout_of(&[1]);
    assert!(!d.split(t(9), t(2), SplitDir::Right));
    assert!(!d.split(t(1), t(1), SplitDir::Right));
    assert_eq!(d.pane_count(), 1);
}

#[test]
fn splitting_a_pane_inside_a_split_nests() {
    let mut d = layout_of(&[1]);
    d.split(t(1), t(2), SplitDir::Right);
    d.split(t(2), t(3), SplitDir::Down);
    d.split(t(1), t(4), SplitDir::Down);
    assert_eq!(
        panes(&d),
        vec![vec![t(1)], vec![t(4)], vec![t(2)], vec![t(3)]]
    );
    assert_eq!(d.tabs(), vec![t(1), t(4), t(2), t(3)]);
}

#[test]
fn focus_next_pane_walks_the_panes_in_order_and_wraps() {
    let mut d = layout_of(&[1]);
    assert_eq!(d.focus_next_pane(), Some(t(1)), "one pane: stays");
    d.split(t(1), t(2), SplitDir::Right);
    d.split(t(2), t(3), SplitDir::Down);
    d.activate(t(1));
    assert_eq!(d.focus_next_pane(), Some(t(2)));
    assert_eq!(d.focused_tab(), Some(t(2)));
    assert_eq!(d.focus_next_pane(), Some(t(3)));
    assert_eq!(d.focus_next_pane(), Some(t(1)));
    assert_eq!(DockLayout::new().focus_next_pane(), None);
}

#[test]
fn pane_tabs_lists_the_pane_of_a_tab() {
    let mut d = layout_of(&[1, 2]);
    d.split(t(2), t(3), SplitDir::Right);
    assert_eq!(d.pane_tabs(t(1)), vec![t(1), t(2)]);
    assert_eq!(d.pane_tabs(t(3)), vec![t(3)]);
    assert!(d.pane_tabs(t(9)).is_empty());
}

// --- session format ----------------------------------------------------------------------

fn tab_of(name: &str) -> Option<TabId> {
    name.strip_prefix("TabId(")
        .and_then(|s| s.strip_suffix(')'))
        .and_then(|s| s.parse().ok())
        .map(TabId::for_test)
}

fn round_trip(d: &DockLayout) {
    let first = d.to_layout(key);
    let back = DockLayout::from_layout(&first, tab_of);
    assert_eq!(back.to_layout(key), first);
    assert_eq!(back.tabs(), d.tabs());
}

fn tabs_node(keys: &[&str], active: usize) -> LayoutNode {
    LayoutNode::Tabs {
        tabs: keys.iter().map(|k| (*k).to_owned()).collect(),
        active,
    }
}

#[test]
fn round_trip_of_a_single_pane() {
    let mut d = layout_of(&[1, 2, 3]);
    d.activate(t(2));
    round_trip(&d);
    assert_eq!(
        d.to_layout(key),
        tabs_node(&["TabId(1)", "TabId(2)", "TabId(3)"], 1)
    );
}

#[test]
fn round_trip_of_a_left_right_split() {
    let mut d = layout_of(&[1, 2]);
    d.split(t(2), t(3), SplitDir::Right);
    d.add_tab(t(4), None);
    d.activate(t(3));
    d.activate(t(1));
    round_trip(&d);
    let layout = d.to_layout(key);
    assert_eq!(
        layout,
        LayoutNode::Split {
            vertical: false,
            fraction: 0.5,
            first: Box::new(tabs_node(&["TabId(1)", "TabId(2)"], 0)),
            second: Box::new(tabs_node(&["TabId(3)", "TabId(4)"], 0)),
        }
    );
}

#[test]
fn round_trip_of_three_nested_splits_keeps_directions_fractions_and_active_tabs() {
    let layout = LayoutNode::Split {
        vertical: false,
        fraction: 0.3,
        first: Box::new(tabs_node(&["TabId(1)", "TabId(2)"], 1)),
        second: Box::new(LayoutNode::Split {
            vertical: true,
            fraction: 0.7,
            first: Box::new(LayoutNode::Split {
                vertical: false,
                fraction: 0.25,
                first: Box::new(tabs_node(&["TabId(3)"], 0)),
                second: Box::new(tabs_node(&["TabId(4)", "TabId(5)", "TabId(6)"], 2)),
            }),
            second: Box::new(tabs_node(&["TabId(7)"], 0)),
        }),
    };
    let d = DockLayout::from_layout(&layout, tab_of);
    assert_eq!(d.to_layout(key), layout);
    assert_eq!(d.pane_count(), 4);
    assert_eq!(d.tabs(), (1..=7).map(t).collect::<Vec<_>>());
    round_trip(&d);
}

#[test]
fn unknown_tab_keys_are_skipped_and_empty_panes_fold_away() {
    let layout = LayoutNode::Split {
        vertical: false,
        fraction: 0.4,
        first: Box::new(tabs_node(&["gone", "TabId(1)", "TabId(2)"], 0)),
        second: Box::new(LayoutNode::Split {
            vertical: true,
            fraction: 0.6,
            first: Box::new(tabs_node(&["gone", "also gone"], 1)),
            second: Box::new(tabs_node(&["TabId(3)", "missing"], 1)),
        }),
    };
    let d = DockLayout::from_layout(&layout, tab_of);
    assert_eq!(
        d.to_layout(key),
        LayoutNode::Split {
            vertical: false,
            fraction: 0.4,
            // The unknown active tab gave way to the next known one.
            first: Box::new(tabs_node(&["TabId(1)", "TabId(2)"], 0)),
            // The inner split lost a side and became its other side.
            second: Box::new(tabs_node(&["TabId(3)"], 0)),
        }
    );
    assert_eq!(d.focused_tab(), Some(t(1)));
}

#[test]
fn a_layout_with_only_unknown_keys_is_empty() {
    let layout = LayoutNode::Split {
        vertical: true,
        fraction: 0.5,
        first: Box::new(tabs_node(&["a"], 0)),
        second: Box::new(tabs_node(&["b", "c"], 1)),
    };
    let d = DockLayout::from_layout(&layout, tab_of);
    assert!(d.is_empty());
    assert_eq!(d.to_layout(key), LayoutNode::default());
    assert!(DockLayout::from_layout(&LayoutNode::default(), tab_of).is_empty());
}

#[test]
fn repeated_keys_and_bad_values_from_a_file_are_tamed() {
    let layout = LayoutNode::Split {
        vertical: false,
        fraction: f32::NAN,
        first: Box::new(tabs_node(&["TabId(1)", "TabId(1)"], 9)),
        second: Box::new(LayoutNode::Split {
            vertical: false,
            fraction: 3.0,
            first: Box::new(tabs_node(&["TabId(1)"], 0)),
            second: Box::new(tabs_node(&["TabId(2)"], 0)),
        }),
    };
    let d = DockLayout::from_layout(&layout, tab_of);
    assert_eq!(d.tabs(), vec![t(1), t(2)]);
    assert_eq!(
        d.to_layout(key),
        LayoutNode::Split {
            vertical: false,
            fraction: 0.5,
            first: Box::new(tabs_node(&["TabId(1)"], 0)),
            second: Box::new(tabs_node(&["TabId(2)"], 0)),
        }
    );
}

#[test]
fn translations_replace_every_english_default() {
    let ko = translations(|k| lookup(Lang::Ko, k).unwrap_or("???"));
    let en = Translations::english();
    let texts = |t: &Translations| {
        let m = &t.tab_context_menu;
        let l = &t.leaf;
        let a = &t.accessibility;
        vec![
            m.close_button.clone(),
            m.eject_button.clone(),
            m.hide_tab_bar_button.clone(),
            m.show_tab_bar_button.clone(),
            l.close_button_disabled_tooltip.clone(),
            l.close_all_button.clone(),
            l.close_all_button_menu_hint.clone(),
            l.close_all_button_modifier_hint.clone(),
            l.close_all_button_modifier_menu_hint.clone(),
            l.close_all_button_disabled_tooltip.clone(),
            l.minimize_button.clone(),
            l.minimize_button_menu_hint.clone(),
            l.minimize_button_modifier_hint.clone(),
            l.minimize_button_modifier_menu_hint.clone(),
            a.close_button.clone(),
            a.add_button.clone(),
            a.close_all_button.clone(),
            a.collapse_button.clone(),
            a.expand_button.clone(),
            a.expand_window_button.clone(),
        ]
    };
    for (ours, default) in texts(&ko).iter().zip(texts(&en)) {
        assert_ne!(ours, "???", "missing key");
        assert_ne!(*ours, default);
    }
}

// --- drawing -----------------------------------------------------------------------------

#[derive(Default)]
struct TestHost {
    drawn: Vec<TabId>,
    closed: Vec<TabId>,
    activated: Vec<TabId>,
}

impl DockHost for TestHost {
    fn title(&mut self, tab: TabId) -> WidgetText {
        format!("{tab:?}").into()
    }
    fn tooltip(&mut self, _tab: TabId) -> Option<String> {
        Some("tip".to_owned())
    }
    fn ui(&mut self, ui: &mut Ui, tab: TabId) {
        self.drawn.push(tab);
        ui.label("content");
    }
    fn context_menu(&mut self, ui: &mut Ui, _tab: TabId) {
        ui.label("menu");
    }
    fn is_closeable(&self, _tab: TabId) -> bool {
        true
    }
    fn close_requested(&mut self, tab: TabId) {
        self.closed.push(tab);
    }
    fn activated(&mut self, tab: TabId) {
        self.activated.push(tab);
    }
    fn title_double_clicked(&mut self, _tab: TabId) {}
}

fn frame(ctx: &egui::Context, d: &mut DockLayout, host: &mut TestHost) {
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        )),
        ..Default::default()
    };
    ctx.run_ui(input, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            d.show(ui, Id::unique("test-dock"), host);
        });
    })
    .drop_without_applying_deltas();
}

#[test]
fn drawing_shows_the_active_tab_of_every_pane_and_records_rects() {
    let ctx = egui::Context::default();
    let mut d = layout_of(&[1, 2]);
    let mut host = TestHost::default();
    frame(&ctx, &mut d, &mut host);
    assert_eq!(host.drawn, vec![t(2)]);

    d.split(t(2), t(3), SplitDir::Right);
    host.drawn.clear();
    frame(&ctx, &mut d, &mut host);
    frame(&ctx, &mut d, &mut host);
    let rects = d.pane_rects();
    assert_eq!(rects.len(), 2);
    let (left, right) = (rects[0].0, rects[1].0);
    assert!(left.is_positive() && right.is_positive());
    assert!(left.right() <= right.left() + 1.0, "{left:?} {right:?}");
    assert!(host.drawn.contains(&t(2)) && host.drawn.contains(&t(3)));
    // Nothing was clicked: no close request, no focus change.
    assert!(host.closed.is_empty());
    assert!(host.activated.is_empty());
    assert_eq!(d.tab_count(), 3);
}

#[test]
fn drawing_an_empty_layout_does_not_panic() {
    let ctx = egui::Context::default();
    let mut d = DockLayout::new();
    let mut host = TestHost::default();
    frame(&ctx, &mut d, &mut host);
    assert!(host.drawn.is_empty());
}
