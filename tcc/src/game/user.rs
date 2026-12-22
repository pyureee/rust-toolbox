//! Party members, guild members and friends.
use crate::{abnormality::AbnormalityDuration, enums::*, packet::{Read, Row}, text::factor};

/// What the party list packet says about one member (`GroupMemberData`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupMember {
    pub player_id: u32, pub server_id: u32, pub entity_id: u64,
    pub name: String, pub class: Class, pub level: u32, pub laurel: Laurel, pub awakened: bool,
    pub order: i32, pub is_leader: bool, pub can_invite: bool, pub online: bool, pub alive: bool, pub in_combat: bool,
    pub guard_id: u32, pub section_id: u32,
    pub hp: i64, pub max_hp: i64, pub mp: i32, pub max_mp: i32, pub st: i32, pub max_st: i32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupChange { Created, Updated, Disbanded }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupInfo { pub in_group: bool, pub is_raid: bool, pub leader: Option<GroupMember>, pub members: Vec<GroupMember> }
impl GroupInfo {
    pub fn size(&self) -> usize { self.members.len() }
    pub fn am_i_leader(&self, me: &str) -> bool { self.in_group && self.leader.as_ref().is_some_and(|leader| leader.name == me) }
    pub fn has(&self, name: &str) -> bool { self.members.iter().any(|m| m.name == name) }
    pub fn has_id(&self, player_id: u32) -> bool { self.members.iter().any(|m| m.player_id == player_id) }
    pub fn has_powers(&self, name: &str) -> bool { self.by_name(name).is_some_and(|m| m.can_invite) }
    pub fn by_name(&self, name: &str) -> Option<&GroupMember> { self.members.iter().find(|m| m.name == name) }
    pub fn by_entity(&self, entity: u64) -> Option<&GroupMember> { self.members.iter().find(|m| m.entity_id == entity) }
    pub fn by_id(&self, player_id: u32, server_id: u32) -> Option<&GroupMember> {
        self.members.iter().find(|m| m.player_id == player_id && m.server_id == server_id)
    }
    /// The whole party as the game sees it now. The second part is true when someone else leads it.
    pub fn update(&mut self, members: Vec<GroupMember>, raid: bool) -> (GroupChange, bool) {
        let change = if self.members.is_empty() { GroupChange::Created } else { GroupChange::Updated };
        let leader = members.iter().find(|m| m.is_leader).cloned();
        (self.members, self.is_raid, self.in_group) = (members, raid, true);
        (change, self.set_leader(leader))
    }
    /// True when someone else leads the party now.
    pub fn change_leader(&mut self, name: &str) -> bool {
        for member in &mut self.members { member.is_leader = member.name == name; }
        self.set_leader(self.by_name(name).cloned())
    }
    fn set_leader(&mut self, leader: Option<GroupMember>) -> bool {
        let id = |member: &Option<GroupMember>| member.as_ref().map(|m| (m.player_id, m.server_id));
        let changed = id(&self.leader) != id(&leader);
        self.leader = leader;
        changed
    }
    /// False when nobody by that number was in the party.
    pub fn remove(&mut self, player_id: u32, server_id: u32) -> bool {
        let before = self.members.len();
        self.members.retain(|m| m.player_id != player_id || m.server_id != server_id);
        before != self.members.len()
    }
}
impl GroupMember {
    /// One row of `S_PARTY_MEMBER_LIST`. The list says nothing about health; that comes in packets of its own.
    pub fn read(row: &Row, leader: (u32, u32)) -> Self {
        let (server_id, player_id) = (row.u32("serverId"), row.u32("playerId"));
        Self { player_id, server_id, entity_id: row.u64("gameId"), name: row.string("name"), class: row.class("class"), level: row.u32("level"),
            laurel: row.laurel("laurel"), awakened: row.i32("awakeningLevel") > 0, order: row.i32("slot"), is_leader: (server_id, player_id) == leader,
            can_invite: row.bool("canInvite"), online: row.bool("online"), alive: true, ..Self::default() }
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GuildInfo { pub in_guild: bool, pub am_i_master: bool, pub master: (u32, String), pub members: Vec<(u32, String)> }
impl GuildInfo {
    pub fn has(&self, name: &str) -> bool { self.members.iter().any(|(_, member)| member == name) }
    pub fn name_of(&self, id: u32) -> &str { self.members.iter().find(|(member, _)| *member == id).map_or("Unknown player", |(_, name)| name) }
    /// The game sends a big guild in several parts, so members are only ever added.
    pub fn add(&mut self, members: impl IntoIterator<Item = (u32, String)>) {
        let mut known: std::collections::HashSet<String> = self.members.iter().map(|(_, name)| name.clone()).collect();
        self.members.extend(members.into_iter().filter(|(_, name)| known.insert(name.clone())));
        self.in_guild = true;
    }
    pub fn set_master(&mut self, id: u32, name: String, me: &str) {
        self.am_i_master = name == me;
        self.master = (id, name);
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FriendStatus { Online, Busy, #[default] Offline }
impl FriendStatus { pub fn from_id(id: i32) -> Self { match id { 0 => Self::Online, 1 => Self::Busy, _ => Self::Offline } } }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Friend {
    pub id: u32, pub group: u32, pub level: i32, pub race: i32, pub class: Class, pub gender: i32,
    /// `kind`: 0 a friend, 1 someone you asked, 2 someone who asked you. `note` is what they wrote.
    pub status: FriendStatus, pub world: u32, pub guard: u32, pub section: u32, pub kind: i32, pub is_note_new: bool,
    pub note: String, pub name: String, pub my_note: String,
    pub summonable: bool, pub last_online: i64, pub bonds: i32,
}
impl Friend {
    /// What `S_FRIEND_LIST` and `S_UPDATE_FRIEND_INFO` both say about someone.
    fn read_common(&mut self, row: &Row) {
        (self.level, self.race, self.class, self.gender) = (row.i32("level"), row.i32("race"), row.class("class"), row.i32("gender"));
        (self.world, self.guard, self.section) = (row.u32("worldId"), row.u32("guardId"), row.u32("sectionId"));
        (self.summonable, self.last_online, self.name) = (row.bool("summonable"), row.i64("lastOnline"), row.string("name"));
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FriendList { pub friends: Vec<Friend>, pub updated_once: bool }
impl FriendList {
    /// Open friend requests don't count.
    pub fn has(&self, name: &str) -> bool { self.friends.iter().any(|friend| friend.name == name && friend.kind == 0) }
    pub fn by_id(&self, id: u32) -> Option<&Friend> { self.friends.iter().find(|friend| friend.id == id) }
    pub fn remove(&mut self, name: &str) { self.friends.retain(|friend| friend.name != name); }
    /// The whole list (`SetFrom`). It doesn't say who is online, so that is kept from before.
    pub fn set(&mut self, rows: &[Row]) {
        let mut old = std::mem::take(&mut self.friends);
        self.friends = rows.iter().map(|row| {
            let id = row.u32("playerId");
            let mut friend = old.iter().position(|f| f.id == id).map(|index| old.swap_remove(index)).unwrap_or_default();
            friend.id = id;
            friend.read_common(row);
            (friend.group, friend.kind, friend.bonds) = (row.u32("group"), row.i32("type"), row.i32("bonds"));
            (friend.my_note, friend.note) = (row.string("myNote"), row.string("theirNote"));
            friend
        }).collect();
    }
    /// News about some of them. Returns who just came online; nobody the first time, when all of them are news.
    pub fn update(&mut self, rows: &[Row]) -> Vec<String> {
        let mut arrived = vec![];
        for row in rows {
            let id = row.u32("playerId");
            let Some(friend) = self.friends.iter_mut().find(|f| f.id == id) else { continue };
            let status = FriendStatus::from_id(row.i32("status"));
            let came = status == FriendStatus::Online && friend.status != status;
            friend.read_common(row);
            friend.status = status;
            if came && self.updated_once { arrived.push(friend.name.clone()); }
        }
        self.updated_once = true;
        arrived
    }
}

/// A piece of gear, as the inspect and party packets show it.
#[derive(Clone, Debug, PartialEq)]
pub struct GearItem { pub id: u32, pub tier: GearTier, pub piece: GearPiece, pub enchant: i32, pub experience: i64 }
impl GearItem {
    pub fn is_jewel(&self) -> bool { self.piece.id() >= 5 }
    pub fn corrected_enchant(&self) -> i32 { if !self.is_jewel() { self.enchant } else if self.tier == GearTier::Low { 6 } else { 9 } }
    pub fn total_level(&self) -> i32 { (if self.tier > GearTier::Low { (self.tier.id() - 1) * 9 + 6 } else { 0 }) + self.corrected_enchant() }
    pub fn level_factor(&self) -> f64 { self.total_level() as f64 / 37. }
}

/// Someone shown in a window: a party member, or a player in the LFG list (`User`).
#[derive(Clone, Debug, PartialEq)]
pub struct User {
    pub entity_id: u64, pub player_id: u32, pub server_id: u32,
    pub name: String, pub class: Class, pub level: u32, pub laurel: Laurel, pub awakened: bool,
    pub order: i32, pub is_leader: bool, pub can_invite: bool, pub online: bool, pub alive: bool, pub in_combat: bool,
    pub visible: bool, pub in_range: bool, pub has_aggro: bool,
    pub hp: i64, pub max_hp: i64, pub mp: i32, pub max_mp: i32, pub st: i32, pub max_st: i32,
    pub ready: ReadyStatus,
    pub is_rolling: bool, pub is_winning: bool, pub roll_result: i32,
    pub location: String,
    pub weapon: Option<GearItem>, pub armor: Option<GearItem>, pub gloves: Option<GearItem>, pub boots: Option<GearItem>,
    pub buffs: Vec<AbnormalityDuration>,
    pub debuffs: Vec<AbnormalityDuration>,
    pub debuff_ids: Vec<u32>,
}
impl Default for User {
    fn default() -> Self {
        Self { entity_id: 0, player_id: 0, server_id: 0, name: String::new(), class: Class::None, level: 0, laurel: Laurel::None, awakened: false,
            order: 0, is_leader: false, can_invite: false, online: false, alive: true, in_combat: false, visible: true, in_range: false,
            has_aggro: false, hp: 1, max_hp: 1, mp: 1, max_mp: 1, st: 1, max_st: 1, ready: ReadyStatus::None, is_rolling: false,
            is_winning: false, roll_result: 0, location: String::new(), weapon: None, armor: None, gloves: None, boots: None,
            buffs: vec![], debuffs: vec![], debuff_ids: vec![] }
    }
}
impl User {
    pub fn role(&self) -> Role { self.class.role() }
    pub fn hp_factor(&self) -> f64 { factor(self.hp as f64, self.max_hp as f64) }
    pub fn mp_factor(&self) -> f64 { factor(self.mp as f64, self.max_mp as f64) }
    pub fn st_factor(&self) -> f64 { factor(self.st as f64, self.max_st as f64) }
    pub fn is_debuffed(&self) -> bool { !self.debuff_ids.is_empty() }
    pub fn set_online(&mut self, online: bool) {
        self.online = online;
        if !online { self.hp = 0; self.mp = 0; }
    }
}
impl From<&GroupMember> for User {
    fn from(m: &GroupMember) -> Self {
        Self { entity_id: m.entity_id, player_id: m.player_id, server_id: m.server_id, name: m.name.clone(), class: m.class, level: m.level,
            laurel: m.laurel, awakened: m.awakened, order: m.order, is_leader: m.is_leader, can_invite: m.can_invite, online: m.online,
            alive: m.alive, in_combat: m.in_combat, hp: m.hp, max_hp: m.max_hp, mp: m.mp, max_mp: m.max_mp, st: m.st, max_st: m.max_st, ..Self::default() }
    }
}
