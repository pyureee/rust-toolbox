//! Guilds and towers of Civil Unrest (`CivilUnrestViewModel`). Its window is off in TCC itself.
use crate::{Event, Module, Packet, Read, Tcc, UiAction, WindowId};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guild { pub id: u32, pub name: String, /** 0 to 1. */ pub tower_hp: f32, pub towers_destroyed: u32 }
#[derive(Clone, Debug, Default)]
pub struct State { pub guilds: Vec<Guild> }
pub const MODULE: Module = Module {
    packets: &["S_REQUEST_CITY_WAR_MAP_INFO", "S_REQUEST_CITY_WAR_MAP_INFO_DETAIL", "S_DESTROY_GUILD_TOWER"],
    on_packet, on_event, ..Module::new("civil unrest")
};

/// The guilds, the one with the healthiest tower first, then the one that broke more of them.
pub fn ranking(t: &Tcc) -> Vec<&Guild> {
    let mut guilds: Vec<_> = t.civil_unrest.guilds.iter().collect();
    guilds.sort_by(|a, b| b.tower_hp.total_cmp(&a.tower_hp).then(b.towers_destroyed.cmp(&a.towers_destroyed)));
    guilds
}
fn change(t: &mut Tcc, id: u32, change: impl FnOnce(&mut Guild)) {
    if let Some(guild) = t.civil_unrest.guilds.iter_mut().find(|guild| guild.id == id) { change(guild); t.touch(WindowId::CivilUnrest); }
}
pub fn set_guild_name(t: &mut Tcc, id: u32, name: &str) { change(t, id, |guild| guild.name = name.into()); }
/// `AddGuild`. The map doesn't name the guilds; the player's own is known.
fn add(t: &mut Tcc, id: u32, tower_hp: f32, mine: bool) {
    let name = if mine { t.game.account.current().map_or_else(String::new, |me| me.guild_name.clone()) } else { String::new() };
    let known = t.civil_unrest.guilds.iter().any(|guild| guild.id == id);
    if !known { t.civil_unrest.guilds.push(Guild { id, ..Guild::default() }); }
    change(t, id, |guild| {
        guild.tower_hp = tower_hp;
        if guild.name.is_empty() { guild.name = name; }
    });
}
/// Copy the five best (a double click on the window).
pub fn copy_ranking(t: &mut Tcc) {
    let mut text = String::from("Civil Unrest temporary rank (top 5):\\");
    for guild in ranking(t).into_iter().take(5) {
        text += &format!("{} | HP: {:.0}% | Towers: {}\\", guild.name, guild.tower_hp * 100., guild.towers_destroyed);
    }
    t.ui(UiAction::Copy(text));
}

fn on_packet(t: &mut Tcc, p: &Packet) {
    match p.name {
        "S_REQUEST_CITY_WAR_MAP_INFO" => for guild in p.list("guilds") { add(t, guild.u32("guildId"), guild.f32("towerHp"), guild.i32("unk") == 0); },
        "S_REQUEST_CITY_WAR_MAP_INFO_DETAIL" => for guild in p.list("guilds") { set_guild_name(t, guild.u32("id"), guild.str("name")); },
        "S_DESTROY_GUILD_TOWER" => change(t, p.u32("sourceGuildId"), |guild| guild.towers_destroyed += 1),
        _ => {}
    }
}
fn on_event(t: &mut Tcc, event: &Event) { if *event == Event::Teleported { t.touch(WindowId::CivilUnrest); } }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{testing::{packet, row, tcc}, Action};
    use toolbox_core::codec::FieldValue as V;
    #[test]
    fn guilds_are_ranked_by_their_tower() {
        let mut t = tcc();
        let now = t.now;
        let guild = |id: u32, hp: f32| row([("unk", V::Int32(1)), ("guildId", V::UInt32(id)), ("towerHp", V::Float(hp))]);
        t.packet(&packet("S_REQUEST_CITY_WAR_MAP_INFO", now, [("guilds", V::Array(vec![guild(1, 0.5), guild(2, 0.5), guild(3, 0.9)]))]));
        let name = |id: u32, name: &str| row([("id", V::UInt32(id)), ("name", V::String(name.into()))]);
        t.packet(&packet("S_REQUEST_CITY_WAR_MAP_INFO_DETAIL", now, [("guilds", V::Array(vec![name(2, "Two"), name(3, "Three")]))]));
        t.packet(&packet("S_DESTROY_GUILD_TOWER", now, [("sourceGuildId", V::UInt32(2))]));
        assert_eq!(ranking(&t).iter().map(|guild| guild.id).collect::<Vec<_>>(), [3, 2, 1]);
        t.take_actions();
        copy_ranking(&mut t);
        let text = "Civil Unrest temporary rank (top 5):\\Three | HP: 90% | Towers: 0\\Two | HP: 50% | Towers: 1\\ | HP: 50% | Towers: 0\\";
        assert_eq!(t.take_actions(), [Action::Ui(UiAction::Copy(text.into()))]);
    }
}
