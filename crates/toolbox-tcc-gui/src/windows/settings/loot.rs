//! "Loot window settings".
use super::common::*;
use crate::ui::*;
use gpui::prelude::*;
use toolbox_tcc::{Tcc, WindowId};
use Common::*;

pub fn page(t: &Tcc, _: &Scrolling) -> Page {
    let (s, id) = (&t.settings.loot_distribution_window_settings, WindowId::LootDistribution);
    Page {
        left: rows![general(t, id, &[Enabled, ShowAlways, OffScreen, AutoDim, ClickThrough, MaxOpacity, DimOpacity, HideInGame]),
            group("Actions", rows![center_one(id, s.enabled), open("Item lists...", WindowId::LootFilterConfig)])],
        right: rows![group("Specific settings", rows![
            tick_row("Show window automatically", s.auto_show_upon_roll, |on, t| t.edit_settings(|s| s.loot_distribution_window_settings.auto_show_upon_roll = on)).enabled(s.enabled),
            key_row("Roll hotkey", s.roll_hot_key, false, None, |key, t| t.edit_settings(|s| s.loot_distribution_window_settings.set_roll_hotkey(key))).enabled(s.enabled),
            key_row("Pass hotkey", s.pass_hot_key, false, None, |key, t| t.edit_settings(|s| s.loot_distribution_window_settings.set_pass_hotkey(key))).enabled(s.enabled),
            tick_row("Always auto-roll on all items", s.always_roll, |on, t| t.edit_settings(|s| s.loot_distribution_window_settings.set_always_roll(on))).enabled(s.enabled),
            tick_row("Always auto-drop on all items", s.always_pass, |on, t| t.edit_settings(|s| s.loot_distribution_window_settings.set_always_pass(on))).enabled(s.enabled),
            number_row("Auto-roll delay (s)", s.autoroll_delay_sec.into(), 0..=59, |value, t| t.edit_settings(|s| s.loot_distribution_window_settings.autoroll_delay_sec = value as i32))
                .note(&[Word::P("How long to wait before the chosen roll or pass is sent.")]).enabled(s.enabled),
        ])],
    }
}
