use crate::meter_theme as theme;
use gpui::{
    div, prelude::*, px, rgb, size, Bounds, Context, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::Duration,
};
use toolbox_native::{
    frontend::Controller,
    shinra::{chat, Preferences},
};
pub struct Chat {
    controller: Arc<Mutex<Controller>>,
    id: u64,
    lines: Vec<chat::Message>,
    preferences: Arc<Preferences>,
    selected: BTreeSet<u64>,
    anchor: Option<u64>,
    text_range: Option<(u64, usize, usize)>,
    text_dragging: bool,
    focus: gpui::FocusHandle,
}
impl Chat {
    pub fn open(
        controller: Arc<Mutex<Controller>>,
        id: u64,
        cx: &mut gpui::App,
    ) -> anyhow::Result<()> {
        let preferences = controller.lock().unwrap().meter_preferences_shared()?;
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(900.), px(450.)),
                    cx,
                ))),
                titlebar: None,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Shinra Meter — chat");
                cx.new(|cx: &mut Context<Self>| {
                    cx.spawn(async move |view, cx| loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(500))
                            .await;
                        if view
                            .update(cx, |view, cx| {
                                let controller = view.controller.lock().unwrap();
                                let mut changed = false;
                                let current = (view.lines.len(), view.lines.last().map(|l| l.sequence));
                                if let Ok(Some(lines)) = controller.meter_chat_if_changed(view.id, current) {
                                    let first = lines.first().map(|l| l.sequence);
                                    view.selected.retain(|id| first.is_some_and(|first| *id >= first));
                                    view.anchor = view.anchor.filter(|id| first.is_some_and(|first| *id >= first));
                                    view.text_range = view.text_range.filter(|(id, _, _)| first.is_some_and(|first| *id >= first));
                                    view.lines = lines;
                                    changed = true;
                                }
                                if let Ok(p) = controller.meter_preferences_shared() {
                                    if !Arc::ptr_eq(&p, &view.preferences) {
                                        changed = true;
                                        view.preferences = p;
                                    }
                                }
                                if changed {
                                    cx.notify();
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                    })
                    .detach();
                    Self {
                        controller,
                        id,
                        lines: vec![],
                        preferences,
                        selected: BTreeSet::new(),
                        anchor: None,
                        text_range: None,
                        text_dragging: false,
                        focus: cx.focus_handle(),
                    }
                })
            },
        )?;
        Ok(())
    }
    fn select(&mut self, id: u64, control: bool, shift: bool, cx: &mut Context<Self>) {
        let text = select_transcript(
            &self.lines,
            &mut self.selected,
            &mut self.anchor,
            id,
            control,
            shift,
        );
        if !text.is_empty() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
        cx.notify();
    }
}
fn select_transcript(
    lines: &[chat::Message],
    selected: &mut BTreeSet<u64>,
    anchor: &mut Option<u64>,
    id: u64,
    control: bool,
    shift: bool,
) -> String {
    if !control {
        selected.clear();
    }
    if shift {
        let start = anchor.unwrap_or(id);
        selected.extend(
            lines
                .iter()
                .map(|l| l.sequence)
                .filter(|i| (start.min(id)..=start.max(id)).contains(i)),
        );
        *anchor = Some(start);
    } else {
        if !control || !selected.remove(&id) {
            selected.insert(id);
        }
        *anchor = Some(id);
    }
    let mut lines: Vec<_> = lines
        .iter()
        .filter(|l| selected.contains(&l.sequence))
        .collect();
    lines.sort_by_key(|l| (l.time, l.sequence));
    lines
        .into_iter()
        .map(chat::Message::transcript_line)
        .collect::<Vec<_>>()
        .join("\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chat_range_and_ctrl_copy_real_selected_lines_in_chronological_order() {
        let lines: Vec<_> = [(29, 3), (30, 1), (31, 2)]
            .into_iter()
            .map(|(sequence, time)| chat::Message {
                sequence,
                time: toolbox_native::shinra::unix_epoch_ticks() + time * 10_000_000,
                sender: "Player".into(),
                channel: 20,
                text: format!("line {sequence}"),
            })
            .collect();
        let (mut selected, mut anchor) = (BTreeSet::new(), None);
        assert!(
            select_transcript(&lines, &mut selected, &mut anchor, 29, false, false)
                .ends_with("[LFG] Player: line 29")
        );
        let range = select_transcript(&lines, &mut selected, &mut anchor, 31, false, true);
        let ids: Vec<_> = range
            .lines()
            .map(|s| s.split_whitespace().last().unwrap())
            .collect();
        assert_eq!(ids, ["30", "31", "29"]);
        let without = select_transcript(&lines, &mut selected, &mut anchor, 30, true, false);
        assert!(!without.contains("line 30"));
        assert_eq!(selected.len(), 2);
        let after_eviction =
            select_transcript(&lines[1..], &mut selected, &mut anchor, 30, true, false);
        assert!(!after_eviction.contains("line 29"));
        assert_eq!(after_eviction.lines().count(), 2);
    }
}
impl Render for Chat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = crate::meter_window::apply_interactive(window, true);
        let a = &self.preferences.appearance;
        let mut body = div()
            .id("meter-chat")
            .track_focus(&self.focus)
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|view, _, _, _| {
                view.text_dragging = false;
            }))
            .on_key_down(cx.listener(|view, e: &gpui::KeyDownEvent, _, cx| {
                if e.keystroke.modifiers.control && e.keystroke.key == "c" {
                    if let Some((id, start, end)) = view.text_range {
                        if let Some(line) = view.lines.iter().find(|line| line.sequence == id) {
                            if let Some(text) = selected_excerpt(&line.text, start, end) {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned()));
                                cx.stop_propagation();
                            }
                        }
                    }
                }
            }))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .text_color(rgb(theme::INK))
            .font_family("Segoe UI")
            .text_size(px(13.))
            .py_2()
            .flex()
            .flex_col();
        if self.lines.is_empty() {
            body = body.child(
                div()
                    .px_4()
                    .py_3()
                    .text_color(rgb(theme::FAINT))
                    .child("No chat messages yet. Lines from the game chat show up here as they arrive."),
            );
        }
        for line in &self.lines {
            let id = line.sequence;
            let (label, key) = chat::channel(line.channel);
            let tint = self
                .preferences
                .advanced
                .chat_colors
                .get(key)
                .copied()
                .unwrap_or(0xffffffff);
            let sender = line.sender.clone();
            let copy = line.text.clone();
            let for_hit = copy.clone();
            let for_drag = copy.clone();
            let highlight = self.text_range
                .filter(|(row, a, b)| *row == id && a != b)
                .map(|(_, a, b)| (a.min(b)..a.max(b), gpui::HighlightStyle {
                    color: Some(rgb(0x122338).into()),
                    background_color: Some(rgb(0x9ecbff).into()),
                    ..Default::default()
                }));
            let message_label = gpui::StyledText::new(copy.clone()).with_highlights(highlight);
            let hit = message_label.layout().clone();
            let drag_hit = hit.clone();
            body = body.child(
                div()
                    .id(("chat-line", id))
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .px_3()
                    .py(px(5.))
                    .cursor_pointer()
                    .text_color(crate::meter::color(tint, 1.))
                    .when(self.selected.contains(&id), |d| {
                        d.bg(theme::alpha(theme::ACCENT, 0.14))
                    })
                    .when(!self.selected.contains(&id), |d| {
                        d.hover(|style| style.bg(theme::alpha(0xffffff, 0.04)))
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(64.))
                            .text_size(px(12.))
                            .text_color(rgb(theme::FAINT))
                            .child(line.local_clock()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .min_w(px(58.))
                            .h(px(20.))
                            .px(px(7.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(crate::meter::color(tint, 0.16))
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .child(
                        div()
                            .id(("chat-sender", id))
                            .flex_shrink_0()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .child(sender.clone())
                            .tooltip(crate::meter_tooltip::text("Copy sender"))
                            .on_click(move |ev, _, cx| {
                                if !ev.modifiers().control && !ev.modifiers().shift {
                                    cx.stop_propagation();
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        sender.clone(),
                                    ));
                                }
                            }),
                    )
                    .child(
                        div().id(("chat-message-text", id)).flex_1().min_w_0().cursor_text()
                            .child(message_label)
                            .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |view, e: &gpui::MouseDownEvent, window, cx| {
                                if e.modifiers.control || e.modifiers.shift { return; }
                                window.focus(&view.focus, cx);
                                let at = boundary(&for_hit, hit.index_for_position(e.position).unwrap_or_else(|edge| edge));
                                view.text_range = Some((id, at, at));
                                view.text_dragging = true;
                                cx.notify();
                            }))
                            .on_mouse_move(cx.listener(move |view, e: &gpui::MouseMoveEvent, _, cx| {
                                if !view.text_dragging || !e.dragging() { return; }
                                let Some((row, a, b)) = view.text_range else { return; };
                                if row != id { return; }
                                let at = boundary(&for_drag, drag_hit.index_for_position(e.position).unwrap_or_else(|edge| edge));
                                if b != at {
                                    view.text_range = Some((id, a, at));
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |view, e: &gpui::ClickEvent, _, cx| {
                                if !e.modifiers().control && !e.modifiers().shift
                                    && view.text_range.is_some_and(|(row, a, b)| row == id && a != b)
                                {
                                    cx.stop_propagation();
                                }
                            })),
                    )
                    .child(
                        theme::icon_button(("chat-copy", id), 0.8)
                            .child(theme::glyph("copy", 13., theme::FAINT))
                            .tooltip(crate::meter_tooltip::text("Copy message text"))
                            .on_click(move |ev, _, cx| {
                                if !ev.modifiers().control && !ev.modifiers().shift {
                                    cx.stop_propagation();
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        copy.clone(),
                                    ));
                                }
                            }),
                    )
                    .tooltip(crate::meter_tooltip::text(
                        "Copy line · Ctrl-click to toggle · Shift-click for a range",
                    ))
                    .on_click(cx.listener(move |view, ev: &gpui::ClickEvent, _, cx| {
                        view.text_range = None;
                        view.select(id, ev.modifiers().control, ev.modifiers().shift, cx)
                    })),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(crate::meter::color(a.background, a.main_opacity))
            .border_1()
            .border_color(theme::alpha(0xffffff, 0.1))
            .font_family("Segoe UI")
            .child(theme::title_bar("close-chat", "Chat", 1.))
            .child(body)
    }
}

fn boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) { at -= 1; }
    at
}

fn selected_excerpt(text: &str, a: usize, b: usize) -> Option<&str> {
    let start = boundary(text, a.min(b));
    let end = boundary(text, a.max(b));
    (start < end).then(|| &text[start..end])
}

#[test]
fn chat_excerpt_preserves_utf8_and_backward_selection() {
    let text = "a\u{1f642}b";
    assert_eq!(selected_excerpt(text, 5, 2), Some("\u{1f642}"));
    assert_eq!(selected_excerpt(text, 4, 2), None);
    assert_eq!(selected_excerpt(text, 5, 99), Some("b"));
}
