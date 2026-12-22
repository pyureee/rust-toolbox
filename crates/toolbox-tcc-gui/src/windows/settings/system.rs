//! "System settings", with the shortcuts.
use super::common::*;
use crate::{theme::Color, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{enums::LanguageOverride, HotKey, Settings, Tcc};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS};

/// The shortcuts and where each is saved, as the page lists them.
type Key = (&'static str, fn(&mut Settings) -> &mut HotKey);
const KEYS: &[Key] = &[
    ("Settings", |s| &mut s.settings_hotkey), ("Configure skills", |s| &mut s.skill_settings_hotkey), ("Configure my buffs", |s| &mut s.abnormal_settings_hotkey),
    ("Dashboard", |s| &mut s.dashboard_hotkey), ("Toggle clickable chat", |s| &mut s.force_clickable_chat_hotkey), ("LFG window", |s| &mut s.lfg_hotkey),
    ("Loot window", |s| &mut s.loot_distribution_window_settings.toggle_hotkey), ("Return to lobby", |s| &mut s.return_to_lobby_hotkey),
    ("Toggle boundaries", |s| &mut s.toggle_boundaries_hotkey), ("Toggle widgets", |s| &mut s.toggle_hide_all_hotkey),
];
/// Every shortcut with its keys, and another one that has the same keys.
pub(super) fn keys(s: &Settings) -> Vec<(&'static str, HotKey, Option<&'static str>)> {
    let mut s = s.clone();
    let all: Vec<_> = KEYS.iter().map(|(name, field)| (*name, *field(&mut s))).collect();
    all.iter().map(|(name, key)| (*name, *key, all.iter().find(|(other, same)| other != name && same == key && *key != HotKey::NONE).map(|(other, _)| *other))).collect()
}

pub fn page(t: &Tcc, _: &Scrolling) -> Page {
    let s = &t.settings;
    let on = |name, value: bool, field: fn(&mut Settings) -> &mut bool| tick_row(name, value, move |on, t| t.edit_settings(|s| *field(s) = on));
    const FPS: Color = Color::rgb(0x1E90FF);
    let keys = keys(s).into_iter().zip(KEYS).map(|((name, key, clash), (_, field))|
        key_row(name, key, true, clash.map(Into::into), move |key, t| t.edit_settings(|s| *field(s) = key)).enabled(s.use_hotkeys).into_any_element());
    Page {
        left: rows![
            group("System settings", rows![
                tick_row("High priority", s.high_priority, |on, t| { t.edit_settings(|s| s.high_priority = on); apply_priority(on); })
                    .note(&[Word::P("Makes Toolbox, and TCC with it, run at High CPU priority. Turn this on if you're experiencing lag in crowded areas (eg. Harrowhold)\n\n"),
                        Word::C(WARN, "Warning: "), Word::P("turning this on may affect overall system performance.")]),
                on("Enable integrated graphics sleep workaround", s.integrated_gpu_sleep_workaround, |s| &mut s.integrated_gpu_sleep_workaround).note_wide(300., &[
                    Word::P("Useful when running TCC on integrated graphic card while TERA runs on dedicated graphic card. Plays a subtle animation on Floating button's border "),
                    Word::P("to keep the integrated GPU awake and prevent delays when any TCC graphical update happens.\n\n"),
                    Word::P("It's suggested to keep it disabled to avoid messing with GPU power saving features and to save on graphical performance.")]),
                choice_row("Region override", s.language_override, LanguageOverride::ALL, LanguageOverride::label, |region, t| t.edit_settings(|s| s.set_language_override(region))),
            ]),
            group("TERA Toolbox settings", rows![
                on("Auto fps mode", s.fps_at_guardian, |s| &mut s.fps_at_guardian).note(&[Word::P("Automatically sets "), Word::C(FPS, "fps mode 3"),
                    Word::P(" when entering Guardian Legion mission zones and switches back to "), Word::C(FPS, "fps mode 1"), Word::P(" when exiting")]),
                on("Enable player menu", s.enable_player_menu, |s| &mut s.enable_player_menu),
                on("Show ingame chat messages", s.show_ingame_chat, |s| &mut s.show_ingame_chat),
            ]),
        ],
        right: rows![
            div().relative().child(section("Hotkeys settings")).child(div().id("keys").absolute().right(u(10.)).top(u(8.)).child(icon("Info", crate::theme::WHITE.a(0.4)).size(u(18.)))
                .tip_bare(note(300., &[Word::P("Use mouse to select a hotkey and press the key combination you want to assign to each command.\n\n"),
                    Word::P("Click away or press Enter to deselect the hotkey. A right click clears it.\n\nAll hotkeys "), Word::B(crate::theme::WHITE, "will"),
                    Word::P(" automatically include the Ctrl modifier.")]))),
            div().id("hotkeys").col().child(on("Enabled", s.use_hotkeys, |s| &mut s.use_hotkeys).note(&[Word::P("Enables/disables keyboard hooks.")])).children(keys),
        ],
    }
}
/// "High priority" works on the whole app, since TCC is part of it.
pub fn apply_priority(high: bool) { unsafe { SetPriorityClass(GetCurrentProcess(), if high { HIGH_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }); } }
