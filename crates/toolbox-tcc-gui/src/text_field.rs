//! The text box of all TCC windows: one line, in the colours and font of whatever it is placed in.
use crate::{theme, ui::u};
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, Bounds, ClipboardItem, ContentMask, Context,
    DispatchPhase, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle,
    KeyDownEvent, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, ShapedLine, TextRun,
    UTF16Selection, Window,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub enum TextEvent {
    Changed(String),
    /// Enter.
    Submit,
    /// Escape.
    Cancel,
}

pub struct TextField {
    pub focus: FocusHandle,
    pub text: String,
    placeholder: String,
    anchor: usize,
    cursor: usize,
    marked: Option<Range<usize>>,
    layout: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
    /// True while the left button is held after a click in the field, so
    /// moving the mouse extends the selection.
    selecting: bool,
    /// How far long text is scrolled left to keep the cursor in view.
    scroll: Pixels,
    numbers: bool,
    select_on_focus: bool,
}

impl EventEmitter<TextEvent> for TextField {}

impl TextField {
    pub fn new(placeholder: &str, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            text: String::new(),
            placeholder: placeholder.into(),
            anchor: 0,
            cursor: 0,
            marked: None,
            layout: None,
            bounds: None,
            selecting: false,
            scroll: px(0.),
            numbers: false,
            select_on_focus: false,
        }
    }
    /// Only digits can be typed or pasted.
    pub fn numbers(mut self) -> Self {
        self.numbers = true;
        self
    }
    /// The first click marks the whole text, so typing replaces it.
    pub fn select_on_focus(mut self) -> Self {
        self.select_on_focus = true;
        self
    }
    /// Take the keyboard, with the whole text marked.
    pub fn focus_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.anchor = 0;
        self.cursor = self.text.len();
        cx.notify();
    }
    /// Put in a text from elsewhere without telling anyone, unless it is being typed in.
    pub fn follow(&mut self, text: &str, window: &Window) {
        if self.text != text && !self.focus.is_focused(window) {
            self.text = text.into();
            self.anchor = 0;
            self.cursor = self.text.len();
            self.marked = None;
        }
    }
    fn allowed(&self, text: &str) -> String {
        text.chars()
            .filter(|c| !c.is_control() && (!self.numbers || c.is_ascii_digit()))
            .collect()
    }
    pub fn set_placeholder(&mut self, text: &str) {
        self.placeholder = text.into();
    }
    pub fn set_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.text = text;
        self.anchor = 0;
        self.cursor = self.text.len();
        self.marked = None;
        cx.emit(TextEvent::Changed(self.text.clone()));
        cx.notify();
    }
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }
    /// The text index nearest to a window x position, allowing for scrolling.
    fn index_at(&self, x: Pixels) -> usize {
        self.layout
            .as_ref()
            .zip(self.bounds)
            .map_or(self.text.len(), |(line, bounds)| {
                line.closest_index_for_x(x - bounds.left() + self.scroll)
                    .min(self.text.len())
            })
    }
    /// The word (or run of spaces or punctuation) around a text index.
    fn word_at(&self, index: usize) -> Range<usize> {
        self.text
            .split_word_bound_indices()
            .map(|(start, word)| start..start + word.len())
            .find(|range| range.contains(&index))
            .or_else(|| {
                self.text
                    .split_word_bound_indices()
                    .last()
                    .map(|(start, word)| start..start + word.len())
            })
            .unwrap_or(0..0)
    }
    fn mouse_down(
        &mut self,
        event: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self.focus.is_focused(window);
        self.focus.focus(window, cx);
        if self.select_on_focus && !focused && event.click_count == 1 {
            self.focus_all(window, cx);
            window.notify_text_selection_changed(&self.focus);
            return cx.stop_propagation();
        }
        let index = self.index_at(event.position.x);
        match event.click_count {
            2 => {
                let word = self.word_at(index);
                self.anchor = word.start;
                self.cursor = word.end;
                self.selecting = false;
            }
            count if count >= 3 => {
                self.anchor = 0;
                self.cursor = self.text.len();
                self.selecting = false;
            }
            _ => {
                if !event.modifiers.shift {
                    self.anchor = index;
                }
                self.cursor = index;
                self.selecting = true;
            }
        }
        window.notify_text_selection_changed(&self.focus);
        cx.stop_propagation();
        cx.notify();
    }
    fn to_utf16(&self, byte: usize) -> usize {
        self.text[..byte].encode_utf16().count()
    }
    fn from_utf16(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        for (index, ch) in self.text.char_indices() {
            if utf16 >= offset {
                return index;
            }
            utf16 += ch.len_utf16();
        }
        self.text.len()
    }
    fn utf8_range(&self, range: Range<usize>) -> Range<usize> {
        self.from_utf16(range.start)..self.from_utf16(range.end)
    }
    fn changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        window.notify_text_input_changed(&self.focus);
        cx.emit(TextEvent::Changed(self.text.clone()));
        cx.notify();
    }
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let control = event.keystroke.modifiers.control;
        match key {
            "a" if control => {
                self.anchor = 0;
                self.cursor = self.text.len();
            }
            "c" | "x" if control => {
                let range = self.selection();
                if !range.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(self.text[range].to_owned()));
                    if key == "x" {
                        self.replace_text_in_range(None, "", window, cx);
                    }
                }
            }
            "v" if control => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.replace_text_in_range(None, &text.replace(['\r', '\n'], " "), window, cx);
                }
            }
            "enter" => cx.emit(TextEvent::Submit),
            "escape" => cx.emit(TextEvent::Cancel),
            "backspace" | "delete" => {
                if self.selection().is_empty() {
                    self.anchor = if key == "backspace" {
                        self.text
                            .grapheme_indices(true)
                            .rev()
                            .find(|(i, _)| *i < self.cursor)
                            .map_or(0, |(i, _)| i)
                    } else {
                        self.text
                            .grapheme_indices(true)
                            .find(|(i, _)| *i > self.cursor)
                            .map_or(self.text.len(), |(i, _)| i)
                    };
                }
                self.replace_text_in_range(None, "", window, cx);
            }
            "left" | "right" | "home" | "end" => {
                let selection = self.selection();
                self.cursor = if !event.keystroke.modifiers.shift
                    && !selection.is_empty()
                    && matches!(key, "left" | "right")
                {
                    if key == "left" {
                        selection.start
                    } else {
                        selection.end
                    }
                } else {
                    match key {
                        "home" => 0,
                        "end" => self.text.len(),
                        "left" => self
                            .text
                            .grapheme_indices(true)
                            .rev()
                            .find(|(i, _)| *i < self.cursor)
                            .map_or(0, |(i, _)| i),
                        _ => self
                            .text
                            .grapheme_indices(true)
                            .find(|(i, _)| *i > self.cursor)
                            .map_or(self.text.len(), |(i, _)| i),
                    }
                };
                if !event.keystroke.modifiers.shift {
                    self.anchor = self.cursor;
                }
            }
            _ => return,
        }
        window.notify_text_selection_changed(&self.focus);
        cx.stop_propagation();
        cx.notify();
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.utf8_range(range);
        *actual = Some(self.to_utf16(range.start)..self.to_utf16(range.end));
        Some(self.text[range].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = self.selection();
        Some(UTF16Selection {
            range: self.to_utf16(range.start)..self.to_utf16(range.end),
            reversed: self.anchor > self.cursor,
        })
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.utf8_range(range);
        self.anchor = range.start;
        self.cursor = range.end;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|r| self.to_utf16(r.start)..self.to_utf16(r.end))
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.changed(window, cx);
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|r| self.utf8_range(r))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let text = &self.allowed(text);
        self.text.replace_range(range.clone(), text);
        self.cursor = range.start + text.len();
        self.anchor = self.cursor;
        self.marked = None;
        self.changed(window, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|r| self.utf8_range(r))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let text = &self.allowed(text);
        self.text.replace_range(range.clone(), text);
        self.marked = (!text.is_empty()).then_some(range.start..range.start + text.len());
        let utf16 = self.to_utf16(range.start);
        let end = utf16 + text.encode_utf16().count();
        let selected =
            selected.map(|r| self.utf8_range((utf16 + r.start).min(end)..(utf16 + r.end).min(end)));
        self.anchor = selected
            .as_ref()
            .map_or(range.start + text.len(), |r| r.start);
        self.cursor = selected.map_or(range.start + text.len(), |r| r.end);
        self.changed(window, cx);
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.layout.as_ref()?;
        let range = self.utf8_range(range);
        let left = bounds.left() - self.scroll;
        Some(Bounds::from_corners(
            point(left + line.x_for_index(range.start), bounds.top()),
            point(left + line.x_for_index(range.end), bounds.bottom()),
        ))
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.bounds?;
        Some(
            self.to_utf16(
                self.layout
                    .as_ref()?
                    .closest_index_for_x(p.x - bounds.left() + self.scroll),
            ),
        )
    }
}

impl Render for TextField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let paint_entity = entity.clone();
        div()
            .w_full()
            .h(u(22.))
            .track_focus(&self.focus)
            .cursor_text()
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let input = entity.read(cx);
                        let style = window.text_style();
                        let text: gpui::SharedString = if input.text.is_empty() {
                            input.placeholder.clone().into()
                        } else {
                            input.text.clone().into()
                        };
                        let run = TextRun {
                            len: text.len(),
                            font: style.font(),
                            color: if input.text.is_empty() {
                                theme::WHITE.a(0.2).into()
                            } else {
                                style.color
                            },
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let line = window.text_system().shape_line(
                            text,
                            style.font_size.to_pixels(window.rem_size()),
                            &[run],
                            None,
                        );
                        (line, bounds)
                    },
                    move |bounds, (line, _), window, cx| {
                        let input = paint_entity.read(cx);
                        window.handle_input(
                            &input.focus,
                            ElementInputHandler::new(bounds, paint_entity.clone()),
                            cx,
                        );
                        let focused = input.focus.is_focused(window);
                        let selection = input.selection();
                        let cursor_x = line.x_for_index(input.cursor);
                        // Keep the cursor in view when the text is wider than the field;
                        // show the start of the text when the field isn't focused.
                        let width = bounds.size.width;
                        let mut scroll = if focused { input.scroll } else { px(0.) };
                        if focused {
                            if cursor_x - scroll > width - px(2.) {
                                scroll = cursor_x - width + px(2.);
                            }
                            if cursor_x < scroll {
                                scroll = cursor_x;
                            }
                        }
                        let scroll = scroll.clamp(px(0.), (line.width - width + px(2.)).max(px(0.)));
                        let left = bounds.left() - scroll;
                        // In the middle of the field, whatever the text's size.
                        let top = bounds.top() + (bounds.size.height - window.line_height()) / 2.;
                        let mask = ContentMask {
                            bounds: Bounds::from_corners(
                                point(bounds.left(), bounds.top() - px(8.)),
                                point(bounds.right(), bounds.bottom() + px(8.)),
                            ),
                        };
                        window.with_content_mask(Some(mask), |window| {
                            if focused {
                                if selection.is_empty() {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(left + cursor_x, bounds.top() + px(2.)),
                                            size(px(1.), bounds.size.height - px(4.)),
                                        ),
                                        theme::WHITE,
                                    ));
                                } else {
                                    window.paint_quad(fill(
                                        Bounds::from_corners(
                                            point(
                                                left + line.x_for_index(selection.start),
                                                bounds.top() + px(2.),
                                            ),
                                            point(
                                                left + line.x_for_index(selection.end),
                                                bounds.bottom() - px(2.),
                                            ),
                                        ),
                                        theme::DEFENSIVE_STANCE.a(0.6),
                                    ));
                                }
                            }
                            let _ = line.paint(
                                point(left, top),
                                window.line_height(),
                                gpui::TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        });
                        // Dragging extends the selection, even past the field's edges.
                        let drag = paint_entity.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase != DispatchPhase::Bubble {
                                return;
                            }
                            drag.update(cx, |input, cx| {
                                if !input.selecting {
                                    return;
                                }
                                if event.pressed_button != Some(MouseButton::Left) {
                                    input.selecting = false;
                                    return;
                                }
                                let index = input.index_at(event.position.x);
                                if index != input.cursor {
                                    input.cursor = index;
                                    window.notify_text_selection_changed(&input.focus);
                                    cx.notify();
                                }
                            });
                        });
                        let release = paint_entity.clone();
                        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                release.update(cx, |input, _| input.selecting = false);
                            }
                        });
                        paint_entity.update(cx, |input, _| {
                            input.layout = Some(line);
                            input.bounds = Some(bounds);
                            input.scroll = scroll;
                        });
                    },
                )
                .w_full()
                .h_full(),
            )
    }
}
