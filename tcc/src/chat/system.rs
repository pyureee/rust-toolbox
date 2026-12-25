//! What to do with each of the game's system messages (`SystemMessagesProcessor`).
use super::{add_message, channel_from, create_system, markup, pieces, ChatMessage};
use crate::{db::{self, SystemMessageData}, enums::*, game::{daily, GuardianInfo}, interop::discord, notifications, text::font, Tcc, WindowId};

/// The number a system message starts with, if it does not say its name itself.
pub fn number(raw: &str) -> Option<u16> { raw.split('\u{b}').next()?.strip_prefix('@')?.trim().parse().ok() }
/// Handle a system message as it comes from the game: `"@123\vName\vValue"` or `"@123?SMT_NAME\v.."`.
pub fn analyze_raw(t: &mut Tcc, raw: &str) {
    let Some(head) = raw.split('\u{b}').next().and_then(|head| head.strip_prefix('@')) else { return };
    let name = match head.split_once('?') {
        Some((_, name)) => name.to_owned(),
        None => match number(raw).and_then(|number| t.game.message_names.get(&number)) { Some(name) => name.clone(), None => return },
    };
    if !db::handled_internally(&name) { analyze(t, raw, &name); }
}
/// Handle one whose name is known, e.g. `("@0\vUserName\vFoo", "SMT_FRIEND_IS_CONNECTED")`.
pub fn analyze(t: &mut Tcc, parameters: &str, name: &str) {
    if t.settings.user_excluded_sys_msg.iter().any(|hidden| hidden == name) { return; }
    let Some(template) = t.db.messages.get(name).cloned() else { return };
    let m = &Message { parameters, template: &template };
    match name {
        "SMT_FRIEND_IS_CONNECTED" | "SMT_FRIEND_WALK_INTO_SAME_AREA" => {
            let friend = markup::directive(parameters, "UserName").unwrap_or("").to_owned();
            m.show_from(t, ChatChannel::Friend, &friend);
        }
        "SMT_CHAT_LINKTEXT_DISCONNECT" => dead_link(t, m),
        "SMT_BATTLE_PARTY_DIE" | "SMT_BATTLE_YOU_DIE" => who_and_what(t, m, ChatChannel::Death),
        "SMT_BATTLE_PARTY_RESURRECT" | "SMT_BATTLE_RESURRECT" => who_and_what(t, m, ChatChannel::Ress),
        "SMT_GRANT_DUNGEON_COOLTIME_AND_COUNT" => dungeon_engaged(t, m),
        "SMT_GQUEST_URGENT_NOTIFY" => {
            m.notify(t, "Guild BAM", m.channel(), 2 * 60 * 1000, false);
            daily::guild_bam_spawned(t);
            discord::guild_bam_soon(t);
        }
        "SMT_GC_SYSMSG_GUILD_CHIEF_CHANGED" => { m.notify(t, "Guild", ChatChannel::GuildNotice, -1, true); }
        "SMT_FIELD_EVENT_REWARD_AVAILABLE" => guardian_cleared(t, m),
        "SMT_FIELDBOSS_APPEAR" => {
            let text = m.notify(t, "Field Boss", m.channel(), 10_000, false);
            // "regionName" "@rgn:213", "npcName" "@creature:26#5001"
            let region = markup::directive(parameters, "regionName").and_then(|link| markup::value(link, "rgn")?.trim().parse().ok());
            let region = region.map_or_else(String::new, |id| t.db.region_name(id));
            discord::field_boss_spawned(t, &boss(t, parameters), &region, &text);
        }
        "SMT_FIELDBOSS_DIE_GUILD" | "SMT_FIELDBOSS_DIE_NOGUILD" => {
            let text = m.notify(t, "Field Boss", m.channel(), 10_000, false);
            let who = |name| markup::directive(parameters, name).unwrap_or("");
            discord::field_boss_died(t, &boss(t, parameters), who("userName"), who("guildName"), &text);
        }
        "SMT_PARTY_MATCHING_CANT_PR_NO_INFORMATION" => { m.show(t, m.channel()); crate::lfg::force_stop_publicize(t); }
        "SMT_WORLDSPAWN_NOTIFY_SPAWN" | "SMT_WORLDSPAWN_NOTIFY_DESPAWN" => { m.notify(t, "Mystery Merchant", ChatChannel::MysteryMerchant, 10_000, false); }
        _ => m.show(t, redirect(name).unwrap_or_else(|| m.channel())),
    }
}
/// Messages that TCC shows in another channel than the game does.
fn redirect(name: &str) -> Option<ChatChannel> {
    Some(match name {
        "SMT_MAX_ENCHANT_SUCCEED" => ChatChannel::Enchant,
        "SMT_ACCEPT_QUEST" | "SMT_CANT_START_QUEST" | "SMT_COMPLATE_GUILD_QUEST" | "SMT_COMPLETE_MISSION" | "SMT_COMPLETE_QUEST" | "SMT_FAILED_QUEST_COMPENSATION"
        | "SMT_FAILED_QUEST" | "SMT_FAILED_QUEST_CANCLE" | "SMT_QUEST_FAILED_GET_FLAG_PARTY_LEVEL" | "SMT_QUEST_ITEM_DELETED" | "SMT_QUEST_RESET_MESSAGE"
        | "SMT_UPDATE_QUEST_TASK" | "SMT_QUEST_SHARE_MESSAGE2" | "SMT_QUEST_USE_SKILL" | "SMT_QUEST_USE_ITEM" => ChatChannel::Quest,
        "SMT_PARTY_LOOT_ITEM_PARTYPLAYER" | "SMT_ITEM_DECOMPOSE_COMPLETE" | "SMT_WAREHOUSE_ITEM_DRAW" | "SMT_WAREHOUSE_ITEM_INSERT" => ChatChannel::Loot,
        "SMT_ACCOMPLISH_ACHIEVEMENT_GRADE_ALL" => ChatChannel::Laurel,
        "SMT_DROPDMG_DAMAGE" => ChatChannel::Damage,
        "SMT_FIELD_EVENT_ENTER" | "SMT_FIELD_EVENT_LEAVE" | "SMT_FIELD_EVENT_COMPLETE" | "SMT_FIELD_EVENT_FAIL_OVERTIME" | "SMT_FIELD_EVENT_CLEAR_REWARD_SENT"
        | "SMT_FIELD_EVENT_WORLD_ANNOUNCE" => ChatChannel::Guardian,
        "SMT_GC_MSGBOX_APPLYLIST_1" | "SMT_GC_MSGBOX_APPLYLIST_2" | "SMT_GC_MSGBOX_APPLYRESULT_1" | "SMT_GC_MSGBOX_APPLYRESULT_2" | "SMT_GC_SYSMSG_ACCEPT_GUILD_APPLY"
        | "SMT_GC_SYSMSG_GUILD_MEMBER_BANNED" | "SMT_GC_SYSMSG_GUILD_MEMBER_BANNED_2" | "SMT_GC_SYSMSG_LEAVE_GUILD" | "SMT_GC_SYSMSG_LEAVE_GUILD_FRIEND"
        | "SMT_GC_SYSMSG_REFUSE_GUILD_APPLY" => ChatChannel::Guild,
        _ => return None,
    })
}

/// One system message while it is handled.
struct Message<'a> { parameters: &'a str, template: &'a SystemMessageData }
impl Message<'_> {
    fn channel(&self) -> ChatChannel { channel_from(self.template.channel) }
    fn create(&self, t: &mut Tcc, channel: ChatChannel, author: &str) -> ChatMessage { create_system(t, self.parameters, self.template, channel, author) }
    fn show(&self, t: &mut Tcc, channel: ChatChannel) { self.show_from(t, channel, "System"); }
    fn show_from(&self, t: &mut Tcc, channel: ChatChannel, author: &str) {
        if !t.settings.chat_enabled() { return; }
        let message = self.create(t, channel, author);
        add_message(t, message);
    }
    /// Show it in chat and as a notification, which comes without the chat too. Returns its text.
    fn notify(&self, t: &mut Tcc, title: &str, channel: ChatChannel, duration_ms: i32, important: bool) -> String {
        let mut message = self.create(t, channel, "System");
        message.contains_player_name |= important;
        let text = message.plain.clone();
        notifications::add(t, title, &text, NotificationType::Info, duration_ms, NotificationTemplate::Default, -1);
        add_message(t, message);
        text
    }
}
/// `GetFieldBossName`: the creature is always the last value.
fn boss(t: &Tcc, parameters: &str) -> String {
    parameters.split('\u{b}').next_back().and_then(|link| pieces::creature(&t.db, link)).unwrap_or_else(|| "Unknown".into())
}
/// `HandleDeathMessage`, `HandleRessMessage`: names in light gray.
fn who_and_what(t: &mut Tcc, m: &Message, channel: ChatChannel) {
    if !t.settings.chat_enabled() { return; }
    let gray = |name: &str| font(name, "cccccc");
    let template = m.template.template.replace("{UserName}", &gray("{UserName}")).replace("{PartyPlayerName}", &gray("{PartyPlayerName}"));
    Message { template: &SystemMessageData { template, channel: channel.id() }, ..*m }.show(t, channel);
}
/// `HandleInvalidLink`: the party behind a clicked entry is gone.
fn dead_link(t: &mut Tcc, m: &Message) {
    if t.settings.lfg_window_settings.enabled {
        if let Some((leader, server)) = t.lfg.last_clicked {
            t.lfg.listings.retain(|l| (l.leader_id, l.server_id) != (leader, server));
            t.touch(WindowId::Lfg);
        }
    }
    if let Some(id) = t.chat.last_clicked_lfg.take() { super::remove_lfg(t, id); }
    m.show(t, m.channel());
}
fn dungeon_engaged(t: &mut Tcc, m: &Message) {
    let id = m.parameters.split_once("dungeon:").and_then(|(_, rest)| rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok());
    let elite = t.game.account.is_elite;
    if let (Some(id), Some(character)) = (id, t.game.account.current_mut()) {
        character.dungeon_info.engage(id, &t.db, elite);
        t.touch(WindowId::Dashboard);
    }
    m.show(t, m.channel());
}
/// `HandleClearedGuardianQuestsMessage`: with the number done today, in red once that is all.
fn guardian_cleared(t: &mut Tcc, m: &Message) {
    let Some(cleared) = t.game.account.current().map(|c| c.guardian_info.cleared) else { return };
    if !t.settings.chat_enabled() { return; }
    let (max, gray) = (GuardianInfo::MAX_DAILIES, |text: &str| font(text, "cccccc"));
    let count = if cleared == max { [gray("("), font(&cleared.to_string(), "ff0000"), gray(&format!("/{max})"))].concat() } else { gray(&format!("({cleared}/{max})")) };
    let template = SystemMessageData { template: format!("{} {count}", m.template.template), channel: m.template.channel };
    let mut message = Message { template: &template, ..*m }.create(t, ChatChannel::Guardian, "System");
    message.contains_player_name |= cleared == max;
    add_message(t, message);
}
