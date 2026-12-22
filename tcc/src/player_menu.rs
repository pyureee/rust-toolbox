//! The menu that opens when a player's name is clicked (`PlayerMenuViewModel`).
use crate::{actions::{UiAction, WindowId}, enums::Class, interop::{input, moongourd}, packet::{Packet, Read}, Event, GameAction, Module, Tcc};

#[derive(Clone, Debug, Default)]
pub struct State {
    pub name: String, pub server_id: u32, pub level: i32, pub class: Class, pub open: bool,
    /// The line under the name: race and gender once the game answered, the class before.
    pub info: String,
    /// Only newer versions of the game say it.
    player_id: Option<u32>,
    /// The game says this player has no party or guild yet.
    no_party: bool, no_guild: bool,
    /// Buttons that were clicked once and need a second click.
    confirming: Vec<Button>,
    /// Who the game was asked about for this menu.
    asked: Option<String>,
    /// The list of dungeon runs is open next to the menu.
    pub runs_open: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Button {
    Inspect, Whisper, Friend, Block, PartyInvite, Powers, Delegate, Kick, GuildInvite, GuildMaster, GuildKick, Runs, HidePlayer, ShowPlayer,
}
pub const MODULE: Module = Module { packets: &["S_ANSWER_INTERACTIVE"], on_packet, on_event, ..Module::new("player menu") };

/// Open the menu next to the mouse. Level 0 and `Class::None` when they are not known.
pub fn open(t: &mut Tcc, name: &str, server_id: u32, level: i32, class: Class) {
    if !t.settings.enable_player_menu || name.is_empty() { return; }
    // Most packets of this version of the game don't name a server; then it is the player's own.
    let server_id = if server_id == 0 { t.game.server.id } else { server_id };
    show(t, State { name: name.into(), server_id, level, class, info: class.display().into(), ..State::default() });
    if is_foreign(t) { t.player_menu.no_party = true; } else {
        t.player_menu.asked = Some(name.into());
        t.send(GameAction::AskInteractive { server_id, name: name.into() });
    }
}
fn show(t: &mut Tcc, state: State) {
    if t.player_menu.runs_open { t.ui(UiAction::Hide(WindowId::Moongourd)); }
    t.player_menu = State { open: true, ..state };
    t.touch(WindowId::PlayerMenu);
    t.ui(UiAction::PlayerMenu);
}
pub fn close(t: &mut Tcc) {
    if !std::mem::take(&mut t.player_menu.open) { return; }
    close_runs(t);
    t.ui(UiAction::Hide(WindowId::PlayerMenu));
}
/// Close the list of dungeon runs but not the menu.
pub fn close_runs(t: &mut Tcc) { if std::mem::take(&mut t.player_menu.runs_open) { t.ui(UiAction::Hide(WindowId::Moongourd)); } }

// ---- what the menu shows
fn is_me(t: &Tcc) -> bool { t.player_menu.name == t.game.me.name }
fn is_foreign(t: &Tcc) -> bool { t.player_menu.server_id != t.game.server.id }
fn is_blocked(t: &Tcc) -> bool { t.game.block_list.contains(&t.player_menu.name) }
fn is_friend(t: &Tcc) -> bool { t.game.friends.has(&t.player_menu.name) }
fn lead(t: &Tcc) -> bool { t.game.group.am_i_leader(&t.game.me.name) }
pub fn is_shown(t: &Tcc, button: Button) -> bool {
    let (menu, other) = (&t.player_menu, !is_me(t));
    let grouped = other && t.game.group.has(&menu.name);
    let my_guild = t.game.guild.am_i_master && t.game.guild.has(&menu.name);
    match button {
        Button::Inspect => true,
        Button::Whisper => other && !is_blocked(t),
        Button::Friend => other && !is_blocked(t) && !is_foreign(t),
        Button::Block => other,
        Button::PartyInvite => other && menu.no_party && !grouped,
        Button::Powers => grouped && t.game.group.is_raid && lead(t),
        Button::Delegate => grouped && lead(t),
        Button::Kick => grouped,
        Button::GuildInvite => other && menu.no_guild,
        Button::GuildMaster | Button::GuildKick => my_guild,
        // Moongourd knows these regions only.
        Button::Runs => matches!(t.settings.last_language.as_str(), "NA" | "RU") || t.settings.last_language.starts_with("EU"),
        Button::HidePlayer | Button::ShowPlayer => other,
    }
}
pub fn is_confirming(t: &Tcc, button: Button) -> bool { t.player_menu.confirming.contains(&button) }
pub fn label(t: &Tcc, button: Button) -> &'static str {
    if is_confirming(t, button) { return "Are you sure?"; }
    match button {
        Button::Inspect => "Inspect", Button::Whisper => "Whisper", Button::Friend => if is_friend(t) { "Remove friend" } else { "Add friend" },
        Button::Block => if is_blocked(t) { "Unblock" } else { "Block" }, Button::PartyInvite => "Party invite",
        Button::Powers => if t.game.group.has_powers(&t.player_menu.name) { "Revoke invite power" } else { "Grant invite power" },
        Button::Delegate => "Delegate leader", Button::Kick => "Kick", Button::GuildInvite => "Guild invite", Button::GuildMaster => "Make guild master",
        Button::GuildKick => "Kick from guild", Button::Runs => "Moongourd info", Button::HidePlayer => "Hide player", Button::ShowPlayer => "Show player",
    }
}

// ---- what its buttons do
/// True when this click only asked for a second one.
fn needs_second_click(t: &mut Tcc, button: Button) -> bool {
    if is_confirming(t, button) { return false; }
    t.player_menu.confirming.push(button);
    t.touch(WindowId::PlayerMenu);
    true
}
pub fn press(t: &mut Tcc, button: Button) {
    if !is_shown(t, button) { return; }
    let name = t.player_menu.name.clone();
    match button {
        Button::Inspect => { let server_id = t.player_menu.server_id; t.send(GameAction::InspectUser { name, server_id }); }
        Button::Whisper => {
            let server = t.db.server(t.player_menu.server_id).filter(|_| is_foreign(t));
            let text = server.map_or_else(|| format!("/w {name} "), |server| format!("/w {name}@({})-{} ", server.region, server.name));
            input::type_in_game(t, &text);
        }
        Button::Friend if is_friend(t) => {
            if needs_second_click(t, button) { return; }
            t.send(match t.player_menu.player_id { Some(player_id) => GameAction::UnfriendUserById { player_id }, None => GameAction::UnfriendUser { name } });
        }
        Button::Friend => t.ui(UiAction::Show(WindowId::FriendMessage)),
        Button::Block if is_blocked(t) => {
            t.game.block_list.retain(|blocked| *blocked != name);
            t.send(GameAction::UnblockUser { name });
        }
        Button::Block => {
            if needs_second_click(t, button) { return; }
            t.game.friends.remove(&name);
            t.game.block_list.push(name.clone());
            let server_id = t.player_menu.server_id;
            t.send(GameAction::BlockUser { name, server_id });
        }
        Button::PartyInvite => { let raid = t.game.group.is_raid; t.send(GameAction::GroupInviteUser { name, raid }); }
        Button::Powers => if let Some(member) = t.game.group.members.iter_mut().find(|m| m.name == name) {
            member.can_invite ^= true;
            let (server_id, player_id, can_invite) = (member.server_id, member.player_id, member.can_invite);
            t.send(GameAction::SetInvitePower { server_id, player_id, can_invite });
        },
        Button::Delegate => if let Some((server_id, player_id)) = member(t) { t.send(GameAction::DelegateLeader { server_id, player_id }); },
        Button::Kick => {
            if needs_second_click(t, button) { return; }
            if let Some((server_id, player_id)) = member(t) { t.send(GameAction::KickUser { server_id, player_id }); }
        }
        Button::GuildInvite => t.send(GameAction::GuildInviteUser { name }),
        Button::GuildMaster => input::type_in_game(t, &format!("/gmaster {name}")),
        Button::GuildKick => {
            if needs_second_click(t, button) { return; }
            input::type_in_game(t, &format!("/gkick {name}"));
        }
        Button::Runs => {
            let region = t.game.server.region.clone();
            t.player_menu.runs_open = true;
            return moongourd::look_up(t, &name, &region);
        }
        Button::HidePlayer => return t.send(GameAction::Command(format!("fps hide {name}"))),
        Button::ShowPlayer => return t.send(GameAction::Command(format!("fps show {name}"))),
    }
    close(t);
}
fn member(t: &Tcc) -> Option<(u32, u32)> { t.game.group.by_name(&t.player_menu.name).map(|m| (m.server_id, m.player_id)) }
/// Send the friend request with the message from its dialog.
pub fn add_friend(t: &mut Tcc, name: &str, message: &str) { t.send(GameAction::FriendUser { name: name.into(), message: message.into() }); }

fn on_event(t: &mut Tcc, event: &Event) {
    if !t.player_menu.open { return; }
    match event {
        Event::Foreground(_) | Event::LoggedOut => close(t),
        Event::Group(_) | Event::LeaderChanged => t.touch(WindowId::PlayerMenu),
        _ => {}
    }
}
/// `S_ANSWER_INTERACTIVE`: more about a player, asked for by this menu or by a click in the game.
fn on_packet(t: &mut Tcc, p: &Packet) {
    if !t.settings.enable_player_menu { return; }
    let (name, model) = (p.str("name"), p.u32("model"));
    let was_asked = t.player_menu.asked.take().is_some_and(|asked| asked == name);
    // The menu may be gone again before the answer to its question comes.
    if was_asked && !t.player_menu.open { return; }
    if !(was_asked && t.player_menu.name == name) {
        let server_id = match p.u32("serverId") { 0 => t.game.server.id, id => id };
        show(t, State { name: name.into(), server_id, ..State::default() });
    }
    let class = Class::from_model(model);
    let info = t.db.monster(model, 0).map_or_else(|| class.display().to_owned(), |monster| monster.name.clone());
    let menu = &mut t.player_menu;
    (menu.level, menu.class, menu.info) = (p.i32("level"), class, info);
    (menu.no_party, menu.no_guild) = (!p.bool("hasParty"), !p.bool("hasGuild"));
    menu.player_id = p.has("playerId").then(|| p.u32("playerId"));
    t.touch(WindowId::PlayerMenu);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{game::GroupMember, testing, Action};
    use toolbox_core::codec::FieldValue as V;

    fn tcc() -> Tcc {
        let mut t = testing::tcc();
        t.settings.enable_player_menu = true;
        t.settings.last_language = "EU-EN".into();
        (t.game.server.id, t.game.me.name) = (5, "Me".into());
        t
    }
    fn answer(name: &str, party: bool) -> Packet {
        testing::packet("S_ANSWER_INTERACTIVE", 0, [("name", V::String(name.into())), ("model", V::Int32(10107)), ("level", V::Int32(70)), ("hasParty", V::Bool(party)),
            ("hasGuild", V::Bool(true)), ("serverId", V::UInt32(5))])
    }
    #[test]
    fn the_answer_fills_in_the_menu() {
        let mut t = tcc();
        open(&mut t, "Foo", 0, 0, Class::None);
        assert_eq!(t.take_actions(), [Action::Ui(UiAction::PlayerMenu), Action::Game(GameAction::AskInteractive { server_id: 5, name: "Foo".into() })]);
        assert!(!is_shown(&t, Button::PartyInvite));
        t.packet(&answer("Foo", false));
        assert_eq!((t.player_menu.class, t.player_menu.level), (Class::Priest, 70));
        assert!(is_shown(&t, Button::PartyInvite) && !is_shown(&t, Button::GuildInvite));
        assert!(t.take_actions().is_empty(), "it is already open");
        close(&mut t);
        t.take_actions();
        // A click on a player inside the game opens it too, a late answer doesn't.
        t.packet(&answer("Bar", true));
        assert_eq!((t.player_menu.name.as_str(), t.player_menu.open), ("Bar", true));
        open(&mut t, "Foo", 5, 0, Class::None);
        close(&mut t);
        t.packet(&answer("Foo", true));
        assert!(!t.player_menu.open);
    }
    #[test]
    fn kicking_takes_two_clicks() {
        let mut t = tcc();
        let person = |name: &str, player_id, is_leader| GroupMember { name: name.into(), player_id, server_id: 5, is_leader, ..Default::default() };
        t.game.group.update(vec![person("Me", 1, true), person("Foo", 2, false)], true);
        open(&mut t, "Foo", 5, 0, Class::None);
        t.take_actions();
        assert!([Button::Powers, Button::Delegate, Button::Kick].iter().all(|b| is_shown(&t, *b)) && !is_shown(&t, Button::PartyInvite));
        press(&mut t, Button::Kick);
        assert!(!t.has_actions() && label(&t, Button::Kick) == "Are you sure?");
        press(&mut t, Button::Kick);
        assert_eq!(t.take_actions(), [Action::Game(GameAction::KickUser { server_id: 5, player_id: 2 }), Action::Ui(UiAction::Hide(WindowId::PlayerMenu))]);
        open(&mut t, "Foo", 5, 0, Class::None);
        assert_eq!(label(&t, Button::Kick), "Kick");
        assert_eq!(label(&t, Button::Powers), "Grant invite power");
        press(&mut t, Button::Powers);
        assert!(t.game.group.has_powers("Foo") && !t.player_menu.open);
    }
    #[test]
    fn blocked_and_foreign_players_have_fewer_buttons() {
        let mut t = tcc();
        open(&mut t, "Foo", 9, 0, Class::None);
        assert!(!is_shown(&t, Button::Friend) && is_shown(&t, Button::PartyInvite) && is_shown(&t, Button::Whisper));
        open(&mut t, "Foo", 5, 0, Class::None);
        press(&mut t, Button::Block);
        press(&mut t, Button::Block);
        assert!(t.game.block_list.contains(&"Foo".to_owned()) && !t.player_menu.open);
        open(&mut t, "Foo", 5, 0, Class::None);
        assert!(!is_shown(&t, Button::Whisper) && label(&t, Button::Block) == "Unblock");
        press(&mut t, Button::Block);
        assert!(t.game.block_list.is_empty());
    }
}
