//! "Group window settings".
use super::common::*;
use crate::ui::*;
use gpui::prelude::*;
use toolbox_tcc::{enums::*, settings::GroupWindow, Tcc, WindowId};

pub fn page(t: &Tcc, _: &Scrolling) -> Page {
    let (s, id) = (&t.settings.group_window_settings, WindowId::Group);
    let size = |name, value: u32, field: fn(&mut GroupWindow) -> &mut u32|
        number_row(name, value.into(), 1..=30, move |value, t| t.edit_settings(|s| *field(&mut s.group_window_settings) = value as u32)).enabled(s.enabled);
    let on = |name, value: bool, field: fn(&mut GroupWindow) -> &mut bool|
        tick_row(name, value, move |on, t| t.edit_settings(|s| *field(&mut s.group_window_settings) = on)).enabled(s.enabled);
    Page {
        left: rows![general(t, id, WITH_GAME_UI), group("Actions", rows![center_one(id, s.enabled), open("Open group buff settings", WindowId::GroupAbnormalConfig)])],
        right: rows![group("Specific settings", rows![
            size("Raid mode at", s.group_size_threshold, |s| &mut s.group_size_threshold)
                .note(&[Word::P("Set the max group size for using big party members indicators (1 to always show raid indicators; 30 to always show party indicators).")]),
            size("Hide buffs at", s.hide_buffs_threshold, |s| &mut s.hide_buffs_threshold)
                .note(&[Word::P("Hides buffs row when members count is above this value. Tracking will still be active and current buffs will be showed if turned back off.")]),
            size("Hide debuffs threshold", s.hide_debuffs_threshold, |s| &mut s.hide_debuffs_threshold)
                .note(&[Word::P("Hides debuffs row when members count is above this value. Tracking will still be active and current debuffs will be showed if turned back off.")]),
            size("Disable (de)buffs animations at", s.disable_abnormalities_animation_threshold, |s| &mut s.disable_abnormalities_animation_threshold)
                .note(&[Word::P("Disables animations for buffs and debuffs when members count is above this value.")]),
            size("Disable (de)buffs at", s.disable_abnormalities_threshold, |s| &mut s.disable_abnormalities_threshold)
                .note(&[Word::P("Completely disables party members' abnormalities tracking to save performance.\n\n"), Word::C(WARN, "Warning: "),
                    Word::P("party members' HP bar will not become purple when a player is debuffed.\n\n"), Word::C(HINT, "Note: "),
                    Word::P("if turned back on while in a party, pre-existing (de)buffs will not be visible until refreshed.\n\n"), Word::C(HINT, "Note: "),
                    Word::P("warriors will not be moved to tank or dps column when switching between stances.")]),
            size("Disable HP at", s.hide_hp_threshold, |s| &mut s.hide_hp_threshold)
                .note(&[Word::P("Disable party members' HP tracking to save performance. HP bars will be hidden.")]),
            size("Disable MP at", s.hide_mp_threshold, |s| &mut s.hide_mp_threshold)
                .note(&[Word::P("Disable party members' MP tracking to save performance (recommended). MP bars will be hidden.")]),
            size("Disable ST at", s.hide_st_threshold, |s| &mut s.hide_st_threshold)
                .note(&[Word::P("Disable party members' ST tracking to save performance. ST bars will be hidden.")]),
            on("Hide me", s.ignore_me, |s| &mut s.ignore_me).note(&[Word::P("Hides current player from group window.")]),
            on("Show only aggro debuff in HH", s.show_only_aggro_stacks, |s| &mut s.show_only_aggro_stacks)
                .note(&[Word::P("Hide all buffs and debuffs except aggro stacks during HH phase 2, 3, and 4.\n"),
                    Word::C(WARN, "Requires 'Hide debuffs' and 'Disable (de)buffs' to be above the size of the group.")]),
            on("Show laurels", s.show_laurels, |s| &mut s.show_laurels).note(&[Word::P("Enables party members' laurels.")]),
            on("Show awaken icon", s.show_awaken_icon, |s| &mut s.show_awaken_icon).note(&[Word::P("Enables party members awaken icon.")]),
            on("Show group info", s.show_details, |s| &mut s.show_details).note(&[Word::P("Enables party members info panel.")]),
            choice_row("Window mode", s.layout, GroupWindowLayout::ALL, GroupWindowLayout::label, |layout, t| t.edit_settings(|s| s.group_window_settings.layout = layout)).enabled(s.enabled),
            choice_row("HP labels mode", s.hp_label_mode, GroupHpLabelMode::ALL, GroupHpLabelMode::label, |mode, t| t.edit_settings(|s| s.group_window_settings.hp_label_mode = mode)).enabled(s.enabled),
        ])],
    }
}
