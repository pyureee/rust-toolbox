use super::*;

impl SettingsWindow {
    pub(super) fn toggle_class_picker(&mut self, cx: &mut Context<Self>) {
        if self.finish_edit(cx) {
            self.discard_action(cx);
            self.picker_open = !self.picker_open;
            if self.picker_open {
                self.classes = self.controller.lock().unwrap().macro_classes();
            }
            cx.notify();
        }
    }
    /// Shows another class. If it can't be read, the menu stays open and says why.
    pub(super) fn choose_class(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let result = self.controller.lock().unwrap().macro_fields(name);
        cx.notify();
        match result {
            Ok(fields) => {
                self.selected_class = Some(name.to_owned());
                self.class_fields = fields;
                self.action_editor = None;
                self.picker_open = false;
                self.error = None;
                self.saved = None;
                true
            }
            Err(e) => {
                self.error = Some(("class".into(), format!("{name} · {e:#}")));
                false
            }
        }
    }

    fn class_picker(&self, class_section: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.colors;
        let entity = cx.entity();
        let button = div()
            .id("macro-class-picker")
            .relative()
            .child(
                gpui::canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |view, cx| {
                            if view.picker_bounds != bounds {
                                view.picker_bounds = bounds;
                                if view.picker_open {
                                    cx.notify();
                                }
                            }
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .w(px(336.))
            .flex()
            .items_center()
            .justify_between()
            .rounded(px(9.))
            .border_1()
            .border_color(tint(p.accent, if self.picker_open { 0xff } else { 0xc0 }))
            .bg(tint(p.accent, if self.picker_open { 0x44 } else { 0x2c }))
            .hover(move |b| b.bg(tint(p.accent, 0x44)).border_color(rgb(p.accent)))
            .h(px(48.))
            .px(px(15.))
            .gap(px(13.))
            .cursor_pointer()
            .child(div().text_size(px(12.)).font_weight(FontWeight::BOLD)
                .text_color(rgb(p.ink)).child("CLASS"))
            .child(div().h(px(22.)).w(px(1.)).bg(tint(p.accent, 0xa0)))
            .child(div().flex_1().text_size(px(18.)).font_weight(FontWeight::BOLD)
                .text_color(rgb(p.ink))
                .child(self.selected_class.clone().unwrap_or_else(|| "Select class".into())))
            .child(div().text_size(px(13.)).child(if self.picker_open { "▲" } else { "▼" }))
            .on_click(cx.listener(|view, _, _, cx| view.toggle_class_picker(cx)));
        div().relative().w(px(336.)).flex_shrink_0().child(button)
            .when(self.picker_open, |d| d.child(self.class_menu(class_section, cx)))
    }

    #[cfg(feature = "ui-verify")]
    pub(crate) fn preview_class(&mut self, open: bool) {
        let name = "Lancer";
        self.selected_class = Some(name.to_owned());
        self.class_fields = self.controller.lock().unwrap().macro_fields(name).unwrap();
        self.picker_open = open;
    }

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
        section = section.child(self.class_picker(class_section, cx));
        let mut items = Vec::new();
        if self.class_fields["macro.names"].is_object() {
            let key_disabled = self.data["toggleRepeaterKeyEnabled"] == false;
            for key in ["macro.enabled", "macro.toggle"] {
                let locked = key == "macro.toggle" && key_disabled;
                section =
                    section.child(self.row(key, &self.class_fields[key], index, locked, None, cx));
                index += 2;
                if key == "macro.enabled" && self.class_fields["macro.idle"] == true {
                    section = section.child(
                        div()
                            .px_3()
                            .text_xs()
                            .text_color(rgb(p.error()))
                            .child("This class has saved macros, but they won't run until Enable Class Macros is on. Held-key repeat works without it."),
                    );
                }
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

        let mut menu = div()
            .id("macro-class-menu")
            .occlude()
            .max_h(px(388.))
            .overflow_y_scroll()
            .shadow_lg()
            .flex()
            .flex_col()
            .w(px(336.))
            .rounded(px(9.))
            .border_1()
            .border_color(tint(p.accent, 0x90))
            .bg(rgb(if p.ink > 0x808080 { 0x171717 } else { 0xffffff }))
            .text_color(rgb(p.ink))
            .on_mouse_down_out(
                cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                    if !view.picker_bounds.contains(&event.position) {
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
                    .text_size(px(15.))
                    .px_3()
                    .justify_between()
                    .h(px(29.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .when(self.selected_class.as_ref() == Some(class), |row| {
                        row.bg(tint(p.accent, 0x48)).font_weight(FontWeight::BOLD)
                    })
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(self.selected_class.as_ref() != Some(class), |row| row.hover(move |s| s.bg(tint(p.accent, 0x26))))
                    .child(name.clone())
                    .when(self.selected_class.as_ref() == Some(class), |row| row.child("✓"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.choose_class(&name, cx) {
                            view.scroll.scroll_to_top_of_item(class_section);
                        }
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
        // Position relative to the picker in this frame, including during resize.
        let popup = gpui::anchored()
            .snap_to_window_with_margin(px(8.))
            .child(menu);
        div()
            .absolute()
            .top(px(52.))
            .left_0()
            .child(gpui::deferred(popup).with_priority(2))
    }
}
