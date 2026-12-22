//! The settings rows under the mouse and the keyboard, without a real window.
use super::{choice_row, key_row, text_row, tick_row, value_row, StyledExt};
use crate::hub;
use gpui::{div, point, px, size, Context, IntoElement, InteractiveElement, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, Styled, TestAppContext, VisualTestContext, Window};
use toolbox_tcc::{enums::ControlShape, interop::hotkeys, testing, Shared, Tcc};

struct Rows;
impl Render for Rows {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_rem_size(px(16.));
        let tcc = hub::shared(cx);
        let t = hub::lock(&tcc);
        let s = &t.settings;
        div().capture_any_mouse_down(|_, window, cx| window.blur(cx)).size_full().col().text_size(px(12.))
            .child(tick_row("tick", s.hide_handles, |on, t| t.edit_settings(|s| s.hide_handles = on)))
            .child(value_row("value", s.cooldown_window_settings.scale, 0. ..=3., |value, t| t.edit_settings(|s| s.cooldown_window_settings.scale = value)))
            .child(choice_row("choice", s.skill_shape, ControlShape::ALL, ControlShape::label, |shape, t| t.edit_settings(|s| s.skill_shape = shape)))
            .child(text_row("text", &s.webhook_url_guild_bam, |text, t| t.edit_settings(|s| s.webhook_url_guild_bam = text)))
            .child(key_row("keys", s.lfg_hotkey, true, None, |key, t| t.edit_settings(|s| s.lfg_hotkey = key)))
            .child(tick_row("off", s.ethical_mode, |on, t| t.edit_settings(|s| s.ethical_mode = on)).enabled(false))
    }
}
/// The middle of a row, counted from 0, `x` from the left.
fn at(row: usize, x: f32) -> Point<Pixels> { point(px(x), px(35. * row as f32 + 17.)) }
/// Rows 400 wide.
fn open(cx: &mut TestAppContext) -> (Shared, &mut VisualTestContext) {
    let tcc = Shared::new(testing::tcc());
    cx.update(|cx| hub::install(hub::Link::new(tcc.clone(), |_| {}), true, cx));
    let (_, cx) = cx.add_window_view(|_, _| Rows);
    cx.update(|window, _| window.activate_window());
    cx.simulate_resize(size(px(400.), px(600.)));
    cx.run_until_parked();
    (tcc, cx)
}
fn click(cx: &mut VisualTestContext, place: Point<Pixels>) { cx.simulate_click(place, Modifiers::none()); redraw(cx); }
/// The rows stand for a window that draws again after every change of the state.
fn redraw(cx: &mut VisualTestContext) { cx.run_until_parked(); cx.update(|window, _| window.refresh()); cx.run_until_parked(); }
fn read<T>(tcc: &Shared, look: impl Fn(&Tcc) -> T) -> T { look(&hub::lock(tcc)) }

#[gpui::test]
fn a_click_anywhere_on_the_row_ticks(cx: &mut TestAppContext) {
    let (tcc, cx) = open(cx);
    click(cx, at(0, 60.));
    assert!(read(&tcc, |t| t.settings.hide_handles));
    click(cx, at(0, 384.));
    assert!(!read(&tcc, |t| t.settings.hide_handles));
    click(cx, at(5, 60.));
    assert!(!read(&tcc, |t| t.settings.ethical_mode), "a row that is off takes no clicks");
}
#[gpui::test]
fn a_value_is_dragged_typed_or_set_to_one(cx: &mut TestAppContext) {
    let (tcc, cx) = open(cx);
    let scale = |tcc: &Shared| read(tcc, |t| t.settings.cooldown_window_settings.scale);
    // The slider is the last 100 before a margin of 7.
    cx.simulate_mouse_down(at(1, 318.), MouseButton::Left, Modifiers::none());
    assert_eq!(scale(&tcc), 0.75);
    cx.simulate_mouse_move(at(1, 343.), Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_move(at(1, 1000.), Some(MouseButton::Left), Modifiers::none());
    assert_eq!(scale(&tcc), 3.);
    cx.simulate_mouse_up(at(1, 1000.), MouseButton::Left, Modifiers::none());
    redraw(cx);
    click(cx, at(1, 280.));
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("1.5");
    assert_eq!(scale(&tcc), 3., "not while typing");
    cx.simulate_keystrokes("enter");
    redraw(cx);
    assert_eq!(scale(&tcc), 1.5);
    click(cx, at(1, 280.));
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("99");
    click(cx, at(1, 60.));
    assert_eq!(scale(&tcc), 3., "a click elsewhere takes it, no more than the most");
    click(cx, at(1, 280.));
    cx.simulate_input("5");
    cx.simulate_keystrokes("escape");
    redraw(cx);
    assert_eq!(scale(&tcc), 3., "Escape leaves it as it was");
    let (position, button, modifiers) = (at(1, 368.), MouseButton::Left, Modifiers::none());
    cx.simulate_event(MouseDownEvent { position, button, modifiers, click_count: 2, first_mouse: false });
    cx.simulate_event(MouseUpEvent { position, button, modifiers, click_count: 2 });
    assert_eq!(scale(&tcc), 1., "a double click means the usual size");
}
#[gpui::test]
fn a_choice_is_picked_from_its_list(cx: &mut TestAppContext) {
    let (tcc, cx) = open(cx);
    let shape = |tcc: &Shared| read(tcc, |t| t.settings.skill_shape);
    // The second entry of the list, which opens below the control.
    let second = point(px(370.), px(147.));
    click(cx, at(2, 60.));
    click(cx, second);
    assert_eq!(shape(&tcc), ControlShape::Square);
    click(cx, second);
    assert_eq!(shape(&tcc), ControlShape::Square, "the list is closed again");
    // Open, close and open once more by the row; then the first entry.
    for _ in 0..3 { click(cx, at(2, 60.)); }
    click(cx, point(px(370.), px(120.)));
    assert_eq!(shape(&tcc), ControlShape::Round);
}
#[gpui::test]
fn text_is_taken_as_it_is_typed(cx: &mut TestAppContext) {
    let (tcc, cx) = open(cx);
    click(cx, at(3, 200.));
    cx.simulate_input("https");
    redraw(cx);
    assert_eq!(read(&tcc, |t| t.settings.webhook_url_guild_bam.clone()), "https");
    cx.simulate_input("://x");
    redraw(cx);
    assert_eq!(read(&tcc, |t| t.settings.webhook_url_guild_bam.clone()), "https://x");
}
#[gpui::test]
fn shortcuts_rest_while_new_keys_are_picked(cx: &mut TestAppContext) {
    let (tcc, cx) = open(cx);
    let active = |tcc: &Shared| read(tcc, |t| hotkeys::active(t).len());
    assert!(active(&tcc) > 0);
    click(cx, at(4, 300.));
    assert_eq!(active(&tcc), 0);
    click(cx, at(4, 60.));
    assert!(active(&tcc) > 0);
    cx.simulate_mouse_down(at(4, 300.), MouseButton::Right, Modifiers::none());
    assert_eq!(read(&tcc, |t| t.settings.lfg_hotkey), toolbox_tcc::HotKey::NONE);
}
