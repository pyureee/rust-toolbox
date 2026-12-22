//! "Discord settings": the messages TCC sends to webhooks.
use super::common::*;
use crate::ui::*;
use gpui::prelude::*;
use toolbox_tcc::{interop::firebase, Settings, Tcc};

pub fn page(t: &Tcc, _: &Scrolling) -> Page {
    let (s, logged) = (&t.settings, t.game.logged);
    let on = |value: bool, field: fn(&mut Settings) -> &mut bool| tick_row("Enabled", value, move |on, t| t.edit_settings(|s| *field(s) = on));
    let text = |name, value: &str, enabled: bool, field: fn(&mut Settings) -> &mut String| text_row(name, value, move |text, t| t.edit_settings(|s| *field(s) = text)).enabled(enabled);
    // Players of one guild share a webhook: registering it makes sure that only one of them sends each message.
    let confirm = |url: &str, enabled: bool| { let url = url.to_owned(); action("Confirm", enabled && logged, move |t| firebase::register_webhook(t, &url, true)) };
    let (bam, boss, mentions) = (s.webhook_enabled_guild_bam, s.webhook_enabled_field_boss, s.webhook_enabled_mentions);
    Page {
        left: rows![
            group("Guild BAM", rows![
                on(bam, |s| &mut s.webhook_enabled_guild_bam), text("Webhook", &s.webhook_url_guild_bam, bam, |s| &mut s.webhook_url_guild_bam),
                text("Message", &s.webhook_message_guild_bam, bam, |s| &mut s.webhook_message_guild_bam), confirm(&s.webhook_url_guild_bam, bam),
            ]),
            group("Field bosses", rows![
                on(boss, |s| &mut s.webhook_enabled_field_boss), text("Webhook", &s.webhook_url_field_boss, boss, |s| &mut s.webhook_url_field_boss),
                text("Spawn message", &s.webhook_message_field_boss_spawn, boss, |s| &mut s.webhook_message_field_boss_spawn),
                text("Death message", &s.webhook_message_field_boss_die, boss, |s| &mut s.webhook_message_field_boss_die), confirm(&s.webhook_url_field_boss, boss),
            ]),
            group("Mentions", rows![
                on(mentions, |s| &mut s.webhook_enabled_mentions).enabled(s.background_notifications),
                text("Webhook", &s.webhook_url_mentions, mentions, |s| &mut s.webhook_url_mentions),
            ]),
        ],
        right: vec![],
    }
}
