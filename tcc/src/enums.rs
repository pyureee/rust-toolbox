//! Every list of named values TCC uses, with the numbers it saves and the game sends.
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A C#-style enum: saved as its number, read back from its number or its name.
macro_rules! cs_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $value:expr $(, $label:literal)?);* $(;)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(i32)]
        #[allow(non_camel_case_types)]
        pub enum $name { $($variant = $value),* }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),*];
            pub fn from_i32(value: i32) -> Option<Self> {
                match value { $(v if v == $value => Some($name::$variant),)* _ => None }
            }
            pub fn id(self) -> i32 { self as i32 }
            /// The name in TCC's code, also used as a key in its saved files.
            pub fn name(self) -> &'static str {
                match self { $($name::$variant => stringify!($variant)),* }
            }
            /// What TCC shows for it.
            #[allow(unreachable_code)]
            pub fn label(self) -> &'static str {
                match self { $($name::$variant => { $(return $label;)? stringify!($variant) }),* }
            }
            pub fn from_name(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.name() == name)
            }
        }
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_i32(*self as i32)
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let value = serde_json::Value::deserialize(deserializer)?;
                value.as_i64().and_then(|n| Self::from_i32(n as i32))
                    .or_else(|| value.as_str().and_then(|s| {
                        Self::from_name(s).or_else(|| s.parse().ok().and_then(Self::from_i32))
                    }))
                    .ok_or_else(|| serde::de::Error::custom(format!(concat!("Unknown ", stringify!($name), ": {}"), value)))
            }
        }
    };
}

cs_enum!(Class {
    Warrior = 0; Lancer = 1; Slayer = 2; Berserker = 3; Sorcerer = 4; Archer = 5; Priest = 6;
    Mystic = 7; Reaper = 8; Gunner = 9; Brawler = 10; Ninja = 11; Valkyrie = 12;
    Common = 255; None = 256
});
impl Class {
    /// The thirteen classes a player can be.
    pub const PLAYABLE: [Class; 13] = [
        Class::Warrior, Class::Lancer, Class::Slayer, Class::Berserker, Class::Sorcerer,
        Class::Archer, Class::Priest, Class::Mystic, Class::Reaper, Class::Gunner, Class::Brawler,
        Class::Ninja, Class::Valkyrie,
    ];
    /// `TccUtils.ClassFromModel`: the class inside a player's template id.
    pub fn from_model(model: u32) -> Class {
        Class::from_i32((model % 100) as i32 - 1).unwrap_or(Class::None)
    }
    /// `TccUtils.ClassEnumToString`.
    pub fn display(self) -> &'static str {
        match self { Class::Common => "All classes", Class::None => "", other => other.name() }
    }
    /// The class picture's asset name, for `ui::svg`.
    pub fn svg(self) -> &'static str {
        match self {
            Class::Warrior => "ClassWarrior", Class::Lancer => "ClassLancer", Class::Slayer => "ClassSlayer",
            Class::Berserker => "ClassBerserker", Class::Sorcerer => "ClassSorcerer", Class::Archer => "ClassArcher",
            Class::Priest => "ClassPriest", Class::Mystic => "ClassMystic", Class::Reaper => "ClassReaper",
            Class::Gunner => "ClassGunner", Class::Brawler => "ClassBrawler", Class::Ninja => "ClassNinja",
            Class::Valkyrie => "ClassValkyrie", Class::Common | Class::None => "ClassCommon",
        }
    }
    pub fn role(self) -> Role {
        match self {
            Class::Lancer | Class::Brawler => Role::Tank,
            Class::Priest | Class::Mystic => Role::Healer,
            _ => Role::Dps,
        }
    }
}
impl Default for Class { fn default() -> Self { Class::None } }

cs_enum!(Race { HumanMale = 1; HumanFemale = 2; ElfMale = 3; ElfFemale = 4; AmanMale = 5; AmanFemale = 6;
    CastanicMale = 7; CastanicFemale = 8; Popori = 9; Elin = 10; Baraka = 11 });
impl Race {
    pub fn from_template(template: u32) -> Option<Race> { Race::from_i32((template as i32 - 10000) / 100) }
}
cs_enum!(Laurel { None = 0; Bronze = 1; Silver = 2; Gold = 3; Diamond = 4; Champion = 5 });
impl Default for Laurel { fn default() -> Self { Laurel::None } }
cs_enum!(CustomLaurel { None = 0; Game = 1, "From game"; Bronze = 2; Silver = 3; Gold = 4; Diamond = 5; Champion = 6;
    ChampionPink = 7, "Pink Champion"; ChampionBlack = 8, "Black Champion"; RainbowBySnug = 9, "Rainbow by Snug";
    WhitebyYngir = 10, "White by Yngir" });
impl From<Laurel> for CustomLaurel {
    fn from(laurel: Laurel) -> Self {
        match laurel {
            Laurel::None => Self::None, Laurel::Bronze => Self::Bronze, Laurel::Silver => Self::Silver,
            Laurel::Gold => Self::Gold, Laurel::Diamond => Self::Diamond, Laurel::Champion => Self::Champion,
        }
    }
}
cs_enum!(Species { Unknown = 0; Giant = 1; Argon = 2; Dragon = 3; God = 4; Faerie = 5; Azart = 6;
    MagicalCreature = 7, "Magical creature"; Beast = 8; MagicalDevice = 9, "Magical device"; Demon = 10; Ancestor = 11 });
cs_enum!(ReadyStatus { NotReady = 0; Ready = 1; None = 254; Undefined = 255 });
cs_enum!(Region { EU = 0; NA = 1; KR = 2; JP = 3; TW = 4; THA = 5; RU = 6 });
impl Region {
    /// `TccUtils.RegionEnumFromLanguage`.
    pub fn from_language(language: &str) -> Region {
        if let Some(region) = Region::from_name(language) { return region; }
        if language.starts_with("KR") { return Region::KR; }
        if matches!(language, "THA" | "SE") { return Region::THA; }
        Region::EU
    }
}
cs_enum!(NpcGuild { Vanguard = 609; Guardian = 611 });
cs_enum!(DespawnType { OutOfView = 1; Dead = 5 });
cs_enum!(AggroCircle { Main = 2; Secondary = 3; None = 255 });
cs_enum!(AggroAction { Add = 1; Remove = 2 });
cs_enum!(GearTier { Low = 0; Mid = 1; High = 2; Top = 3; Heroic = 4 });
cs_enum!(GearPiece { Weapon = 1; Armor = 2; Hands = 3; Feet = 4; CritNecklace = 5; CritEarring = 6; CritRing = 7;
    PowerNecklace = 8; PowerEarring = 9; PowerRing = 10; Circlet = 11; Belt = 12 });

cs_enum!(MentionMode { Disabled = 0; Current = 1, "Current character"; All = 2, "All characters" });
cs_enum!(GroupWindowLayout { RoleSeparated = 0, "Role separated"; SingleColumn = 1, "Single column" });
cs_enum!(GroupHpLabelMode { None = 0; Amount = 1; Percentage = 2 });
cs_enum!(ItemLevelTier { Tier0 = 0, "None"; Tier1 = 412, "412"; Tier2 = 431, "431"; Tier3 = 439, "439";
    Tier4 = 446, "446"; Tier5 = 453, "453"; Tier6 = 455, "455"; Tier7 = 456, "456" });
cs_enum!(WarriorStance { None = 0; Assault = 1; Defensive = 2 });
cs_enum!(CooldownMode { Normal = 0; Pre = 1 });
cs_enum!(ControlShape { Round = 0; Square = 1 });
cs_enum!(FlightStackType { None = 0; Air = 1; Fire = 2; Spark = 3 });
cs_enum!(WarriorEdgeMode { Rhomb = 0; Arrow = 1; Bar = 2 });
cs_enum!(HpChangeSource { CreatureChangeHp = 0; BossGage = 1; SkillResult = 2; Me = 3 });
cs_enum!(RareGrade { Common = 0; Uncommon = 1; Rare = 2; Superior = 3; Heroic = 4 });
cs_enum!(BoundType { None = 0; Equip = 1; Loot = 2 });
cs_enum!(CooldownType { Skill = 0; Item = 1; Passive = 2 });
cs_enum!(AbnormalityType { Debuff = 1; DOT = 2; Stun = 3; Buff = 4; Special = 100 });
cs_enum!(Dragon { None = 0; Ignidrax = 1100; Terradrax = 1101; Umbradrax = 1102; Aquadrax = 1103 });
cs_enum!(HarrowholdPhase { None = 0; Phase1 = 1; Phase2 = 2; Phase3 = 3; Phase4 = 4; Balistas = 5 });
cs_enum!(ShieldStatus { Off = 0; On = 1; Broken = 2; Failed = 3 });
cs_enum!(ClickThruMode { Never = 0; Always = 1; WhenDim = 2, "When dim"; WhenUndim = 3, "When undim"; GameDriven = 4, "Game-driven" });
cs_enum!(ButtonsPosition { Above = 0; Below = 1 });
cs_enum!(CooldownBarMode { Normal = 0; Fixed = 1 });
cs_enum!(EnrageLabelMode { Next = 0; Remaining = 1 });
cs_enum!(Role { Dps = 0; Tank = 1; Healer = 2 });
cs_enum!(MessageBoxType { ConfirmationWithYesNo = 0; ConfirmationWithYesNoCancel = 1; Information = 2; Error = 3; Warning = 4 });
cs_enum!(CooldownDecimalMode { Never = 0; LessThanOne = 1, "Less than one second"; LessThanTen = 2, "Less than ten seconds" });
cs_enum!(TranslationMode { Separated = 0; MergedTranslationFirst = 1, "Merged, translation first"; MergedOriginalFirst = 2, "Merged, original first" });
cs_enum!(ResetMode { Daily = 0; Weekly = 1 });
cs_enum!(FlowDirection { LeftToRight = 0, "Left to right"; RightToLeft = 1, "Right to left" });
cs_enum!(CaptureMode { Npcap = 0; RawSockets = 1; Toolbox = 2 });
cs_enum!(NotificationType { None = 0; Info = 1; Success = 2; Warning = 3; Error = 4 });
cs_enum!(NotificationTemplate { Default = 0; Progress = 1; Confirm = 2 });
cs_enum!(LanguageOverride { None = 0; EU_EN = 1, "EU-EN"; EU_FR = 2, "EU-FR"; EU_GER = 3, "EU-GER"; RU = 4; NA = 5; KR = 6; JP = 7; TW = 8; SE = 9; THA = 10 });
cs_enum!(ChatChannel {
    Say = 0; Party = 1; Guild = 2; Area = 3; Trade = 4; Greet = 9; Angler = 10;
    Private1 = 11; Private2 = 12; Private3 = 13; Private4 = 14; Private5 = 15; Private6 = 16; Private7 = 17; Private8 = 18;
    PartyNotice = 21; TeamAlert = 22; SystemDefault = 24; RaidNotice = 25; Emote = 26; Global = 27; Raid = 32;
    Notify = 201; Event = 202; Error = 203; Group = 204; GuildNotice = 205; Deathmatch = 206; ContractAlert = 207;
    GroupAlerts = 208; Loot = 209; Exp = 210; Money = 211; Megaphone = 213; GuildAdvertising = 214;
    SentWhisper = 300; ReceivedWhisper = 301; System = 302; TradeRedirect = 303; RaidLeader = 306; Bargain = 307;
    Apply = 308; Death = 309; Ress = 310; Quest = 311; Friend = 312; WorldBoss = 316; Laurel = 317; Damage = 318;
    Guardian = 319; Enchant = 320; LFG = 321; MysteryMerchant = 322; TCC = 1000; Twitch = 1001
});

/// Which of a Sorcerer's three elements are on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FusionElements { pub flame: bool, pub frost: bool, pub arcane: bool }
impl FusionElements { pub fn any(self) -> bool { self.flame || self.frost || self.arcane } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enums_are_saved_as_numbers_and_read_from_numbers_or_names() {
        assert_eq!(serde_json::to_string(&Class::Valkyrie).unwrap(), "12");
        assert_eq!(serde_json::from_str::<Class>("12").unwrap(), Class::Valkyrie);
        assert_eq!(serde_json::from_str::<Class>("\"Valkyrie\"").unwrap(), Class::Valkyrie);
        assert_eq!(ClickThruMode::WhenDim.label(), "When dim");
        assert_eq!(ClickThruMode::Never.label(), "Never");
        assert_eq!(Class::from_model(10101), Class::Warrior);
        assert_eq!(Class::from_model(11013), Class::Valkyrie);
    }
}
