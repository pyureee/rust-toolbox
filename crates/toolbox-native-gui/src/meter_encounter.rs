//! Boss debuff window from windows/entitystatsmain.xaml.
use crate::meter::{color, skill_image};
use crate::meter_theme as theme;
use gpui::{
    div, point, prelude::*, px, relative, rgb, size, Bounds, Context, MouseButton, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::Duration,
};
use toolbox_native::{
    frontend::Controller,
    shinra::{
        presentation,
        report::{BuffRow, EncounterReport},
        Preferences, SessionPollKey,
    },
};
pub struct EncounterWindow {
    controller: Arc<Mutex<Controller>>,
    id: u64,
    report: EncounterReport,
    /// What the report was made from.
    seen: Option<SessionPollKey>,
    preferences: Arc<Preferences>,
    prefs_seq: u64,
    expanded: BTreeSet<u32>,
    height: f32,
    geometry_dirty: bool,
    _bounds: gpui::Subscription,
}
/// Whether the table shows both the same.
fn looks_the_same(old: &[BuffRow], new: &[BuffRow]) -> bool {
    old.len() == new.len()
        && old.iter().zip(new).all(|(old, new)| {
            let BuffRow { id, name, icon, tooltip, duration, interval, stacks, caster_class } = old;
            (*id, *duration, *interval, *caster_class) == (new.id, new.duration, new.interval, new.caster_class)
                && (name, icon, tooltip) == (&new.name, &new.icon, &new.tooltip)
                && stacks.iter().map(|stack| (stack.stack, stack.duration))
                    .eq(new.stacks.iter().map(|stack| (stack.stack, stack.duration)))
        })
}
impl EncounterWindow {
    pub fn open(
        controller: Arc<Mutex<Controller>>,
        id: u64,
        cx: &mut gpui::App,
    ) -> anyhow::Result<()> {
        let (report, (preferences, prefs_seq)) = {
            let c = controller.lock().unwrap();
            (c.meter_encounter(id)?, c.meter_preferences_shared_with_seq()?)
        };
        Self::open_with(controller, id, report, preferences, prefs_seq, cx)?;
        Ok(())
    }
    fn open_with(
        controller: Arc<Mutex<Controller>>,
        id: u64,
        report: EncounterReport,
        preferences: Arc<Preferences>,
        prefs_seq: u64,
        cx: &mut gpui::App,
    ) -> anyhow::Result<gpui::WindowHandle<Self>> {
        let status = &preferences.advanced.debuffs;
        let scale = preferences.scale * status.scale;
        let mut bounds = Bounds::centered(None, size(px(665. * scale), px(150. * scale)), cx);
        let saved_origin = point(px(status.x as f32), px(status.y as f32));
        if (status.x != 0. || status.y != 0.)
            && cx
                .displays()
                .iter()
                .any(|display| display.bounds().contains(&saved_origin))
        {
            bounds.origin = saved_origin;
        }
        cx.open_window(
            WindowOptions {
                display_id: crate::meter_window::display_for(bounds, cx),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                focus: false,
                kind: WindowKind::PopUp,
                is_resizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Shinra Meter — encounter debuffs");
                cx.new(|cx: &mut Context<Self>| {
                    let bounds_sub = cx.observe_window_bounds(window, |view, window, _| {
                        let origin = window.bounds().origin;
                        let (x, y) = (f32::from(origin.x) as f64, f32::from(origin.y) as f64);
                        if x.is_finite()
                            && y.is_finite()
                            && (view.preferences.advanced.debuffs.x != x
                                || view.preferences.advanced.debuffs.y != y)
                        {
                            let place = &mut Arc::make_mut(&mut view.preferences).advanced.debuffs;
                            (place.x, place.y) = (x, y);
                            view.geometry_dirty = true;
                        }
                    });
                    cx.spawn(async move |view, cx| loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(250))
                            .await;
                        let Ok((controller, id, seen, prefs_seq, moved)) = view.read_with(cx, |view, _| {
                            (view.controller.clone(), view.id, view.seen, view.prefs_seq, view.geometry_dirty)
                        }) else {
                            break;
                        };
                        let (report, preferences) = cx
                            .background_executor()
                            .spawn(async move {
                                let c = controller.lock().unwrap();
                                let now = c.meter_session_poll_key(id).map(|mut key| {
                                    // The table has no running clocks.
                                    key.has_live_boss_timers = false;
                                    key
                                });
                                let report = (now.is_none() || now != seen).then(|| (c.meter_encounter(id), now));
                                let preferences = (moved || c.meter_prefs_seq() != prefs_seq)
                                    .then(|| c.meter_preferences_shared_with_seq());
                                (report, preferences)
                            })
                            .await;
                        if report.is_none() && preferences.is_none() {
                            continue;
                        }
                        if view
                            .update(cx, |view, cx| {
                                let mut changed = false;
                                if let Some((result, seen)) = report {
                                    view.seen = seen;
                                    if let Ok(report) = result {
                                        changed = !looks_the_same(&view.report.buffs, &report.buffs);
                                        view.report = report;
                                    }
                                }
                                // Moved just now: saved next time, with the settings read then.
                                let dirty = view.geometry_dirty && preferences.is_some();
                                let (x, y) = (
                                    view.preferences.advanced.debuffs.x,
                                    view.preferences.advanced.debuffs.y,
                                );
                                if let Some(Ok((next, seq))) = preferences {
                                    changed |= *view.preferences != *next;
                                    view.preferences = next;
                                    view.prefs_seq = seq;
                                }
                                if dirty {
                                    let place = &mut Arc::make_mut(&mut view.preferences).advanced.debuffs;
                                    (place.x, place.y) = (x, y);
                                    if view
                                        .controller
                                        .lock()
                                        .unwrap()
                                        .set_meter_preferences(view.id, (*view.preferences).clone())
                                        .is_ok()
                                    {
                                        view.geometry_dirty = false;
                                    }
                                }
                                if changed {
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
                        report,
                        seen: None,
                        preferences,
                        prefs_seq,
                        expanded: BTreeSet::new(),
                        height: 0.,
                        geometry_dirty: false,
                        _bounds: bounds_sub,
                    }
                })
            },
        )
    }
    fn cell(text: impl Into<gpui::SharedString>, width: f32, s: f32) -> gpui::Div {
        div()
            .w(px(width * s))
            .flex_shrink_0()
            .text_right()
            .px(px(6. * s))
            .overflow_hidden()
            .child(text.into())
    }
    fn share(percent: i64, strong: bool, s: f32) -> gpui::Div {
        Self::cell(format!("{percent}%"), 70., s).child(
            div()
                .mt(px(3. * s))
                .h(px(4. * s))
                .w_full()
                .rounded(px(2. * s))
                .bg(theme::alpha(0xffffff, 0.12))
                .child(
                    div()
                        .h_full()
                        .w(relative((percent.clamp(0, 100)) as f32 / 100.))
                        .rounded(px(2. * s))
                        .bg(rgb(if strong { theme::ACCENT } else { theme::MUTED })),
                ),
        )
    }
}
const TITLE: f32 = 44.;
const HEADER: f32 = 32.;
const ROW: f32 = 46.;
const STACK: f32 = 32.;
impl Render for EncounterWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = crate::meter_window::apply(
            window,
            &self.preferences,
            cx.try_global::<crate::meter_window::ShortcutReady>()
                .is_some_and(|ready| ready.0),
        );
        let s = self.preferences.scale * self.preferences.advanced.debuffs.scale;
        let content = (HEADER
            + self
                .report
                .buffs
                .iter()
                .map(|buff| {
                    ROW + if self.expanded.contains(&buff.id) {
                        STACK * buff.stacks.len() as f32
                    } else {
                        0.
                    }
                })
                .sum::<f32>())
        .min(500.);
        let height = (TITLE + content) * s + 2.;
        if self.height != height {
            self.height = height;
            crate::meter_geometry::resize(window, size(px(665. * s), px(height)), cx.foreground_executor());
        }
        let mut table = div()
            .id("encounter-buffs")
            .max_h(px(500. * s))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .text_size(px(13. * s))
            .child(
                div()
                    .h(px(HEADER * s))
                    .flex_shrink_0()
                    .px(px(10. * s))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(theme::alpha(0xffffff, 0.08))
                    .text_size(px(12. * s))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::FAINT))
                    .child(Self::cell("Debuff", 365., s).text_left().pl(px(40. * s)))
                    .child(Self::cell("Caster", 70., s))
                    .child(Self::cell("Uptime", 70., s))
                    .child(Self::cell("Fight", 70., s))
                    .child(Self::cell("Share", 70., s)),
            );
        if self.report.buffs.is_empty() {
            table = table.child(
                div()
                    .h(px(ROW * s))
                    .px(px(16. * s))
                    .flex()
                    .items_center()
                    .text_color(rgb(theme::MUTED))
                    .child("No debuffs on the boss yet."),
            );
        }
        for buff in &self.report.buffs {
            let id = buff.id;
            let expanded = self.expanded.contains(&id);
            let percent = if buff.interval == 0 {
                0
            } else {
                buff.duration * 100 / buff.interval
            };
            let caster_class = if buff.caster_class == 0 {
                "Common"
            } else {
                presentation::class_name(buff.caster_class)
            };
            table = table.child(
                div()
                    .id(("boss-debuff", id as usize))
                    .h(px(ROW * s))
                    .flex_shrink_0()
                    .px(px(10. * s))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .when(expanded, |row| row.bg(theme::alpha(theme::ACCENT, 0.07)))
                    .when(!expanded, |row| {
                        row.hover(|style| style.bg(theme::alpha(0xffffff, 0.05)))
                    })
                    .child(
                        div()
                            .w(px(26. * s))
                            .flex()
                            .justify_center()
                            .child(theme::glyph(
                                if expanded { "chevron-up" } else { "chevron-down" },
                                14. * s,
                                if expanded { theme::ACCENT } else { theme::FAINT },
                            )),
                    )
                    .child(skill_image(&buff.icon, 30. * s))
                    .child(
                        div()
                            .w(px(309. * s))
                            .pl(px(10. * s))
                            .truncate()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(buff.name.clone())
                            .id(("debuff-name", buff.id as usize))
                            .tooltip(crate::meter_tooltip::text(buff.tooltip.clone())),
                    )
                    .child(Self::cell(caster_class, 70., s).text_color(rgb(theme::MUTED)))
                    .child(Self::cell(presentation::clock(buff.duration), 70., s))
                    .child(
                        Self::cell(presentation::clock(buff.interval), 70., s)
                            .text_color(rgb(theme::FAINT)),
                    )
                    .child(Self::share(percent as i64, expanded, s))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !view.expanded.remove(&id) {
                            view.expanded.insert(id);
                        }
                        cx.notify();
                    })),
            );
            if expanded {
                for stack in &buff.stacks {
                    table = table.child(
                        div()
                            .h(px(STACK * s))
                            .flex_shrink_0()
                            .px(px(10. * s))
                            .flex()
                            .items_center()
                            .text_color(rgb(theme::MUTED))
                            .child(
                                div()
                                    .w(px(365. * s))
                                    .flex_shrink_0()
                                    .pl(px(66. * s))
                                    .child(format!("Stack {}", stack.stack)),
                            )
                            .child(Self::cell("", 70., s))
                            .child(Self::cell(presentation::clock(stack.duration), 70., s))
                            .child(Self::cell("", 70., s))
                            .child(Self::cell(
                                format!(
                                    "{}%",
                                    if buff.interval == 0 {
                                        0
                                    } else {
                                        stack.duration * 100 / buff.interval
                                    }
                                ),
                                70.,
                                s,
                            )),
                    );
                }
            }
        }
        let a = &self.preferences.appearance;
        div()
            .id("encounter-detail")
            .size_full()
            .rounded(px(10. * s))
            .overflow_hidden()
            .bg(color(a.background, a.main_opacity))
            .border_1()
            .border_color(color(a.border, a.main_opacity))
            .text_color(rgb(theme::INK))
            .font_family("Segoe UI")
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(TITLE * s))
                    .flex_shrink_0()
                    .pl(px(14. * s))
                    .pr(px(6. * s))
                    .flex()
                    .items_center()
                    .gap(px(8. * s))
                    .border_b_1()
                    .border_color(theme::alpha(0xffffff, 0.08))
                    .child(
                        div()
                            .text_size(px(14. * s))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Boss debuffs"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5 * s))
                            .text_color(rgb(theme::FAINT))
                            .child(format!("{} tracked", self.report.buffs.len())),
                    )
                    .child(div().flex_1())
                    .child(
                        theme::close_button("close-encounter", s)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(table)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, _| {
                    if let Err(error) = crate::meter_window::start_drag(window) {
                        view.controller.lock().unwrap().note(
                            "ERROR",
                            format!("[Shinra] Moving encounter details: {error:#}"),
                        );
                    }
                }),
            )
    }
}
#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::*;
    use toolbox_native::shinra::report::BuffStack;

    #[test]
    fn the_debuffs_are_drawn_again_only_when_they_change() {
        let root = std::env::temp_dir().join(format!("toolbox-debuffs-{}", std::process::id()));
        toolbox_native::profile::init_demo(&root).unwrap();
        let controller = Arc::new(Mutex::new(Controller::open(&root).unwrap()));
        let row = BuffRow {
            id: 1, name: "Debilitate".into(), icon: "icon".into(), tooltip: "Endurance".into(), duration: 50, interval: 100,
            stacks: vec![BuffStack { stack: 1, count: 1, duration: 50 }], caster_class: 2,
        };
        let changes: [fn(&mut BuffRow); 9] = [
            |row| row.id = 2,
            |row| row.name.clear(),
            |row| row.icon.clear(),
            |row| row.tooltip.clear(),
            |row| row.duration += 1,
            |row| row.interval += 1,
            |row| row.caster_class = 1,
            |row| row.stacks[0].duration += 1,
            |row| row.stacks.clear(),
        ];
        let rows = std::slice::from_ref(&row);
        assert!(looks_the_same(rows, rows) && !looks_the_same(rows, &[]));
        for (index, change) in changes.into_iter().enumerate() {
            let mut new = row.clone();
            change(&mut new);
            assert!(!looks_the_same(rows, &[new]), "{index}");
        }

        let app = gpui::TestAppContext::single();
        let report = EncounterReport { target: 1, name: "Boss".into(), begin: 0, end: 100, buffs: vec![row] };
        let (preferences, seq) = controller.lock().unwrap().meter_preferences_shared_with_seq().unwrap();
        let window = app.update(|cx| {
            let window = EncounterWindow::open_with(controller.clone(), 1, report, preferences, seq, cx).unwrap();
            window.entity(cx).unwrap()
        });
        let drawn = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = drawn.clone();
        app.update(|cx| cx.observe(&window, move |_, _| count.set(count.get() + 1)).detach());
        let ten_seconds = || {
            for _ in 0..40 {
                app.executor().advance_clock(Duration::from_millis(250));
                app.run_until_parked();
            }
            drawn.take()
        };
        ten_seconds(); // It saves where it opened.
        assert_eq!(ten_seconds(), 0);
        // A new setting is taken over, and a new place is saved over it.
        let mut settings = controller.lock().unwrap().meter_preferences().unwrap();
        settings.scale = 1.5;
        controller.lock().unwrap().set_meter_preferences(0, settings).unwrap();
        app.update(|cx| {
            window.update(cx, |view, _| {
                Arc::make_mut(&mut view.preferences).advanced.debuffs.x = 77.;
                view.geometry_dirty = true;
            })
        });
        assert_eq!(ten_seconds(), 1);
        assert_eq!(app.read(|cx| (window.read(cx).preferences.scale, window.read(cx).geometry_dirty)), (1.5, false));
        let saved = controller.lock().unwrap().meter_preferences().unwrap();
        assert_eq!((saved.scale, saved.advanced.debuffs.x), (1.5, 77.));
        drop(window);
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }
}
