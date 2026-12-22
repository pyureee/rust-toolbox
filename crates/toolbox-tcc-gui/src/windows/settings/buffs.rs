//! "Buff window settings".
use super::common::*;
use crate::ui::*;
use gpui::prelude::*;
use toolbox_tcc::{enums::FlowDirection, Tcc, WindowId};

pub fn page(t: &Tcc, _: &Scrolling) -> Page {
    let (s, id) = (&t.settings.buff_window_settings, WindowId::Buffs);
    Page {
        left: rows![general(t, id, WITH_GAME_UI), group("Actions", rows![center_one(id, s.enabled), open("Open buffs settings", WindowId::SelfAbnormalConfig)])],
        right: rows![group("Specific settings", rows![
            choice_row("Direction", s.direction, FlowDirection::ALL, FlowDirection::label, |direction, t| t.edit_settings(|s| s.buff_window_settings.direction = direction)).enabled(s.enabled),
            value_row("Overlap factor", s.overlap, -4. ..=4., |value, t| t.edit_settings(|s| s.buff_window_settings.overlap = value)).enabled(s.enabled),
        ])],
    }
}
