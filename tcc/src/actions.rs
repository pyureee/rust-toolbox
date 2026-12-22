//! What TCC asks others to do: the game, the web, or the windows.
//! The rules only push these; the toolbox side carries them out.
use crate::enums::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Something to send to the game.
    Game(GameAction),
    /// A web request. The answer comes back as `Event::Http`.
    Http { id: u64, request: HttpRequest },
    /// Read one value from the game's data file. The answer comes back as `Event::Query`.
    Query { id: u64, path: String, arguments: Vec<String>, attribute: String },
    /// Do something in TCC's own windows or on the desktop.
    Ui(UiAction),
    /// A line for TCC's log.
    Log(String),
}
/// Everything the original's helper module could send to the game.
#[derive(Clone, Debug, PartialEq)]
pub enum GameAction {
    RequestPartyInfo { player_id: u32, server_id: u32 },
    ApplyToGroup { player_id: u32, server_id: u32 },
    FriendUser { name: String, message: String },
    UnfriendUser { name: String },
    UnfriendUserById { player_id: u32 },
    BlockUser { name: String, server_id: u32 },
    UnblockUser { name: String },
    SetInvitePower { server_id: u32, player_id: u32, can_invite: bool },
    DelegateLeader { server_id: u32, player_id: u32 },
    KickUser { server_id: u32, player_id: u32 },
    InspectUser { name: String, server_id: u32 },
    InspectUserByGameId { game_id: u64 },
    GroupInviteUser { name: String, raid: bool },
    GuildInviteUser { name: String },
    AcceptBrokerOffer { player_id: u32, listing_id: u32 },
    DeclineBrokerOffer { player_id: u32, listing_id: u32 },
    DeclineUserGroupApply { player_id: u32, server_id: u32 },
    PublicizeListing,
    RemoveListing,
    RequestListings { min_level: i32, max_level: i32 },
    RequestListingsPage { page: i32 },
    AskInteractive { server_id: u32, name: String },
    RequestExTooltip { item_uid: i64, owner: String },
    RequestNonDbItemInfo { item_id: u32 },
    RegisterListing { message: String, raid: bool },
    DisbandGroup,
    LeaveGroup,
    RequestListingCandidates,
    ForceSystemMessage { message: String },
    /// Run a toolbox chat command, as if typed after `/8`.
    Command(String),
    ReturnToLobby,
    ChatLink { data: String },
    ResetInstance,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HttpRequest {
    /// `GET`, `POST`, `PUT` or `PATCH`.
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum UiAction {
    Show(WindowId),
    Hide(WindowId),
    Toggle(WindowId),
    /// Open the settings at a page (0 = the first).
    SettingsPage(usize),
    /// Open the menu of a player next to the mouse.
    PlayerMenu,
    /// Bring the game window to the front.
    FocusGame,
    /// Type into the game as if pasted, with Enter around it when asked.
    TypeInGame { text: String, enter_first: bool, enter_after: bool },
    PressKey(crate::settings::HotKey),
    OpenUrl(String),
    Copy(String),
    /// Put the widgets in the middle, or read their places from the settings again.
    ResetPositions,
    ReloadPositions,
    /// Redraw every window.
    Refresh,
    Restart,
}

/// Every window TCC has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WindowId {
    Cooldowns, Character, Boss, Buffs, Group, Class, CivilUnrest, FloatingButton, NotificationArea, Flight, PerfMonitor,
    LootDistribution, Lfg, Dashboard, Settings, SkillConfig, SelfAbnormalConfig, GroupAbnormalConfig, SystemMessagesConfig,
    LfgFilterConfig, LootFilterConfig, DungeonEdit, NewDungeon, LaurelSelection, MergedInventory, PlayerMenu, MessageBox,
    Welcome, Splash, Fubh, FriendMessage, Moongourd,
    /// A chat window, counted from 0 as in the settings.
    Chat(usize),
    /// The settings of that chat window.
    ChatSettings(usize),
}
impl WindowId {
    /// The game overlays that hide and dim together.
    pub const WIDGETS: &'static [WindowId] = &[
        Self::Cooldowns, Self::Character, Self::Boss, Self::Buffs, Self::Group, Self::Class, Self::CivilUnrest,
        Self::FloatingButton, Self::NotificationArea, Self::Flight, Self::PerfMonitor, Self::LootDistribution,
    ];
}

/// A question for the player (TCC's message box). Answers arrive as `Event::Answer`.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    /// Who asked and about what, e.g. `("group.disband", 0)`.
    pub tag: &'static str,
    pub data: u64,
    pub title: String,
    pub text: String,
    pub kind: MessageBoxType,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer { Ok, Yes, No, Cancel }
