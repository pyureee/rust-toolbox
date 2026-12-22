//! One line of the chat (`ChatMessageControl`): time, channel, author and what was said, or an offer, an application, a party.
use crate::{draw, hub, theme::{self, Color}, ui::*};
use chrono::{Local, TimeZone};
use gpui::{prelude::*, *};
use std::{cell::RefCell, rc::Rc, sync::Arc};
use toolbox_tcc::{chat::{self, tabs, windows, Body, ChatMessage, Money, Piece, PieceKind}, game, lfg, player_menu, ChatChannel, Class, GameAction, Tcc,
    TranslationMode, UiAction, WindowId};

/// The link under the mouse: its message and what a click sends. All its words are underlined together.
type Hovered = Rc<RefCell<Option<(u64, String)>>>;
/// Where messages are drawn and what the mouse is on there. One per view.
#[derive(Clone, Default)]
pub struct Look { pub window: usize, pub hovered: Hovered }
/// How much of a text's height the lines overlap (`Margin="0 0 0 -3"` of the pieces).
const OVERLAP: f32 = 3.;
/// The height Noto Sans takes for a text size.
fn text_height(size: f32) -> f32 { size * 1.362 }
/// No message is lower than this, so a window never has to draw more than what fits.
pub fn least_height(font: f32) -> f32 { (text_height(font) + 2.).max(15.) + 1. }

/// `MegaphoneChannelLabelTemplate` and the sign of `TranslationIndicator`.
fn sign(svg: &'static [u8]) -> Img { img(Arc::new(Image::from_bytes(ImageFormat::Svg, svg.to_vec()))).flex_none() }
const MEGAPHONE: &[u8] = include_bytes!("megaphone.svg");
const TRANSLATE: &[u8] = include_bytes!("translate.svg");

pub fn message(t: &Tcc, m: &ChatMessage, look: &Look) -> Stateful<Div> {
    let font = t.settings.font_size.max(1) as f32;
    let (shown, second) = m.sides(t.settings.translation_mode);
    let content = match (&m.body, m.channel) {
        (Body::Lfg { author_id, server_id }, _) => party(t, m, (*author_id, *server_id), font, look),
        (Body::Broker { .. }, _) => offer(m, font, look),
        (Body::Apply { class, level, .. }, _) => application(t, m, *class, *level),
        (Body::Text, _) => said(m, shown, second.is_some(), font, look),
    };
    div().id(("message", m.id)).group(group(m)).flex().flex_none().mx(u(2.)).mb(u(1.)).min_w_0()
        .child(header(t, m, font)).child(content)
}
fn group(m: &ChatMessage) -> SharedString { format!("message {}", m.id).into() }

// ---- the part in front (`ChatMessageHeader`)
fn header(t: &Tcc, m: &ChatMessage, font: f32) -> Div {
    let color = theme::channel(m.channel);
    let lit = if m.contains_player_name { theme::GOLD } else { theme::BLACK };
    let s = &t.settings;
    div().relative().flex().flex_none().items_start().rounded(u(1.)).bg(lit.a(0.35))
        .when(s.show_timestamp, |row| row.child(div().mx(u(4.)).my(u(2.)).text_size(u(11.)).line_height(u(15.)).whitespace_nowrap().text_color(color.a(0.8)).child(time(m.time, s.chat_timestamp_seconds))))
        .when(s.show_channel, |row| row.child(channel(t, m.channel)))
        .child(author(m, font, color))
        .child(div().absolute().top_0().bottom_0().right_0().w(u(1.)).bg(lit.a(0.8)))
}
fn time(ms: i64, seconds: bool) -> String {
    Local.timestamp_millis_opt(ms).single().map_or(String::new(), |time| time.format(if seconds { "%H:%M:%S" } else { "%H:%M" }).to_string())
}
/// `ChannelLabelDataTemplateSelector`.
fn channel(t: &Tcc, channel: ChatChannel) -> Div {
    let place = div().w(u(42.)).flex_none().flex().justify_center().overflow_hidden();
    let arrow = |points, color: Color| draw::polygon(points, color.a(0.7)).size(u(12.));
    match channel {
        ChatChannel::SentWhisper => place.pt(u(5.)).child(arrow(&[(0.5, 0.25), (0.5, 0.), (1., 0.5), (0.5, 1.), (0.5, 0.75), (0., 0.75), (0., 0.25)], theme::CHAT_WHISPER)),
        ChatChannel::ReceivedWhisper => place.pt(u(5.)).child(arrow(&[(0.5, 0.25), (0.5, 0.), (0., 0.5), (0.5, 1.), (0.5, 0.75), (1., 0.75), (1., 0.25)], Color::rgb(0xFFA500))),
        ChatChannel::Megaphone => place.pt(u(5.)).child(sign(MEGAPHONE).opacity(0.7).size(u(12.))),
        _ => place.pt(u(2.)).child(div().text_size(u(11.)).line_height(u(15.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().text_color(theme::channel(channel).a(0.5))
            .child(game::channel_name(t, channel))),
    }
}
/// `AuthorLabelTemplateSelector`: these are said by the game, whoever they name.
fn by_the_game(m: &ChatMessage) -> bool {
    use ChatChannel::*;
    matches!(m.channel, System | Damage | Notify | Event | Error | Group | GuildNotice | Deathmatch | ContractAlert | GroupAlerts | Loot | Exp | Money | Emote | TCC | Death
        | Ress | Quest | Friend | SystemDefault | WorldBoss | MysteryMerchant | Laurel | Guardian) || m.author == "System" || m.author.trim().is_empty()
}
fn author(m: &ChatMessage, font: f32, color: Color) -> Stateful<Div> {
    let place = div().id("author").flex_none().mx(u(2.)).my(u(1.));
    let place = if m.author == "System" || matches!(m.channel, ChatChannel::Twitch | ChatChannel::Private8) { place } else {
        let (name, server) = (m.author.clone(), m.author_server_id);
        place.on_mouse_down(MouseButton::Right, press(move |t| {
            let server = if server != 0 { server } else { t.game.server.id };
            player_menu::open(t, &name, server, 0, Class::None);
        }))
    };
    if by_the_game(m) {
        // Its box is as high as the square with its margin, and the square stands on a corner.
        return place.w(u(13.)).pt(u(((text_height(font) - 7.) / 2.).max(5.) - 1.5)).child(draw::rhomb_box(color.a(0.5), theme::TRANSPARENT, 0.).w(u(9.9)).h(u(9.9)).ml(u(1.5)));
    }
    place.row().px(u(3.)).font_family(NOTO).text_size(u(font)).line_height(u(text_height(font))).whitespace_nowrap().text_color(color.a(0.9)).cursor_pointer()
        .hover(|s| s.text_color(color.mix(theme::WHITE, 0.45)))
        .child(m.shown_author.clone())
        .when(m.is_gm, |s| s.child(div().ml(u(5.)).rounded_full().glow(theme::GOLD.a(0.6), 10.).child(icon("Star", theme::GOLD).size(u(12.)))))
}

// ---- text (`DefaultMessageBody`)
fn said(m: &ChatMessage, shown: &ChatMessage, translated: bool, font: f32, look: &Look) -> Div {
    let (id, window) = (m.id, look.window);
    let copied: String = m.pieces.iter().map(|piece| piece.text.as_str()).collect();
    let small = |name: &'static str, picture: &'static str, tip: &'static str| {
        div().id(name).size(u(18.)).mx(u(3.)).center().rounded_full().bg(theme::REVAMP_DARK_BACKGROUND.a(0.8)).cursor_pointer().opacity(0.6).hover(|s| s.opacity(1.)).tip(tip)
            .child(icon(picture, theme::WHITE).size(u(12.)))
    };
    div().relative().flex_1().min_w_0().col().justify_center().pl(u(5.)).pt(u(OVERLAP / 2.)).pb(u(5. - OVERLAP / 2.))
        .child(lines(shown, m, translated, font, Some(look)))
        // Only on the message under the mouse (`IsMouseOver`).
        .child(div().absolute().top_0().bottom_0().right_0().row().invisible().group_hover(group(m), |s| s.visible())
            .child(small("pin", "Pin", "Pin/Unpin").on_mouse_down(MouseButton::Left, press(move |t| windows::toggle_pin(t, window, id))))
            .child(small("copy", "Copy", "Copy text to clipboard").on_mouse_down(MouseButton::Left, press(move |t| t.ui(UiAction::Copy(copied.clone()))))))
}
/// The text of a message, wrapped word by word as in the original (`WrapPanel`), so icons and money sit between the words.
/// Without a `look` nothing in it can be clicked, as in the popup of a translation.
fn lines(shown: &ChatMessage, m: &ChatMessage, translated: bool, font: f32, look: Option<&Look>) -> Div {
    let color = theme::channel(m.channel);
    let mut rows: Vec<Vec<AnyElement>> = vec![vec![]];
    for (index, piece) in shown.pieces.iter().enumerate() {
        if piece.new_line && index > 0 { rows.push(vec![]); }
        if let Some(row) = rows.last_mut() { words(row, index, piece, color, m.id, font, look); }
    }
    if let Some(row) = rows.last_mut().filter(|_| translated) { row.push(translation_mark(m.id, font).into_any_element()); }
    div().col().font_family(NOTO).children(rows.into_iter().map(|row| {
        div().flex().flex_wrap().items_center().min_h(u(text_height(font) - OVERLAP)).children(row)
    }))
}
fn words(row: &mut Vec<AnyElement>, index: usize, piece: &Piece, channel: Color, id: u64, font: f32, look: Option<&Look>) {
    let color = Color::parse(&piece.color).unwrap_or(channel);
    let size = piece.size.map_or(font, |size| size as f32);
    let word = |text: &str| {
        // Only what may be wider than the window is broken inside.
        let word = div().flex_none().text_size(u(size)).line_height(u(text_height(size) - OVERLAP)).text_color(color).child(SharedString::from(text.to_owned()));
        if text.len() > 24 { word.max_w_full().min_w_0() } else { word.whitespace_nowrap() }
    };
    let (sent, act): (&str, Rc<dyn Fn(&mut Tcc)>) = match &piece.kind {
        PieceKind::Icon(name) => return row.push(game_icon(name).size(u(24.)).rounded_full().mr(u(3.)).mb(u(-OVERLAP)).into_any_element()),
        PieceKind::Money(money) => return row.push(coins(*money, size).into_any_element()),
        PieceKind::TranslationMark => return,
        PieceKind::Text | PieceKind::Emoji(_) => return row.extend(piece.text.split_inclusive(' ').map(|text| word(text).into_any_element())),
        PieceKind::Link(link) => { let data = link.clone(); (link, Rc::new(move |t| t.send(GameAction::ChatLink { data: data.clone() }))) }
        PieceKind::Url(url) => { let url = url.clone(); (&piece.text, Rc::new(move |t| t.ui(UiAction::OpenUrl(url.clone())))) }
    };
    let Some(look) = look else { return row.extend(piece.text.split_inclusive(' ').map(|text| word(text).into_any_element())) };
    let key = (id, sent.to_owned());
    let lit = look.hovered.borrow().as_ref() == Some(&key);
    for (at, text) in piece.text.split_inclusive(' ').enumerate() {
        let (act, hovered, key) = (act.clone(), look.hovered.clone(), key.clone());
        row.push(word(text).id(("word", index * 1000 + at)).relative().cursor_pointer()
            .when(lit, |s| s.child(div().absolute().left_0().right_0().bottom_0().h(u(2.)).bg(color)))
            .on_hover(move |inside, window, _| {
                let mut hovered = hovered.borrow_mut();
                if *inside { *hovered = Some(key.clone()); } else if hovered.as_ref() == Some(&key) { *hovered = None; }
                window.refresh();
            })
            .on_mouse_down(MouseButton::Left, press(move |t| act(t))).into_any_element());
    }
}
/// `MoneyMessagePieceControl`.
fn coins(money: Money, size: f32) -> Div {
    let coin = |amount: i64, color: Color| (amount != 0).then(|| div().row().mx(u(2.)).child(div().whitespace_nowrap().text_color(color).child(grouped(amount)))
        .child(div().size(u(11.)).ml(u(1.)).mr(u(2.)).rounded_full().bg(color).border_1().border_color(theme::BLACK.a(0.6))));
    div().row().flex_none().font_family(NOTO).text_size(u(size)).line_height(u(text_height(size) - OVERLAP))
        .children(coin(money.gold, theme::GOLD)).children(coin(money.silver, theme::SILVER)).children(coin(money.copper, theme::COPPER))
}
/// `1,234,567`.
fn grouped(number: i64) -> String {
    let digits = number.unsigned_abs().to_string();
    let mut out = String::from(if number < 0 { "-" } else { "" });
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 { out.push(','); }
        out.push(digit);
    }
    out
}

/// `TranslationIndicator`: the other language appears while the mouse is on it.
fn translation_mark(id: u64, font: f32) -> Stateful<Div> {
    div().id("translation").flex_none().center().h(u(font)).ml(u(3.)).px(u(4.)).py(u(1.)).rounded(u(5.)).bg(theme::WHITE.a(0.07))
        .child(sign(TRANSLATE).opacity(0.6).size(u(font - 2.)))
        .tip_bare(move |t| chat::find(t, id).map_or_else(|| div().into_any_element(), |m| translation(t, m).into_any_element()))
}
pub fn translation(t: &Tcc, m: &ChatMessage) -> Div {
    let font = t.settings.font_size.max(1) as f32;
    let title = if t.settings.translation_mode == TranslationMode::MergedTranslationFirst { "Original message" } else { "Translated message" };
    div().max_w(u(300.)).p(u(10.)).rounded(u(5.)).bg(theme::REVAMP_DARKER_BACKGROUND).border_1().border_color(theme::REVAMP_BORDER).glow(theme::BLACK.a(0.4), 15.).col()
        .child(div().row().mb(u(2.)).text_size(u(12.)).child(title).child(sign(TRANSLATE).opacity(0.2).size(u(12.)).ml(u(4.))))
        .child(div().h(px(1.)).bg(theme::WHITE.a(0.13)))
        .children(m.sides(t.settings.translation_mode).1.map(|other| lines(other, m, false, font, None).mt(u(4. + OVERLAP / 2.))))
}

// ---- a party looking for members (`LfgBody`)
fn party(t: &Tcc, m: &ChatMessage, leader: (u32, u32), font: f32, look: &Look) -> Div {
    let listing = chat::listing_of(t, m);
    let linked = listing.map(|listing| (listing.leader_id, listing.server_id));
    let key = (m.id, String::new());
    let lit = look.hovered.borrow().as_ref() == Some(&key);
    let hovered = look.hovered.clone();
    let players = listing.map(|listing| &listing.players[..]).filter(|players| !players.is_empty() && players.len() <= 7);
    div().flex_1().min_w_0().row()
        .child(div().id("party").relative().min_w_0().ml(u(4.)).cursor_pointer().font_family(NOTO).text_size(u(font)).line_height(u(text_height(font))).text_color(theme::CHAT_SYSTEM_FRIEND)
            .child(SharedString::from(m.raw.clone()))
            .when(lit, |s| s.child(div().absolute().left_0().right_0().bottom_0().h(u(2.)).bg(theme::CHAT_SYSTEM_FRIEND)))
            .on_hover(move |inside, window, _| {
                let mut hovered = hovered.borrow_mut();
                if *inside { *hovered = Some(key.clone()); } else if hovered.as_ref() == Some(&key) { *hovered = None; }
                window.refresh();
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                let open = hub::is_open(cx, WindowId::Lfg);
                hub::with(cx, |t| {
                    if linked.is_some() {
                        t.lfg.last_clicked = linked;
                        if open { lfg::request_list(t) } else { t.ui(UiAction::Show(WindowId::Lfg)) }
                    }
                    lfg::request(t, leader.0, leader.1);
                });
            }))
        .children(players.map(|players| div().flex_none().row().mx(u(5.)).px(u(3.)).rounded(u(10.)).bg(theme::WHITE.a(0.07)).children(players.iter().enumerate().map(|(at, user)| {
            let (name, server) = (user.name.clone(), user.server_id);
            div().id(("member", at)).w(u(18.)).h(u(12.)).center().opacity(0.6).hover(|s| s.opacity(1.)).tip(user.name.clone())
                .child(icon(&format!("Class{}", user.class.name()), theme::class(user.class)).size(u(12.)))
                .on_mouse_down(MouseButton::Right, press(move |t| player_menu::open(t, &name, server, 0, Class::None)))
        }))))
}

// ---- someone wants to join (`ApplyBody`)
fn application(t: &Tcc, m: &ChatMessage, class: Class, level: i16) -> Div {
    let Body::Apply { player_id, server_id, handled, .. } = m.body else { return div() };
    let (id, name, inspected, raid) = (m.id, m.author.clone(), m.author.clone(), t.game.group.is_raid);
    let label = |text: &'static str, picture: &'static str| div().id(text).row().mx(u(2.)).px(u(10.)).rounded(u(2.)).bg(theme::REVAMP_BORDER.a(0.36)).hover(|s| s.bg(theme::REVAMP_BORDER.a(0.72)))
        .cursor_pointer().text_size(u(12.)).child(icon(picture, theme::WHITE).size(u(10.))).child(div().mx(u(4.)).whitespace_nowrap().child(text));
    div().flex().flex_none().ml(u(2.))
        .child(div().row().px(u(6.)).rounded(u(2.)).bg(theme::BLACK.a(0.47)).child(icon(&format!("Class{}", class.name()), theme::WHITE).size(u(12.)).mr(u(3.)))
            .child(div().text_size(u(13.)).text_color(theme::WHITE.a(0.67)).child(level.to_string())))
        .child(label("ACCEPT", "Confirm").on_mouse_down(MouseButton::Left, press(move |t| if !handled {
            t.send(GameAction::GroupInviteUser { name: name.clone(), raid });
            chat::set_handled(t, id);
        })))
        .child(label("INSPECT", "Eye").on_mouse_down(MouseButton::Left, press(move |t| t.send(GameAction::InspectUser { name: inspected.clone(), server_id }))))
        .child(label("DECLINE", "Close").on_mouse_down(MouseButton::Left, press(move |t| if !handled {
            t.send(GameAction::DeclineUserGroupApply { player_id, server_id });
            chat::set_handled(t, id);
        })))
}

// ---- an offer through the broker (`BrokerOfferBody`)
fn offer(m: &ChatMessage, font: f32, look: &Look) -> Div {
    let Body::Broker { player_id, listing_id, ref item, amount, seller_price, offered_price, handled } = m.body else { return div() };
    let (id, color) = (m.id, theme::channel(m.channel));
    let mut first: Vec<AnyElement> = vec![];
    let about = Piece { text: format!("Offer for {amount} "), ..Piece::default() };
    for (index, piece) in std::iter::once(&about).chain(item).enumerate() { words(&mut first, index, piece, color, m.id, font, Some(look)); }
    let row = |name: &'static str, price: Money| div().row().h(u(19.)).child(div().w(u(100.)).mx(u(5.)).text_size(u(14.)).whitespace_nowrap().text_color(color).child(name)).child(coins(price, font));
    let label = |text: &'static str, picture: &'static str, back: Color, front: Color| div().id(text).row().h(u(19.)).pr(u(6.)).rounded(u(10.)).bg(back.a(0.33)).hover(|s| s.bg(back.a(0.5)))
        .cursor_pointer().text_size(u(12.)).child(icon(picture, front).size(u(19.))).child(div().mx(u(2.)).child(text));
    div().flex_1().min_w_0().mx(u(3.)).font_family(NOTO)
        .child(div().flex().flex_wrap().items_center().pt(u(OVERLAP / 2.)).pb(u(2. + OVERLAP / 2.)).children(first))
        .child(div().flex()
            .child(div().col().child(row("Starting price", seller_price)).child(row("Offered price", offered_price)))
            .child(div().id("answers").col().ml(u(4.)).font_family(FONT)
                // The list stands still while the mouse is here, so the click hits the right offer.
                .on_hover(move |inside, _, cx| { let inside = *inside; hub::with(cx, |t| if inside { tabs::hold(t, id) } else { tabs::jump(t) }); })
                .child(label("ACCEPT", "CheckCircle", theme::GREEN, theme::GREEN).on_mouse_down(MouseButton::Left, press(move |t| {
                    t.send(GameAction::AcceptBrokerOffer { player_id, listing_id });
                    tabs::jump(t);
                })))
                .child(label("DECLINE", "RemoveCircle", Color::rgb(0xFF5555), theme::HP).on_mouse_down(MouseButton::Left, press(move |t| if !handled {
                    t.send(GameAction::DeclineBrokerOffer { player_id, listing_id });
                    chat::set_handled(t, id);
                    tabs::jump(t);
                })))))
}

/// Grows a new message to its height (`AnimateChatMessages`).
pub struct Growing { content: AnyElement, part: f32 }
/// `part`: 0 is flat, 1 is the whole height.
pub fn growing(content: impl IntoElement, part: f32) -> Growing { Growing { content: content.into_any_element(), part } }
impl IntoElement for Growing { type Element = Self; fn into_element(self) -> Self { self } }
impl Element for Growing {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        // Close enough: a message mostly has one line, and it is whole a quarter of a second later.
        let natural = self.content.layout_as_root(size(AvailableSpace::Definite(window.viewport_size().width), AvailableSpace::MaxContent), window, cx);
        let mut style = Style::default();
        style.size = size(relative(1.).into(), (natural.height * self.part).into());
        style.flex_shrink = 0.;
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.content.layout_as_root(size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::MaxContent), window, cx);
        window.with_content_mask(Some(ContentMask { bounds }), |window| self.content.prepaint_at(bounds.origin, window, cx));
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| self.content.paint(window, cx));
    }
}
