//! Dragging tabs (Dragablz): along the others to reorder them, away from them into a window of their own, and onto another window's tabs.
use super::View;
use crate::{frame::Frame, hub::{self, Command, Hub}, native::{self, Handle, Rect}};
use gpui::{prelude::*, *};
use std::{cell::RefCell, collections::BTreeMap, time::Duration};
use toolbox_tcc::{chat::{tabs, windows}, WindowId};

/// Where a window drew its tabs, inside the window.
#[derive(Clone, Debug, Default)]
struct Strip { row: Bounds<Pixels>, tabs: Vec<Bounds<Pixels>>, scale: f32 }
thread_local! { static STRIPS: RefCell<BTreeMap<usize, Strip>> = const { RefCell::new(BTreeMap::new()) }; }

/// Remembers where the row of tabs is (`tab` = `None`) or one of them. Put it into the row or the tab.
pub fn remember(index: usize, tab: Option<usize>) -> impl IntoElement {
    canvas(move |bounds, window, _| STRIPS.with_borrow_mut(|strips| {
        let strip = strips.entry(index).or_default();
        strip.scale = window.scale_factor();
        match tab {
            None => strip.row = bounds,
            Some(tab) => { if tab == 0 { strip.tabs.clear(); } strip.tabs.push(bounds); }
        }
    }), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
}
/// Where the open tab begins and ends in its window, for the line beside it (`SetTopBorder`).
pub fn tab_place(index: usize, tab: usize) -> Option<Bounds<Pixels>> { STRIPS.with_borrow(|strips| strips.get(&index)?.tabs.get(tab).copied()) }

/// A window's tabs as they are on the screen now, in its pixels.
struct Seen { window: Rect, row: Rect, tabs: Vec<Rect>, scale: f32 }
fn native_of(index: usize, cx: &App) -> Option<Handle> { cx.global::<Hub>().windows.get(&WindowId::Chat(index)).map(|entry| entry.native) }
fn seen(index: usize, cx: &App) -> Option<Seen> {
    let native = native_of(index, cx).filter(|native| native.is_visible())?;
    let window = native.rect()?;
    let strip = STRIPS.with_borrow(|strips| strips.get(&index).cloned())?;
    let place = |bounds: &Bounds<Pixels>| {
        let whole = |pixels: Pixels| (f32::from(pixels) * strip.scale).round() as i32;
        Rect { x: window.x + whole(bounds.left()), y: window.y + whole(bounds.top()), w: whole(bounds.size.width), h: whole(bounds.size.height) }
    };
    Some(Seen { window, row: place(&strip.row), tabs: strip.tabs.iter().map(place).collect(), scale: strip.scale })
}

/// How far the mouse has to move before a press becomes a drag, and how far from the tabs one comes loose.
const START: i32 = 5;
const LOOSE: f32 = 20.;
#[derive(Clone, Copy, Debug, PartialEq)]
enum State { Pressed, /** Among the tabs of its window. */ Among { grab: i32 }, /** The window is at the mouse, held at this point. */ Flying { grab: (i32, i32) } }
struct Drag { window: usize, tab: usize, from: (i32, i32), again: bool, state: State, target: Option<usize>, view: WeakEntity<Frame<View>> }

/// A tab was pressed. It opens, and follows the mouse until the button is let go.
pub fn start(index: usize, tab: usize, view: WeakEntity<Frame<View>>, cx: &mut App) {
    let again = hub::with(cx, |t| { let again = tabs::current(t, index) == tab; windows::select_tab(t, index, tab); again });
    if hub::is_fixture(cx) { return; }
    let mut drag = Drag { window: index, tab, from: native::cursor(), again, state: State::Pressed, target: None, view };
    cx.spawn(async move |cx| {
        while native::left_button_down() {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            cx.update(|cx| drag.follow(cx));
        }
        cx.update(|cx| drag.finish(cx));
    }).detach();
}
/// The place among the others for a tab whose middle is at `middle`; `widths` are those of all tabs in their order now.
fn place_for(tab: usize, middle: i32, widths: &[i32]) -> usize {
    let mut left = 0;
    let mut place = 0;
    for (at, width) in widths.iter().enumerate() {
        if at != tab && left + width / 2 < middle { place += 1; }
        left += width;
    }
    place
}
impl Drag {
    fn follow(&mut self, cx: &mut App) {
        let (x, y) = native::cursor();
        match self.state {
            State::Pressed => {
                if (x - self.from.0).abs() < START && (y - self.from.1).abs() < START { return; }
                let Some(seen) = seen(self.window, cx) else { return };
                let Some(tab) = seen.tabs.get(self.tab) else { return };
                self.state = if seen.tabs.len() == 1 { State::Flying { grab: (self.from.0 - seen.window.x, self.from.1 - seen.window.y) } } else { State::Among { grab: self.from.0 - tab.x } };
                let window = self.window;
                hub::with(cx, |t| { tabs::set_dragging(t, true); tabs::set_popup(t, window, None); });
            }
            State::Among { grab } => {
                let Some(seen) = seen(self.window, cx) else { return };
                let (row, loose) = (seen.row, (LOOSE * seen.scale) as i32);
                let near = Rect { x: row.x - loose, y: row.y - loose, w: row.w + 2 * loose, h: row.h + 2 * loose };
                // A new window has no LFG bar above its tabs.
                if !near.contains(x, y) { return self.tear_off((x, y), (grab + row.x - seen.window.x, (3. * seen.scale) as i32 + row.h / 2), cx); }
                // With the gap behind each.
                let widths: Vec<i32> = seen.tabs.iter().map(|tab| tab.w + (2. * seen.scale) as i32).collect();
                let Some(width) = widths.get(self.tab) else { return };
                let left = x - grab - row.x;
                let to = place_for(self.tab, left + width / 2, &widths);
                let mut order = widths.clone();
                let moved = order.remove(self.tab);
                order.insert(to.min(order.len()), moved);
                let slot: i32 = order[..to].iter().sum();
                let (window, from) = (self.window, std::mem::replace(&mut self.tab, to));
                if from != to { hub::with(cx, |t| tabs::reorder(t, window, from, to)); }
                self.show(Some((to, (left - slot) as f32 / seen.scale)), cx);
            }
            State::Flying { grab } => {
                // A new window is still being made; it appears at its place.
                if let Some((native, rect)) = native_of(self.window, cx).filter(|native| native.is_visible()).and_then(|native| Some((native, native.rect()?))) {
                    let to = Rect { x: x - grab.0, y: y - grab.1, ..rect };
                    if to != rect { native.place(to, cx); }
                }
                let count = hub::with(cx, |t| t.chat.windows.len());
                let target = (0..count).filter(|index| *index != self.window).find(|index| seen(*index, cx).is_some_and(|seen| seen.row.contains(x, y)));
                if std::mem::replace(&mut self.target, target) != target { hub::with(cx, |t| tabs::set_drop_target(t, target)); }
            }
        }
    }
    fn tear_off(&mut self, (x, y): (i32, i32), grab: (i32, i32), cx: &mut App) {
        self.show(None, cx);
        let (screen, window, tab) = (hub::screen(cx), self.window, self.tab);
        let place = ((x - grab.0 - screen.x) as f64 / screen.w as f64, (y - grab.1 - screen.y) as f64 / screen.h as f64);
        let Some(new) = hub::with(cx, |t| tabs::tear_off(t, window, tab, place.0, place.1)) else { return };
        (self.window, self.tab, self.state) = (new, 0, State::Flying { grab });
    }
    /// Draw a tab at the mouse instead of at its place.
    fn show(&self, dragged: Option<(usize, f32)>, cx: &mut App) {
        let _ = self.view.update(cx, |frame, cx| if std::mem::replace(&mut frame.widget.dragged, dragged) != dragged { cx.notify(); });
    }
    fn finish(&mut self, cx: &mut App) {
        self.show(None, cx);
        let (window, target, again) = (self.window, self.target, self.again);
        match self.state {
            // Clicking the open tab goes to its newest messages.
            State::Pressed => return if again { hub::with(cx, tabs::jump) },
            State::Among { .. } => {}
            State::Flying { grab } => {
                let ((x, y), screen) = (native::cursor(), hub::screen(cx));
                match target.and_then(|target| Some((target, seen(target, cx)?))) {
                    Some((target, seen)) => {
                        let at = seen.tabs.iter().filter(|tab| tab.x + tab.w / 2 < x).count();
                        hub::with(cx, |t| tabs::merge(t, window, target, at));
                    }
                    None => {
                        hub::with(cx, |t| t.edit_window(WindowId::Chat(window), |base, class| {
                            let place = &mut base.place_mut(class).position;
                            (place.x, place.y) = ((x - grab.0 - screen.x) as f64 / screen.w as f64, (y - grab.1 - screen.y) as f64 / screen.h as f64);
                        }));
                        let command = cx.global::<Hub>().windows.get(&WindowId::Chat(window)).map(|entry| entry.command.clone());
                        if let Some(command) = command { command(Command::Reload, cx); }
                    }
                }
            }
        }
        hub::with(cx, |t| { tabs::set_drop_target(t, None); tabs::set_dragging(t, false); });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_dragged_tab_passes_the_middle_of_its_neighbours() {
        let widths = [40, 100, 60];
        let place = |tab, middle| super::place_for(tab, middle, &widths);
        assert_eq!([place(0, 20), place(0, 89), place(0, 91), place(0, 171)], [0, 0, 1, 2]);
        assert_eq!([place(2, 170), place(2, 80), place(2, 10)], [2, 1, 0]);
    }
}
