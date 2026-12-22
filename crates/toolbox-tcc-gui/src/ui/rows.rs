//! The lines of the settings window: name on the left, control on the right (`CheckboxSetting`, `ValueSetting`, `SelectionSetting`,
//! `FieldSetting`, `HotkeySetting`), its headers, buttons and tooltips.
use super::*;
use crate::text_field::{TextEvent, TextField};
use std::ops::RangeInclusive;
use toolbox_tcc::{interop::hotkeys, Class, HotKey, Tcc};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_MENU, VK_SHIFT};

// ---- tooltips
/// A piece of a tooltip: plain, coloured, or coloured and bold.
#[derive(Clone, Copy)]
pub enum Word { P(&'static str), C(Color, &'static str), B(Color, &'static str) }
pub const WARN: Color = Color::rgb(0xFF8C00);
pub const HINT: Color = Color::rgb(0x5599FF);
/// A tooltip in the settings' own style, for `.tip_bare(note(200., &[P("...")]))`.
pub fn note(width: f32, words: &'static [Word]) -> impl Fn(&mut Tcc) -> AnyElement + 'static {
    move |_| {
        let (mut text, mut marks) = (String::new(), vec![]);
        for word in words {
            let from = text.len();
            let (part, color, bold) = match *word { Word::P(part) => (part, None, false), Word::C(color, part) => (part, Some(color), false), Word::B(color, part) => (part, Some(color), true) };
            text += part;
            if let Some(color) = color {
                marks.push((from..text.len(), HighlightStyle { color: Some(color.into()), font_weight: bold.then_some(FontWeight::BOLD), ..Default::default() }));
            }
        }
        note_box(width, StyledText::new(text).with_highlights(marks))
    }
}
fn note_box(width: f32, content: impl IntoElement) -> AnyElement {
    div().m(px(5.)).p(px(10.)).max_w(px(width + 20.)).rounded(px(5.)).bg(theme::REVAMP_BACKGROUND).border_1().border_color(theme::REVAMP_BORDER).drop_shadow()
        .text_color(Color::rgb(0xD3D3D3)).child(content).into_any_element()
}

// ---- headers and buttons
/// A named part of a page with a line under its name (`SectionHeaderTemplate`).
pub fn section(title: impl Into<SharedString>) -> Div {
    div().col().flex_none().h(u(35.)).child(div().row().flex_1().mx(u(10.)).text_color(theme::WHITE.a(0.5)).child(title.into()))
        .child(div().h(px(1.)).mr(u(5.)).bg(theme::WHITE.a(0.3)))
}
/// `ClassHeaderTemplate`.
pub fn class_section(class: Class) -> Div {
    let line = || div().h(px(1.)).bg(theme::WHITE.a(0.2));
    div().row().flex_none().mx(u(10.)).my(u(8.)).child(line().w(u(20.))).child(icon(&format!("Class{}", class.name()), theme::WHITE.a(0.2)).ml(u(5.)).size(u(15.)))
        .child(div().m(u(5.)).text_color(theme::WHITE.a(0.2)).child(class.name())).child(line().flex_1())
}
/// `SettingsButton`; `mark` is the icon a link has in front.
pub fn action_button(id: impl Into<ElementId>, text: impl Into<SharedString>, mark: &str, color: Color, enabled: bool) -> Stateful<Div> {
    let mark = (!mark.is_empty()).then(|| icon(mark, theme::BLACK.a(0.87)).size(u(16.)));
    div().id(id).relative().flex_none().row().when(mark.is_none(), |s| s.justify_center()).gap(u(5.)).h(u(24.)).ml(u(35.)).mr(u(7.)).my(u(5.)).px(u(10.)).rounded(u(12.))
        .bg(color).drop_shadow().text_color(theme::BLACK.a(0.87)).font_weight(FontWeight::SEMIBOLD).cursor_pointer()
        .child(hover_fade("light", 150, |part| div().cover().rounded(u(12.)).bg(theme::WHITE.a(0.15 * part))))
        .active(|s| s.opacity(0.7)).children(mark).child(text.into())
        .when(!enabled, |s| s.opacity(0.3).child(div().cover().occlude()))
}

// ---- rows
type Set<T> = Rc<dyn Fn(T, &mut Tcc)>;
enum What {
    Tick(bool, Set<bool>),
    Value { value: f64, range: RangeInclusive<f64>, whole: bool, set: Set<f64> },
    Choice(Select),
    Text(String, Set<String>),
    Key { key: HotKey, modifiers: bool, clash: Option<SharedString>, set: Set<HotKey> },
}
/// One line of a settings page.
#[derive(IntoElement)]
pub struct Line { id: ElementId, name: SharedString, what: What, enabled: bool, tip: Option<Rc<dyn Fn(&mut Tcc) -> AnyElement>> }
fn line(name: impl Into<SharedString>, what: What) -> Line { let name = name.into(); Line { id: name.clone().into(), name, what, enabled: true, tip: None } }
/// On or off; the whole row takes the click.
pub fn tick_row(name: impl Into<SharedString>, on: bool, set: impl Fn(bool, &mut Tcc) + 'static) -> Line { line(name, What::Tick(on, Rc::new(set))) }
/// A number with a slider. It can be typed too; a double click on the slider makes it 1.
pub fn value_row(name: impl Into<SharedString>, value: f64, range: RangeInclusive<f64>, set: impl Fn(f64, &mut Tcc) + 'static) -> Line {
    line(name, What::Value { value, range, whole: false, set: Rc::new(set) })
}
/// The same for whole numbers.
pub fn number_row(name: impl Into<SharedString>, value: i64, range: RangeInclusive<i64>, set: impl Fn(i64, &mut Tcc) + 'static) -> Line {
    line(name, What::Value { value: value as f64, range: *range.start() as f64..=*range.end() as f64, whole: true, set: Rc::new(move |value, t| set(value as i64, t)) })
}
/// One of several; a click anywhere on the row opens the list.
pub fn choice_row<T: Copy + PartialEq + 'static>(name: impl Into<SharedString>, value: T, all: &'static [T], label: fn(T) -> &'static str, set: impl Fn(T, &mut Tcc) + 'static) -> Line {
    line(name, What::Choice(select_enum("list", value, all, label, set).fit()))
}
pub fn text_row(name: impl Into<SharedString>, text: &str, set: impl Fn(String, &mut Tcc) + 'static) -> Line { line(name, What::Text(text.into(), Rc::new(set))) }
/// A key combination: click, press the keys. Ctrl is always part of it unless `modifiers` are off; a right click clears it.
/// `clash` names another command with the same keys.
pub fn key_row(name: impl Into<SharedString>, key: HotKey, modifiers: bool, clash: Option<SharedString>, set: impl Fn(HotKey, &mut Tcc) + 'static) -> Line {
    line(name, What::Key { key, modifiers, clash, set: Rc::new(set) })
}
impl Line {
    pub fn enabled(mut self, on: bool) -> Self { self.enabled &= on; self }
    pub fn note(self, words: &'static [Word]) -> Self { self.note_wide(200., words) }
    pub fn note_wide(mut self, width: f32, words: &'static [Word]) -> Self { self.tip = Some(Rc::new(note(width, words))); self }
}
impl RenderOnce for Line {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id.clone();
        let mut tip = self.tip;
        let row = div().id(id.clone()).relative().row().h(u(35.)).w_full().flex_none().child(row_glow("glow"));
        // Icons were planned for these rows but none was ever set: only their place is there.
        let name = div().ml(u(37.)).mr(u(5.)).text_color(theme::WHITE.a(0.72)).child(self.name);
        let row = match self.what {
            What::Tick(on, set) => row.cursor_pointer().child(name.flex_1().min_w_0()).child(tick(on).mr(u(7.)))
                .on_click(move |_, _, cx| hub::with(cx, |t| set(!on, t))),
            What::Value { value, range, whole, set } => {
                let (min, max) = (*range.start(), *range.end());
                let slide = { let set = set.clone(); move |value: f64, _: &mut Window, cx: &mut App| hub::with(cx, |t| set(rounded(value, whole), t)) };
                let one = { let set = set.clone(); move |event: &ClickEvent, _: &mut Window, cx: &mut App| if event.click_count() == 2 { hub::with(cx, |t| set(1., t)) } };
                let typed: Set<String> = Rc::new(move |text, t| if let Some(value) = typed_value(&text, min, max, whole) { set(value, t) });
                let field = editor((id.clone(), "typed"), &shown(value), false, typed, window, cx);
                let width = text_width(&field.read(cx).text, window) / unit(window) + 4.;
                row.child(name.flex_1().min_w_0()).child(div().flex_none().w(u(width.clamp(16., 120.))).mr(u(5.)).pt(u(2.5)).text_color(theme::WHITE).child(field))
                    .child(slider((id.clone(), "slider"), value, range, if whole { 1. } else { 0.01 }, 100., slide).on_click(one).mr(u(7.)))
            }
            What::Choice(mut select) => {
                let popup = window.use_keyed_state((id.clone(), "popup"), cx, |_, _| Popup::default());
                select.popup = Some(popup.clone());
                row.cursor_pointer().child(name.flex_1().min_w_0()).child(div().mr(u(7.)).child(select)).on_click(move |click, _, cx| popup.update(cx, |popup, cx| popup.toggle(click, cx)))
            }
            What::Text(text, set) => {
                let field = editor((id.clone(), "text"), &text, true, set, window, cx);
                if !text.is_empty() { tip = Some(Rc::new(move |_| note_box(300., div().text_color(theme::WHITE.a(0.6)).child(text.clone())))); }
                row.child(name.flex_none()).child(div().flex_1().min_w_0().mx(u(7.)).px(u(5.)).h(u(27.)).pt(u(2.5)).row().overflow_hidden().bg(theme::WHITE.a(0.067)).text_color(theme::WHITE).child(field))
            }
            What::Key { key, modifiers, clash, set } => {
                let state = window.use_keyed_state((id.clone(), "keys"), cx, KeyBox::new);
                let (focus, focused) = state.update(cx, |state, _| {
                    (state.set, state.modifiers) = (Some(set.clone()), modifiers);
                    (state.focus.clone(), state.focus.is_focused(window))
                });
                let (down, up, other) = (state.clone(), state.clone(), state);
                if let Some(clash) = &clash {
                    let text = format!("Also used for \"{clash}\". Only one of them will react.");
                    tip = Some(Rc::new(move |_| note_box(200., div().text_color(WARN).child(text.clone()))));
                }
                row.child(name.flex_1().min_w_0()).child(div().id("box").track_focus(&focus).flex_none().center().w(u(155.)).h(u(25.)).mr(u(7.)).cursor_pointer()
                    .bg(theme::WHITE.a(0.067)).border_2().border_color(if focused { Color::rgb(0xFFA500) } else { theme::TRANSPARENT })
                    .text_color(if clash.is_some() { WARN } else { theme::WHITE.a(0.33) }).child(key.to_string())
                    .on_key_down(move |event, window, cx| { cx.stop_propagation(); down.update(cx, |keys, cx| keys.changed(event.keystroke.key == "enter", window, cx)); })
                    .on_key_up(move |_, window, cx| { cx.stop_propagation(); up.update(cx, |keys, cx| keys.changed(false, window, cx)); })
                    .on_modifiers_changed(move |_, window, cx| other.update(cx, |keys, cx| keys.changed(false, window, cx)))
                    .on_mouse_down(MouseButton::Right, move |_, _, cx| { cx.stop_propagation(); hub::with(cx, |t| set(HotKey::NONE, t)); }))
            }
        };
        match tip.filter(|_| self.enabled) { Some(tip) => row.tip_bare(move |t| tip(t)), None => row }.when(!self.enabled, |s| s.opacity(0.3).child(div().cover().occlude()))
    }
}

/// The tick of a settings row: a filled square with the tick cut out, fading in.
pub fn tick(on: bool) -> Div {
    const TICK: &[(f32, f32)] = &[(0.4167, 0.7083), (0.2083, 0.5), (0.2671, 0.4408), (0.4167, 0.5904), (0.7329, 0.2742), (0.7917, 0.3333)];
    div().flex_none().relative().size(u(18.)).child(fade("tick", on, 200, |part| {
        let square = || div().absolute().top(u(2.)).left(u(2.)).size(u(14.)).rounded(u(1.5));
        div().cover().child(square().border(px(1.5)).border_color(theme::SILVER.a(1. - part)))
            .child(div().cover().opacity(part).child(square().bg(theme::DEFENSIVE_STANCE)).child(crate::draw::polygon(TICK, theme::REVAMP_DARKER_BACKGROUND).cover()))
    }))
}

// ---- typed values
fn rounded(value: f64, whole: bool) -> f64 { if whole { value.round() } else { (value * 100.).round() / 100. } }
/// As the row shows it: at most two decimals.
fn shown(value: f64) -> String { rounded(value, false).to_string() }
/// What was typed, kept in range; `None` when it is no number.
fn typed_value(text: &str, min: f64, max: f64, whole: bool) -> Option<f64> {
    let value = text.trim().replace(',', ".").parse::<f64>().ok().filter(|value| value.is_finite())?;
    Some(if whole { value.round() } else { value }.clamp(min, max))
}
fn text_width(text: &str, window: &mut Window) -> f32 {
    let style = window.text_style();
    let run = TextRun { len: text.len(), font: style.font(), color: style.color, background_color: None, underline: None, strikethrough: None };
    let size = style.font_size.to_pixels(window.rem_size());
    window.text_system().shape_line(SharedString::from(text.to_owned()), size, &[run], None).width.into()
}
/// A text field that shows a setting while nobody types in it.
struct Editor { field: Entity<TextField>, shown: String, live: bool, /** Something was typed that is not handed on yet. */ typed: bool, set: Set<String> }
/// `live`: hand on every change, otherwise only the finished text (Enter, or a click elsewhere).
fn editor(id: impl Into<ElementId>, text: &str, live: bool, set: Set<String>, window: &mut Window, cx: &mut App) -> Entity<TextField> {
    let state = window.use_keyed_state(id, cx, |window, cx| {
        let field = cx.new(|cx| TextField::new("", cx));
        let focus = field.read(cx).focus.clone();
        cx.subscribe_in(&field, window, |this: &mut Editor, field, event, window, cx| match event {
            TextEvent::Changed(text) => {
                if field.read(cx).focus.is_focused(window) { this.typed = true; if this.live && *text != this.shown { this.hand_on(text.clone(), cx); } }
                cx.notify();
            }
            TextEvent::Submit => window.blur(cx),
            TextEvent::Cancel => { this.typed &= this.live; window.blur(cx); }
        }).detach();
        cx.on_blur(&focus, window, |this, _, cx| {
            let text = this.field.read(cx).text.clone();
            if std::mem::take(&mut this.typed) && text != this.shown { this.hand_on(text, cx); }
            cx.notify();
        }).detach();
        Editor { field, shown: String::new(), live, typed: false, set: set.clone() }
    });
    state.update(cx, |this, cx| {
        (this.set, this.shown) = (set, text.to_owned());
        let field = this.field.read(cx);
        // The field loses the keyboard before what was typed in it is handed on: until then it keeps its text.
        if field.text != text && !this.typed && !field.focus.is_focused(window) { this.field.update(cx, |field, cx| field.set_text(text.to_owned(), cx)); }
        this.field.clone()
    })
}
impl Editor {
    fn hand_on(&mut self, text: String, cx: &mut App) { let set = self.set.clone(); hub::with(cx, |t| set(text, t)); }
}

// ---- key combinations
/// Listens for a combination while it has the keyboard; meanwhile no shortcut works.
struct KeyBox { focus: FocusHandle, held: Vec<u32>, modifiers: bool, set: Option<Set<HotKey>> }
impl KeyBox {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        cx.on_focus(&focus, window, |_, _, cx| { hub::with(cx, |t| hotkeys::pause(t, true)); cx.notify(); }).detach();
        cx.on_blur(&focus, window, |this, _, cx| { this.held.clear(); hub::with(cx, |t| hotkeys::pause(t, false)); cx.notify(); }).detach();
        Self { focus, held: vec![], modifiers: true, set: None }
    }
    /// A key went down or up (`UpdateValue`). Which ones are held comes from Windows: GPUI names keys, but shortcuts are saved as numbers.
    fn changed(&mut self, done: bool, window: &mut Window, cx: &mut App) {
        if done { self.held.clear(); return window.blur(cx); }
        let down = |key: u32| unsafe { GetKeyState(key as i32) } < 0;
        follow(&mut self.held, (8..=254).filter(|key| !is_modifier(*key) && down(*key)).collect());
        let modifiers = self.modifiers.then(|| (down(VK_SHIFT as u32), down(VK_MENU as u32)));
        if let (Some(key), Some(set)) = (combination(&self.held, modifiers), self.set.clone()) { hub::with(cx, |t| set(key, t)); }
    }
}
fn is_modifier(key: u32) -> bool { matches!(key, 16..=18 | 91 | 92 | 160..=165) }
/// Keep the keys in the order they were pressed.
fn follow(held: &mut Vec<u32>, down: Vec<u32>) {
    held.retain(|key| down.contains(key));
    for key in down { if !held.contains(&key) { held.push(key); } }
}
/// The first key held, with Ctrl and whatever of `(shift, alt)` is held too; `None` for modifiers leaves all of them out.
fn combination(held: &[u32], modifiers: Option<(bool, bool)>) -> Option<HotKey> {
    let modifier = modifiers.map_or(0, |(shift, alt)| HotKey::CONTROL | if shift { HotKey::SHIFT } else { 0 } | if alt { HotKey::ALT } else { 0 });
    held.first().map(|key| HotKey::new(*key, modifier))
}

#[cfg(test)]
mod tests {
    use super::{combination, follow, is_modifier, rounded, shown, typed_value};
    use crate::ui::thumb;
    use toolbox_tcc::HotKey;
    #[test]
    fn typed_values_stay_in_range_and_nonsense_is_ignored() {
        assert_eq!(typed_value("0.75", 0., 1., false), Some(0.75));
        assert_eq!(typed_value(" 0,5 ", 0., 1., false), Some(0.5));
        assert_eq!((typed_value("7", 0., 3., false), typed_value("-7", -4., 4., false)), (Some(3.), Some(-4.)));
        assert_eq!(typed_value("12.6", 1., 30., true), Some(13.));
        assert_eq!((typed_value("", 0., 1., false), typed_value("abc", 0., 1., false), typed_value("NaN", 0., 1., false)), (None, None, None));
    }
    #[test]
    fn values_show_at_most_two_decimals() {
        assert_eq!([1., 0.1 + 0.2, 0.123456, 2147483647.].map(shown), ["1", "0.3", "0.12", "2147483647"]);
        assert_eq!((rounded(4.49, true), rounded(0.12999, false)), (4., 0.13));
    }
    #[test]
    fn the_first_key_held_counts_and_ctrl_is_always_there() {
        let mut held = vec![];
        follow(&mut held, vec![]);
        assert_eq!(combination(&held, Some((true, true))), None);
        follow(&mut held, vec![75]);
        follow(&mut held, vec![65, 75]);
        assert_eq!(combination(&held, Some((false, false))), Some(HotKey::new(75, HotKey::CONTROL)));
        assert_eq!(combination(&held, Some((true, true))), Some(HotKey::new(75, HotKey::CONTROL | HotKey::SHIFT | HotKey::ALT)));
        follow(&mut held, vec![65]);
        assert_eq!(combination(&held, None), Some(HotKey::new(65, 0)));
        assert!(is_modifier(17) && is_modifier(164) && !is_modifier(34));
    }
    #[test]
    fn the_scroll_bar_shows_where_the_view_is() {
        assert_eq!(thumb(100., 0., 0.), None);
        assert_eq!(thumb(100., 100., 0.), Some((50., 0.)));
        assert_eq!(thumb(100., 100., 100.), Some((50., 50.)));
        assert_eq!(thumb(100., 9900., 9900.), Some((24., 76.)));
    }
}
