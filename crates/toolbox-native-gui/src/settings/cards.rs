//! Pieces that the mods' own pages share.
use super::*;

/// Behind what is shown like in the game.
pub(super) const GAME: u32 = 0x1c1e23;

/// (saved name, title, tip)
pub(super) type Switch = (&'static str, &'static str, &'static str);

/// What a button is for.
#[derive(Clone, Copy)]
enum Use {
    /// Something to choose, lit while it is chosen.
    Choice(bool),
    /// The main thing to do.
    Main,
    Tab(bool),
}

/// The launcher's look of a small button.
pub(super) fn chip(button: gpui::Stateful<gpui::Div>, on: bool, p: Colors) -> gpui::Stateful<gpui::Div> {
    button
        .h(px(34.))
        .px(px(14.))
        .rounded_full()
        .border_color(p.choice_edge(on))
        .bg(p.choice(on))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if on { slate::peach_ink() } else { slate::ink() }))
}

/// GPUI also sends a click when Space or Enter is let go on a focused button.
pub(super) fn is_key(event: &gpui::ClickEvent) -> bool {
    matches!(event, gpui::ClickEvent::Keyboard(_))
}

/// Runs `press` once for each click, and once each time Space or Enter goes down.
pub(super) fn on_press(
    button: gpui::Stateful<gpui::Div>,
    press: impl Fn(&mut SettingsWindow, &mut Window, &mut Context<SettingsWindow>) + 'static,
    cx: &mut Context<SettingsWindow>,
) -> gpui::Stateful<gpui::Div> {
    let click = std::rc::Rc::new(press);
    let press = click.clone();
    button
        .on_click(cx.listener(move |view, event, window, cx| {
            if !is_key(event) {
                click(view, window, cx);
            }
        }))
        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            if !event.is_held
                && !event.keystroke.modifiers.control
                && matches!(event.keystroke.key.as_str(), "space" | "enter")
            {
                press(view, window, cx);
                cx.stop_propagation();
            }
        }))
}

impl SettingsWindow {
    /// A button that stays lit while `on`. Whatever is being typed is saved first.
    pub(super) fn push_button(
        &self,
        key: String,
        label: String,
        on: bool,
        locked: bool,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        self.any_button(key, label, Use::Choice(on), locked, press, cx)
    }
    /// The button for what most people want to do next.
    pub(super) fn main_button(
        &self,
        key: &'static str,
        label: &'static str,
        locked: bool,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        self.any_button(key.into(), label.into(), Use::Main, locked, press, cx)
    }
    /// One of the parts a page is split into. They stand in `tab_row`.
    pub(super) fn tab_button(
        &self,
        key: String,
        label: &'static str,
        on: bool,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        self.any_button(key, label.into(), Use::Tab(on), false, press, cx)
    }
    pub(super) fn tab_row(&self) -> gpui::Div {
        if self.colors.slate {
            // They go on in a second row where the window is narrow.
            slate::segments().self_start().max_w_full().flex_wrap().rounded(px(20.))
        } else {
            div().flex().flex_wrap().flex_shrink_0().gap(px(6.))
        }
    }
    /// Shows that a button opens a list.
    pub(super) fn menu_arrow(&self, open: bool) -> gpui::AnyElement {
        if self.colors.slate {
            return slate::icon(if open { "chevron-up" } else { "chevron-down" }, slate::ink(), 16.).into_any_element();
        }
        div().text_size(px(10.)).child(if open { "▲" } else { "▼" }).into_any_element()
    }
    /// A button that says On or Off.
    pub(super) fn on_button(
        &self,
        key: String,
        on: bool,
        locked: bool,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        if self.colors.slate {
            let button = slate::switch_button(key, on, locked);
            return if locked { button } else { on_press(button, Self::save_first(press), cx) };
        }
        self.push_button(key, if on { "On" } else { "Off" }.into(), on, locked, press, cx)
    }
    /// Saves what is being typed before `press`.
    fn save_first(
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static {
        move |view, window, cx| {
            if view.finish_or_refocus(window, cx) {
                press(view, cx);
                cx.notify();
            }
        }
    }
    fn any_button(
        &self,
        key: String,
        label: String,
        what: Use,
        locked: bool,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let p = self.colors;
        let on = match what {
            Use::Choice(on) | Use::Tab(on) => on,
            Use::Main => !locked,
        };
        let own_look = match what {
            Use::Main if p.slate => Some(slate::button(SharedString::from(key.clone()), slate::Kind::Primary, !locked).h(px(36.))),
            Use::Tab(on) if p.slate => Some(slate::segment(SharedString::from(key.clone()), on)),
            _ => None,
        };
        if let Some(button) = own_look {
            let button = button.child(label);
            return if locked { button } else { on_press(button, Self::save_first(press), cx) };
        }
        div()
            .debug_selector(|| key.clone())
            .id(SharedString::from(key))
            .h(px(32.))
            .px(px(11.))
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(7.))
            .rounded(px(8.))
            .border_1()
            .border_color(p.choice_edge(on))
            .bg(p.choice(on))
            .text_sm()
            .when(on, |b| b.font_weight(FontWeight::SEMIBOLD))
            .when(p.slate, |b| chip(b, on, p))
            .child(label)
            .when(locked, |b| b.opacity(0.4))
            .when(!locked, |b| {
                let b = b
                    .tab_index(0)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.hover(on, 0x24)))
                    .focus_visible(move |s| p.focus(s));
                on_press(b, Self::save_first(press), cx)
            })
    }

    /// The switch of one setting, if this mod has it.
    pub(super) fn switch(
        &self,
        key: &'static str,
        on: bool,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        self.focus.contains_key(key).then(|| {
            div()
                .debug_selector(|| key.to_owned())
                .flex_shrink_0()
                .when(locked, |control| control.opacity(0.4))
                .child(self.control(key, &Value::Bool(on), 0, locked, cx))
        })
    }
    pub(super) fn switch_row(
        &self,
        key: &'static str,
        title: &'static str,
        tip: &'static str,
        on: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap_4()
            .child(self.pot_text(title, tip))
            .children(self.switch(key, on, false, cx))
    }
    /// Fills a card with switches.
    pub(super) fn switch_card(
        &self,
        card: gpui::Div,
        switches: &'static [Switch],
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        card.child(self.fps_switches(switches, cx))
            .children(switches.iter().filter_map(|(key, ..)| self.pot_note(key, cx)))
            .into_any_element()
    }
    /// A card with one number. Its error or typing hint is left to the page.
    pub(super) fn dial_card(
        &self,
        dial: &'static camera::Dial,
        tip: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.pot_card(false)
            .child(self.pot_text(dial.label, tip))
            .child(self.camera_controls(&[dial], false, cx))
    }
    /// The chat commands of the mod.
    pub(super) fn play_card(&self, tip: &'static str) -> gpui::AnyElement {
        self.pot_card(false)
            .py(px(12.))
            .child(self.pot_text("While You Play", tip))
            .into_any_element()
    }
    /// Shown while the mod itself is off, when nothing on its page does anything.
    pub(super) fn mod_off(&self, text: &'static str) -> gpui::AnyElement {
        if self.colors.slate {
            return slate::notice("info", text).into_any_element();
        }
        self.pot_card(true)
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(text))
            .into_any_element()
    }
}
