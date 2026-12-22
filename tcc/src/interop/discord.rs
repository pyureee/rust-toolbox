//! Messages to a Discord webhook (`Discord`), and which events send one (`GameEventManager`, `TccUtils`).
use super::{ask, firebase, Request};
use crate::{enums::*, settings, HttpRequest, Tcc};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Message { pub webhook: String, pub text: String, pub username: String }

/// Send `message` to a webhook as `username`. Does nothing without an address.
/// Of all players with the same webhook only one really sends it (see `firebase`).
pub fn fire_webhook(t: &mut Tcc, webhook: &str, message: &str, username: &str) {
    if webhook.is_empty() { return; }
    if !webhook.starts_with("https://") && !webhook.starts_with("http://") { return failed(t, "the webhook is not a web address"); }
    firebase::request(t, Message { webhook: webhook.into(), text: message.into(), username: username.into() });
}
pub(super) fn send(t: &mut Tcc, message: Message) {
    let body = serde_json::json!({ "content": message.text, "username": message.username, "avatar_url": "http://i.imgur.com/8IltuVz.png" });
    let headers = vec![("Content-Type".into(), "application/json".into())];
    ask(t, HttpRequest { method: "POST", url: message.webhook, headers, body: Some(body.to_string()) }, Request::Webhook);
}
pub(super) fn failed(t: &mut Tcc, error: &str) {
    t.notify("TCC Discord notifier", "Failed to send Discord notification.", NotificationType::Error);
    t.log(format!("Failed to execute webhook: {error}"));
}

/// `FocusManager.IsForeground`.
fn in_front(t: &Tcc) -> bool { crate::visibility::is_foreground(t) }
/// `TccUtils.CheckDiscordNotify`: tell Discord about a mention while the game is in the background.
pub fn notify_mention(t: &mut Tcc, message: &str, username: &str) {
    if in_front(t) || !t.settings.webhook_enabled_mentions { return; }
    let webhook = t.settings.webhook_url_mentions.clone();
    fire_webhook(t, &webhook, message, username);
}
/// `TccUtils.CheckWindowNotify`: a notification while the game is in the background.
pub fn notify_background(t: &mut Tcc, message: &str, title: &str) {
    if in_front(t) || !t.settings.background_notifications { return; }
    crate::notifications::add(t, title, message, NotificationType::None, 6000, NotificationTemplate::Default, -1);
}

/// `ExecuteGuildBamWebhook`: the guild BAM comes soon.
pub fn guild_bam_soon(t: &mut Tcc) {
    if !t.settings.webhook_enabled_guild_bam { return; }
    let (webhook, text) = (t.settings.webhook_url_guild_bam.clone(), t.settings.webhook_message_guild_bam.clone());
    fire_webhook(t, &webhook, &text, settings::VERSION);
}
/// `ExecuteFieldBossSpawnWebhook`. `default` is sent when the player's own text is empty.
pub fn field_boss_spawned(t: &mut Tcc, boss: &str, region: &str, default: &str) {
    let text = t.settings.webhook_message_field_boss_spawn.clone();
    field_boss(t, text, &[("{bossName}", boss), ("{regionName}", region)], default);
}
/// `ExecuteFieldBossDieWebhook`. Without a guild it says `-no guild-`.
pub fn field_boss_died(t: &mut Tcc, boss: &str, user: &str, guild: &str, default: &str) {
    let text = t.settings.webhook_message_field_boss_die.clone();
    field_boss(t, text, &[("{bossName}", boss), ("{userName}", user), ("{guildName}", if guild.is_empty() { "-no guild-" } else { guild })], default);
}
fn field_boss(t: &mut Tcc, mut text: String, values: &[(&str, &str)], default: &str) {
    if !t.settings.webhook_enabled_field_boss { return; }
    if text.contains("{time}") {
        let time = chrono::DateTime::from_timestamp_millis(t.now).unwrap_or_default().with_timezone(&chrono::Local);
        text = text.replace("{time}", &time.format("%Y/%m/%d %H:%M%p").to_string());
    }
    for (name, value) in values { text = text.replace(name, value); }
    let webhook = t.settings.webhook_url_field_boss.clone();
    fire_webhook(t, &webhook, if text.is_empty() { default } else { &text }, settings::VERSION);
}

#[cfg(test)]
mod tests {
    use crate::{testing, Action, Event, HttpRequest, Tcc};
    fn requests(t: &mut Tcc) -> Vec<(u64, HttpRequest)> {
        t.take_actions().into_iter().filter_map(|a| if let Action::Http { id, request } = a { Some((id, request)) } else { None }).collect()
    }
    fn boss() -> Tcc {
        let mut t = testing::tcc();
        (t.settings.webhook_enabled_field_boss, t.settings.webhook_url_field_boss) = (true, "https://discord.com/api/webhooks/1/x".into());
        t.game.account_name_hash = "me".into();
        super::field_boss_spawned(&mut t, "Hazard", "Harbor", "default");
        t
    }
    #[test]
    fn one_of_several_players_sends_the_message() {
        let mut t = boss();
        let [(id, ask)] = &requests(&mut t)[..] else { panic!() };
        assert!(ask.url.ends_with("/fire_webhook") && ask.body.as_ref().unwrap().contains("\"user\":\"me\"") && !ask.body.as_ref().unwrap().contains("discord"));
        t.event(Event::Http { id: *id, result: Ok("{\"canFire\": true}".into()) });
        let [(id, send)] = &requests(&mut t)[..] else { panic!() };
        assert_eq!(send.url, "https://discord.com/api/webhooks/1/x");
        assert!(send.body.as_ref().unwrap().contains("\"content\":\"@here Hazard spawned in Harbor!\"") && send.body.as_ref().unwrap().contains("TCC v1.4.166"));
        t.event(Event::Http { id: *id, result: Ok(String::new()) });
        assert!(!t.has_actions());
    }
    #[test]
    fn another_player_was_first_or_nobody_can_tell() {
        let mut t = boss();
        let id = requests(&mut t)[0].0;
        t.event(Event::Http { id, result: Ok("{\"canFire\": false}".into()) });
        assert!(requests(&mut t).is_empty());
        for result in [Err("timeout".to_owned()), Ok("nonsense".to_owned())] {
            let mut t = boss();
            let id = requests(&mut t)[0].0;
            t.event(Event::Http { id, result });
            assert_eq!(requests(&mut t).len(), 1, "without an answer the message is sent anyway");
        }
    }
    #[test]
    fn mentions_are_only_sent_from_the_background() {
        let mut t = testing::tcc();
        (t.settings.webhook_enabled_mentions, t.settings.webhook_url_mentions) = (true, "https://x".into());
        t.visibility.foreground = true;
        super::notify_mention(&mut t, "hi", "Foo");
        assert!(requests(&mut t).is_empty());
        t.visibility.foreground = false;
        super::notify_mention(&mut t, "hi", "Foo");
        assert_eq!(requests(&mut t).len(), 1);
    }
}
