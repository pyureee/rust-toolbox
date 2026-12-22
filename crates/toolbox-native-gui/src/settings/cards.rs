//! Pieces that the mods' own pages share.
use super::*;

/// (saved name, title, tip)
pub(super) type Switch = (&'static str, &'static str, &'static str);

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
        let p = self.colors;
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
            .border_color(if on { tint(p.accent, 0xa8) } else { p.edge() })
            .bg(if on { tint(p.accent, 0x30) } else { tint(p.ink, 0x06) })
            .text_sm()
            .when(on, |b| b.font_weight(FontWeight::SEMIBOLD))
            .child(label)
            .when(locked, |b| b.opacity(0.4))
            .when(!locked, |b| {
                let b = b
                    .tab_index(0)
                    .cursor_pointer()
                    .hover(move |s| s.bg(tint(p.accent, 0x24)))
                    .focus_visible(move |s| s.border_color(rgb(p.accent)));
                let press = move |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    if view.finish_or_refocus(window, cx) {
                        press(view, cx);
                        cx.notify();
                    }
                };
                on_press(b, press, cx)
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
        self.pot_card(true)
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(text))
            .into_any_element()
    }
}
