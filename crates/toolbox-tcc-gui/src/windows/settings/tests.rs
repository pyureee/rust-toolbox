use super::{common, misc, notifications, system, PAGES};
use toolbox_tcc::{enums::LanguageOverride, testing, HotKey, WindowId};

#[test]
fn a_window_switched_on_also_shows() {
    let mut t = testing::tcc();
    common::edit(&mut t, WindowId::Boss, |w| { w.enabled = false; w.visible = false; });
    assert!(!t.settings.npc_window_settings.visible);
    common::edit(&mut t, WindowId::Boss, |w| w.enabled = true);
    assert!(t.settings.npc_window_settings.visible);
    common::edit(&mut t, WindowId::Boss, |w| w.visible = false);
    assert!(!t.settings.npc_window_settings.visible, "it can still be hidden");
}
#[test]
fn the_same_keys_twice_are_pointed_out() {
    let mut t = testing::tcc();
    assert!(system::keys(&t.settings).iter().all(|(_, _, clash)| clash.is_none()), "not with the original's own keys");
    t.settings.lfg_hotkey = t.settings.dashboard_hotkey;
    let of = |t: &toolbox_tcc::Tcc, name| system::keys(&t.settings).into_iter().find(|(n, _, _)| *n == name).unwrap().2;
    assert_eq!((of(&t, "LFG window"), of(&t, "Dashboard"), of(&t, "Settings")), (Some("Dashboard"), Some("LFG window"), None));
    (t.settings.lfg_hotkey, t.settings.dashboard_hotkey) = (HotKey::NONE, HotKey::NONE);
    assert_eq!(of(&t, "LFG window"), None);
}
#[test]
fn one_place_for_every_class() {
    let mut t = testing::tcc();
    let class = t.my_class();
    let place = &mut t.settings.cooldown_window_settings.place_mut(class).position;
    (place.x, place.y) = (0.1, 0.2);
    misc::make_global(&mut t);
    for class in toolbox_tcc::Class::ALL { assert_eq!(t.settings.cooldown_window_settings.place(*class).position.x, 0.1, "{class:?}"); }
}
#[test]
fn every_page_draws_and_the_pages_others_open_are_the_right_ones() {
    let mut t = testing::tcc();
    common::scene(&mut t, "0");
    for (title, _, page) in PAGES { let page = page(&t, &Default::default()); assert!(!page.left.is_empty(), "{title}"); }
    assert_eq!((PAGES[9].0, PAGES[11].0), ("System settings", "Misc settings"));
}
#[test]
fn a_test_notification_shows() {
    let mut t = testing::tcc();
    t.visibility.force_visible = true;
    notifications::test(&mut t);
    assert_eq!(t.notifications.shown.len() + t.notifications.queue.len(), 1);
}
#[test]
fn regions_and_message_limits_follow_the_original() {
    let mut s = toolbox_tcc::Settings::default();
    s.last_language = "RU".into();
    s.set_language_override(LanguageOverride::KR);
    assert_eq!(s.language(), "KR");
    s.set_language_override(LanguageOverride::None);
    assert_eq!(s.language(), "EU-EN");
    s.set_max_messages(0);
    assert_eq!(s.max_messages, i32::MAX);
}
