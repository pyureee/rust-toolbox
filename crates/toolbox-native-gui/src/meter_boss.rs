use crate::meter::{icon, skill_image};
use crate::meter_theme as theme;
use gpui::{
    div, point, prelude::*, px, relative, rgb, size, Bounds, Context, MouseButton, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use toolbox_native::{
    frontend::Controller,
    shinra::{hud, presentation, Preferences, SessionPollKey, View},
};
pub struct BossWindow {
    controller: Arc<Mutex<Controller>>,
    id: u64,
    view: View,
    preferences: Arc<Preferences>,
    height: f32,
    geometry_dirty: bool,
    last_poll_key: Option<SessionPollKey>,
    last_prefs_seq: u64,
    _bounds: gpui::Subscription,
}
/// Whether the window draws both the same. The time a buff has left is only in its
/// tooltip, which reads it when it opens.
fn looks_the_same(old: &View, new: &View) -> bool {
    fn seconds(boss: &hud::Boss) -> i64 {
        boss.remaining_enrage_ms.max(0) / 1000
    }
    let same_buff = |(old, new): (&hud::Buff, &hud::Buff)| {
        (old.id, old.stacks) == (new.id, new.stacks) && old.icon == new.icon
    };
    let same_boss = |(old, new): (&hud::Boss, &hud::Boss)| {
        (old.id, old.hp, old.max_hp, old.enraged, old.runemarks) == (new.id, new.hp, new.max_hp, new.enraged, new.runemarks)
            && old.name == new.name
            && seconds(old) == seconds(new)
            && old.buffs.len() == new.buffs.len()
            && old.buffs.iter().zip(&new.buffs).all(same_buff)
    };
    let left = |view: &View| (view.preferences.advanced.show_time_left && !view.bosses.is_empty())
        .then(|| (view.summary.total_damage, view.summary.interval()));
    old.me_class == new.me_class
        && old.preferences == new.preferences
        && left(old) == left(new)
        && old.bosses.len() == new.bosses.len()
        && old.bosses.iter().zip(&new.bosses).all(same_boss)
}
/// What the tooltip of a buff says now.
fn about_buff(view: &View, boss: u64, buff: u32) -> String {
    let boss = view.bosses.iter().find(|other| other.id == boss);
    let buff = boss.and_then(|boss| boss.buffs.iter().find(|other| other.id == buff));
    buff.map_or_else(String::new, |buff| {
        format!(
            "{} · {} stacks · {}s",
            buff.name,
            buff.stacks,
            buff.remaining_ms.unwrap_or(0).max(0) / 1000
        )
    })
}
struct Handle(gpui::WindowHandle<BossWindow>);
impl gpui::Global for Handle {}
impl BossWindow {
    pub fn open(
        controller: Arc<Mutex<Controller>>,
        id: u64,
        cx: &mut gpui::App,
    ) -> anyhow::Result<()> {
        if let Some(handle) = cx.try_global::<Handle>().map(|value| value.0) {
            if handle.update(cx, |_, _, _| ()).is_ok() {
                return Ok(());
            }
        }
        let (view, initial_poll_key, initial_prefs_seq) = {
            let c = controller.lock().unwrap();
            let (view, poll_key, prefs_seq) = c
                .meter_view_with_key(id)
                .ok_or_else(|| anyhow::anyhow!("Meter session is closed"))?;
            (view, Some(poll_key), prefs_seq)
        };
        let preferences = view.preferences.as_arc().clone();
        let status = &preferences.advanced.boss_gauge;
        let mut bounds = Bounds::centered(
            None,
            size(px(400. * status.scale), px(100. * status.scale)),
            cx,
        );
        let saved_origin = point(px(status.x as f32), px(status.y as f32));
        if (status.x != 0. || status.y != 0.)
            && cx
                .displays()
                .iter()
                .any(|display| display.bounds().contains(&saved_origin))
        {
            bounds.origin = saved_origin;
        }
        let handle = cx.open_window(
            WindowOptions {
                display_id: crate::meter_window::display_for(bounds, cx),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                focus: false,
                is_resizable: false,
                kind: WindowKind::PopUp,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Shinra Meter — boss HP");
                cx.new(|cx: &mut Context<Self>| {
                    let bounds_sub = cx.observe_window_bounds(window, |view, window, _| {
                        let origin = window.bounds().origin;
                        let (x, y) = (f32::from(origin.x) as f64, f32::from(origin.y) as f64);
                        if x.is_finite()
                            && y.is_finite()
                            && (view.preferences.advanced.boss_gauge.x != x
                                || view.preferences.advanced.boss_gauge.y != y)
                        {
                            let prefs = Arc::make_mut(&mut view.preferences);
                            prefs.advanced.boss_gauge.x = x;
                            prefs.advanced.boss_gauge.y = y;
                            view.geometry_dirty = true;
                        }
                    });
                    cx.spawn(async move |view, cx| loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(250))
                            .await;
                        if view
                            .update_in(cx, |view, window, cx| {
                                let dirty = view.geometry_dirty;
                                let (x, y) = (
                                    view.preferences.advanced.boss_gauge.x,
                                    view.preferences.advanced.boss_gauge.y,
                                );
                                enum BossPollResult {
                                    Unchanged,
                                    Snapshot(View, SessionPollKey, u64),
                                    Closed(Option<(Arc<Preferences>, u64)>),
                                }
                                let polled = {
                                    let c = view.controller.lock().unwrap();
                                    let poll_key = c.meter_session_poll_key(view.id);
                                    let prefs_seq = c.meter_prefs_seq();
                                    let needs_snapshot = dirty
                                        || poll_key != view.last_poll_key
                                        || prefs_seq != view.last_prefs_seq
                                        || poll_key.is_some_and(|k| k.has_live_boss_timers);
                                    if !needs_snapshot {
                                        BossPollResult::Unchanged
                                    } else if let Some((snapshot, snap_key, snap_prefs_seq)) =
                                        c.meter_view_with_key(view.id)
                                    {
                                        BossPollResult::Snapshot(
                                            snapshot,
                                            snap_key,
                                            snap_prefs_seq,
                                        )
                                    } else {
                                        BossPollResult::Closed(
                                            c.meter_preferences_shared_with_seq().ok(),
                                        )
                                    }
                                };
                                let mut changed = dirty;
                                match polled {
                                    BossPollResult::Unchanged => return,
                                    BossPollResult::Snapshot(
                                        snapshot,
                                        snap_key,
                                        snap_prefs_seq,
                                    ) => {
                                        view.last_poll_key = Some(snap_key);
                                        view.last_prefs_seq = snap_prefs_seq;
                                        changed |= !looks_the_same(&view.view, &snapshot);
                                        if view.view != snapshot {
                                            view.preferences =
                                                snapshot.preferences.as_arc().clone();
                                            view.view = snapshot;
                                        }
                                    }
                                    BossPollResult::Closed(prefs) => {
                                        view.last_poll_key = None;
                                        if let Some((p, pseq)) = prefs {
                                            view.last_prefs_seq = pseq;
                                            if !Arc::ptr_eq(&view.preferences, &p)
                                                && *view.preferences != *p
                                            {
                                                view.preferences = p;
                                                changed = true;
                                            }
                                        }
                                    }
                                }
                                if dirty {
                                    let prefs = Arc::make_mut(&mut view.preferences);
                                    prefs.advanced.boss_gauge.x = x;
                                    prefs.advanced.boss_gauge.y = y;
                                    if view
                                        .controller
                                        .lock()
                                        .unwrap()
                                        .set_meter_preferences(
                                            view.id,
                                            (*view.preferences).clone(),
                                        )
                                        .is_ok()
                                    {
                                        view.geometry_dirty = false;
                                    }
                                }
                                if !view.preferences.advanced.boss_gauge.visible {
                                    window.remove_window();
                                } else if changed {
                                    cx.notify();
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                    })
                    .detach();
                    Self {
                        controller,
                        id,
                        view,
                        preferences,
                        height: 0.,
                        geometry_dirty: false,
                        last_poll_key: initial_poll_key,
                        last_prefs_seq: initial_prefs_seq,
                        _bounds: bounds_sub,
                    }
                })
            },
        )?;
        cx.set_global(Handle(handle));
        Ok(())
    }
}
impl Render for BossWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = self.preferences.advanced.boss_gauge.scale;
        let _ = crate::meter_window::apply(
            window,
            &self.preferences,
            cx.try_global::<crate::meter_window::ShortcutReady>()
                .is_some_and(|ready| ready.0),
        );
        let show_buffs = !self.preferences.advanced.no_abnormals_in_hud;
        let height = if self.view.bosses.is_empty() {
            44.
        } else {
            self.view
                .bosses
                .iter()
                .map(|boss| {
                    CARD_BASE
                        + if self.view.me_class == 13 { RUNE_ROW } else { 0. }
                        + if show_buffs && !boss.buffs.is_empty() {
                            BUFF_GAP
                                + ((boss.buffs.len() + BUFFS_PER_ROW - 1) / BUFFS_PER_ROW) as f32
                                    * BUFF_ROW
                        } else {
                            0.
                        }
                })
                .sum::<f32>()
                + CARD_GAP * (self.view.bosses.len() - 1) as f32
        } * scale;
        if self.height != height {
            self.height = height;
            crate::meter_geometry::resize(window, size(px(400. * scale), px(height)), cx.foreground_executor());
        }
        let a = &self.preferences.appearance;
        let korean = self.preferences.language == "ko-KR";
        let card = || {
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap(px(7. * scale))
                .px(px(12. * scale))
                .py(px(10. * scale))
                .rounded(px(10. * scale))
                .bg(crate::meter::color(a.background, a.main_opacity))
                .border_1()
                .border_color(crate::meter::color(a.border, a.main_opacity))
        };
        let mut body = div()
            .id("boss-hud")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(CARD_GAP * scale))
            .text_color(rgb(theme::INK))
            .font_family("Segoe UI");
        for (index, boss) in self.view.bosses.iter().enumerate() {
            let fraction = if boss.max_hp <= 0 {
                0.
            } else {
                (boss.hp as f32 / boss.max_hp as f32).clamp(0., 1.)
            };
            let time_left = (self.preferences.advanced.show_time_left
                && boss.hp > 0
                && self.view.summary.total_damage > 0
                && self.view.summary.interval() > 0)
                .then(|| {
                    (self.view.summary.interval() as i128 * boss.hp as i128
                        / self.view.summary.total_damage) as i64
                })
                .filter(|ticks| *ticks > 0);
            let next_enrage = (fraction * 100. - 10.).max(0.);
            let mut status = div()
                .h(px(18. * scale))
                .flex()
                .items_center()
                .gap(px(10. * scale))
                .text_size(px(12. * scale))
                .text_color(rgb(theme::FAINT));
            status = if boss.enraged {
                status.child(
                    theme::chip(theme::alpha(0xff4466, 0.2), 0xffb3c0, scale)
                        .h(px(18. * scale))
                        .child(format!(
                            "Enraged · {} s",
                            boss.remaining_enrage_ms.max(0) / 1000
                        )),
                )
            } else {
                status.child(
                    div()
                        .text_color(rgb(theme::WARN))
                        .child(format!("Next enrage at {next_enrage:.0}%")),
                )
            };
            if let Some(ticks) = time_left {
                status = status.child(format!("~{} left", presentation::clock(ticks)));
            }
            status = status.child(div().flex_1()).child(format!(
                "{} / {}",
                presentation::format_value(boss.hp as i128, korean, false),
                presentation::format_value(boss.max_hp as i128, korean, false)
            ));
            let mut track = div()
                .relative()
                .h(px(8. * scale))
                .w_full()
                .rounded(px(4. * scale))
                .overflow_hidden()
                .bg(theme::alpha(0xffffff, 0.14))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(fraction))
                        .bg(rgb(if boss.enraged { 0xff0000 } else { 0x0097ce })),
                );
            if !boss.enraged && next_enrage > 0. {
                track = track.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(next_enrage / 100.))
                        .w(px(2. * scale))
                        .bg(rgb(theme::WARN)),
                );
            }
            let mut boss_card = card()
                .child(
                    div()
                        .h(px(22. * scale))
                        .flex()
                        .items_center()
                        .gap(px(8. * scale))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(14. * scale))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(boss.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(17. * scale))
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(format!("{:.2}%", fraction * 100.)),
                        )
                        .when(index == 0, |row| {
                            row.child(
                                theme::icon_button("hide-boss-hp", scale)
                                    .size(px(22. * scale))
                                    .rounded(px(6. * scale))
                                    .child(theme::glyph("close", 13. * scale, theme::MUTED))
                                    .tooltip(crate::meter_tooltip::text("Hide boss HP"))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click(cx.listener(|view, _, window, cx| view.hide(window, cx))),
                            )
                        }),
                )
                .child(track)
                .child(status);
            if self.view.me_class == 13 {
                let mut runes = div().h(px(16. * scale)).flex().items_center().gap(px(3. * scale));
                for index in 0..7 {
                    runes = runes.child(
                        div()
                            .w(px(18. * scale))
                            .h(px(8. * scale))
                            .rounded(px(2. * scale))
                            .bg(if index < boss.runemarks {
                                theme::alpha(0xffe3bd, 1.)
                            } else {
                                theme::alpha(0xffffff, 0.18)
                            }),
                    );
                }
                boss_card = boss_card.child(
                    runes.child(
                        div()
                            .ml(px(8. * scale))
                            .text_size(px(12. * scale))
                            .text_color(rgb(theme::MUTED))
                            .child(format!("Runemarks {} / 7", boss.runemarks)),
                    ),
                );
            }
            if show_buffs && !boss.buffs.is_empty() {
                let mut buffs = div().flex().flex_wrap().gap(px(4. * scale));
                let boss_id = boss.id;
                for buff in &boss.buffs {
                    let (view, buff_id) = (cx.weak_entity(), buff.id);
                    buffs = buffs.child(
                        div()
                            .id(("hud-buff", buff.id as usize))
                            .relative()
                            .size(px(26. * scale))
                            .child(
                                skill_image(&buff.icon, 26. * scale),
                            )
                            .when(buff.stacks > 1, |tile| {
                                tile.child(
                                    div()
                                        .absolute()
                                        .right(px(-3. * scale))
                                        .bottom(px(-3. * scale))
                                        .min_w(px(13. * scale))
                                        .h(px(13. * scale))
                                        .px(px(2. * scale))
                                        .rounded_full()
                                        .bg(rgb(0x0d0f12))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(9.5 * scale))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .child(buff.stacks.to_string()),
                                )
                            })
                            .tooltip(move |window, cx| {
                                let about = view.read_with(cx, |view, _| about_buff(&view.view, boss_id, buff_id));
                                crate::meter_tooltip::text(about.unwrap_or_default())(window, cx)
                            }),
                    );
                }
                boss_card = boss_card.child(buffs);
            }
            body = body.child(boss_card);
        }
        if self.view.bosses.is_empty() {
            body = body.child(
                card()
                    .h(px(44. * scale))
                    .flex_row()
                    .items_center()
                    .gap(px(8. * scale))
                    .text_size(px(12.5 * scale))
                    .text_color(rgb(theme::MUTED))
                    .child(icon("Svg.Timer", 14. * scale, 0xff000000 | theme::FAINT))
                    .child(div().flex_1().child("Waiting for boss HP"))
                    .child(
                        theme::icon_button("hide-boss-hp", scale)
                            .size(px(22. * scale))
                            .rounded(px(6. * scale))
                            .child(theme::glyph("close", 13. * scale, theme::MUTED))
                            .tooltip(crate::meter_tooltip::text("Hide boss HP"))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|view, _, window, cx| view.hide(window, cx))),
                    ),
            );
        }
        body.on_mouse_down(MouseButton::Left, |_, window, _| {
            let _ = crate::meter_window::start_drag(window);
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|view, _, window, cx| view.hide(window, cx)),
        )
    }
}
impl BossWindow {
    /// Turns the boss HP bar off in the meter settings and closes it.
    fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Arc::make_mut(&mut self.preferences)
            .advanced
            .boss_gauge
            .visible = false;
        let _ = self
            .controller
            .lock()
            .unwrap()
            .set_meter_preferences(self.id, (*self.preferences).clone());
        window.remove_window();
        cx.notify();
    }
}
/// Card heights at scale 1, used to size the window to its cards.
const CARD_BASE: f32 = 84.;
const RUNE_ROW: f32 = 23.;
const BUFF_GAP: f32 = 7.;
const BUFF_ROW: f32 = 30.;
const BUFFS_PER_ROW: usize = 12;
const CARD_GAP: f32 = 4.;
#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::*;
    use crate::meter::MeterWindow;

    #[test]
    fn the_boss_bar_is_drawn_again_only_for_what_it_shows() {
        let buff = |id| hud::Buff { id, name: format!("Buff {id}"), icon: "icon".into(), stacks: 2, remaining_ms: Some(9500) };
        let mut old = MeterWindow::sample_view(&mut Arc::default());
        old.bosses = vec![hud::Boss {
            id: 10, name: "Clawrider".into(), hp: 5, max_hp: 9, enraged: true, remaining_enrage_ms: 36_900, runemarks: 0, buffs: vec![buff(1), buff(2)],
        }];
        let after = |change: fn(&mut View)| {
            let mut new = old.clone();
            change(&mut new);
            looks_the_same(&old, &new)
        };
        let hidden: [fn(&mut View); 4] = [
            |view| view.packets += 1,
            |view| Arc::make_mut(&mut view.summary).total_damage += 1,
            |view| view.bosses[0].remaining_enrage_ms -= 250,
            |view| view.bosses[0].buffs[1].remaining_ms = Some(400),
        ];
        assert!(hidden.into_iter().all(after));
        let shown: [fn(&mut View); 11] = [
            |view| view.me_class = 13,
            |view| view.bosses[0].hp -= 1,
            |view| view.bosses[0].max_hp += 1,
            |view| view.bosses[0].enraged = false,
            |view| view.bosses[0].remaining_enrage_ms -= 1000,
            |view| view.bosses[0].runemarks = 3,
            |view| view.bosses[0].buffs[1].stacks = 3,
            |view| view.bosses[0].buffs[0].icon.clear(),
            |view| view.bosses[0].buffs.truncate(1),
            |view| view.bosses.clear(),
            |view| Arc::make_mut(&mut view.preferences.0).scale = 2.,
        ];
        for (index, change) in shown.into_iter().enumerate() {
            assert!(!after(change), "{index}");
        }
        // The time that is left needs the damage.
        Arc::make_mut(&mut old.preferences.0).advanced.show_time_left = true;
        let mut new = old.clone();
        Arc::make_mut(&mut new.summary).total_damage += 1;
        assert!(!looks_the_same(&old, &new));

        assert_eq!(about_buff(&old, 10, 2), "Buff 2 · 2 stacks · 9s");
        new.bosses[0].buffs[1].remaining_ms = Some(400);
        assert_eq!(about_buff(&new, 10, 2), "Buff 2 · 2 stacks · 0s");
        assert_eq!(about_buff(&new, 10, 3), "");
    }
}
