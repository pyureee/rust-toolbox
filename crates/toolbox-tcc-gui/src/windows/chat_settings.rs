//! What one chat tab shows and hides (`ChatSettingsWindow`, `TabSettingControl`). Every change is seen in the chat at once.
use crate::{dialog::*, hub, text_field::{TextEvent, TextField}, theme, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{chat::{tabs, windows}, settings::TabInfo, ChatChannel, Tcc, WindowId};

/// The lists of words of a tab: which one, its title, what it does.
const WORDS: [(fn(&mut TabInfo) -> &mut Vec<String>, &str, &str); 4] = [
    (|tab| &mut tab.showed_authors, "Displayed authors", "Authors to display in this tab. All other authors will be excluded."),
    (|tab| &mut tab.showed_keywords, "Displayed keywords", "Keywords to display in this tab."),
    (|tab| &mut tab.hidden_authors, "Hidden authors", "Authors to hide from this tab"),
    (|tab| &mut tab.hidden_keywords, "Hidden keywords", "Keywords to hide from this tab"),
];
const CHANNELS: [(fn(&mut TabInfo) -> &mut Vec<ChatChannel>, &str, &str); 2] = [
    (|tab| &mut tab.showed_channels, "Displayed channels", "Channels to display in this tab. All other channels will be excluded."),
    (|tab| &mut tab.hidden_channels, "Hidden channels", "Channels to hide from this tab"),
];

pub struct View {
    number: usize,
    name: Entity<TextField>,
    /// The boxes for new words, in the order of `WORDS`.
    words: [Entity<TextField>; 4],
    /// "Delete tab" was pressed; it goes once the window has faded out.
    delete: bool,
}
impl Dialog for View {
    const TITLE: &'static str = "Chat tab settings";
    fn new(id: WindowId, window: &mut Window, cx: &mut Context<Sheet<Self>>) -> Self {
        let number = if let WindowId::ChatSettings(number) = id { number } else { 0 };
        let name = cx.new(|cx| TextField::new("Tab name", cx));
        cx.subscribe(&name, move |_, _, event, cx| if let TextEvent::Changed(text) = event {
            let text = text.clone();
            hub::with(cx, |t| tabs::rename(t, number, &text));
        }).detach();
        let words = std::array::from_fn(|at| {
            let (list, title, _) = WORDS[at];
            let field = cx.new(|cx| TextField::new(if title.ends_with("authors") { "New author..." } else { "New keyword..." }, cx));
            cx.subscribe(&field, move |_, field, event, cx| if let TextEvent::Submit = event {
                let text = field.read(cx).text.trim().to_owned();
                hub::with(cx, |t| if !text.is_empty() { tabs::edit(t, number, |tab| add(list(tab), text)) });
                field.update(cx, |field, cx| field.set_text(String::new(), cx));
            }).detach();
            // What was not confirmed with Enter is dropped.
            let focus = field.read(cx).focus.clone();
            let left = field.downgrade();
            cx.on_blur(&focus, window, move |_, _, cx| { let _ = left.update(cx, |field, cx| field.set_text(String::new(), cx)); }).detach();
            field
        });
        Self { number, name, words, delete: false }
    }
    fn closed(&mut self, cx: &mut Context<Sheet<Self>>) {
        let (number, delete) = (self.number, std::mem::take(&mut self.delete));
        hub::with(cx, |t| {
            let edited = tabs::edited(t, number);
            tabs::settings_closed(t, number);
            if let Some((index, at)) = edited.filter(|_| delete) { tabs::remove(t, index, at); }
        });
    }
    fn render(&mut self, t: &mut Tcc, window: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        let tab = tabs::edited(t, self.number).and_then(|(index, at)| t.settings.chat_windows_settings.get(index)?.tabs.get(at).cloned());
        let Some(mut tab) = tab else {
            // The tab was closed in its chat window.
            let id = WindowId::ChatSettings(self.number);
            cx.defer(move |cx| if hub::is_open(cx, id) { hub::hide(id, cx); });
            return card().w(u(650.)).h(u(35.)).into_any_element();
        };
        self.name.update(cx, |field, _| field.follow(&tab.name, window));
        let number = self.number;
        let [left, right] = [0, 1].map(|side| {
            let (channels, title, tip) = CHANNELS[side];
            div().flex_1().min_w_0().col().m(u(5.)).p(u(5.)).rounded(u(5.)).bg(theme::REVAMP_DARKER_BACKGROUND).border_1().border_color(theme::REVAMP_BORDER)
                .child(heading(title, tip, picker(("channel", side), move |channel, t| tabs::edit(t, number, |tab| add(channels(tab), channel)))))
                .child(entries(("channels", side), channels(&mut tab).iter().map(|channel| {
                    let channel = *channel;
                    (channel.label().into(), theme::channel(channel), Box::new(move |t: &mut Tcc| tabs::edit(t, number, |tab| channels(tab).retain(|other| *other != channel))) as _)
                }).collect()))
                .children((side * 2..side * 2 + 2).flat_map(|at| {
                    let (list, title, tip) = WORDS[at];
                    let field = div().w(u(150.)).px(u(5.)).rounded(u(2.)).bg(theme::WHITE.a(0.07)).child(self.words[at].clone());
                    let words = list(&mut tab).iter().map(|word| {
                        let gone = word.clone();
                        (word.clone().into(), theme::WHITE, Box::new(move |t: &mut Tcc| tabs::edit(t, number, |tab| list(tab).retain(|other| *other != gone))) as _)
                    }).collect();
                    [separator(), heading(title, tip, field), entries(("words", at), words)]
                }))
        });
        card().w(u(650.))
            .child(div().row().flex_none().h(u(35.)).pr(u(5.)).bg(theme::REVAMP_DARK_BACKGROUND).cursor_move()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.start_drag()))
                .child(icon("Tera", theme::WHITE.a(0.4)).size(u(20.)).mx(u(7.)))
                .child(div().flex_1().text_size(u(15.)).text_color(theme::WHITE.a(0.6)).child(Self::TITLE))
                .child(icon_button("close", "Close", 25., theme::WHITE).on_click(cx.listener(|this, _, _, cx| this.close(cx)))))
            .child(div().col().mx(u(10.)).mb(u(10.))
                .child(div().id("name").row().mx(u(5.)).mt(u(8.)).mb(u(3.)).text_size(u(14.)).tip("Tab name").child(icon("Pen", theme::WHITE.a(0.3)).size(u(15.)).mr(u(6.)))
                    .child(div().flex_1().border_b_1().border_color(theme::WHITE.a(0.13)).child(self.name.clone())))
                .child(div().flex().items_start().child(left).child(right))
                .child(div().row().justify_center().mt(u(5.)).child(div().id("delete").px(u(10.)).py(u(5.)).rounded(u(14.)).bg(theme::HP).drop_shadow().cursor_pointer()
                    .hover(|s| s.bg(theme::HP.mix(theme::WHITE, 0.15))).font_weight(FontWeight::SEMIBOLD).child("Delete tab")
                    .on_click(cx.listener(|this, _, _, cx| { this.dialog.delete = true; this.close(cx); })))))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, _: &str) {
        t.settings.chat_windows_settings = vec![windows::new_window(0.1, 0.5, windows::default_tabs())];
        windows::sync(t);
        tabs::open_settings(t, 0, 1);
        t.settings.chat_windows_settings[0].tabs[1] = TabInfo {
            name: "Guild and friends".into(),
            showed_channels: vec![ChatChannel::Guild, ChatChannel::GuildNotice, ChatChannel::Party, ChatChannel::SentWhisper, ChatChannel::ReceivedWhisper],
            hidden_channels: vec![ChatChannel::Trade, ChatChannel::Global],
            showed_authors: vec![], hidden_authors: vec!["Goldseller".into(), "Another.long.name.of.someone".into(), "Spammer".into()],
            showed_keywords: vec!["lfm".into()], hidden_keywords: vec!["wts".into(), "wtb".into()],
        };
    }
}
fn add<T: PartialEq>(list: &mut Vec<T>, new: T) { if !list.contains(&new) { list.push(new); } }
fn heading(title: &'static str, tip: &'static str, control: impl IntoElement) -> Div {
    div().row().flex_none().h(u(30.)).child(div().id(title).flex_1().ml(u(5.)).text_color(theme::WHITE.a(0.8)).child(title).tip(tip)).child(control)
}
fn separator() -> Div { div().flex_none().w(u(50.)).h(px(1.)).mx(u(5.)).my(u(4.)).bg(theme::WHITE.a(0.13)) }
type Remove = Box<dyn Fn(&mut Tcc)>;
/// What is on a list, in two columns. Nothing is drawn for an empty one.
fn entries(id: (&'static str, usize), entries: Vec<(SharedString, theme::Color, Remove)>) -> Div {
    let some = !entries.is_empty();
    div().when(some, |s| s.child(div().id(id).flex().flex_wrap().my(u(3.)).p(u(5.)).rounded(u(5.)).bg(theme::WHITE.a(0.07)).children(entries.into_iter().enumerate().map(|(at, (name, color, remove))| {
        div().w(relative(0.5)).h(u(20.)).row().child(icon_button(at, "Close", 16., theme::HP).on_click(act(remove)))
            .child(div().flex_1().min_w_0().ml(u(3.)).truncate().text_color(color).child(name))
    }))))
}
/// The list of all channels; picking one adds it.
fn picker(id: (&'static str, usize), picked: impl Fn(ChatChannel, &mut Tcc) + Clone + 'static) -> ChannelPicker { ChannelPicker { id: id.into(), picked: std::rc::Rc::new(picked) } }
#[derive(IntoElement)]
struct ChannelPicker { id: ElementId, picked: std::rc::Rc<dyn Fn(ChatChannel, &mut Tcc)> }
impl RenderOnce for ChannelPicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = window.use_keyed_state(self.id.clone(), cx, |_, _| false);
        let (is_open, toggle) = (*open.read(cx), open.clone());
        div().id(self.id).flex_none().w(u(150.)).h(u(22.)).px(u(6.)).row().justify_end().cursor_pointer().rounded(u(2.)).bg(theme::Color::argb(0x1199AAAA))
            .hover(|s| s.bg(theme::WHITE.a(0.13))).child(icon("DownArrow", theme::WHITE.a(0.6)).size(u(8.)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| toggle.update(cx, |open, cx| { *open = !*open; cx.notify(); }))
            .when(is_open, |s| {
                let close = open.clone();
                s.child(deferred(anchored().snap_to_window_with_margin(px(12.)).child(div().id("list").occlude().w(u(180.)).max_h(u(320.)).overflow_y_scroll().rounded(u(4.)).py(u(3.))
                    .bg(theme::DEFAULT_BACKGROUND).border_1().border_color(theme::WHITE.a(0.1)).drop_shadow()
                    .on_mouse_down_out(move |_, _, cx| close.update(cx, |open, cx| { *open = false; cx.notify(); }))
                    .children(ChatChannel::ALL.iter().enumerate().map(|(at, channel)| {
                        let (channel, picked, open) = (*channel, self.picked.clone(), open.clone());
                        div().id(at).row().px(u(8.)).py(u(3.)).cursor_pointer().hover(|s| s.bg(theme::WHITE.a(0.08)))
                            .child(div().size(u(12.)).mr(u(6.)).rounded_full().bg(theme::channel(channel))).child(div().text_color(theme::WHITE.a(0.53)).child(channel.label()))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                open.update(cx, |open, cx| { *open = false; cx.notify(); });
                                hub::with(cx, |t| picked(channel, t));
                            })
                    })))).with_priority(10))
            })
    }
}
