use super::*;

impl SettingsWindow {
    pub(super) fn classes_section(
        &self,
        mut index: usize,
        class_section: usize,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let p = self.colors;
        let mut section = div().flex().flex_col().flex_shrink_0().gap(px(7.)).child(
            div()
                .mt_2()
                .mb_1()
                .text_size(px(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(p.ink))
                .child("Repeater Config"),
        );
        if self.classes.is_empty() {
            return vec![section
                .child(div().text_sm().child("No class macros installed."))
                .into_any_element()];
        }
        let entity = cx.entity();
        let picker = div()
            .id("macro-class-picker")
            .relative()
            .child(
                gpui::canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |view, _| view.picker_bounds = bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .w(px(252.))
            .flex()
            .items_center()
            .justify_between()
            .rounded(px(9.))
            .border_1()
            .border_color(tint(p.accent, 0x86))
            .bg(tint(p.accent, 0x12))
            .px_3()
            .py_2()
            .text_sm()
            .cursor_pointer()
            .child(
                self.selected_class
                    .clone()
                    .unwrap_or_else(|| "Select Class".into()),
            )
            .child(if self.picker_open { "▲" } else { "▼" })
            .on_click(cx.listener(|view, _, _, cx| {
                if view.finish_edit(cx) && view.can_leave_action(cx) {
                    view.picker_open = !view.picker_open;
                    if view.picker_open {
                        view.classes = view.controller.lock().unwrap().macro_classes();
                    }
                    cx.notify();
                }
            }));
        section = section.child(picker);
        let mut items = Vec::new();
        if self.class_fields["macro.names"].is_object() {
            let key_disabled = self.data["toggleRepeaterKeyEnabled"] == false;
            for key in ["macro.enabled", "macro.toggle"] {
                let locked = key == "macro.toggle" && key_disabled;
                section =
                    section.child(self.row(key, &self.class_fields[key], index, locked, None, cx));
                index += 2;
            }
        }
        items.push(section.into_any_element());
        if let Some(names) = self.class_fields["macro.names"].as_object() {
            let ids = names.keys().collect::<Vec<_>>();
            for pair in ids.chunks(2) {
                let mut line = div().flex().w_full().gap(px(10.)).flex_shrink_0();
                if self
                    .action_editor
                    .as_ref()
                    .is_some_and(|e| pair.contains(&&e.skill))
                {
                    line = line.items_start();
                }
                // Equal unpadded columns keep an unpaired last card aligned.
                for column in 0..2 {
                    let mut cell = div().flex().flex_1().min_w_0();
                    if let Some(id) = pair.get(column) {
                        let key = format!("macro.repeat.{id}");
                        cell = cell.child(self.row(
                            &key,
                            &self.class_fields[&key],
                            index,
                            false,
                            Some(class_section + items.len()),
                            cx,
                        ));
                        index += 4;
                    }
                    line = line.child(cell);
                }
                items.push(line.into_any_element());
            }
        }
        items
    }
    pub(super) fn class_menu(
        &self,
        class_section: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors;
        let target = self.picker_bounds;
        let mut menu = div()
            .id("macro-class-menu")
            .occlude()
            .shadow_lg()
            .flex()
            .flex_col()
            .w(px(252.))
            .rounded(px(9.))
            .border_1()
            .border_color(tint(p.accent, 0x90))
            .bg(rgb(if p.ink > 0x808080 { 0x171717 } else { 0xffffff }))
            .text_color(rgb(p.ink))
            .on_mouse_down_out(
                cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                    if !target.contains(&event.position) {
                        view.picker_open = false;
                        cx.notify();
                    }
                }),
            )
            .p_1();
        for class in &self.classes {
            let name = class.clone();
            menu = menu.child(
                div()
                    .id(SharedString::from(format!("choose-{class}")))
                    .text_sm()
                    .px_2()
                    .h(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .when(self.selected_class.as_ref() == Some(class), |row| {
                        row.bg(tint(p.accent, 0x30))
                    })
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(tint(p.accent, 0x26)))
                    .child(name.clone())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let result = view.controller.lock().unwrap().macro_fields(&name);
                        match result {
                            Ok(fields) => {
                                view.selected_class = Some(name.clone());
                                view.class_fields = fields;
                                view.action_editor = None;
                                view.scroll.scroll_to_top_of_item(class_section);
                                view.picker_open = false;
                                view.error = None;
                                view.saved = None;
                            }
                            Err(e) => {
                                view.error = Some(("class".into(), format!("{name} · {e:#}")))
                            }
                        }
                        cx.notify();
                    })),
            );
        }

        if let Some((_, msg)) = self.error.as_ref().filter(|(key, _)| key == "class") {
            menu = menu.child(
                div()
                    .text_xs()
                    .text_color(rgb(p.error()))
                    .child(msg.clone()),
            );
        }
        // Paint outside the scrolling list so it can open above a low button.
        let popup = gpui::anchored()
            .attach(target, gpui::Anchor::BottomLeft)
            .offset(gpui::point(px(0.), px(4.)))
            .snap_to_window_with_margin(px(8.))
            .child(menu);
        div()
            .absolute()
            .top_0()
            .left_0()
            .child(gpui::deferred(popup).with_priority(2))
    }
}
