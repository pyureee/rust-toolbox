//! What a chat message is made of. The rules in `chat` build these, the chat windows draw them.
use crate::{enums::*, settings::TabInfo};

#[derive(Clone, Debug, PartialEq)]
pub struct ChatMessage {
    /// Never used twice in one run.
    pub id: u64,
    pub channel: ChatChannel,
    /// When it arrived, in ms since 1970.
    pub time: i64,
    /// As it came from the game, tags included.
    pub raw: String,
    /// Without tags; what filters look at.
    pub plain: String,
    pub author: String,
    /// The author as shown; may differ from the real name.
    pub shown_author: String,
    pub author_game_id: u64,
    pub author_player_id: u32,
    pub author_server_id: u32,
    pub contains_player_name: bool,
    pub is_gm: bool,
    pub pieces: Vec<Piece>,
    pub translation: Option<Box<ChatMessage>>,
    pub body: Body,
}
impl Default for ChatMessage {
    fn default() -> Self {
        Self { id: 0, channel: ChatChannel::Say, time: 0, raw: String::new(), plain: String::new(), author: String::new(), shown_author: String::new(),
            author_game_id: 0, author_player_id: 0, author_server_id: 0, contains_player_name: false, is_gm: false, pieces: vec![], translation: None,
            body: Body::Text }
    }
}
impl ChatMessage {
    /// What to show first and what under it, as a translation is shown (`DisplayedLines`, `SecondaryLines`).
    pub fn sides(&self, mode: TranslationMode) -> (&ChatMessage, Option<&ChatMessage>) {
        match self.translation.as_deref() {
            None => (self, None),
            Some(translation) if mode == TranslationMode::MergedTranslationFirst => (translation, Some(self)),
            Some(translation) => (self, Some(translation)),
        }
    }
    /// Whether it asks for the player's attention.
    pub fn is_important(&self) -> bool { self.contains_player_name || self.channel == ChatChannel::ReceivedWhisper }
}
/// Messages that are more than text.
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Text,
    /// Someone offers to buy or sell through the broker (`BrokerChatMessage`).
    Broker { player_id: u32, listing_id: u32, item: Vec<Piece>, amount: i64, seller_price: Money, offered_price: Money, handled: bool },
    /// Someone wants to join the party (`ApplyMessage`).
    Apply { player_id: u32, server_id: u32, class: Class, level: i16, handled: bool },
    /// A listing published in chat (`LfgMessage`); its details are in `lfg::find`.
    Lfg { author_id: u32, server_id: u32 },
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Piece {
    pub kind: PieceKind,
    pub text: String,
    /// `RRGGBB`, or empty for the channel's own colour.
    pub color: String,
    /// The size asked for by the message; `None` for the size from the settings.
    pub size: Option<i32>,
    /// Starts on a new line.
    pub new_line: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub enum PieceKind {
    #[default] Text,
    /// Clicking sends this link to the game (item, quest, map point, achievement).
    Link(String),
    Url(String),
    Icon(String),
    Emoji(String),
    Money(Money),
    /// Marks where the translation begins.
    TranslationMark,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Money { pub gold: i64, pub silver: i64, pub copper: i64 }
impl Money { pub fn new(copper: i64) -> Self { Self { gold: copper / 10_000, silver: copper / 100 % 100, copper: copper % 100 } } }
impl std::fmt::Display for Money {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let parts = [(self.gold, "g"), (self.silver, "s"), (self.copper, "c")];
        f.write_str(&parts.iter().filter(|(n, _)| *n != 0).map(|(n, unit)| format!("{n}{unit}")).collect::<Vec<_>>().join(" "))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrivateChannel { pub id: u32, pub name: String, pub joined: bool }
/// An LFG entry shown on top of the chat window (`Lfg`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lfg {
    pub id: u32, pub server_id: u32, pub name: String, pub message: String, pub raid: bool, pub dungeon: String, pub members: i32,
    pub refreshed: i64,
}
/// What a chat window shows now. Its saved part is `settings.chat_windows_settings` at the same index.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowState {
    pub current_tab: usize,
    pub paused: bool,
    pub collapsed: bool,
    pub visible: bool,
    pub mouse_over: bool,
    /// The last message or touch, for fading out.
    pub last_active: i64,
    pub tabs: Vec<TabState>,
    /// It would be collapsed if the settings allowed that; `collapsed` is what to show.
    pub wants_collapse: bool,
    /// What is open next to the window now.
    pub popup: Option<Popup>,
    /// A tab is being dragged over its tabs and would land here.
    pub drop_here: bool,
}
/// The small windows a chat window opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popup {
    Settings,
    /// The messages that mention the player, of this tab.
    Important(usize),
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabState {
    /// Numbers of messages that mention the player and were not looked at yet.
    pub important: Vec<u64>,
    pub pinned: Option<u64>,
    /// The lowest message shown while scrolled up; `None` at the newest one.
    pub scroll: Option<u64>,
    /// The number of the settings window that is open for it (`WindowId::ChatSettings`).
    pub settings: Option<usize>,
}
/// Whether a tab shows a message (`Tab.Filter`).
pub fn shows(tab: &TabInfo, message: &ChatMessage) -> bool {
    fn allows<T: PartialEq<U>, U>(shown: &[T], hidden: &[T], value: U) -> bool {
        (shown.is_empty() || shown.iter().any(|x| *x == value)) && !hidden.iter().any(|x| *x == value)
    }
    if !allows(&tab.showed_channels, &tab.hidden_channels, message.channel) || !allows(&tab.showed_authors, &tab.hidden_authors, message.author.as_str()) { return false; }
    if tab.showed_keywords.is_empty() && tab.hidden_keywords.is_empty() { return true; }
    let text = message.plain.to_lowercase();
    let has = |words: &[String]| words.iter().any(|word| text.contains(&word.to_lowercase()));
    (tab.showed_keywords.is_empty() || has(&tab.showed_keywords)) && !has(&tab.hidden_keywords)
}
