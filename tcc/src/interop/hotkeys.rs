//! What each shortcut does. The windows side listens for the keys and reports them as `Event::HotKey`.
use crate::{actions::{UiAction, WindowId}, enums::*, settings::HotKey, GameAction, Tcc};
#[derive(Clone, Debug, Default)]
pub struct State {
    /// A new combination is being picked in the settings: nothing may react to it.
    paused: bool,
    /// The chat windows take the mouse whatever their click-through setting says (`ForcedClickable`).
    pub chat_clickable: bool,
}

/// Everything a shortcut can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Lfg, Dashboard, Settings, SkillSettings, AbnormalSettings, ForceClickableChat, ReturnToLobby, ToggleBoundaries, ToggleHideAll, ShowLoot,
    /// For the item being handed out: roll, pass, or decide later. `loot` does these.
    LootRoll, LootPass, LootWait,
}
/// Every shortcut with its keys, in the order TCC registers them.
fn all(t: &Tcc) -> [(Shortcut, HotKey); 13] {
    let (s, loot) = (&t.settings, &t.settings.loot_distribution_window_settings);
    // The keys that roll and pass in the game's own window do it for all items of a kind with Shift.
    let with = |key: HotKey, modifier| HotKey { modifier, ..key };
    [
        (Shortcut::ToggleBoundaries, s.toggle_boundaries_hotkey), (Shortcut::ToggleHideAll, s.toggle_hide_all_hotkey), (Shortcut::SkillSettings, s.skill_settings_hotkey),
        (Shortcut::AbnormalSettings, s.abnormal_settings_hotkey), (Shortcut::ForceClickableChat, s.force_clickable_chat_hotkey), (Shortcut::Dashboard, s.dashboard_hotkey),
        (Shortcut::Lfg, s.lfg_hotkey), (Shortcut::ShowLoot, loot.toggle_hotkey), (Shortcut::LootRoll, with(loot.roll_hot_key, HotKey::SHIFT)),
        (Shortcut::LootPass, with(loot.pass_hot_key, HotKey::SHIFT)), (Shortcut::LootWait, with(loot.pass_hot_key, HotKey::SHIFT | HotKey::CONTROL)),
        (Shortcut::Settings, s.settings_hotkey), (Shortcut::ReturnToLobby, s.return_to_lobby_hotkey),
    ]
}
/// The shortcuts to listen for right now: none while the player types in the game's chat. The caller looks whether the game is in front.
pub fn active(t: &Tcc) -> Vec<HotKey> {
    if !t.settings.use_hotkeys || t.game.in_game_chat_open || t.interop.hotkeys.paused { return vec![]; }
    let mut keys: Vec<_> = all(t).iter().map(|(_, key)| *key).filter(|key| key.key != 0).collect();
    keys.sort_by_key(|key| (key.key, key.modifier));
    keys.dedup();
    keys
}
/// What a combination stands for. The one registered last wins, as in TCC.
pub fn shortcut(t: &Tcc, key: HotKey) -> Option<Shortcut> { all(t).iter().rev().find(|(_, k)| k.key != 0 && *k == key).map(|(shortcut, _)| *shortcut) }
/// Stop reacting while a settings row waits for a new combination (`KeyboardHook.Disable` in `HotkeySetting`).
pub fn pause(t: &mut Tcc, paused: bool) { t.interop.hotkeys.paused = paused; }

pub(super) fn pressed(t: &mut Tcc, key: HotKey) {
    match shortcut(t, key) {
        Some(Shortcut::Lfg) => if t.game.logged { t.ui(UiAction::Toggle(WindowId::Lfg)) },
        Some(Shortcut::Dashboard) => t.ui(UiAction::Toggle(WindowId::Dashboard)),
        Some(Shortcut::Settings) => t.ui(UiAction::Toggle(WindowId::Settings)),
        Some(Shortcut::SkillSettings) => if t.game.logged { t.ui(UiAction::Toggle(WindowId::SkillConfig)) },
        Some(Shortcut::AbnormalSettings) => t.ui(UiAction::Show(WindowId::SelfAbnormalConfig)),
        Some(Shortcut::ForceClickableChat) => force_clickable_chat(t),
        Some(Shortcut::ReturnToLobby) => if t.game.logged && !t.game.loading_screen && !t.game.combat() { t.send(GameAction::ReturnToLobby) },
        Some(Shortcut::ToggleBoundaries) => { t.visibility.show_boundaries ^= true; t.touch_all(); }
        Some(Shortcut::ToggleHideAll) => { t.visibility.hide_all ^= true; t.touch_all(); }
        Some(Shortcut::ShowLoot) => if t.game.group.in_group { t.ui(UiAction::Show(WindowId::LootDistribution)) },
        Some(Shortcut::LootRoll | Shortcut::LootPass | Shortcut::LootWait) | None => {}
    }
}
/// `ChatManager.ToggleForcedClickThru`.
fn force_clickable_chat(t: &mut Tcc) {
    if t.settings.chat_windows_settings.is_empty() { return; }
    t.interop.hotkeys.chat_clickable ^= true;
    t.touch_all();
    let text = format!("Forcing chat clickable turned {}", if t.interop.hotkeys.chat_clickable { "on" } else { "off" });
    crate::notifications::add(t, "TCC", &text, NotificationType::None, 2000, NotificationTemplate::Default, -1);
    t.say(&text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{testing, Action, Event};
    #[test]
    fn shortcuts_rest_while_typing() {
        let mut t = testing::tcc();
        assert_eq!(active(&t).len(), 13);
        t.settings.lfg_hotkey = HotKey::NONE;
        t.settings.dashboard_hotkey = t.settings.settings_hotkey;
        assert_eq!(active(&t).len(), 11, "none and the same twice are left out");
        assert_eq!(shortcut(&t, t.settings.settings_hotkey), Some(Shortcut::Settings));
        t.game.in_game_chat_open = true;
        assert!(active(&t).is_empty());
        t.game.in_game_chat_open = false;
        pause(&mut t, true);
        assert!(active(&t).is_empty());
    }
    #[test]
    fn each_does_its_thing() {
        let mut t = testing::tcc();
        let lobby = t.settings.return_to_lobby_hotkey;
        t.event(Event::HotKey(lobby));
        assert!(!t.has_actions(), "nowhere to return from");
        (t.game.logged, t.game.loading_screen) = (true, false);
        t.event(Event::HotKey(lobby));
        t.event(Event::HotKey(t.settings.dashboard_hotkey));
        t.event(Event::HotKey(t.settings.toggle_hide_all_hotkey));
        assert_eq!(t.take_actions(), [Action::Game(GameAction::ReturnToLobby), Action::Ui(UiAction::Toggle(WindowId::Dashboard))]);
        assert!(t.visibility.hide_all);
    }
}
