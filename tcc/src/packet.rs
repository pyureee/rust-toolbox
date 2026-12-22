//! One game packet, taken apart, with forgiving typed reads.
use crate::enums::{Class, Laurel};
use std::{collections::BTreeMap, sync::OnceLock};
use toolbox_core::codec::{FieldValue, Name};

pub type Fields = BTreeMap<Name, FieldValue>;

/// A packet as TCC's rules see it. Reads never fail: a missing field counts as zero or empty,
/// and test builds remember its name so a wrong field name is found (see `testing::missing`).
#[derive(Clone, Debug, PartialEq)]
pub struct Packet {
    pub name: &'static str,
    /// When it arrived, in ms since 1970.
    pub time: i64,
    pub fields: Fields,
}

/// Typed reads shared by a packet and by the rows of its lists.
pub trait Read {
    fn raw(&self, name: &str) -> Option<&FieldValue>;
    fn owner(&self) -> &'static str { "" }
    fn has(&self, name: &str) -> bool { self.raw_quiet(name).is_some() }
    fn raw_quiet(&self, name: &str) -> Option<&FieldValue>;

    fn u64(&self, name: &str) -> u64 { self.raw(name).map_or(0, as_u64) }
    fn i64(&self, name: &str) -> i64 { self.raw(name).map_or(0, as_i64) }
    fn u32(&self, name: &str) -> u32 { self.u64(name) as u32 }
    fn i32(&self, name: &str) -> i32 { self.i64(name) as i32 }
    fn f32(&self, name: &str) -> f32 { self.f64(name) as f32 }
    fn f64(&self, name: &str) -> f64 { self.raw(name).map_or(0., as_f64) }
    fn bool(&self, name: &str) -> bool { self.raw(name).is_some_and(|value| as_u64(value) != 0) }
    fn str(&self, name: &str) -> &str {
        match self.raw(name) { Some(FieldValue::String(text)) => text, _ => "" }
    }
    fn string(&self, name: &str) -> String { self.str(name).to_owned() }
    fn bytes(&self, name: &str) -> &[u8] {
        match self.raw(name) { Some(FieldValue::Bytes(bytes)) => bytes, _ => &[] }
    }
    fn vec3(&self, name: &str) -> (f64, f64, f64) {
        match self.raw(name) { Some(FieldValue::Vec3(v) | FieldValue::Vec3fa(v)) => (v.x, v.y, v.z), _ => (0., 0., 0.) }
    }
    /// A skill's number, without the flags packed around it.
    fn skill(&self, name: &str) -> u32 {
        match self.raw(name) {
            Some(FieldValue::SkillId(skill) | FieldValue::SkillId32(skill)) => skill.id as u32,
            Some(other) => as_u64(other) as u32 & 0x0FFF_FFFF,
            None => 0,
        }
    }
    fn class(&self, name: &str) -> Class { Class::from_i32(self.i32(name)).unwrap_or(Class::None) }
    fn laurel(&self, name: &str) -> Laurel { Laurel::from_i32(self.i32(name)).unwrap_or(Laurel::None) }
    /// The rows of a list whose entries have fields.
    fn list(&self, name: &str) -> Vec<Row<'_>> {
        let owner = self.owner();
        match self.raw(name) {
            Some(FieldValue::Array(rows)) => rows.iter().filter_map(|row| Some(Row { owner, fields: row.as_object()? })).collect(),
            _ => vec![],
        }
    }
    /// The entries of a list of plain numbers.
    fn numbers(&self, name: &str) -> Vec<u64> {
        match self.raw(name) { Some(FieldValue::Array(rows)) => rows.iter().map(as_u64).collect(), _ => vec![] }
    }
    /// A group of fields inside the packet (`object` in the layout).
    fn object(&self, name: &str) -> Row<'_> {
        static EMPTY: OnceLock<Fields> = OnceLock::new();
        let fields = self.raw(name).and_then(FieldValue::as_object).unwrap_or_else(|| EMPTY.get_or_init(Fields::new));
        Row { owner: self.owner(), fields }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Row<'a> { owner: &'static str, pub fields: &'a Fields }
impl Read for Packet {
    fn raw(&self, name: &str) -> Option<&FieldValue> { lookup(self.name, &self.fields, name) }
    fn raw_quiet(&self, name: &str) -> Option<&FieldValue> { self.fields.get(name) }
    fn owner(&self) -> &'static str { self.name }
}
impl Read for Row<'_> {
    fn raw(&self, name: &str) -> Option<&FieldValue> { lookup(self.owner, self.fields, name) }
    fn raw_quiet(&self, name: &str) -> Option<&FieldValue> { self.fields.get(name) }
    fn owner(&self) -> &'static str { self.owner }
}
fn lookup<'a>(_packet: &'static str, fields: &'a Fields, name: &str) -> Option<&'a FieldValue> {
    let found = fields.get(name);
    #[cfg(debug_assertions)]
    if found.is_none() { crate::testing::note_missing(_packet, name); }
    found
}

pub fn as_u64(value: &FieldValue) -> u64 {
    match value {
        FieldValue::Bool(on) => *on as u64,
        FieldValue::Float(n) => *n as u64,
        FieldValue::Double(n) => *n as u64,
        FieldValue::SkillId(skill) | FieldValue::SkillId32(skill) => skill.id as u64,
        other => other.as_u64().unwrap_or(0),
    }
}
pub fn as_i64(value: &FieldValue) -> i64 {
    match value {
        FieldValue::Int16(n) => *n as i64,
        FieldValue::Int32(n) => *n as i64,
        FieldValue::Float(n) => *n as i64,
        FieldValue::Double(n) => *n as i64,
        other => as_u64(other) as i64,
    }
}
pub fn as_f64(value: &FieldValue) -> f64 {
    match value {
        FieldValue::Float(n) => *n as f64,
        FieldValue::Double(n) | FieldValue::Angle(n) => *n,
        FieldValue::UInt64(n) => *n as f64,
        other => as_i64(other) as f64,
    }
}

/// Layouts of packets the toolbox has no layout for, taken from TCC's own readers.
/// `(packet, layout)`; used only when the toolbox knows the packet but not its shape.
pub const EXTRA_LAYOUTS: &[(&str, &str)] = &[
    ("S_ACCOMPLISH_ACHIEVEMENT", "uint64 gameId\nuint64 unk\nuint32 achievement\n"),
    ("S_BAN_PARTY", ""),
    ("S_CHECK_TO_READY_PARTY", "array members\n- uint32 serverId\n- uint32 playerId\n- byte status\n"),
    ("S_CHECK_TO_READY_PARTY_FIN", ""),
    ("S_FATIGABILITY_POINT", "int32 unk\nint32 max\nint32 current\n"),
    ("S_FIELD_EVENT_ON_ENTER", ""),
    ("S_FIELD_EVENT_ON_LEAVE", ""),
    ("S_GUILD_TOWER_INFO", "string logo\nstring guildName\nuint64 towerId\nuint32 guildId\n"),
    ("S_RETURN_TO_LOBBY", ""),
    ("S_SET_ITEM_BIDDING_FLAG", "uint64 gameId\nbool flag\n"),
    ("S_SHOW_CANDIDATE_LIST", "array candidates\n- string name\n- uint32 playerId\n- uint16 class\n- uint16 race\n- uint16 gender\n- uint16 level\n- uint32 worldId\n- uint32 guardId\n- uint32 sectionId\n"),
    ("S_UPDATE_NPCGUILD", "uint64 gameId\nuint64 unk\nint32 guild\nuint64 unk2\nint32 credits\n"),
];
