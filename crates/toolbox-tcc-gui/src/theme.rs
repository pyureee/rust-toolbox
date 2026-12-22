//! TCC's colours, straight from its `Colors.xaml` and `Brushes.xaml`.
use gpui::{linear_color_stop, linear_gradient, Background, Fill, Hsla, Rgba};
use toolbox_tcc::{enums::*, Class};

/// A colour as `0xRRGGBBAA`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub u32);
impl Color {
    pub const fn rgb(rgb: u32) -> Self { Self(rgb << 8 | 0xFF) }
    /// WPF writes the see-through part first: `argb(0xDD222233)` is `#dd222233`.
    pub const fn argb(argb: u32) -> Self { Self(argb << 8 | argb >> 24) }
    /// The same colour, this much of it (0 to 1).
    pub fn a(self, opacity: f32) -> Self { Self(self.0 & 0xFFFF_FF00 | ((self.0 & 0xFF) as f32 * opacity.clamp(0., 1.)).round() as u32) }
    /// A mix: 0 is `self`, 1 is `other`.
    pub fn mix(self, other: Self, part: f32) -> Self {
        let part = part.clamp(0., 1.);
        let channel = |shift: u32| {
            let (a, b) = ((self.0 >> shift & 0xFF) as f32, (other.0 >> shift & 0xFF) as f32);
            ((a + (b - a) * part).round() as u32) << shift
        };
        Self(channel(24) | channel(16) | channel(8) | channel(0))
    }
    /// `RRGGBB` or `#RRGGBB`, as chat messages write it.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim_start_matches('#');
        (text.len() <= 6 && !text.is_empty()).then(|| u32::from_str_radix(text, 16).ok()).flatten().map(Self::rgb)
    }
}
impl From<Color> for Rgba { fn from(color: Color) -> Rgba { gpui::rgba(color.0) } }
impl From<Color> for Hsla { fn from(color: Color) -> Hsla { gpui::rgba(color.0).into() } }
impl From<Color> for Fill { fn from(color: Color) -> Fill { Fill::Color(Hsla::from(color).into()) } }
impl From<Color> for Background { fn from(color: Color) -> Background { Hsla::from(color).into() } }

pub const TRANSPARENT: Color = Color(0);
pub const WHITE: Color = Color(0xFFFF_FFFF);
pub const BLACK: Color = Color(0x0000_00FF);
pub const CARD_DARK: Color = Color::rgb(0x424245);
pub const BACKGROUND_DARK: Color = Color::rgb(0x2A2A30);
pub const DEFAULT_BACKGROUND: Color = Color::rgb(0x222228);
pub const TOOLTIP: Color = Color::rgb(0x404040);
pub const REVAMP_BACKGROUND: Color = Color::rgb(0x2C313B);
pub const REVAMP_DARK_BACKGROUND: Color = Color::rgb(0x233147);
pub const REVAMP_DARKER_BACKGROUND: Color = Color::rgb(0x101216);
pub const REVAMP_BORDER: Color = Color::rgb(0x515B65);
pub const TERA_RESTYLE_PANEL: Color = Color::rgb(0x10141E);
pub const TERA_RESTYLE_BORDER: Color = Color::rgb(0x627088);
pub const TERA_RESTYLE_BORDER_LIGHT: Color = Color::rgb(0x96ABCE);
pub const CLASS_GLOW: Color = Color::rgb(0x55CCFF);
pub const MAIN: Color = Color::rgb(0xA1C8DD);
pub const GREEN: Color = Color::rgb(0x00A561);
pub const LIGHT_GREEN: Color = Color::rgb(0x55FF77);
pub const DARK_GREEN: Color = Color::rgb(0x234842);
pub const TWITCH: Color = Color::rgb(0x975EFF);
pub const WEEKLY: Color = Color::rgb(0x2F9952);
pub const DAILY: Color = Color::rgb(0x42B0F4);
pub const MARKS: Color = Color::rgb(0xAAAADD);
pub const GUARDIAN: Color = Color::rgb(0xFFC896);
pub const ENCHANT_LOW: Color = Color::rgb(0xFF713C);
pub const ENCHANT_HIGH: Color = Color::rgb(0xFF4500);
pub const HP: Color = Color::rgb(0xFF3333);
pub const HP_LIGHT: Color = Color::rgb(0xFAA089);
pub const MP: Color = Color::rgb(0x054AAD);
pub const MP_LIGHT: Color = Color::rgb(0x0AB8F6);
pub const HP_DEBUFF: Color = Color::rgb(0x9C04BD);
pub const HP_DEBUFF_LIGHT: Color = Color::rgb(0xB24CC8);
pub const RUNEMARK: Color = Color::rgb(0xFFE3BD);
pub const MAX_RUNEMARK: Color = Color::rgb(0xFF98BB);
pub const FIRE: Color = Color::rgb(0xFF695A);
pub const FIRE_LIGHT: Color = Color::rgb(0xFFB2A5);
pub const ICE: Color = Color::rgb(0x73D6FE);
pub const ICE_LIGHT: Color = Color::rgb(0xADE7FF);
pub const ARCANE: Color = Color::rgb(0xD68AFF);
pub const ARCANE_LIGHT: Color = Color::rgb(0xE7D7FF);
pub const RAGE: Color = Color::rgb(0xE0713B);
pub const RAGE_LIGHT: Color = Color::rgb(0xEFE3C6);
pub const RAGE_DARK: Color = Color::rgb(0xA55129);
pub const WILLPOWER: Color = Color::rgb(0x49D0E7);
pub const WILLPOWER_LIGHT: Color = Color::rgb(0xC5FAF6);
pub const GOLD: Color = Color::rgb(0xFFB033);
pub const SILVER: Color = Color::rgb(0x708090);
pub const COPPER: Color = Color::rgb(0xBE6F4D);
pub const ASSAULT_STANCE: Color = Color::rgb(0xFF264B);
pub const ASSAULT_STANCE_LIGHT: Color = Color::rgb(0xFFDDE3);
pub const ASSAULT_STANCE_DARK: Color = Color::rgb(0xB51933);
pub const DEFENSIVE_STANCE: Color = Color::rgb(0x2381A3);
pub const DEFENSIVE_STANCE_LIGHT: Color = Color::rgb(0xD6F4FF);
pub const DEFENSIVE_STANCE_DARK: Color = Color::rgb(0x1A617A);
pub const SNIPER_EYE: Color = Color::rgb(0x38BDE5);
pub const DPS_ROLE: Color = Color::rgb(0xff694a);
pub const HEALER_ROLE: Color = Color::rgb(0x8BDB83);
pub const TANK_ROLE: Color = Color::rgb(0x32B3E2);
pub const IGNIDRAX: Color = Color::rgb(0xFF894A);
pub const TERRADRAX: Color = Color::rgb(0xFFCB76);
pub const AQUADRAX: Color = Color::rgb(0xDFF7FF);
pub const UMBRADRAX: Color = Color::rgb(0xAA1E1E);
pub const TIER1_DUNGEON: Color = Color::rgb(0x88D9F7);
pub const TIER2_DUNGEON: Color = Color::rgb(0x3BDB83);
pub const TIER3_DUNGEON: Color = Color::rgb(0xFCB06F);
pub const TIER4_DUNGEON: Color = Color::rgb(0xFC946F);
pub const TIER5_DUNGEON: Color = Color::rgb(0xFC6F6F);
pub const MOONGOURD_BACKGROUND: Color = Color::rgb(0x34495E);
pub const MOONGOURD_DARK_BACKGROUND: Color = Color::rgb(0x2A3F54);
pub const MOONGOURD_HEADER: Color = Color::rgb(0x3B5167);
pub const MOONGOURD_ACCENT: Color = Color::rgb(0x26B99A);
pub const MOONGOURD_FADED_ACCENT: Color = Color::rgb(0x1B9190);
pub const ABNORMALITY_BUFF: Color = Color::rgb(0x3F9FFF);
pub const ABNORMALITY_STUN: Color = Color::rgb(0xFF0000);
pub const ABNORMALITY_DEBUFF: Color = Color::rgb(0x8FF442);
pub const ABNORMALITY_DOT: Color = Color::rgb(0x9842F4);
pub const ITEM_COMMON: Color = Color::rgb(0xFFFFFF);
pub const ITEM_UNCOMMON: Color = Color::rgb(0x4DCB30);
pub const ITEM_RARE: Color = Color::rgb(0x009ED9);
pub const ITEM_SUPERIOR: Color = Color::rgb(0xEEBE00);
pub const ITEM_HEROIC: Color = Color::rgb(0xF28730);
pub const TOOLBOX: Color = Color::rgb(0x5980FF);
pub const CHAT_SAY: Color = Color::rgb(0xFFFFFF);
pub const CHAT_PARTY: Color = Color::rgb(0x33B7FA);
pub const CHAT_GUILD: Color = Color::rgb(0x00E974);
pub const CHAT_AREA: Color = Color::rgb(0xA1A1E6);
pub const CHAT_TRADE: Color = Color::rgb(0xC07A81);
pub const CHAT_GREET: Color = Color::rgb(0x999999);
pub const CHAT_PARTY_NOTICE: Color = Color::rgb(0x8EFFFF);
pub const CHAT_RAID_NOTICE: Color = Color::rgb(0xF28730);
pub const CHAT_EMOTE: Color = Color::rgb(0xFFB9B9);
pub const CHAT_GLOBAL: Color = Color::rgb(0xF0FF89);
pub const CHAT_RAID: Color = Color::rgb(0xFFCC00);
pub const CHAT_MEGAPHONE: Color = Color::rgb(0x00D8FF);
pub const CHAT_MEGAPHONE_DARK: Color = Color::rgb(0x00B5D6);
pub const CHAT_GUILD_AD: Color = Color::rgb(0x70C401);
pub const CHAT_PRIVATE: Color = Color::rgb(0xD5FFC6);
pub const CHAT_PROXY: Color = Color::rgb(0x8ABBFF);
pub const CHAT_WHISPER: Color = Color::rgb(0xE996FA);
pub const CHAT_SYSTEM_GENERIC: Color = Color::rgb(0xC8C8B6);
pub const CHAT_SYSTEM_NOTIFY: Color = Color::rgb(0xC8C8B6);
pub const CHAT_SYSTEM_EVENT: Color = Color::rgb(0xC8C8B6);
pub const CHAT_SYSTEM_ERROR: Color = Color::rgb(0xFF5555);
pub const CHAT_SYSTEM_GROUP: Color = Color::rgb(0xD9D9D9);
pub const CHAT_SYSTEM_DEATHMATCH: Color = Color::rgb(0xD9D9D9);
pub const CHAT_SYSTEM_CONTRACT_ALERT: Color = Color::rgb(0xD9D9D9);
pub const CHAT_SYSTEM_GROUP_ALERT: Color = Color::rgb(0xD9D9D9);
pub const CHAT_SYSTEM_LOOT: Color = Color::rgb(0xA7F9BE);
pub const CHAT_SYSTEM_EXP: Color = Color::rgb(0xA0E5FF);
pub const CHAT_SYSTEM_MONEY: Color = Color::rgb(0xFFFACC);
pub const CHAT_SYSTEM_BARGAIN: Color = Color::rgb(0xFFBF8F);
pub const CHAT_SYSTEM_QUEST: Color = Color::rgb(0xFFDDB6);
pub const CHAT_SYSTEM_FRIEND: Color = Color::rgb(0x84E1FB);
pub const CHAT_SYSTEM_WORLD_BOSS: Color = Color::rgb(0xFCB7FF);
pub const CHAT_DIAMOND_LAUREL: Color = Color::rgb(0x38BDE5);
pub const CHAT_CHAMPION_LAUREL: Color = Color::rgb(0xFF264B);
pub const TCC_NORMAL_LIGHT_GRADIENT0: Color = Color::rgb(0x55CCFF);
pub const TCC_NORMAL_LIGHT_GRADIENT1: Color = Color::rgb(0x55FFCC);
pub const TCC_WHITE_GRADIENT0: Color = Color::rgb(0xFFFFFF);
pub const TCC_WHITE_GRADIENT1: Color = Color::rgb(0xCCCCCC);
pub const TCC_NORMAL_GRADIENT0: Color = Color::rgb(0x0099FF);
pub const TCC_NORMAL_GRADIENT1: Color = Color::rgb(0x00FFE1);
pub const TCC_GREEN_GRADIENT0: Color = Color::rgb(0x00A35A);
pub const TCC_GREEN_GRADIENT1: Color = Color::rgb(0x00DE85);
pub const TCC_YELLOW_GRADIENT0: Color = Color::rgb(0xFFBB33);
pub const TCC_YELLOW_GRADIENT1: Color = Color::rgb(0xFF5522);
pub const TCC_RED_GRADIENT0: Color = Color::rgb(0xFF1122);
pub const TCC_RED_GRADIENT1: Color = Color::rgb(0xFF3366);
pub const SKILL_STROKE: Color = Color::rgb(0x888888);
pub const COOLDOWN_ARC: Color = Color::argb(0xAA000000);
pub const PRE_COOLDOWN_ARC: Color = Color::argb(0x99FFAA00);
pub const TOOLTIP_GOOD: Color = Color::rgb(0x0099FF);
pub const TOOLTIP_BAD: Color = Color::rgb(0xFF5555);

/// A two-colour gradient; 90 runs left to right, 180 top to bottom, 135 corner to corner.
pub fn gradient(angle: f32, from: Color, to: Color) -> Background {
    linear_gradient(angle, linear_color_stop(Hsla::from(from), 0.), linear_color_stop(Hsla::from(to), 1.))
}
/// TCC's named gradients run corner to corner.
pub fn normal_gradient() -> Background { gradient(135., TCC_NORMAL_GRADIENT0, TCC_NORMAL_GRADIENT1) }
pub fn green_gradient() -> Background { gradient(135., TCC_GREEN_GRADIENT0, TCC_GREEN_GRADIENT1) }
pub fn yellow_gradient() -> Background { gradient(135., TCC_YELLOW_GRADIENT0, TCC_YELLOW_GRADIENT1) }
pub fn red_gradient() -> Background { gradient(135., TCC_RED_GRADIENT0, TCC_RED_GRADIENT1) }
pub fn white_gradient() -> Background { gradient(135., TCC_WHITE_GRADIENT0, TCC_WHITE_GRADIENT1) }

pub fn role(role: Role) -> Color { match role { Role::Dps => DPS_ROLE, Role::Healer => HEALER_ROLE, Role::Tank => TANK_ROLE } }
/// `ClassToFillConverter`: a class in the colour of its role.
pub fn class(class: Class) -> Color { if matches!(class, Class::Common | Class::None) { WHITE } else { role(class.role()) } }
pub fn grade(grade: RareGrade) -> Color {
    match grade { RareGrade::Common => ITEM_COMMON, RareGrade::Uncommon => ITEM_UNCOMMON, RareGrade::Rare => ITEM_RARE,
        RareGrade::Superior => ITEM_SUPERIOR, RareGrade::Heroic => ITEM_HEROIC }
}
/// `AbnormalityTypeToColorConverter`.
pub fn abnormality(kind: AbnormalityType) -> Color {
    match kind { AbnormalityType::Stun => ABNORMALITY_STUN, AbnormalityType::DOT => ABNORMALITY_DOT, AbnormalityType::Debuff => ABNORMALITY_DEBUFF,
        AbnormalityType::Buff => ABNORMALITY_BUFF, AbnormalityType::Special => GOLD }
}
pub fn notification(kind: NotificationType) -> Background {
    match kind { NotificationType::Success => green_gradient(), NotificationType::Warning => yellow_gradient(), NotificationType::Error => red_gradient(),
        NotificationType::Info => normal_gradient(), NotificationType::None => white_gradient() }
}
/// `TccUtils.ChatChannelToBrush`.
pub fn channel(channel: ChatChannel) -> Color {
    use ChatChannel::*;
    match channel {
        Say => CHAT_SAY, Party => CHAT_PARTY, Guild | GuildNotice => CHAT_GUILD, Area => CHAT_AREA, Trade | TradeRedirect => CHAT_TRADE,
        Greet | Angler => CHAT_GREET, PartyNotice => CHAT_PARTY_NOTICE, RaidNotice | RaidLeader => CHAT_RAID_NOTICE, Emote => CHAT_EMOTE,
        Global => CHAT_GLOBAL, Raid => CHAT_RAID, GuildAdvertising => CHAT_GUILD_AD,
        Private1 | Private2 | Private3 | Private4 | Private5 | Private6 => CHAT_PRIVATE, Private7 | Private8 => CHAT_PROXY,
        SentWhisper | ReceivedWhisper => CHAT_WHISPER, Notify => CHAT_SYSTEM_NOTIFY, Event => CHAT_SYSTEM_EVENT, Error => CHAT_SYSTEM_ERROR,
        Group => CHAT_SYSTEM_GROUP, Deathmatch => CHAT_SYSTEM_DEATHMATCH, ContractAlert => CHAT_SYSTEM_CONTRACT_ALERT,
        GroupAlerts => CHAT_SYSTEM_GROUP_ALERT, Loot => CHAT_SYSTEM_LOOT, Exp => CHAT_SYSTEM_EXP, Money => CHAT_SYSTEM_MONEY,
        Enchant => ENCHANT_LOW, Laurel => ENCHANT_HIGH, TCC => MAIN, Bargain => CHAT_SYSTEM_BARGAIN, Apply | LFG | Megaphone => CHAT_MEGAPHONE,
        Death | Damage => HP, Ress => GREEN, Quest => CHAT_SYSTEM_QUEST, Friend => CHAT_SYSTEM_FRIEND, Twitch => TWITCH,
        WorldBoss | MysteryMerchant => CHAT_SYSTEM_WORLD_BOSS, ChatChannel::Guardian => self::GUARDIAN, _ => CHAT_SYSTEM_GENERIC,
    }
}
