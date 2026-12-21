use super::*;

impl SettingsWindow {
    pub(super) fn block_plugin(&self, key: &str) -> Option<&'static str> {
        match (self.id.as_str(), key) {
            ("ping-remover-legacy", "lancer_auto_block.enabled") => Some("lancer_auto_block"),
            ("ping-remover-legacy", "zerk_auto_block.enabled") => Some("zerk_auto_block"),
            ("ping-remover-legacy", "lancer_entry_precast.enabled") => Some(block_settings::ENTRY),
            _ => None,
        }
    }

    fn toggle_block_panel(&mut self, plugin: &'static str, cx: &mut Context<Self>) {
        if !self.finish_edit(cx) || self.data[plugin]["enabled"] != true {
            return;
        }
        self.block_panel = (self.block_panel != Some(plugin)).then_some(plugin);
        if self.block_panel.is_some() {
            let has_settings = PR_SETTINGS
                .iter()
                .any(|(key, _)| self.data[*key].is_boolean());
            self.scroll.scroll_to_top_of_item(usize::from(has_settings));
        }
        cx.notify();
    }

    pub(super) fn block_button(
        &self,
        plugin: &'static str,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let enabled = self.data[plugin]["enabled"] == true;
        let open = self.block_panel == Some(plugin);
        let p = self.colors;
        div()
            .id(plugin)
            .flex()
            .items_center()
            .justify_center()
            .h(px(32.))
            .px_2()
            .rounded(px(8.))
            .border_1()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(if open { p.accent } else { p.ink }))
            .border_color(if open { tint(p.accent, 0x90) } else { p.edge() })
            .bg(tint(p.accent, if open { 0x22 } else { 0x06 }))
            .child(if open { "Settings  −" } else { "Settings  +" })
            .when(!enabled, |b| b.opacity(0.36))
            .when(enabled, |b| {
                b.cursor_pointer()
                    .track_focus(
                        &self.focus[plugin]
                            .clone()
                            .tab_index(index as isize)
                            .tab_stop(true),
                    )
                    .hover(move |s| s.bg(tint(p.accent, 0x24)))
                    .focus_visible(move |s| s.border_color(rgb(p.accent)))
                    .on_click(
                        cx.listener(move |view, _, _, cx| view.toggle_block_panel(plugin, cx)),
                    )
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                        if !event.is_held
                            && matches!(event.keystroke.key.as_str(), "space" | "enter")
                        {
                            view.toggle_block_panel(plugin, cx);
                            cx.stop_propagation();
                        }
                    }))
            })
    }

    pub(super) fn pr_line(
        &self,
        pair: &[(String, &Value)],
        index: &mut usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut line = div().flex().w_full().gap(px(10.)).flex_shrink_0();
        // An empty right cell keeps an unpaired setting aligned.
        for column in 0..2 {
            let mut cell = div().flex().flex_1().min_w_0();
            if let Some((key, value)) = pair.get(column) {
                cell = cell.child(self.row(key, value, *index, false, None, cx));
                *index += if self.block_plugin(key).is_some() {
                    3
                } else {
                    2
                };
            }
            line = line.child(cell);
        }
        line
    }

    pub(super) fn block_skills(
        &self,
        plugin: &str,
        index: &mut usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors;
        let entry = plugin == block_settings::ENTRY;
        let title = if entry {
            "Lancer Entry Keys".to_owned()
        } else {
            format!("{} Skills", field_label(&self.id, &format!("{plugin}.enabled")))
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(6.))
            .p_3()
            .border_1()
            .rounded(px(11.))
            .border_color(tint(p.accent, 0x55))
            .bg(tint(p.accent, 0x08))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.accent))
                    .child(title),
            )
            .when(entry, |panel| {
                let missing = block_settings::missing_entry_keys(&self.data);
                let hint = if missing.is_empty() {
                    "Use the same keys as your in-game skill bar.".to_owned()
                } else {
                    format!(
                        "Use the same keys as your in-game skill bar. Still needed: {}.",
                        missing.join(", ")
                    )
                };
                panel.child(div().text_xs().text_color(rgb(p.muted)).child(hint))
            });
        let fields: Vec<_> = block_settings::fields(&self.data, plugin)
            .into_iter()
            .filter_map(|key| self.field(&key).map(|v| (key, v)))
            .collect();
        for pair in fields.chunks(2) {
            panel = panel.child(self.pr_line(pair, index, cx));
        }
        panel
    }
}
