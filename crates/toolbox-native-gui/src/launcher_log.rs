// Log: what Toolbox and its mods report, with search, levels and copying.
fn log_row_text(entry: &toolbox_native::frontend::UiLog) -> String {
    let mut text = String::with_capacity(entry.level.len() + entry.message.len() + 3);
    text.push('[');
    text.push_str(&entry.level);
    text.push_str("] ");
    if entry.message.contains(['\r', '\n']) {
        text.extend(entry.message.chars().map(|ch| if matches!(ch, '\r' | '\n') { ' ' } else { ch }));
    } else {
        text.push_str(&entry.message);
    }
    text
}
fn log_prefixes(text: &str) -> impl Iterator<Item = (std::ops::Range<usize>, bool)> + '_ {
    let mut start = 0;
    std::iter::from_fn(move || {
        let rest = text.get(start..)?;
        let inside = rest.strip_prefix('[')?;
        let close = inside.find(']')?;
        let bracket = &inside[..close];
        // Treat only consecutive leading labels as prefixes, not brackets in prose.
        let end = start + close + 2;
        let range = start..end;
        start = end + text[end..].len() - text[end..].trim_start().len();
        let bytes = bracket.as_bytes();
        let timestamp = bytes.windows(5).any(|w| {
            w[0].is_ascii_digit() && w[1].is_ascii_digit() && w[2] == b':'
                && w[3].is_ascii_digit() && w[4].is_ascii_digit()
        });
        Some((range, timestamp))
    })
}
/// Where the columns of a line are in its `log_row_text`. Selections and matches are
/// places in that whole text; the message is the end of it, from `message` on.
#[derive(Debug, Default, PartialEq)]
struct LogColumns {
    level: std::ops::Range<usize>,
    time: Option<std::ops::Range<usize>>,
    source: Option<std::ops::Range<usize>>,
    message: usize,
}
/// Whether a label is only a time of day, such as 06:00:02 or 06:00:02.125.
fn is_clock(label: &str) -> bool {
    label.len() <= 12
        && label.contains(':')
        && label.starts_with(|ch: char| ch.is_ascii_digit())
        && label.bytes().all(|b| b.is_ascii_digit() || matches!(b, b':' | b'.'))
}
fn log_columns(text: &str) -> LogColumns {
    let mut columns = LogColumns::default();
    for (ix, (label, timestamp)) in log_prefixes(text).enumerate() {
        let rest = text.len() - text[label.end..].trim_start().len();
        let inside = label.start + 1..label.end - 1;
        let name = &text[inside.clone()];
        if ix == 0 {
            columns.level = inside;
        } else if rest == text.len() {
            // A line that is only a label is the message itself.
            break;
        } else if columns.time.is_none() && is_clock(name) {
            columns.time = Some(inside);
        } else if columns.source.is_none()
            && !timestamp
            && name.chars().count() <= 24
            && name.contains(char::is_alphabetic)
        {
            columns.source = Some(inside);
        } else {
            break;
        }
        columns.message = rest;
    }
    columns
}
impl LogColumns {
    fn display_time(&self, text: &str, received_at: chrono::NaiveTime) -> String {
        match &self.time {
            Some(range) => text[range.clone()].to_owned(),
            None => received_at.format("%H:%M:%S").to_string(),
        }
    }

    /// The part of `range` that is in the message, as places in the message.
    fn in_message(&self, range: &std::ops::Range<usize>) -> Option<std::ops::Range<usize>> {
        let start = range.start.max(self.message);
        (start < range.end).then(|| start - self.message..range.end - self.message)
    }
    /// Whether `range` touches the column at `cell` or its brackets.
    fn touches(cell: &std::ops::Range<usize>, range: &std::ops::Range<usize>) -> bool {
        range.start < cell.end + 1 && cell.start < range.end + 1
    }
}
/// The styles of a message: labels left in it are bold, and what is selected is marked.
fn styled_log_ranges(
    text: &str,
    selected: Option<std::ops::Range<usize>>,
) -> Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> {
    let prefixes: Vec<_> = log_prefixes(text).map(|(range, _)| range).collect();
    let mut boundaries = vec![0, text.len()];
    boundaries.extend(prefixes.iter().flat_map(|r| [r.start, r.end]));
    if let Some(r) = &selected {
        boundaries.extend([r.start, r.end]);
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    boundaries.windows(2).filter_map(|pair| {
        let range = pair[0]..pair[1];
        let bold = prefixes.iter().any(|r| r.contains(&range.start));
        let marked = selected.as_ref().is_some_and(|r| r.contains(&range.start));
        (bold || marked).then(|| {
            let style = gpui::HighlightStyle {
                font_weight: bold.then_some(FontWeight::BOLD),
                background_color: marked.then(log_mark),
                ..Default::default()
            };
            (range, style)
        })
    }).collect()
}
/// Behind selected text and the match a search is at.
fn log_mark() -> gpui::Hsla {
    slate::alpha(slate::rust(), 0.27)
}
/// About how many letters wide a text is; Chinese, Japanese and Korean letters count double.
fn log_letters(text: &str) -> usize {
    text.chars().map(|ch| if ch < '\u{1100}' { 1 } else { 2 }).sum()
}
fn log_pointer(layout: &gpui::TextLayout, mut position: Point<Pixels>) -> Point<Pixels> {
    if let Some(origin) = layout.position_for_index(0) {
        position.y = origin.y + px(1.);
    }
    position
}
/// The place in the whole line under the pointer. `left` is where the message starts on
/// screen; the columns before it stand for the start of the line.
fn log_index(
    layout: &gpui::TextLayout,
    text: &str,
    message: usize,
    left: Pixels,
    position: Point<Pixels>,
) -> usize {
    if position.x < left - px(8.) {
        return 0;
    }
    let index = layout.index_for_position(log_pointer(layout, position)).unwrap_or_else(|edge| edge);
    log_boundary(text, message + index)
}
fn log_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}
/// The width of the log's columns. What is left goes to the message.
#[derive(Clone, Copy)]
struct LogWidths {
    inset: f32,
    time: f32,
    level: f32,
    source: f32,
}
impl LogWidths {
    fn new(f: Frame) -> Self {
        Self {
            inset: if f.compact { 16. } else { 20. },
            time: if f.compact { 84. } else { 113. },
            level: if f.compact { 84. } else { 110. },
            source: (164. - (952. - f.page).max(0.)).max(116.),
        }
    }
    fn before_message(self) -> f32 {
        self.inset + self.time + self.level + self.source
    }
}
const LOG_ROW: f32 = 34.;
const LOG_TEXT: f32 = 14.;
impl Launcher {
    fn search_logs(&mut self, reset: bool) {
        self.log_matches.clear();
        if !self.log_query.is_empty() {
            let needle = self.log_query.to_lowercase();
            let level = self.log_level;
            let mut scratch = crate::log_search::SearchScratch::default();
            for (row, entry) in self.state.logs.iter().enumerate() {
                if !level.shows(&entry.level) {
                    continue;
                }
                let message = log_row_text(entry);
                scratch.matches(&message, &needle, |range| self.log_matches.push((row, range)));
            }
        }
        if self.log_matches.capacity() > self.log_matches.len().saturating_mul(4).max(4096) {
            self.log_matches.shrink_to(1024);
        }
        if self.log_matches.is_empty() {
            self.current_match = None;
        } else {
            self.current_match = Some(if reset {
                0
            } else {
                self.current_match
                    .unwrap_or(0)
                    .min(self.log_matches.len() - 1)
            });
            if reset {
                self.follow_logs = false;
                let position = self.log_position(self.log_matches[0].0);
                self.log_scroll
                    .scroll_to_item(position, gpui::ScrollStrategy::Center);
            }
        }
    }
    fn next_log_match(&mut self, direction: isize) {
        if self.log_matches.is_empty() {
            return;
        }
        let count = self.log_matches.len();
        let next = (self.current_match.unwrap_or(0) as isize + direction).rem_euclid(count as isize)
            as usize;
        self.current_match = Some(next);
        self.follow_logs = false;
        let position = self.log_position(self.log_matches[next].0);
        self.log_scroll
            .scroll_to_item(position, gpui::ScrollStrategy::Center);
    }
    fn hide_log_search(&mut self) {
        self.search_visible = false;
        // A broad search can accumulate millions of ranges. Do not retain that
        // high-water allocation after the search is cleared.
        self.log_matches = Vec::new();
        self.current_match = None;
        self.show_latest_log();
    }
    /// Ends a search and empties the always-visible search field.
    fn clear_log_search(&mut self, cx: &mut Context<Self>) {
        self.hide_log_search();
        if !self.log_query.is_empty() || !self.log_search.read(cx).text.is_empty() {
            self.log_query.clear();
            self.log_search
                .update(cx, |field, cx| field.set_text(String::new(), cx));
        }
    }
    /// Rows shown for the current level filter.
    fn visible_log_len(&self, logs: &[Arc<toolbox_native::frontend::UiLog>]) -> usize {
        if self.log_level == LogLevel::All {
            logs.len()
        } else {
            logs.iter().filter(|entry| self.log_level.shows(&entry.level)).count()
        }
    }
    /// Position in the filtered list of the log row `row`.
    fn log_position(&self, row: usize) -> usize {
        if self.log_level == LogLevel::All {
            row
        } else {
            self.state.logs[..row.min(self.state.logs.len())]
                .iter()
                .filter(|entry| self.log_level.shows(&entry.level))
                .count()
        }
    }
    /// Shows other levels. The line at the top stays there, or the newest one the next.
    fn show_log_level(&mut self, level: LogLevel, cx: &mut Context<Self>) {
        if self.log_level == level {
            return;
        }
        let top = {
            let offset = self.log_scroll.0.borrow().base_handle.offset();
            (-f32::from(offset.y) / LOG_ROW).round().max(0.) as usize
        };
        let shown = |(row, entry): (usize, &Arc<toolbox_native::frontend::UiLog>)| {
            self.log_level.shows(&entry.level).then_some(row)
        };
        let row = self.state.logs.iter().enumerate().filter_map(shown).nth(top).unwrap_or(0);
        let found = self.current_match.and_then(|ix| self.log_matches.get(ix)).cloned();
        self.log_level = level;
        self.clear_log_selection();
        if self.follow_logs {
            self.show_latest_log();
        } else {
            self.log_scroll.scroll_to_item_strict(self.log_position(row), gpui::ScrollStrategy::Top);
        }
        if self.search_visible {
            self.search_logs(false);
            // Stay at the same match, or go on to the next one that is shown.
            if let Some((row, range)) = found.filter(|_| !self.log_matches.is_empty()) {
                let next = self.log_matches.partition_point(|hit| (hit.0, hit.1.start) < (row, range.start));
                self.current_match = Some(next.min(self.log_matches.len() - 1));
            }
            self.next_log_match(0);
        }
        cx.notify();
    }
    /// Goes to the end and stays there when lines come in.
    fn show_latest_log(&mut self) {
        self.follow_logs = true;
        self.shift_logs(0.);
        let shown = self.visible_log_len(&self.state.logs);
        if shown > 0 {
            self.log_scroll.scroll_to_item(shown - 1, gpui::ScrollStrategy::Bottom);
        }
    }
    /// Moves the messages sideways.
    fn shift_logs(&self, shift: f32) {
        let handle = self.log_scroll.0.borrow().base_handle.clone();
        handle.set_offset(gpui::point(px(-shift), handle.offset().y));
    }
    /// When the list is about to go to the current match, also moves the messages sideways
    /// so that the match is in the `width` that shows.
    fn reveal_log_match(&self, width: f32, window: &Window) {
        let hit = self.current_match.and_then(|ix| self.log_matches.get(ix));
        let going = !self.follow_logs && self.log_scroll.0.borrow().deferred_scroll_to_item.is_some();
        let Some((row, range)) = hit.filter(|_| going) else {
            return;
        };
        let Some(entry) = self.state.logs.get(*row) else { return };
        let text = log_row_text(entry);
        let columns = log_columns(&text);
        let Some(range) = columns.in_message(range) else {
            return self.shift_logs(0.);
        };
        let message = gpui::SharedString::from(text[columns.message..].to_owned());
        let run = gpui::TextRun {
            len: message.len(),
            font: gpui::font(slate::MONO),
            color: gpui::Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(message, px(LOG_TEXT), &[run], None);
        let (start, end) = (f32::from(line.x_for_index(range.start)), f32::from(line.x_for_index(range.end)));
        let shift = -f32::from(self.log_scroll.0.borrow().base_handle.offset().x);
        if start < shift || end > shift + width {
            self.shift_logs(if end <= width { 0. } else { (start - width / 3.).max(0.) });
        }
    }
    fn log_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let actions = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(14.))
            .child(
                slate::button("copy-log", Kind::Outline, true)
                    .child(slate::icon("copy", slate::ink(), 17.))
                    .child("Copy")
                    .tooltip(crate::meter_tooltip::text("Copy the lines shown (Ctrl+C copies a selection)"))
                    .on_click(cx.listener(|view, _, _, cx| view.copy_logs(false, cx))),
            )
            .child(
                slate::button("clear-logs", Kind::Outline, true)
                    .child(slate::icon("trash", slate::ink(), 17.))
                    .child("Clear")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.controller.lock().unwrap().clear_logs();
                        let state = view.controller.lock().unwrap().snapshot();
                        view.adopt_state(state);
                        view.clear_log_selection();
                        view.clear_log_search(cx);
                        cx.notify();
                    })),
            );
        #[cfg(feature = "memory-profile")]
        let actions = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(
                slate::button("capture-memory-profile", Kind::Outline, true).child("Capture memory").on_click(
                    cx.listener(|view, _, _, _| {
                        let result = crate::memory_profile::capture(&view.controller);
                        match result {
                            Ok(path) => view.controller.lock().unwrap().note(
                                "INFO",
                                format!("[memory profile] Saved {}", path.display()),
                            ),
                            Err(error) => view
                                .controller
                                .lock()
                                .unwrap()
                                .note("ERR", format!("[memory profile] {error:#}")),
                        }
                    }),
                ),
            )
            .child(
                slate::button("sample-idle-allocations", Kind::Outline, true)
                    .child("Sample allocations (60s)")
                    .on_click(cx.listener(|view, _, _, _| {
                        let controller = std::sync::Arc::downgrade(&view.controller);
                        std::thread::spawn(move || {
                            let result = crate::memory_profile::sample_idle();
                            if let Some(controller) = controller.upgrade() {
                                match result {
                                    Ok(path) => controller.lock().unwrap().note(
                                        "INFO",
                                        format!(
                                            "[memory profile] Idle sample saved {}",
                                            path.display()
                                        ),
                                    ),
                                    Err(error) => controller.lock().unwrap().note(
                                        "ERR",
                                        format!("[memory profile] {error:#}"),
                                    ),
                                }
                            }
                        });
                    })),
            )
            .child(actions);
        actions.into_any_element()
    }
    /// Sample lines for a picture of the log.
    #[cfg(feature = "ui-verify")]
    fn preview_log(&mut self, what: &str, cx: &mut Context<Self>) {
        {
            let controller = self.controller.lock().unwrap();
            if what == "empty" {
                controller.clear_logs();
            } else {
                for (level, message) in [
                    ("INFO", "[launcher] Toolbox ready"),
                    ("INFO", "[06:00:02] [proxy] Connected to TERA"),
                    ("INFO", "[06:00:03] [Auto Boss Cards] Loaded the cards of 14 bosses"),
                    ("WARN", "[mods] A sample module is disabled"),
                    ("INFO", "[06:00:05] [奥术脉冲] 測定 [not a prefix] of the proxy"),
                    ("INFO", "A line without any label"),
                    ("ERROR", "[updates] Could not download the catalog from the server because it did not answer in time. Using the local copy until the proxy connects again."),
                    ("DEBUG", "[Preset Switch] [bar-debug] Bars are the same"),
                ] {
                    controller.note(level, message);
                }
            }
        }
        // The line of the first frame would be the only one.
        self.first_frame = what == "empty";
        let state = self.controller.lock().unwrap().snapshot();
        self.adopt_state(state);
        match what {
            "search" => self.log_search.update(cx, |field, cx| field.set_text("proxy".into(), cx)),
            "no-match" => self.log_search.update(cx, |field, cx| field.set_text("dragon".into(), cx)),
            // The match is far to the right in a long line. The picture's window gets its size
            // first, so go there a moment later.
            "far" => {
                self.log_search.update(cx, |field, cx| field.set_text("connects again".into(), cx));
                cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(Duration::from_millis(300)).await;
                    let _ = view.update(cx, |view, cx| {
                        view.next_log_match(1);
                        cx.notify();
                    });
                })
                .detach();
            }
            "errors" => self.show_log_level(LogLevel::Error, cx),
            "warnings" => self.show_log_level(LogLevel::Warn, cx),
            "selection" => {
                let row = self.state.logs.iter().position(|entry| entry.message.contains("Connected")).unwrap();
                self.log_anchor = Some((row, 30));
                self.log_cursor = Some((row + 2, 20));
            }
            _ => {}
        }
    }
    fn selected_log_range(&self) -> Option<((usize, usize), (usize, usize))> {
        let a = self.log_anchor?;
        let b = self.log_cursor?;
        (a != b).then_some((a.min(b), a.max(b)))
    }
    fn clear_log_selection(&mut self) {
        self.log_anchor = None;
        self.log_cursor = None;
        self.log_dragging = false;
    }
    fn reconcile_log_selection(&mut self, next: &Arc<[Arc<toolbox_native::frontend::UiLog>]>) {
        if Arc::ptr_eq(&self.state.logs, next) {
            return;
        }
        if let Some((row, _)) = self.log_anchor {
            let end = row.max(self.log_cursor.map_or(row, |point| point.0)) + 1;
            // If the bounded buffer rolls over or is cleared, never copy unrelated lines.
            if self.state.logs.get(..end) != next.get(..end) {
                self.clear_log_selection();
            }
        }
    }
    fn log_copy_text(&self, selection_only: bool) -> String {
        let selection = if selection_only {
            self.selected_log_range()
        } else {
            None
        };
        self.state
            .logs
            .iter()
            .enumerate()
            .filter(|(_, entry)| self.log_level.shows(&entry.level))
            .filter_map(|(ix, entry)| {
                if selection.is_some_and(|((first, _), (last, _))| ix < first || ix > last) {
                    return None;
                }
                let text = log_row_text(entry);
                Some(match selection {
                    Some(((first, start), (last, end))) => {
                        let a = if ix == first {
                            log_boundary(&text, start)
                        } else {
                            0
                        };
                        let b = if ix == last {
                            log_boundary(&text, end)
                        } else {
                            text.len()
                        };
                        text[a..b].to_owned()
                    }
                    None => format!("[{}] {}", entry.level, entry.message),
                })
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn copy_logs(&self, selection_only: bool, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
            self.log_copy_text(selection_only),
        ));
    }
    /// Search with its matches at the left, the levels at the right.
    fn log_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let count = self.log_matches.len();
        let step = |id: &'static str, icon: &str, tip: &'static str, direction: isize, cx: &mut Context<Self>| {
            slate::icon_button(id, icon, 17., slate::wash())
                .when(count == 0, |b| b.opacity(0.4).cursor_default())
                .tooltip(crate::meter_tooltip::text(tip))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.next_log_match(direction);
                    cx.notify();
                }))
        };
        div()
            .h(px(42.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(slate::search(&self.log_search, true, window, cx).w(px(365.)))
            .when(self.search_visible && !self.log_query.is_empty(), |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if count == 0 { slate::bad() } else { slate::muted() }))
                        .child(match self.current_match {
                            Some(at) => format!("{} of {count}", at + 1),
                            None => "No match".into(),
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .child(step("log-previous-match", "chevron-up", "Previous match (Shift+Enter)", -1, cx))
                        .child(step("log-next-match", "chevron-down", "Next match (Enter)", 1, cx)),
                )
            })
            .child(div().flex_1())
            .child(slate::segments().children(
                [
                    (LogLevel::All, "log-level-all", "All"),
                    (LogLevel::Info, "log-level-info", "Info"),
                    (LogLevel::Warn, "log-level-warnings", "Warnings"),
                    (LogLevel::Error, "log-level-errors", "Errors"),
                ]
                .map(|(level, id, label)| {
                    slate::segment(id, self.log_level == level)
                        .child(label)
                        .on_click(cx.listener(move |view, _, _, cx| view.show_log_level(level, cx)))
                }),
            ))
            .into_any_element()
    }
    fn log_page(&self, f: Frame, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let logs = self.state.logs.clone();
        let total = logs.len();
        let rows: Option<Arc<[usize]>> = self
            .log_rows_cache
            .as_ref()
            .filter(|(cached, level, _)| Arc::ptr_eq(cached, &logs) && *level == self.log_level)
            .map(|(_, _, rows)| rows.clone())
            .unwrap_or_else(|| {
                (self.log_level != LogLevel::All).then(|| {
                    logs.iter()
                        .enumerate()
                        .filter(|(_, entry)| self.log_level.shows(&entry.level))
                        .map(|(row, _)| row)
                        .collect()
                })
            });
        let count = rows.as_ref().map_or(total, |rows| rows.len());
        let widths = LogWidths::new(f);
        // Without the table's edges and the space at its right.
        let room = f.page - 2. - widths.before_message() - widths.inset;
        self.reveal_log_match(room, window);
        let list: AnyElement = if count == 0 {
            slate::nothing(
                match self.log_level {
                    _ if total == 0 => "No log lines yet. Press Start to begin.",
                    LogLevel::Info => "No info lines.",
                    LogLevel::Warn => "No warnings.",
                    _ => "No errors.",
                },
                None,
            )
            .size_full()
            .justify_center()
            .into_any_element()
        } else {
            self.log_list(logs, rows, count, widths, room, cx)
        };
        let head = |width: f32, text: &'static str| slate::caption(text).w(px(width)).flex_shrink_0();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                slate::heading("Log", Some(format!("{count} {}", if count == 1 { "line" } else { "lines" })))
                    .child(self.log_actions(cx)),
            )
            .child(self.log_toolbar(window, cx))
            .child(
                div()
                    .mt(px(22.))
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .rounded(px(17.))
                    .border_1()
                    .border_color(rgb(slate::log_edge()))
                    .bg(rgb(slate::log()))
                    .child(
                        div()
                            .h(px(41.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .px(px(widths.inset))
                            // The table's own corners, because clipping is rectangular.
                            .rounded_t(px(16.))
                            .bg(rgb(slate::bar_bg()))
                            .border_b_1()
                            .border_color(rgb(slate::log_rule()))
                            .child(head(widths.time, "TIME"))
                            .child(head(widths.level, "LEVEL"))
                            .child(head(widths.source, "SOURCE"))
                            .child(slate::caption("MESSAGE")),
                    )
                    .child(div().flex_1().min_h_0().child(list))
                    .child(
                        div()
                            .h(px(41.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .pl(px(widths.inset))
                            .pr(px(widths.inset - 4.))
                            .rounded_b(px(16.))
                            .bg(rgb(slate::bar_bg()))
                            .border_t_1()
                            .border_color(rgb(slate::log_rule()))
                            .text_size(px(13.))
                            .text_color(rgb(slate::muted()))
                            .child(slate::icon("terminal", slate::muted(), 16.))
                            .child("Session log")
                            .child(div().flex_1())
                            .child(
                                slate::button("log-latest", Kind::Plain, true)
                                    .h(px(31.))
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(slate::muted()))
                                    .child(slate::icon("arrow-down", slate::muted(), 16.))
                                    .child("Latest")
                                    .tooltip(crate::meter_tooltip::text("Go to the newest line and follow new ones"))
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.show_latest_log();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
    fn log_list(
        &self,
        logs: Arc<[Arc<toolbox_native::frontend::UiLog>]>,
        rows: Option<Arc<[usize]>>,
        count: usize,
        widths: LogWidths,
        room: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mouse_selection = self.selected_log_range();
        let found = self.current_match.and_then(|ix| self.log_matches.get(ix)).cloned();
        let row_at = move |ix: usize| rows.as_ref().map_or(ix, |rows| rows[ix]);
        // The longest message says how far the messages can be moved sideways.
        let longest = (0..count).max_by_key(|ix| log_letters(&logs[row_at(*ix)].message));
        uniform_list(
            "engine-log-list",
            count,
            cx.processor(move |view, range: std::ops::Range<usize>, _, cx| {
                // The columns stay where they are while the messages move.
                let shift = -view.log_scroll.0.borrow().base_handle.offset().x;
                range
                    .filter_map(|ix| {
                        let row = row_at(ix);
                        logs.get(row).map(|entry| {
                            let text = log_row_text(entry);
                            let columns = log_columns(&text);
                            let level = LogLevel::of(&entry.level);
                            let (fill, ink) = match level {
                                LogLevel::Error => (Some(slate::bad_fill()), slate::bad()),
                                LogLevel::Warn => (Some(slate::warn_fill()), slate::warn()),
                                _ => (None, slate::ink()),
                            };
                            let drag_range = mouse_selection
                                .filter(|((first, _), (last, _))| *first <= row && row <= *last)
                                .map(|((first, start), (last, end))| {
                                    let start = if row == first { start } else { 0 };
                                    let end = if row == last { end } else { text.len() };
                                    start..end
                                });
                            let hit = found.as_ref().filter(|(match_row, _)| *match_row == row);
                            let marked = drag_range
                                .or_else(|| hit.map(|(_, range)| range.clone()))
                                .map(|range| log_boundary(&text, range.start)..log_boundary(&text, range.end))
                                .filter(|range| !range.is_empty());
                            let cell = |place: Option<&std::ops::Range<usize>>, width: f32, value: String| {
                                let mark = place.zip(marked.as_ref())
                                    .is_some_and(|(place, range)| LogColumns::touches(place, range));
                                let shown = div().min_w_0().truncate().when(mark, |d| d.bg(log_mark())).child(value);
                                div().w(px(width)).pr(px(12.)).flex().flex_shrink_0().child(shown)
                            };
                            let message = &text[columns.message..];
                            let styles = styled_log_ranges(
                                message,
                                marked.as_ref().and_then(|range| columns.in_message(range)),
                            );
                            let label = gpui::StyledText::new(message.to_owned()).with_highlights(styles);
                            let layout = label.layout().clone();
                            let drag_layout = layout.clone();
                            let start = columns.message;
                            let pointer_text = gpui::SharedString::from(text.clone());
                            let drag_text = pointer_text.clone();
                            // What doesn't fit can be read here too, without moving the messages.
                            let cut = log_letters(message) as f32 * LOG_TEXT * 0.55 > room
                                || columns.source.as_ref().is_some_and(|place| {
                                    log_letters(&text[place.clone()]) as f32 * LOG_TEXT * 0.55 > widths.source - 12.
                                });
                            let left = move |layout: &gpui::TextLayout| {
                                layout.position_for_index(0).map_or(px(0.), |origin| origin.x + shift)
                            };
                            div()
                                .id(("log-row", row))
                                .relative()
                                .h(px(LOG_ROW))
                                .w_full()
                                .pl(px(widths.inset) + shift)
                                .pr(px(widths.inset))
                                .flex()
                                .items_center()
                                .border_b_1()
                                .border_color(rgb(slate::log_rule()))
                                .whitespace_nowrap()
                                .text_size(px(LOG_TEXT))
                                .line_height(px(20.))
                                .text_color(rgb(ink))
                                .cursor_text()
                                .when_some(fill, |d, fill| d.bg(rgb(fill)))
                                .when(cut, |d| d.tooltip(crate::meter_tooltip::text(entry.message.clone())))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |view, event: &gpui::MouseDownEvent, window, cx| {
                                        view.focus.focus(window, cx);
                                        let index =
                                            log_index(&layout, &pointer_text, start, left(&layout), event.position);
                                        view.log_anchor = Some((row, index));
                                        view.log_cursor = Some((row, index));
                                        view.log_dragging = true;
                                        view.follow_logs = false;
                                        cx.notify();
                                    }),
                                )
                                .on_mouse_move(cx.listener(move |view, event: &gpui::MouseMoveEvent, _, cx| {
                                    if view.log_dragging && event.dragging() {
                                        let index =
                                            log_index(&drag_layout, &drag_text, start, left(&drag_layout), event.position);
                                        if view.log_cursor != Some((row, index)) {
                                            view.log_cursor = Some((row, index));
                                            cx.notify();
                                        }
                                    }
                                }))
                                // Also shows the line of a match that is in none of the columns.
                                .when(hit.is_some(), |d| {
                                    d.child(div().absolute().left(shift).top_0().h_full().w(px(3.)).bg(rgb(slate::rust())))
                                })
                                .child(
                                    cell(columns.time.as_ref(), widths.time, columns.display_time(&text, entry.received_at))
                                        .font_family(slate::MONO)
                                        .text_color(rgb(slate::log_time())),
                                )
                                .child({
                                    let mark = marked
                                        .as_ref()
                                        .is_some_and(|range| LogColumns::touches(&columns.level, range));
                                    div()
                                        .w(px(widths.level))
                                        .flex()
                                        .flex_shrink_0()
                                        .font_family(slate::MONO)
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .when(level == LogLevel::Info, |d| d.text_color(rgb(slate::good())))
                                        .child(div().when(mark, |d| d.bg(log_mark())).child(match level {
                                            LogLevel::Error => "ERROR".to_owned(),
                                            LogLevel::Warn => "WARNING".to_owned(),
                                            _ => entry.level.to_uppercase(),
                                        }))
                                })
                                .child({
                                    let source = columns.source.clone().map(|r| text[r].to_owned()).unwrap_or_default();
                                    cell(columns.source.as_ref(), widths.source, source).font_weight(FontWeight::SEMIBOLD)
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .overflow_hidden()
                                        .font_family(slate::MONO)
                                        .child(div().ml(-shift).child(label)),
                                )
                        })
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.log_scroll)
        .with_width_from_item(longest)
        .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
        .size_full()
        .on_scroll(cx.listener(|view, event: &gpui::ScrollEvent, _, cx| {
            let following = {
                let scroll = view.log_scroll.0.borrow();
                let handle = &scroll.base_handle;
                let delta = event.delta.pixel_delta(px(LOG_ROW)).y;
                delta < px(0.) && (handle.offset().y.abs() + px(2. * LOG_ROW) >= handle.max_offset().y.abs())
            };
            if view.follow_logs != following {
                view.follow_logs = following;
                cx.notify();
            }
        }))
        .into_any_element()
    }
}

#[cfg(test)]
mod ping_and_log_tests {
    use super::*;

    fn line(message: &str) -> toolbox_native::frontend::UiLog {
        toolbox_native::frontend::UiLog {
            level: "INFO".into(),
            message: message.into(),
            received_at: chrono::NaiveTime::from_hms_opt(7, 8, 9).unwrap(),
        }
    }
    #[test]
    fn time_uses_arrival_unless_the_line_has_its_own_clock() {
        for (message, expected) in [
            ("Toolbox ready", "07:08:09"),
            ("[launcher] Profile loaded", "07:08:09"),
            ("[12:34:56.789] [proxy] Connected", "12:34:56.789"),
        ] {
            let entry = line(message);
            let text = log_row_text(&entry);
            assert_eq!(log_columns(&text).display_time(&text, entry.received_at), expected);
            assert_eq!(text, format!("[INFO] {message}"));
        }
    }
    /// The time, source and message a line is shown with.
    fn cells(text: &str) -> (Option<&str>, Option<&str>, &str) {
        let columns = log_columns(text);
        (columns.time.map(|r| &text[r]), columns.source.map(|r| &text[r]), &text[columns.message..])
    }

    #[test]
    fn log_style_keeps_brackets_and_ignores_brackets_in_prose() {
        let text = "[INFO] [06:00:02] [pinger] 測定 [not a prefix]";
        let labels: Vec<_> = log_prefixes(text)
            .map(|(range, time)| (&text[range], time))
            .collect();
        assert_eq!(labels, [("[INFO]", false), ("[06:00:02]", true), ("[pinger]", false)]);
    }

    #[test]
    fn log_highlight_can_split_a_bold_prefix_without_overlapping_runs() {
        let styles = styled_log_ranges("[pinger] 測定", Some(2..5));
        assert!(styles.windows(2).all(|runs| runs[0].0.end <= runs[1].0.start));
        assert_eq!(styles[1].0, 2..5);
        assert_eq!(styles[1].1.font_weight, Some(FontWeight::BOLD));
        assert!(styles[1].1.background_color.is_some());
    }

    #[test]
    fn log_columns_come_only_from_the_labels_before_the_message() {
        let shown = [
            ("[06:00:02] [proxy] Connected [again] to TERA", (Some("06:00:02"), Some("proxy"), "Connected [again] to TERA")),
            ("[奥术脉冲] 測定 [1]", (None, Some("奥术脉冲"), "測定 [1]")),
            ("[Preset Switch] [bar-debug] on", (None, Some("Preset Switch"), "[bar-debug] on")),
            ("Plain [proxy] text", (None, None, "Plain [proxy] text")),
            ("[06:00:02.125] No source", (Some("06:00:02.125"), None, "No source")),
            // Nothing is lost when a label fits no column, or when there is nothing after it.
            ("[2026-12-26T06:00:02Z] [proxy] Hi", (None, None, "[2026-12-26T06:00:02Z] [proxy] Hi")),
            ("[1, 2] numbers", (None, None, "[1, 2] numbers")),
            ("[only this]", (None, None, "[only this]")),
            ("[never closed", (None, None, "[never closed")),
            ("", (None, None, "")),
        ];
        for (message, expected) in shown {
            assert_eq!(cells(&log_row_text(&line(message))), expected, "{message}");
        }
    }

    #[test]
    fn places_in_a_line_and_in_its_message_name_the_same_letters() {
        let texts = ["[06:00:02] [proxy] İstanbul [測定] ok", "[奥术脉冲] é [x] 測定", "no labels [é]", "[a]b"];
        for text in texts.map(|message| log_row_text(&line(message))) {
            let columns = log_columns(&text);
            let message = &text[columns.message..];
            let places: Vec<_> = text.char_indices().map(|(ix, _)| ix).chain([text.len()]).collect();
            for (nth, start) in places.iter().enumerate() {
                for end in &places[nth..] {
                    let shown = columns.in_message(&(*start..*end)).map_or("", |range| &message[range]);
                    assert_eq!(shown, &text[(*start).max(columns.message).min(*end)..*end], "{text} {start}..{end}");
                }
            }
        }
    }

    /// Selects with the mouse, searches and picks levels in a real page.
    #[cfg(feature = "ui-verify")]
    #[test]
    fn the_log_page_selects_finds_and_filters_whole_lines() {
        let root = std::env::temp_dir().join(format!("toolbox-log-page-{}", std::process::id()));
        toolbox_native::profile::init_demo(&root).unwrap();
        let controller = Controller::open(&root).unwrap();
        let app = gpui::TestAppContext::single();
        let window = app
            .update(|cx| {
                let bounds = gpui::Bounds { origin: gpui::point(px(0.), px(0.)), size: gpui::size(px(1280.), px(780.)) };
                let options = gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                    ..Default::default()
                };
                cx.open_window(options, |_, cx| cx.new(|cx| Launcher::new(controller, true, cx)))
            })
            .unwrap();
        let mut page = gpui::VisualTestContext::from_window(window.into(), &app);
        page.run_until_parked();
        let long = format!("[proxy] {} the end", "far ".repeat(80));
        window.update(&mut page.cx, |view, _, cx| {
            let controller = view.controller.clone();
            let controller = controller.lock().unwrap();
            controller.clear_logs();
            for (level, message) in [("INFO", "[06:00:02] [proxy] é 測定 [x] ok"), ("WARN", "[mods] Second"), ("INFO", "Third"), ("ERR", &long)] {
                controller.note(level, message);
            }
            let state = controller.snapshot();
            drop(controller);
            view.adopt_state(state);
            cx.notify();
        }).unwrap();
        let read = |page: &mut gpui::VisualTestContext, read: &dyn Fn(&mut Launcher) -> String| {
            window.update(&mut page.cx, |view, _, _| read(view)).unwrap()
        };
        let draw = |page: &mut gpui::VisualTestContext| page.update(|window, cx| { let _ = window.draw(cx); });
        // From one place to another: the row, and how far right of the window's left edge.
        let drag = |page: &mut gpui::VisualTestContext, from: (f32, f32), to: (f32, f32)| {
            draw(page);
            let at = |(row, x): (f32, f32)| gpui::point(px(x), px(273. + 34. * row + 17.));
            page.simulate_mouse_down(at(from), MouseButton::Left, gpui::Modifiers::default());
            page.simulate_mouse_move(at(to), MouseButton::Left, gpui::Modifiers::default());
            page.simulate_mouse_up(at(to), MouseButton::Left, gpui::Modifiers::default());
            window.update(&mut page.cx, |view, _, _| {
                assert!(!view.log_dragging && !view.follow_logs);
                view.log_copy_text(true)
            }).unwrap()
        };
        // The message starts at 704.
        assert_eq!(drag(&mut page, (0., 700.), (0., 1230.)), "é 測定 [x] ok");
        assert_eq!(drag(&mut page, (0., 320.), (0., 1230.)), "[INFO] [06:00:02] [proxy] é 測定 [x] ok");
        assert_eq!(drag(&mut page, (2., 1230.), (0., 700.)), "é 測定 [x] ok\n[WARN] [mods] Second\n[INFO] Third");
        assert_eq!(drag(&mut page, (1., 700.), (2., 320.)), "Second\n");

        let click = |page: &mut gpui::VisualTestContext, button: &'static str| {
            draw(page);
            let bounds = page.debug_bounds(button).unwrap_or_else(|| panic!("{button} is not on the page"));
            page.simulate_click(bounds.center(), gpui::Modifiers::default());
            page.run_until_parked();
        };
        let hit = |view: &mut Launcher| {
            view.current_match.map_or("none".into(), |at| {
                let (row, range) = view.log_matches[at].clone();
                format!("{} of {}: {row} {}", at + 1, view.log_matches.len(), &log_row_text(&view.state.logs[row])[range])
            })
        };
        window.update(&mut page.cx, |view, _, cx| view.log_search.update(cx, |field, cx| field.set_text("PROXY".into(), cx))).unwrap();
        page.run_until_parked();
        assert_eq!(read(&mut page, &hit), "1 of 2: 0 proxy");
        click(&mut page, "log-previous-match");
        assert_eq!(read(&mut page, &hit), "2 of 2: 3 proxy");
        // The match stays the same one when the level still shows it; the selection goes.
        click(&mut page, "log-level-errors");
        assert_eq!(read(&mut page, &hit), "1 of 1: 3 proxy");
        assert_eq!(read(&mut page, &|view| format!("{:?}", view.selected_log_range())), "None");
        assert_eq!(read(&mut page, &|view| view.log_copy_text(false)), format!("[ERR] {long}"));
        click(&mut page, "log-level-warnings");
        assert_eq!(read(&mut page, &hit), "none");
        click(&mut page, "log-level-all");
        assert_eq!(read(&mut page, &hit), "1 of 2: 0 proxy");

        // A match far to the right comes into view, and the mouse still finds the right letters.
        let shift = |page: &mut gpui::VisualTestContext| {
            draw(page);
            window.update(&mut page.cx, |view, _, _| -f32::from(view.log_scroll.0.borrow().base_handle.offset().x)).unwrap()
        };
        assert_eq!(shift(&mut page), 0.);
        window.update(&mut page.cx, |view, _, cx| view.log_search.update(cx, |field, cx| field.set_text("the end".into(), cx))).unwrap();
        page.run_until_parked();
        assert!(shift(&mut page) > 400.);
        let end = drag(&mut page, (3., 720.), (3., 1246.));
        assert!(long.ends_with(&end) && end.starts_with(|ch| "far ".contains(ch)) && end.len() < 200, "{end}");
        assert_eq!(drag(&mut page, (3., 560.), (3., 1246.)), format!("[ERR] {long}"));
        click(&mut page, "log-latest");
        assert_eq!(shift(&mut page), 0.);
        assert_eq!(read(&mut page, &|view| view.follow_logs.to_string()), "true");
        click(&mut page, "clear-logs");
        assert_eq!(read(&mut page, &|view| format!("{} {}", view.state.logs.len(), view.search_visible)), "0 false");

        window.update(&mut page.cx, |_, window, _| window.remove_window()).unwrap();
        page.run_until_parked();
        drop(page);
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_match_in_the_columns_is_marked_there() {
        let text = log_row_text(&line("[06:00:02] [proxy] 測定 proxy"));
        let columns = log_columns(&text);
        let mut found = Vec::new();
        for needle in ["info", "06:00", "proxy", "] [", "y] 測"] {
            crate::log_search::SearchScratch::default().matches(&text, needle, |range| {
                let touched = |cell: Option<&std::ops::Range<usize>>| cell.is_some_and(|cell| LogColumns::touches(cell, &range));
                found.push((
                    touched(Some(&columns.level)),
                    touched(columns.time.as_ref()),
                    touched(columns.source.as_ref()),
                    columns.in_message(&range).map(|range| text[columns.message..][range].to_owned()),
                ));
            });
        }
        let message = |text: &str| Some(text.to_owned());
        assert_eq!(found, [
            (true, false, false, None),
            (false, true, false, None),
            (false, false, true, None),
            (false, false, false, message("proxy")),
            (true, true, false, None),
            (false, true, true, None),
            (false, false, true, message("測")),
        ]);
    }
}
