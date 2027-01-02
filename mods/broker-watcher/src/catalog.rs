//! Authoritative Asura 100.02 (DataCenter rev 2107 / SHA-256 2a8d7bf...)
//! Mahtnan equipment catalog and verified protocol 376012 search frame builder.

use crate::store::{EquipmentRules, SavedQuery, WatchEntry};
use base64::{engine::general_purpose::STANDARD, Engine as _};

pub const ASURA_PROTOCOL_VERSION: u32 = 376012;
pub const DEFAULT_SCOPE: &str = "gf/500/eur/376012";
pub const DEFAULT_ITEM_ID: u32 = 981035;
pub const DEFAULT_ITEM_NAME: &str = "Occult Mahtnan Shuriken (Mythical)";
pub const DEFAULT_SEARCH_TEXT: &str = "occult shuriken mythical";
pub const STORM_SUPPRESSOR_V_ID: u32 = 5160089;
pub const SEARCH_OPCODE_376012: u16 = 36295;

/// Verified 8-byte opaque prefix (bytes 4..12) from native Asura 376012 capture.
const NATIVE_SEARCH_PREFIX: [u8; 8] = [0x0B, 0x00, 0x00, 0x00, 0x7A, 0xC4, 0xC8, 0x00];

/// Verified 97-byte cleared-filter body (bytes 20..117), identical across all
/// four native Asura 376012 Trade Broker search captures.
const NATIVE_SEARCH_FILTER_BODY: [u8; 97] = [
    0x01, 0x00, 0x00, 0x00, 0x46, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x44, 0x02, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1A,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x07, 0x81, 0x42, 0x17, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x4A, 0x5D, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00,
];

/// All 28 Mythical Mahtnan equipment item IDs verified in Asura DataCenter
/// `RandomEquipmentTemplate` (each has 3 purple random + 1 support option + 2 support roll slots).
const MYTHICAL_MAHTNAN_ITEMS: [u32; 28] = [
    981002, 981005, 981008, 981011, 981014, 981017, 981020, 981023, 981026, 981029, 981032, 981035,
    981038, 981041, 981044, 981047, 981050, 981053, 981056, 981059, 981062, 981065, 981068, 981071,
    981074, 981077, 981080, 981083,
];

/// All 138 Mahtnan Support Option passivity IDs verified from Asura DataCenter
/// `RandomEquipmentPassivity` groups (sorted for binary search).
const SUPPORT_OPTIONS: [i32; 138] = [
    5140001, 5140004, 5140007, 5140010, 5140013, 5140016, 5140017, 5140018, 5140019, 5140020,
    5140021, 5140024, 5140027, 5140030, 5140033, 5140046, 5140047, 5140048, 5140049, 5140050,
    5140051, 5140054, 5140057, 5140060, 5140063, 5140066, 5140067, 5140068, 5140069, 5140070,
    5140101, 5140102, 5140103, 5140104, 5140105, 5140106, 5140108, 5140110, 5140112, 5140114,
    5140131, 5140132, 5140133, 5140134, 5140135, 5150016, 5150017, 5150018, 5150019, 5150020,
    5150021, 5150022, 5150023, 5150024, 5150025, 5150026, 5150027, 5150028, 5150029, 5150030,
    5150031, 5150032, 5150033, 5150034, 5150035, 5150036, 5150037, 5150038, 5150039, 5150040,
    5150041, 5150042, 5150043, 5150044, 5150045, 5150051, 5150052, 5150053, 5150054, 5150055,
    5150061, 5150062, 5150063, 5150064, 5150065, 5150066, 5150067, 5150068, 5150069, 5150070,
    5150071, 5150072, 5150073, 5150074, 5150075, 5150076, 5150077, 5150078, 5150079, 5150080,
    5150081, 5150082, 5150083, 5150084, 5150085, 5150086, 5150087, 5150088, 5150089, 5150090,
    5160008, 5160009, 5160010, 5160011, 5160012, 5160081, 5160083, 5160085, 5160087, 5160089,
    5160091, 5160094, 5160097, 5160100, 5160103, 5160200, 5160201, 5160202, 5160203, 5160204,
    5160263, 5160264, 5160265, 5160266, 5160267, 5160282, 5160283, 5160284,
];

/// All 18 Rogash/Mahtnan support roll stat families (5 ranks each: 5100001..=5100090).
pub const SUPPORT_ROLL_STAT_FAMILIES: [&str; 18] = [
    "Physical Amplification",
    "Magic Amplification",
    "Physical Piercing",
    "Magic Piercing",
    "Ignore Physical Resistance",
    "Ignore Magic Resistance",
    "Physical Crit Power",
    "Magic Crit Power",
    "Crit Factor",
    "Physical Resistance",
    "Magic Resistance",
    "Max HP",
    "Max MP",
    "MP Recovery",
    "Increased Healing",
    "Reduced Crit Damage",
    "Fixed Damage Reduction",
    "Crit Resist Factor",
];

/// A Support Option by name, with its passivity IDs for the ranks III, IV and V.
pub type SupportOption = (&'static str, [u32; 3]);
pub const RANKS: [&str; 3] = ["III", "IV", "V"];

const WEAPON_OPTIONS: [SupportOption; 9] = [
    ("Magic Storm", [5140007, 5140010, 5140013]),
    ("Cruel Curse", [5140018, 5140019, 5140020]),
    ("Heavy Blow", [5140027, 5140030, 5140033]),
    ("Mark of Annihilation", [5140048, 5140049, 5140050]),
    ("Blood Oath", [5140057, 5140060, 5140063]),
    ("Hymn of Courage", [5140068, 5140069, 5140070]),
    ("Destruction King", [5160010, 5160011, 5160012]),
    ("Storm Suppressor", [5160085, 5160087, 5160089]),
    ("Chop-Chop Strike", [5160097, 5160100, 5160103]),
];
const BODY_OPTIONS: [SupportOption; 6] = [
    ("Survivalist", [5150018, 5150019, 5150020]),
    ("Perfection", [5150023, 5150024, 5150025]),
    ("Sacred Guardian", [5150028, 5150029, 5150030]),
    ("Optimized Reflexes", [5150033, 5150034, 5150035]),
    ("Crisis Manager", [5150038, 5150039, 5150040]),
    ("Hymn of Faith", [5150043, 5150044, 5150045]),
];
const HAND_OPTIONS: [SupportOption; 5] = [
    ("Veteran's Tribute", [5140103, 5140104, 5140105]),
    ("Combat Essence", [5140110, 5140112, 5140114]),
    ("War Drums", [5140133, 5140134, 5140135]),
    ("Oath of Desire", [5160202, 5160203, 5160204]),
    ("No Retreat", [5160265, 5160266, 5160267]),
];
const FOOT_OPTIONS: [SupportOption; 7] = [
    ("Lucidity", [5150053, 5150054, 5150055]),
    ("Inverted Result", [5150063, 5150064, 5150065]),
    ("Hairsbreadth", [5150068, 5150069, 5150070]),
    ("Breath of Life", [5150073, 5150074, 5150075]),
    ("Lightning Speed", [5150078, 5150079, 5150080]),
    ("Last Stand", [5150083, 5150084, 5150085]),
    ("Mage Song", [5150088, 5150089, 5150090]),
];
/// The Dauntless (physical) ones of the items above. The others are Occult (magic).
const DAUNTLESS: [u32; 13] = [
    981002, 981005, 981008, 981011, 981017, 981032, 981038, 981041, 981047, 981056, 981062, 981071,
    981077,
];

/// The Support Options and the support roll stats an item can have
/// (`RandomEquipmentTemplate`), or nothing for an item without them.
pub fn possible_rolls(item_id: u32) -> Option<(&'static [SupportOption], Vec<&'static str>)> {
    if !is_supported_mahtnan_item(item_id) {
        return None;
    }
    let (options, attack): (&[SupportOption], bool) = match item_id {
        ..=981038 => (&WEAPON_OPTIONS, true),
        ..=981053 => (&BODY_OPTIONS, false),
        ..=981068 => (&HAND_OPTIONS, true),
        _ => (&FOOT_OPTIONS, false),
    };
    let magic = usize::from(!DAUNTLESS.contains(&item_id));
    let stats: Vec<usize> = if attack {
        vec![magic, 2 + magic, 4 + magic, 6 + magic, 8]
    } else {
        std::iter::once(9 + magic).chain(11..18).collect()
    };
    Some((options, stats.into_iter().map(|at| SUPPORT_ROLL_STAT_FAMILIES[at]).collect()))
}

pub fn is_supported_mahtnan_item(item_id: u32) -> bool {
    MYTHICAL_MAHTNAN_ITEMS.binary_search(&item_id).is_ok()
}

pub fn is_support_option(passivity_id: i32) -> bool {
    SUPPORT_OPTIONS.binary_search(&passivity_id).is_ok()
}

pub fn is_random_roll(passivity_id: i32) -> bool {
    (5101001..=5101065).contains(&passivity_id)
}

pub fn support_roll_stat(passivity_id: i32) -> Option<&'static str> {
    if !(5100001..=5100090).contains(&passivity_id) {
        return None;
    }
    let idx = ((passivity_id - 5100001) / 5) as usize;
    SUPPORT_ROLL_STAT_FAMILIES.get(idx).copied()
}

pub fn is_valid_stat_name(name: &str) -> bool {
    SUPPORT_ROLL_STAT_FAMILIES.contains(&name)
}

/// Builds a `C_TRADE_BROKER_WAITING_ITEM_LIST_NEW` packet for Asura protocol 376012
/// using the verified native cleared-filter body and UTF-16LE four-string tail.
pub fn build_asura_376012_search_packet(search_text: &str) -> Vec<u8> {
    let utf16: Vec<u16> = search_text.encode_utf16().collect();
    let o1: u16 = 117;
    let first_str_bytes = (utf16.len() + 1) * 2;
    let o2 = o1 + first_str_bytes as u16;
    let o3 = o2 + 2;
    let o4 = o3 + 2;
    let total_len = o4 + 2;

    let mut out = Vec::with_capacity(total_len as usize);
    out.extend_from_slice(&total_len.to_le_bytes());
    out.extend_from_slice(&SEARCH_OPCODE_376012.to_le_bytes());
    out.extend_from_slice(&NATIVE_SEARCH_PREFIX);
    out.extend_from_slice(&o1.to_le_bytes());
    out.extend_from_slice(&o2.to_le_bytes());
    out.extend_from_slice(&o3.to_le_bytes());
    out.extend_from_slice(&o4.to_le_bytes());
    out.extend_from_slice(&NATIVE_SEARCH_FILTER_BODY);
    for unit in utf16 {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    // NUL terminator for search text + 3 empty trailing UTF-16LE NUL strings.
    out.extend_from_slice(&[0u8; 8]);
    debug_assert_eq!(out.len(), total_len as usize);
    out
}

pub fn default_981035_search_packet_b64() -> String {
    STANDARD.encode(build_asura_376012_search_packet(DEFAULT_SEARCH_TEXT))
}

pub fn default_981035_watch() -> WatchEntry {
    WatchEntry {
        id: DEFAULT_ITEM_ID,
        name: DEFAULT_ITEM_NAME.into(),
        rules: Some(EquipmentRules {
            support_passivity_id: STORM_SUPPRESSOR_V_ID,
            support_name: "Storm Suppressor V".into(),
            roll_count: 2,
            allowed_stats: vec![
                "Magic Amplification".into(),
                "Magic Piercing".into(),
                "Ignore Magic Resistance".into(),
            ],
            support_passivity_ids: None,
        }),
        query: Some(SavedQuery {
            packet: default_981035_search_packet_b64(),
            scope: DEFAULT_SCOPE.into(),
        }),
    }
}

pub fn preset_for_item(item_id: u32) -> Option<WatchEntry> {
    match item_id {
        DEFAULT_ITEM_ID => Some(WatchEntry {
            id: DEFAULT_ITEM_ID,
            name: DEFAULT_ITEM_NAME.into(),
            rules: Some(EquipmentRules {
                support_passivity_id: STORM_SUPPRESSOR_V_ID,
                support_name: "Storm Suppressor V".into(),
                roll_count: 2,
                allowed_stats: vec![
                    "Magic Amplification".into(),
                    "Magic Piercing".into(),
                    "Ignore Magic Resistance".into(),
                ],
                support_passivity_ids: None,
            }),
            query: None,
        }),
        _ => None,
    }
}
