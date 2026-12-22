//! A `tcc-settings.json` the way the original writes it (Newtonsoft, indented, numbers for enums), put together by hand from its classes.
use toolbox_tcc::{enums::*, settings::Settings, Class, HotKey};

const FILE: &str = include_str!("data/tcc-settings.json");

#[test]
fn every_kind_of_setting_is_taken_over() {
    let s = Settings::parse(FILE).unwrap();
    // General
    assert_eq!((s.last_language.as_str(), s.language(), s.language_override), ("EU-EN", "NA", LanguageOverride::NA));
    assert!(!s.show_trade_lfg && s.use_hotkeys && s.ethical_mode && s.hide_handles && s.high_priority && s.show_ingame_chat);
    assert!(!s.fps_at_guardian && s.dont_show_fubh && s.integrated_gpu_sleep_workaround && s.background_notifications && s.enable_player_menu);
    assert_eq!((s.abnormality_shape, s.skill_shape, s.mention_mode), (ControlShape::Square, ControlShape::Square, MentionMode::Current));
    assert_eq!((s.cooldowns_decimal_mode, s.translation_mode), (CooldownDecimalMode::Never, TranslationMode::Separated));
    assert_eq!((s.lfg_hotkey.to_string(), s.toggle_boundaries_hotkey), ("Ctrl + Shift + U".into(), HotKey::NONE));
    assert_eq!((s.webhook_enabled_guild_bam, s.webhook_url_guild_bam.as_str(), s.webhook_message_field_boss_die.as_str()), (true, "https://example.com/hook", "{bossName} fell"));
    // Chat
    assert_eq!((s.max_messages, s.spam_threshold, s.font_size, s.chat_scroll_amount), (2147483647, 4, 18, 3));
    assert!(s.chat_enabled() && !s.show_channel && !s.show_timestamp && s.chat_timestamp_seconds && s.animate_chat_messages && !s.disable_lfg_chat_messages);
    assert_eq!(s.user_excluded_sys_msg, ["SMT_BATTLE_START", "SMT_BATTLE_END"]);
    let chat = &s.chat_windows_settings[0];
    assert_eq!((chat.hide_timeout, chat.background_opacity, chat.frame_opacity, chat.w, chat.h), (25, 0.45, 0.9, 560., 260.));
    assert!(!chat.fade_out && !chat.lfg_on && chat.can_collapse && chat.stays_collapsed && !chat.show_important);
    assert_eq!((chat.tabs[0].name.as_str(), chat.tabs[0].hidden_authors.as_slice()), ("ALL", ["System".to_owned()].as_slice()));
    assert_eq!((chat.tabs[1].showed_channels.as_slice(), chat.tabs[1].showed_keywords.len()), ([ChatChannel::Party, ChatChannel::Guild].as_slice(), 1));
    // Windows
    let cooldowns = &s.cooldown_window_settings;
    assert_eq!((cooldowns.place(Class::Warrior).position.x, cooldowns.place(Class::Warrior).buttons), (0.312, ButtonsPosition::Below));
    assert_eq!((cooldowns.place(Class::Valkyrie).position.y, cooldowns.scale, cooldowns.click_thru_mode), (0.8, 1.25, ClickThruMode::WhenDim));
    assert!(!cooldowns.show_items && cooldowns.mode == CooldownBarMode::Normal && !cooldowns.allow_off_screen);
    assert_eq!((s.character_window_settings.custom_laurel, s.character_window_settings.compact_mode), (CustomLaurel::ChampionPink, false));
    assert!(!s.npc_window_settings.hide_ingame_ui && s.npc_window_settings.hide_adds && !s.npc_window_settings.accurate_hp);
    assert_eq!((s.buff_window_settings.direction, s.buff_window_settings.overlap), (FlowDirection::LeftToRight, -2.5));
    assert_eq!((s.class_window_settings.warrior_edge_mode, s.class_window_settings.valkyrie_show_ragnarok), (WarriorEdgeMode::Bar, true));
    let group = &s.group_window_settings;
    assert_eq!((group.hide_hp_threshold, group.group_size_threshold, group.layout, group.hp_label_mode), (30, 10, GroupWindowLayout::SingleColumn, GroupHpLabelMode::Amount));
    assert_eq!((s.flight_gauge_window_settings.flip, s.flight_gauge_window_settings.rotation), (true, 15.));
    assert_eq!((s.lfg_window_settings.min_level, s.lfg_window_settings.blacklisted_words.len(), s.lfg_window_settings.auto_publicize_cooldown), (65, 2, 45));
    let loot = &s.loot_distribution_window_settings;
    assert_eq!((loot.autoroll_delay_sec, loot.roll_hot_key.to_string(), loot.auto_roll_items.as_slice()), (5, "F9".into(), [369, 45474].as_slice()));
    assert_eq!((s.notification_area_settings.max_notifications, s.notification_area_settings.default_notification_duration), (3, 8));
    // Effects
    let effects = &s.abnormality_settings;
    assert!(effects.is_favorite(4830) && effects.own.can_collapse(6001) && !effects.own.show_all && effects.group.show_all);
    assert_eq!(effects.own.list(Class::Warrior), [100800], "the list replaces the usual one");
    // What this version fixes by itself, whatever the file says.
    assert!(!s.civil_unrest_window_settings.enabled && s.perf_monitor_settings.enabled && s.enable_proxy);
}
#[test]
fn what_is_saved_again_has_every_name_of_the_original() {
    let saved = serde_json::to_value(Settings::parse(FILE).unwrap()).unwrap();
    let original: serde_json::Value = serde_json::from_str(FILE).unwrap();
    // Only the original's own housekeeping.
    const LEFT_OUT: [&str; 6] = ["LastRun", "LastScreenSize", "StatSentTime", "Npcap", "ChatSettings", "StatSentVersion"];
    for (name, value) in original.as_object().unwrap() {
        if LEFT_OUT.contains(&name.as_str()) { continue; }
        let Some(kept) = saved.get(name) else { panic!("{name} got lost") };
        for inner in value.as_object().into_iter().flatten() { assert!(kept.get(inner.0).is_some(), "{name}.{} got lost", inner.0); }
    }
}
