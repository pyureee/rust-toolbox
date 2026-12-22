//! "Misc settings": the small windows and what belongs to no window.
use super::common::*;
use crate::{hub, theme, ui::*};
use gpui::prelude::*;
use toolbox_tcc::{enums::*, Tcc, WindowId};
use Common::*;

const ALL_CLASSES: &str = "Copy current window positions to all classes";
pub fn page(t: &Tcc, _: &Scrolling) -> Page {
    let (s, flight, lfg) = (&t.settings, &t.settings.flight_gauge_window_settings, &t.settings.lfg_window_settings);
    Page {
        left: rows![
            group("Flight gauge", rows![
                window_row(t, WindowId::Flight, Enabled).note(&[Word::P("Enables/disables flight gauge.")]), window_row(t, WindowId::Flight, ClickThrough),
                tick_row("Flip gauge", flight.flip, |on, t| t.edit_settings(|s| s.flight_gauge_window_settings.flip = on)).enabled(flight.enabled),
                value_row("Gauge rotation", flight.rotation, 0. ..=360., |value, t| t.edit_settings(|s| s.flight_gauge_window_settings.rotation = value)).enabled(flight.enabled),
                window_row(t, WindowId::Flight, HideInGame), to_center("Move gauge to center screen", flight.enabled, |_| vec![WindowId::Flight]),
            ]),
            group("Floating button", rows![
                tick_row("Show notification bubble", s.floating_button_settings.show_notification_bubble, |on, t| t.edit_settings(|s| s.floating_button_settings.show_notification_bubble = on)),
                window_row(t, WindowId::FloatingButton, ShowAlways), window_row(t, WindowId::FloatingButton, ClickThrough),
            ]),
            group("LFG window", rows![
                tick_row("Enabled", lfg.enabled, |on, t| edit(t, WindowId::Lfg, |w| w.enabled = on)).note(&[Word::P("Enables/disables TCC LFG window.")]),
                tick_row("Hide trade listings", lfg.hide_trade_listings, |on, t| t.edit_settings(|s| s.lfg_window_settings.hide_trade_listings = on))
                    .note(&[Word::P("Hides/shows trade LFGs.")]).enabled(lfg.enabled),
                open("Configure LFG filter", WindowId::LfgFilterConfig),
            ]),
        ],
        right: rows![
            group("Other settings", rows![
                tick_row("Hide handles", s.hide_handles, |on, t| t.edit_settings(|s| s.hide_handles = on)).note(&[Word::P("Hides windows' handles.")]),
                choice_row("Decimals in cooldowns", s.cooldowns_decimal_mode, CooldownDecimalMode::ALL, CooldownDecimalMode::label, |mode, t| t.edit_settings(|s| s.cooldowns_decimal_mode = mode)),
                choice_row("Abnormalities shape", s.abnormality_shape, ControlShape::ALL, ControlShape::label, |shape, t| t.edit_settings(|s| s.abnormality_shape = shape)),
                choice_row("Mention mode", s.mention_mode, MentionMode::ALL, MentionMode::label, |mode, t| t.edit_settings(|s| s.mention_mode = mode)).note_wide(300., &[
                    Word::P("Sets the method used to trigger chat mentions (highlighted chat messages and background notifications).\n\n"),
                    Word::B(theme::TCC_NORMAL_GRADIENT0, "Disabled"), Word::P(": mentions are not triggered.\n\n"),
                    Word::B(theme::TCC_NORMAL_GRADIENT0, "Current character"), Word::P(": mentions are triggered based on currently logged character name.\n\n"),
                    Word::B(theme::TCC_NORMAL_GRADIENT0, "All characters"), Word::P(": mentions are triggered based on all registered character names.")]),
                tick_row("Ethical mode", s.ethical_mode, |on, t| t.edit_settings(|s| s.ethical_mode = on)).note(&[
                    Word::P("Disables some info which are not natively displayed in game and considered 'unethical' by some:\n- Enrage info in boss HP bars\n- Timers info in boss HP bars\n"),
                    Word::P("- Dragon passive cooldown\n- Insignia of the punisher cooldown\n- Concentration cooldown")]),
            ]),
            group("Windows actions", rows![
                action(ALL_CLASSES, true, make_global).tip_bare(note(200., &[Word::P("Use current window positions for all classes")])),
                to_center("Move all windows to center screen", true, all_windows)
                    .tip_bare(note(200., &[Word::P("Move all windows to the center of the primary screen. Use only in case some windows are outside the screen.")])),
            ]),
            group("Misc actions", rows![
                action_button("Open config folder", "Open config folder", "", theme::DEFENSIVE_STANCE, true).on_click(|_, _, cx| {
                    let folder = hub::with(cx, |t| t.folder.clone());
                    cx.open_with_system(&folder);
                }).tip_bare(note(200., &[Word::P("Opens the folder with TCC's settings and tables.")])),
                open("Open welcome window", WindowId::Welcome),
            ]),
        ],
    }
}
/// `WindowManager.MakeGlobal`.
pub(super) fn make_global(t: &mut Tcc) {
    for id in all_windows(t) { t.edit_window(id, |window, class| window.make_global(class)); }
    t.edit_settings(|_| {});
    t.save_settings();
}
