use serde::Serialize;
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Buff {
    pub id: u32,
    pub name: String,
    pub icon: String,
    pub stacks: i32,
    pub remaining_ms: Option<i64>,
}
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Boss {
    pub id: u64,
    pub name: String,
    pub hp: i64,
    pub max_hp: i64,
    pub enraged: bool,
    pub remaining_enrage_ms: i64,
    pub runemarks: u8,
    pub buffs: Vec<Buff>,
}
