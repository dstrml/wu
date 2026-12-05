use gpui::{ScrollDelta, ScrollWheelEvent};
use std::cell::Cell;
use std::rc::Rc;

use crate::{
    self as gpui, AppContext, Bounds, Context, Element, FollowMode, InteractiveElement,
    IntoElement, ListState, Render, Styled, TestAppContext, Window, canvas, div, list, point, px,
    size,
};

#[gpui::test]
fn test_autoscroll_above_item_top_renders_items_above(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let state = ListState::new(5, crate::ListAlignment::Top, px(10.));
    state.scroll_to(gpui::ListOffset {
        item_ix: 2,
        offset_in_item: px(0.),
    });

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |ix, _, _| {
                if ix == 2 {
                    // Request an autoscroll whose top sits 30px above item 2's
                    // own top, mimicking a scroll-margin overshoot.
                    canvas(
                        |bounds, window, _| {
                            window.request_autoscroll(Bounds::from_corners(
                                point(bounds.left(), bounds.top() - px(30.)),
                                point(bounds.right(), bounds.top() + px(5.)),
                            ));
                        },
                        |_, _, _, _| {},
                    )
                    .h(px(20.))
                    .w_full()
                    .into_any()
                } else {
                    div().h(px(20.)).w_full().into_any()
                }
            })
            .w_full()
            .h_full()
        }
    }

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(60.)), |_, cx| {
        cx.new(|_| TestView(state.clone())).into_any_element()
    });

    // 30px above item 2's top, with 20px items, lands 10px into item 0.
    let scroll_top = state.logical_scroll_top();
    assert!(
        scroll_top.offset_in_item >= px(0.),
        "offset_in_item must never be negative (would leave blank space above), got {:?}",
        scroll_top.offset_in_item,
    );
    assert_eq!(scroll_top.item_ix, 0);
    assert_eq!(scroll_top.offset_in_item, px(10.));
}

#[gpui::test]
fn test_reset_after_paint_before_scroll(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let state = ListState::new(5, crate::ListAlignment::Top, px(10.));

    // Ensure that the list is scrolled to the top
    state.scroll_to(gpui::ListOffset {
        item_ix: 0,
        offset_in_item: px(0.0),
    });

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| {
                div().h(px(10.)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    // Paint
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(20.)), |_, cx| {
        cx.new(|_| TestView(state.clone())).into_any_element()
    });

    // Reset
    state.reset(5);

    // And then receive a scroll event _before_ the next paint
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(1.), px(1.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-500.))),
        ..Default::default()
    });

    // Scroll position should stay at the top of the list
    assert_eq!(state.logical_scroll_top().item_ix, 0);
    assert_eq!(state.logical_scroll_top().offset_in_item, px(0.));
}

#[gpui::test]
fn test_scroll_by_positive_and_negative_distance(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let state = ListState::new(5, crate::ListAlignment::Top, px(10.));

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| {
                div().h(px(20.)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    // Paint
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(100.)), |_, cx| {
        cx.new(|_| TestView(state.clone())).into_any_element()
    });

    // Test positive distance: start at item 1, move down 30px
    state.scroll_by(px(30.));

    // Should move to item 2
    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 1);
    assert_eq!(offset.offset_in_item, px(10.));

    // Test negative distance: start at item 2, move up 30px
    state.scroll_by(px(-30.));

    // Should move back to item 1
    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 0);
    assert_eq!(offset.offset_in_item, px(0.));

    // Test zero distance
    state.scroll_by(px(0.));
    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 0);
    assert_eq!(offset.offset_in_item, px(0.));
}

#[gpui::test]
fn test_child_scroll_handler_can_stop_list_scroll(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let state = ListState::new(5, crate::ListAlignment::Top, px(10.));
    let child_saw_event = Rc::new(Cell::new(false));

    struct TestView {
        state: ListState,
        child_saw_event: Rc<Cell<bool>>,
    }
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let child_saw_event = self.child_saw_event.clone();
            list(self.state.clone(), move |_, _, _| {
                let child_saw_event = child_saw_event.clone();
                div()
                    .h(px(20.))
                    .w_full()
                    .on_scroll_wheel(move |_, _, cx| {
                        child_saw_event.set(true);
                        cx.stop_propagation();
                    })
                    .into_any()
            })
            .w_full()
            .h_full()
        }
    }

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(100.)), |_, cx| {
        cx.new(|_| TestView {
            state: state.clone(),
            child_saw_event: child_saw_event.clone(),
        })
        .into_any_element()
    });

    cx.simulate_event(ScrollWheelEvent {
        position: point(px(50.), px(10.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-30.))),
        ..Default::default()
    });

    assert!(
        child_saw_event.get(),
        "the child's scroll-wheel handler should run"
    );
    // The child stopped propagation, so the list must not have scrolled.
    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 0);
    assert_eq!(offset.offset_in_item, px(0.));
}

#[gpui::test]
fn test_scroll_by_from_negative_item_offset(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let state = ListState::new(5, crate::ListAlignment::Top, px(10.)).measure_all();
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(100.)), |_, cx| {
        cx.new(|_| TestListView(state.clone())).into_any_element()
    });

    for (distance, item_ix, offset) in [
        (1., 1, 11.),
        (9., 1, 19.),
        (10., 2, 0.),
        (11., 2, 1.),
        (-1., 1, 9.),
    ] {
        state.scroll_to(gpui::ListOffset {
            item_ix: 2,
            offset_in_item: px(-10.),
        });
        state.scroll_by(px(distance));
        let actual = state.logical_scroll_top();
        assert_eq!(actual.item_ix, item_ix);
        assert_eq!(actual.offset_in_item, px(offset));
    }
}

struct TestListView(ListState);
impl Render for TestListView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        list(self.0.clone(), |_, _, _| {
            div().h(px(20.)).w_full().into_any()
        })
        .w_full()
        .h_full()
    }
}

#[gpui::test]
fn test_item_viewport_queries_return_none_before_layout(_cx: &mut TestAppContext) {
    let state = ListState::new(5, crate::ListAlignment::Top, px(10.)).measure_all();

    assert_eq!(state.item_is_above_viewport(0), None);
    assert_eq!(state.item_is_below_viewport(0), None);
}

#[gpui::test]
fn test_item_viewport_queries_before_logical_scroll_top(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let state = ListState::new(5, crate::ListAlignment::Top, px(10.)).measure_all();

    state.scroll_to(gpui::ListOffset {
        item_ix: 2,
        offset_in_item: px(0.),
    });
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(20.)), |_, cx| {
        cx.new(|_| TestListView(state.clone())).into_any_element()
    });

    assert_eq!(state.item_is_above_viewport(1), Some(true));
    assert_eq!(state.item_is_below_viewport(1), Some(false));
}

#[gpui::test]
fn test_item_viewport_queries_measured_item_inside_viewport(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let state = ListState::new(5, crate::ListAlignment::Top, px(10.)).measure_all();

    state.scroll_to(gpui::ListOffset {
        item_ix: 2,
        offset_in_item: px(0.),
    });
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(20.)), |_, cx| {
        cx.new(|_| TestListView(state.clone())).into_any_element()
    });

    assert_eq!(state.item_is_above_viewport(2), Some(false));
    assert_eq!(state.item_is_below_viewport(2), Some(false));
}

#[gpui::test]
fn test_item_viewport_queries_measured_item_above_viewport(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let state = ListState::new(5, crate::ListAlignment::Top, px(10.)).measure_all();

    state.scroll_to(gpui::ListOffset {
        item_ix: 2,
        offset_in_item: px(20.),
    });
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(20.)), |_, cx| {
        cx.new(|_| TestListView(state.clone())).into_any_element()
    });

    assert_eq!(state.item_is_above_viewport(2), Some(true));
    assert_eq!(state.item_is_below_viewport(2), Some(false));
}

#[gpui::test]
fn test_item_viewport_queries_measured_item_below_viewport(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let state = ListState::new(5, crate::ListAlignment::Top, px(10.)).measure_all();

    state.scroll_to(gpui::ListOffset {
        item_ix: 2,
        offset_in_item: px(0.),
    });
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(20.)), |_, cx| {
        cx.new(|_| TestListView(state.clone())).into_any_element()
    });

    assert_eq!(state.item_is_above_viewport(3), Some(false));
    assert_eq!(state.item_is_below_viewport(3), Some(true));
}

#[gpui::test]
fn test_item_viewport_queries_remain_stable_with_zero_height_viewport(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let state = ListState::new(5, crate::ListAlignment::Top, px(10.)).measure_all();

    state.scroll_to(gpui::ListOffset {
        item_ix: 2,
        offset_in_item: px(0.),
    });
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(20.)), |_, cx| {
        cx.new(|_| TestListView(state.clone())).into_any_element()
    });

    assert_eq!(state.item_is_above_viewport(3), Some(false));
    assert_eq!(state.item_is_below_viewport(3), Some(true));

    // Squeeze the list to zero height, e.g. because a sibling element
    // (sized based on the queries above) consumed all the space. The
    // answers must remain definitive rather than becoming `None`,
    // otherwise the sibling's size can oscillate between frames.
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(0.)), |_, cx| {
        cx.new(|_| TestListView(state.clone())).into_any_element()
    });

    assert_eq!(state.item_is_above_viewport(1), Some(true));
    assert_eq!(state.item_is_below_viewport(1), Some(false));
    assert_eq!(state.item_is_above_viewport(3), Some(false));
    assert_eq!(state.item_is_below_viewport(3), Some(true));
}

#[gpui::test]
fn test_item_viewport_queries_after_scroll_to_end_before_layout(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let state = ListState::new(5, crate::ListAlignment::Top, px(10.)).measure_all();

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(20.)), |_, cx| {
        cx.new(|_| TestListView(state.clone())).into_any_element()
    });

    state.scroll_to_end();

    assert_eq!(state.logical_scroll_top().item_ix, state.item_count());
    assert_eq!(state.item_is_above_viewport(0), Some(true));
    assert_eq!(state.item_is_below_viewport(0), Some(false));
}

#[gpui::test]
fn test_measure_all_after_width_change(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let state = ListState::new(10, crate::ListAlignment::Top, px(0.)).measure_all();

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| {
                div().h(px(50.)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let view = cx.update(|_, cx| cx.new(|_| TestView(state.clone())));

    // First draw at width 100: all 10 items measured (total 500px).
    // Viewport is 200px, so max scroll offset should be 300px.
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });
    assert_eq!(state.max_offset_for_scrollbar().y, px(300.));

    // Second draw at a different width: items get invalidated.
    // Without the fix, max_offset would drop because unmeasured items
    // contribute 0 height.
    cx.draw(point(px(0.), px(0.)), size(px(200.), px(200.)), |_, _| {
        view.into_any_element()
    });
    assert_eq!(state.max_offset_for_scrollbar().y, px(300.));
}

#[gpui::test]
fn test_remeasure(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    // Create a list with 10 items, each 100px tall. We'll keep a reference
    // to the item height so we can later change the height and assert how
    // `ListState` handles it.
    let item_height = Rc::new(Cell::new(100usize));
    let state = ListState::new(10, crate::ListAlignment::Top, px(10.));

    struct TestView {
        state: ListState,
        item_height: Rc<Cell<usize>>,
    }

    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let height = self.item_height.get();
            list(self.state.clone(), move |_, _, _| {
                div().h(px(height as f32)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let state_clone = state.clone();
    let item_height_clone = item_height.clone();
    let view = cx.update(|_, cx| {
        cx.new(|_| TestView {
            state: state_clone,
            item_height: item_height_clone,
        })
    });

    // Simulate scrolling 40px inside the element with index 2. Since the
    // original item height is 100px, this equates to 40% inside the item.
    state.scroll_to(gpui::ListOffset {
        item_ix: 2,
        offset_in_item: px(40.),
    });

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });

    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 2);
    assert_eq!(offset.offset_in_item, px(40.));

    // Update the `item_height` to be 50px instead of 100px so we can assert
    // that the scroll position is proportionally preserved, that is,
    // instead of 40px from the top of item 2, it should be 20px, since the
    // item's height has been halved.
    item_height.set(50);
    state.remeasure();

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.into_any_element()
    });

    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 2);
    assert_eq!(offset.offset_in_item, px(20.));
}

#[gpui::test]
fn test_remeasure_item_preserves_scroll_offset(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let item_height = Rc::new(Cell::new(100usize));
    let state = ListState::new(20, crate::ListAlignment::Top, px(10.));

    struct TestView {
        state: ListState,
        item_height: Rc<Cell<usize>>,
    }

    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let height = self.item_height.get();
            list(self.state.clone(), move |index, _, _| {
                let height = if index == 5 { height } else { 100 };
                div().h(px(height as f32)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let state_clone = state.clone();
    let item_height_clone = item_height.clone();
    let view = cx.update(|_, cx| {
        cx.new(|_| TestView {
            state: state_clone,
            item_height: item_height_clone,
        })
    });

    state.scroll_to(gpui::ListOffset {
        item_ix: 5,
        offset_in_item: px(40.),
    });

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });

    item_height.set(200);
    state.remeasure_items(5..6);

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.into_any_element()
    });

    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 5);
    assert_eq!(offset.offset_in_item, px(40.));
}

#[gpui::test]
fn test_remeasure_then_scroll_does_not_revert_scroll_position(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let state = ListState::new(20, crate::ListAlignment::Top, px(10.));

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| {
                div().h(px(100.)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let view = {
        let state = state.clone();
        cx.update(|_, cx| cx.new(|_| TestView(state)))
    };

    state.scroll_to(gpui::ListOffset {
        item_ix: 5,
        offset_in_item: px(40.),
    });

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });

    state.remeasure_items(5..6);

    cx.simulate_event(ScrollWheelEvent {
        position: point(px(50.), px(100.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-30.))),
        ..Default::default()
    });

    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 5);
    assert_eq!(offset.offset_in_item, px(70.));

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.into_any_element()
    });

    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 5);
    assert_eq!(
        offset.offset_in_item,
        px(70.),
        "scrolling after a remeasure should not be reverted by the stale pending scroll"
    );
}

#[gpui::test]
fn test_scroll_after_remeasure_clamps_to_shrunk_item_height(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let item_height = Rc::new(Cell::new(100usize));
    let state = ListState::new(20, crate::ListAlignment::Top, px(10.));

    struct TestView {
        state: ListState,
        item_height: Rc<Cell<usize>>,
    }

    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let height = self.item_height.get();
            list(self.state.clone(), move |index, _, _| {
                let height = if index == 5 { height } else { 100 };
                div().h(px(height as f32)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let view = {
        let state = state.clone();
        let item_height = item_height.clone();
        cx.update(|_, cx| cx.new(|_| TestView { state, item_height }))
    };

    state.scroll_to(gpui::ListOffset {
        item_ix: 5,
        offset_in_item: px(40.),
    });

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });

    // Item 5 shrinks from 100px to 50px and is remeasured...
    item_height.set(50);
    state.remeasure_items(5..6);

    // ...and then the user scrolls down by 30px before the next frame,
    // landing at offset 70.
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(50.), px(100.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-30.))),
        ..Default::default()
    });

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.into_any_element()
    });

    // The rebased pending scroll clamps the user's offset to the item's
    // new height instead of leaving it pointing past the end of the item.
    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 5);
    assert_eq!(offset.offset_in_item, px(50.));
}

#[gpui::test]
fn test_follow_tail_stays_at_bottom_as_items_grow(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    // 10 items, each 50px tall → 500px total content, 200px viewport.
    // With follow-tail on, the list should always show the bottom.
    let item_height = Rc::new(Cell::new(50usize));
    let state = ListState::new(10, crate::ListAlignment::Top, px(0.));

    struct TestView {
        state: ListState,
        item_height: Rc<Cell<usize>>,
    }
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let height = self.item_height.get();
            list(self.state.clone(), move |_, _, _| {
                div().h(px(height as f32)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let state_clone = state.clone();
    let item_height_clone = item_height.clone();
    let view = cx.update(|_, cx| {
        cx.new(|_| TestView {
            state: state_clone,
            item_height: item_height_clone,
        })
    });

    state.set_follow_mode(FollowMode::Tail);

    // First paint — items are 50px, total 500px, viewport 200px.
    // Follow-tail should anchor to the end.
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });

    // The scroll should be at the bottom: the last visible items fill the
    // 200px viewport from the end of 500px of content (offset 300px).
    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 6);
    assert_eq!(offset.offset_in_item, px(0.));
    assert!(state.is_following_tail());

    // Simulate items growing (e.g. streaming content makes each item taller).
    // 10 items × 80px = 800px total.
    item_height.set(80);
    state.remeasure();

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.into_any_element()
    });

    // After growth, follow-tail should have re-anchored to the new end.
    // 800px total − 200px viewport = 600px offset → item 7 at offset 40px,
    // but follow-tail anchors to item_count (10), and layout walks back to
    // fill 200px, landing at item 7 (7 × 80 = 560, 800 − 560 = 240 > 200,
    // so item 8: 8 × 80 = 640, 800 − 640 = 160 < 200 → keeps walking →
    // item 7: offset = 800 − 200 = 600, item_ix = 600/80 = 7, remainder 40).
    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 7);
    assert_eq!(offset.offset_in_item, px(40.));
    assert!(state.is_following_tail());
}

#[gpui::test]
fn test_pause_following_tail_reengages_when_still_at_bottom(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    // 10 items × 50px = 500px total, 200px viewport.
    let state = ListState::new(10, crate::ListAlignment::Top, px(0.));

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| {
                div().h(px(50.)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let view = cx.update(|_, cx| cx.new(|_| TestView(state.clone())));
    state.set_follow_mode(FollowMode::Tail);

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });
    assert!(state.is_following_tail());

    // Pausing while the view is still at the bottom (e.g. a no-op zoom)
    // must not strand follow-tail: the next layout has to re-engage so the
    // invariant "at the bottom + new content => visible" is preserved.
    state.pause_following_tail();
    assert!(!state.is_following_tail());

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.into_any_element()
    });
    assert!(
        state.is_following_tail(),
        "pausing while at the bottom must re-engage follow-tail on the next layout"
    );
}

#[gpui::test]
fn test_pause_following_tail_freezes_off_bottom(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    // 10 items, 200px viewport. Item height is adjustable to simulate a
    // diagram block growing/shrinking on zoom.
    let item_height = Rc::new(Cell::new(50usize));
    let state = ListState::new(10, crate::ListAlignment::Top, px(0.));

    struct TestView {
        state: ListState,
        item_height: Rc<Cell<usize>>,
    }
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let height = self.item_height.get();
            list(self.state.clone(), move |_, _, _| {
                div().h(px(height as f32)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let view = cx.update(|_, cx| {
        cx.new(|_| TestView {
            state: state.clone(),
            item_height: item_height.clone(),
        })
    });
    state.set_follow_mode(FollowMode::Tail);

    // At the bottom: 500px content, 200px viewport → top at item 6.
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });
    assert_eq!(state.logical_scroll_top().item_ix, 6);
    assert!(state.is_following_tail());

    // Pause, then grow items (a zoom-in that pushes content below the fold).
    // The frozen top must stay put rather than snapping to the new end, and
    // following stays paused since we're no longer at the bottom.
    state.pause_following_tail();
    item_height.set(80);
    state.remeasure();
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });
    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 6);
    assert_eq!(offset.offset_in_item, px(0.));
    assert!(
        !state.is_following_tail(),
        "a paused list must not re-engage while the frozen top is off the bottom"
    );

    // Shrink back (zoom-out) so the frozen top once again reaches the
    // bottom: follow-tail must re-engage on its own.
    item_height.set(50);
    state.remeasure();
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.into_any_element()
    });
    assert!(
        state.is_following_tail(),
        "returning to the bottom must restore follow-tail"
    );
}

#[gpui::test]
fn test_follow_tail_disengages_on_user_scroll(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    // 10 items × 50px = 500px total, 200px viewport.
    let state = ListState::new(10, crate::ListAlignment::Top, px(0.));

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| {
                div().h(px(50.)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    state.set_follow_mode(FollowMode::Tail);

    // Paint with follow-tail — scroll anchored to the bottom.
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, cx| {
        cx.new(|_| TestView(state.clone())).into_any_element()
    });
    assert!(state.is_following_tail());

    // Simulate the user scrolling up.
    // This should disengage follow-tail.
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(50.), px(100.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(100.))),
        ..Default::default()
    });

    assert!(
        !state.is_following_tail(),
        "follow-tail should disengage when the user scrolls toward the start"
    );
}

#[gpui::test]
fn test_follow_tail_disengages_on_scrollbar_reposition(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    // 10 items × 50px = 500px total, 200px viewport.
    let state = ListState::new(10, crate::ListAlignment::Top, px(0.)).measure_all();

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| {
                div().h(px(50.)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let view = cx.update(|_, cx| cx.new(|_| TestView(state.clone())));

    state.set_follow_mode(FollowMode::Tail);

    // Paint with follow-tail — scroll anchored to the bottom.
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });
    assert!(state.is_following_tail());

    // Simulate the scrollbar moving the viewport to the middle.
    state.set_offset_from_scrollbar(point(px(0.), px(-150.)));

    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 3);
    assert_eq!(offset.offset_in_item, px(0.));
    assert!(
        !state.is_following_tail(),
        "follow-tail should disengage when the scrollbar manually repositions the list"
    );

    // A subsequent draw should preserve the user's manual position instead
    // of snapping back to the end.
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.into_any_element()
    });

    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 3);
    assert_eq!(offset.offset_in_item, px(0.));
}

#[gpui::test]
fn test_scrollbar_drag_with_growing_content(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    let last_item_height = Rc::new(Cell::new(50usize));
    let state = ListState::new(10, crate::ListAlignment::Top, px(0.)).measure_all();

    struct TestView {
        state: ListState,
        last_item_height: Rc<Cell<usize>>,
    }
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let last_item_height = self.last_item_height.clone();
            list(self.state.clone(), move |index, _, _| {
                let height = if index == 9 {
                    last_item_height.get()
                } else {
                    50
                };
                div().h(px(height as f32)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let view = cx.update(|_, cx| {
        cx.new(|_| TestView {
            state: state.clone(),
            last_item_height: last_item_height.clone(),
        })
    });

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });

    state.scrollbar_drag_started();

    state.set_offset_from_scrollbar(point(px(0.), px(-150.)));
    let scrollbar_offset_before_growth = state.scroll_px_offset_for_scrollbar();

    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 3);
    assert_eq!(offset.offset_in_item, px(0.));

    last_item_height.set(550);
    state.remeasure_items(9..10);
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });

    assert_eq!(state.max_offset_for_scrollbar().y, px(300.));
    assert_eq!(
        state.scroll_px_offset_for_scrollbar(),
        scrollbar_offset_before_growth
    );

    state.set_offset_from_scrollbar(point(px(0.), px(-150.)));
    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 3);
    assert_eq!(offset.offset_in_item, px(0.));
}

#[gpui::test]
fn test_set_follow_tail_snaps_to_bottom(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    // 10 items × 50px = 500px total, 200px viewport.
    let state = ListState::new(10, crate::ListAlignment::Top, px(0.));

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| {
                div().h(px(50.)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let view = cx.update(|_, cx| cx.new(|_| TestView(state.clone())));

    // Scroll to the middle of the list (item 3).
    state.scroll_to(gpui::ListOffset {
        item_ix: 3,
        offset_in_item: px(0.),
    });

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });

    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 3);
    assert_eq!(offset.offset_in_item, px(0.));
    assert!(!state.is_following_tail());

    // Enable follow-tail — this should immediately snap the scroll anchor
    // to the end, like the user just sent a prompt.
    state.set_follow_mode(FollowMode::Tail);

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.into_any_element()
    });

    // After paint, scroll should be at the bottom.
    // 500px total − 200px viewport = 300px offset → item 6, offset 0.
    let offset = state.logical_scroll_top();
    assert_eq!(offset.item_ix, 6);
    assert_eq!(offset.offset_in_item, px(0.));
    assert!(state.is_following_tail());
}

#[gpui::test]
fn test_bottom_aligned_scrollbar_offset_at_end(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    const ITEMS: usize = 10;
    const ITEM_SIZE: f32 = 50.0;

    let state = ListState::new(
        ITEMS,
        crate::ListAlignment::Bottom,
        px(ITEMS as f32 * ITEM_SIZE),
    );

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| {
                div().h(px(ITEM_SIZE)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(100.)), |_, cx| {
        cx.new(|_| TestView(state.clone())).into_any_element()
    });

    // Bottom-aligned lists start pinned to the end: logical_scroll_top returns
    // item_ix == item_count, meaning no explicit scroll position has been set.
    assert_eq!(state.logical_scroll_top().item_ix, ITEMS);

    let max_offset = state.max_offset_for_scrollbar();
    let scroll_offset = state.scroll_px_offset_for_scrollbar();

    assert_eq!(
        -scroll_offset.y, max_offset.y,
        "scrollbar offset ({}) should equal max offset ({}) when list is pinned to bottom",
        -scroll_offset.y, max_offset.y,
    );
}

/// When the user scrolls away from the bottom during follow_tail,
/// follow_tail suspends. If they scroll back to the bottom, the
/// next paint should re-engage follow_tail using fresh measurements.
#[gpui::test]
fn test_follow_tail_reengages_when_scrolled_back_to_bottom(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    // 10 items × 50px = 500px total, 200px viewport.
    let state = ListState::new(10, crate::ListAlignment::Top, px(0.));

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| {
                div().h(px(50.)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let view = cx.update(|_, cx| cx.new(|_| TestView(state.clone())));

    state.set_follow_mode(FollowMode::Tail);

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });
    assert!(state.is_following_tail());

    // Scroll up — follow_tail should suspend (not fully disengage).
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(50.), px(100.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(50.))),
        ..Default::default()
    });
    assert!(!state.is_following_tail());

    // Scroll back down to the bottom.
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(50.), px(100.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-10000.))),
        ..Default::default()
    });

    // After a paint, follow_tail should re-engage because the
    // layout confirmed we're at the true bottom.
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });
    assert!(
        state.is_following_tail(),
        "follow_tail should re-engage after scrolling back to the bottom"
    );
}

/// When an item is spliced to unmeasured (0px) while follow_tail
/// is suspended, the re-engagement check should still work correctly
#[gpui::test]
fn test_follow_tail_reengagement_not_fooled_by_unmeasured_items(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    // 20 items × 50px = 1000px total, 200px viewport, 1000px
    // overdraw so all items get measured during the follow_tail
    // paint (matching realistic production settings).
    let state = ListState::new(20, crate::ListAlignment::Top, px(1000.));

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| {
                div().h(px(50.)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let view = cx.update(|_, cx| cx.new(|_| TestView(state.clone())));

    state.set_follow_mode(FollowMode::Tail);

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });
    assert!(state.is_following_tail());

    // Scroll up a meaningful amount — suspends follow_tail.
    // 20 items × 50px = 1000px. viewport 200px. scroll_max = 800px.
    // Scrolling up 200px puts us at 600px, clearly not at bottom.
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(50.), px(100.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(200.))),
        ..Default::default()
    });
    assert!(!state.is_following_tail());

    // Invalidate the last item (simulates EntryUpdated calling
    // remeasure_items). This makes items.summary().height
    // temporarily wrong (0px for the invalidated item).
    state.remeasure_items(19..20);

    // Paint — layout re-measures the invalidated item with its true
    // height. The re-engagement check uses these fresh measurements.
    // Since we scrolled 200px up from the 800px max, we're at
    // ~600px — NOT at the bottom, so follow_tail should NOT
    // re-engage.
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });
    assert!(
        !state.is_following_tail(),
        "follow_tail should not falsely re-engage due to an unmeasured item \
             reducing items.summary().height"
    );
}

#[gpui::test]
fn test_follow_tail_reengages_after_scrollbar_disengagement(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();

    // 10 items × 50px = 500px total, 200px viewport, scroll_max = 300px.
    let state = ListState::new(10, crate::ListAlignment::Top, px(0.)).measure_all();

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| {
                div().h(px(50.)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let view = cx.update(|_, cx| cx.new(|_| TestView(state.clone())));

    state.set_follow_mode(FollowMode::Tail);
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });
    assert!(state.is_following_tail());

    // Drag the scrollbar up to the middle — follow_tail should suspend.
    state.set_offset_from_scrollbar(point(px(0.), px(-150.)));
    assert!(!state.is_following_tail());

    // Drag the scrollbar back to the bottom — follow_tail should re-engage
    // on the next paint.
    state.set_offset_from_scrollbar(point(px(0.), px(-300.)));
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.into_any_element()
    });
    assert!(
        state.is_following_tail(),
        "follow_tail should re-engage after scrolling back to the bottom via the scrollbar"
    );
}

#[gpui::test]
fn test_follow_tail_reengages_after_scrollbar_drag_to_bottom_while_growing(
    cx: &mut TestAppContext,
) {
    let cx = cx.add_empty_window();

    let state = ListState::new(10, crate::ListAlignment::Top, px(0.)).measure_all();

    struct TestView(ListState);
    impl Render for TestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| {
                div().h(px(50.)).w_full().into_any()
            })
            .w_full()
            .h_full()
        }
    }

    let view = cx.update(|_, cx| cx.new(|_| TestView(state.clone())));

    state.set_follow_mode(FollowMode::Tail);
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });
    assert!(state.is_following_tail());

    state.scrollbar_drag_started();

    state.splice(10..10, 10);
    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.clone().into_any_element()
    });

    state.set_offset_from_scrollbar(point(px(0.), px(-300.)));
    state.scrollbar_drag_ended();

    cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), |_, _| {
        view.into_any_element()
    });

    assert!(
        state.is_following_tail(),
        "follow_tail should re-engage when the user drags the scrollbar to \
             the bottom of its track, even when content has grown during the drag \
             (so frozen_bottom < live_bottom)"
    );
}
