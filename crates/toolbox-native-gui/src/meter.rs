//! Compact overlay dimensions, glyphs and row templates recovered from Asura XAML.
use gpui::{
    div, font, linear_gradient, point, prelude::*, px, rgb, rgba, size, svg, Bounds, Context,
    MouseButton, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};
use crate::meter_theme as theme;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use toolbox_native::{
    frontend::Controller,
    shinra::{
        presentation::{self, Metric},
        Preferences, View,
    },
};

struct RenderLayoutCache {
    summary_owner: std::sync::Weak<toolbox_native::shinra::aggregate::Summary>,
    prefs_owner: std::sync::Weak<Preferences>,
    own_player: Option<toolbox_native::shinra::entity::PlayerKey>,
    me_name: String,
    scale_bits: u32,
    name_width: f32,
    widths: [f32; 5],
    metrics: Vec<[String; 5]>,
}

pub struct MeterWindow {
    controller: Arc<Mutex<Controller>>,
    views: Vec<View>,
    preferences: Arc<Preferences>,
    error: Option<String>,
    hovered: bool,
    encounters_open: bool,
    show_time_left: bool,
    geometry_dirty: bool,
    rendered_size: (f32, f32),
    _bounds: gpui::Subscription,
    graph: toolbox_native::shinra::graph::Chart,
    keyboard: Option<crate::meter_keyboard::Keyboard>,
    last_reset_seq: u64,
    was_in_combat: bool,
    geometry: crate::meter_geometry::Geometry,
    hover_leave: Option<std::time::Instant>,
    measure_cache: std::collections::HashMap<String, f32>,
    measure_scale_bits: u32,
    layout_cache: Option<RenderLayoutCache>,
}
struct MeterHandle(gpui::WindowHandle<MeterWindow>);
impl gpui::Global for MeterHandle {}
pub fn color(argb: u32, opacity: f32) -> gpui::Rgba {
    rgba(((argb & 0x00ffffff) << 8) | (((argb >> 24) as f32 * opacity).round() as u32))
}
pub fn icon(name: &str, pixels: f32, tint: u32) -> gpui::Svg {
    svg()
        .path(format!("{name}.svg"))
        .size(px(pixels))
        .text_color(color(tint, 1.))
}
pub fn raster(name: &str, pixels: f32) -> gpui::Img {
    gpui::img(format!("shinra/img/{name}"))
        .size(px(pixels))
        .object_fit(gpui::ObjectFit::Contain)
}
pub fn skill_image(name: &str, pixels: f32) -> gpui::Div {
    div()
        .size(px(pixels))
        .flex_shrink_0()
        .rounded_full()
        .overflow_hidden()
        .bg(rgba(0x99999911))
        .when(!name.is_empty(), |element| {
            element.child(
                gpui::img(format!("shinra/icons/{name}.png"))
                    .size(px(pixels))
                    .rounded_full()
                    .object_fit(gpui::ObjectFit::Cover),
            )
        })
}
fn measure(window: &Window, text: &str, scale: f32) -> f32 {
    let run = gpui::TextRun {
        len: text.len(),
        font: font("Segoe UI"),
        color: rgb(0xffffff).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    f32::from(
        window
            .text_system()
            .shape_line(text.to_owned().into(), px(13. * scale), &[run], None)
            .width,
    )
}
fn displayed_players<'a>(
    view: &'a View,
    preferences: &Preferences,
) -> Vec<&'a toolbox_native::shinra::aggregate::PlayerSummary> {
    let mut players: Vec<_> = view.summary.players.iter().collect();
    if preferences.advanced.self_on_top {
        if let Some(index) = players.iter().position(|player| {
            view.own_player == Some(player.key)
                || (!view.me_name.is_empty() && player.name == view.me_name)
        }) {
            let me = players.remove(index);
            players.insert(0, me);
        }
    }
    players.truncate(preferences.shown_players);
    players
}
/// Whether the meter draws both the same. Most packets change nothing that it shows.
/// The settings and the graph are compared where they are taken over.
fn looks_the_same(old: &View, new: &View) -> bool {
    let View {
        id,
        game_pid,
        server_name,
        me_name,
        me_class: _,
        me_level: _,
        party_size: _,
        bosses,
        paused,
        awaiting_map,
        overloaded,
        enraged: _,
        packets: _,
        summary,
        errors,
        missing: _,
        current_boss,
        boss_name,
        own_player,
        preferences: _,
        boss_area,
        encounters,
        is_raid: _,
        reset_seq: _,
        in_combat: _,
    } = old;
    *id == new.id
        && *game_pid == new.game_pid
        && *server_name == new.server_name
        && *me_name == new.me_name
        // For the time that is left.
        && bosses.iter().map(|boss| (boss.id, boss.hp)).eq(new.bosses.iter().map(|boss| (boss.id, boss.hp)))
        && (*paused, *awaiting_map, *overloaded) == (new.paused, new.awaiting_map, new.overloaded)
        && *summary == new.summary
        && *errors == new.errors
        && *current_boss == new.current_boss
        && *boss_name == new.boss_name
        && *own_player == new.own_player
        && *boss_area == new.boss_area
        && *encounters == new.encounters
}
/// "Hide when there's no fight" hides the meter then.
fn has_nothing_to_show(view: Option<&View>, preferences: &Preferences) -> bool {
    let advanced = &preferences.advanced;
    advanced.invisible_when_no_stats
        && !advanced.always_visible
        && view.is_none_or(|view| {
            view.summary.players.is_empty() && view.bosses.is_empty() && view.encounters.is_empty()
        })
}
/// Room for the 1, 2, 3… place number in front of each player row.
const ROW_PAD: f32 = 6.;
pub fn refresh_interval(updates_per_second: u32) -> Duration {
    Duration::from_millis((1000 / u64::from(updates_per_second.clamp(1, 60))).max(16))
}
impl MeterWindow {
    pub fn close(cx: &mut gpui::App) {
        crate::meter_notify::Popup::clear(cx);
        if let Some(handle) = cx.try_global::<MeterHandle>().map(|entry| entry.0) {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }
    pub fn open(
        controller: Arc<Mutex<Controller>>,
        cx: &mut gpui::App,
    ) -> anyhow::Result<gpui::WindowHandle<Self>> {
        if let Some(handle) = cx.try_global::<MeterHandle>().map(|entry| entry.0) {
            if handle.update(cx, |_, _, _| ()).is_ok() {
                return Ok(handle);
            }
        }
        let handle = Self::open_visible(controller, true, cx)?;
        cx.set_global(MeterHandle(handle));
        Ok(handle)
    }
    pub fn open_visible(
        controller: Arc<Mutex<Controller>>,
        visible: bool,
        cx: &mut gpui::App,
    ) -> anyhow::Result<gpui::WindowHandle<Self>> {
        let preferences = controller.lock().unwrap().meter_preferences()?;
        let initial_ups = preferences.updates_per_second;
        let s = preferences.scale;
        let footer_space = if preferences.click_through { 0. } else { 35. };
        let mut bounds = Bounds::centered(
            None,
            size(px(235. * s), px((60. + footer_space) * s)),
            cx,
        );
        let p = point(
            px(preferences.appearance.x as f32),
            px(preferences.appearance.y as f32),
        );
        if preferences.appearance.remember_position
            && cx
                .displays()
                .iter()
                .any(|display| display.bounds().contains(&p))
        {
            bounds.origin = p;
        }
        Ok(cx.open_window(
            WindowOptions {
                display_id: crate::meter_window::display_for(bounds, cx),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                focus: false,
                show: visible,
                is_resizable: false,
                is_minimizable: false,
                kind: WindowKind::PopUp,
                window_background: WindowBackgroundAppearance::Transparent,
                app_id: Some("tera.toolbox.shinra".into()),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title(&format!("Shinra Meter Native {}", std::process::id()));
                apply_native_window(true);
                cx.new(|cx: &mut Context<Self>| {
                    let bounds = cx.observe_window_bounds(window, |view, window, _| {
                        if crate::meter_geometry::is_moving(window) {
                            view.geometry.note_move();
                        }
                    });
                    let keyboard = if visible {
                        match crate::meter_keyboard::Keyboard::open() {
                            Ok(keyboard) => Some(keyboard),
                            Err(error) => {
                                controller.lock().unwrap().note(
                                    "ERROR",
                                    format!("[Shinra] Keyboard shortcuts unavailable: {error:#}"),
                                );
                                None
                            }
                        }
                    } else {
                        None
                    };
                    if visible {
                        cx.set_global(crate::meter_window::ShortcutReady(keyboard.is_some()));
                        cx.set_global(crate::meter_presence::MeterRunning(true));
                    }
                    cx.on_release(move |_, cx| {
                        if visible {
                            cx.set_global(crate::meter_window::ShortcutReady(false));
                            cx.set_global(crate::meter_presence::MeterRunning(false));
                        }
                    })
                        .detach();
                    cx.spawn(async move |view, cx| {
                        let mut next_delay = Duration::from_millis(25);
                        loop {
                            cx.background_executor().timer(next_delay).await;
                            let result = view.update_in(cx, |view, window, cx| {
                                let placed = view.geometry.tick(
                                    window,
                                    view.rendered_size,
                                    view.preferences.advanced.snap_to_borders,
                                    view.preferences.scale,
                                    cx.foreground_executor(),
                                );
                                if placed.user_moved && view.preferences.appearance.remember_position
                                {
                                    let origin = window.bounds().origin;
                                    let prefs = Arc::make_mut(&mut view.preferences);
                                    prefs.appearance.x = f32::from(origin.x) as f64;
                                    prefs.appearance.y = f32::from(origin.y) as f64;
                                    view.geometry_dirty = true;
                                }
                                if placed.changed {
                                    cx.notify();
                                }
                                if visible && !placed.moving {
                                    let idle = has_nothing_to_show(view.views.first(), &view.preferences)
                                        .then_some((&*window, view.hovered));
                                    crate::meter_window::follow_game(view.preferences.topmost, idle);
                                }
                                if visible {
                                    let inside = placed.moving
                                        || crate::meter_window::is_cursor_inside(window);
                                    if inside {
                                        view.hover_leave = None;
                                        if !view.hovered {
                                            view.hovered = true;
                                            cx.notify();
                                        }
                                    } else if view.hovered {
                                        let since = view
                                            .hover_leave
                                            .get_or_insert_with(std::time::Instant::now);
                                        if since.elapsed() >= Duration::from_millis(100) {
                                            view.hovered = false;
                                            view.encounters_open = false;
                                            view.hover_leave = None;
                                            cx.notify();
                                        }
                                    }
                                }
                                let foreground = crate::meter_window::foreground_pid();
                                let selected = view
                                    .views
                                    .iter()
                                    .find(|entry| entry.game_pid == foreground)
                                    .or_else(|| view.views.first());
                                let pid = selected.map_or(0, |entry| entry.game_pid);
                                let events = if let Some(keyboard) = &view.keyboard {
                                    keyboard.set_target_shared(pid, &view.preferences);
                                    keyboard.poll()
                                } else {
                                    Vec::new()
                                };
                                for event in events {
                                    if let Some(id) = view
                                        .views
                                        .iter()
                                        .find(|entry| entry.game_pid == event.pid)
                                        .map(|entry| entry.id)
                                    {
                                        view.shortcut(id, event, window, cx);
                                    }
                                }
                                let active_poll = view.hovered
                                    || placed.moving
                                    || (pid != 0 && foreground == pid);
                                if active_poll {
                                    Duration::from_millis(25)
                                } else {
                                    Duration::from_millis(100)
                                }
                            });
                            match result {
                                Ok(delay) => next_delay = delay,
                                Err(_) => break,
                            }
                        }
                    })
                    .detach();
                    if visible {
                        crate::meter_notify::show_in_volume_mixer();
                        let poll = controller.clone();
                        cx.spawn(async move |view, cx| {
                            let mut interval = refresh_interval(initial_ups);
                            let mut prev_keys = Vec::new();
                            let mut prev_prefs_seq = 0u64;
                            loop {
                                cx.background_executor().timer(interval).await;
                                let controller = poll.clone();
                                let prev = prev_keys.clone();
                                let batch = cx
                                    .background_executor()
                                    .spawn(async move {
                                        let fg_pid = crate::meter_window::foreground_pid();
                                        controller
                                            .lock()
                                            .unwrap()
                                            .meter_poll_batch(&prev, prev_prefs_seq, fg_pid)
                                    })
                                    .await;
                                prev_keys = batch.keys;
                                if let Some((_, seq)) = &batch.idle_prefs {
                                    prev_prefs_seq = *seq;
                                }
                                let toolbox_native::frontend::MeterPollBatch {
                                    keys: _,
                                    views: next_views,
                                    pending_inspect,
                                    notifications,
                                    resources,
                                    idle_prefs,
                                } = batch;
                                if view
                                    .update(cx, |view, cx| {
                                        let views_changed = match next_views {
                                            Some(views) => {
                                                let same = view.views.len() == views.len()
                                                    && view.views.iter().zip(&views).all(|(old, new)| looks_the_same(old, new));
                                                view.views = views;
                                                !same
                                            }
                                            None => false,
                                        };
                                        let mut prefs_changed = false;
                                        if view.geometry_dirty {
                                            let id = view.views.first().map_or(0, |view| view.id);
                                            let (x, y) = (
                                                view.preferences.appearance.x,
                                                view.preferences.appearance.y,
                                            );
                                            if let Some((settings, _)) = idle_prefs.as_ref() {
                                                view.preferences = settings.clone();
                                            } else if let Some(active) = view.views.first() {
                                                view.preferences =
                                                    active.preferences.as_arc().clone();
                                            }
                                            {
                                                let prefs = Arc::make_mut(&mut view.preferences);
                                                prefs.appearance.x = x;
                                                prefs.appearance.y = y;
                                            }
                                            if let Err(error) = view
                                                .controller
                                                .lock()
                                                .unwrap()
                                                .set_meter_preferences(
                                                    id,
                                                    (*view.preferences).clone(),
                                                )
                                            {
                                                view.error = Some(format!("{error:#}"));
                                            }
                                            view.geometry_dirty = false;
                                            prefs_changed = true;
                                        } else if let Some(active) = view.views.first() {
                                            if !Arc::ptr_eq(
                                                &view.preferences,
                                                active.preferences.as_arc(),
                                            ) {
                                                if *view.preferences != active.preferences {
                                                    prefs_changed = true;
                                                }
                                                view.preferences =
                                                    active.preferences.as_arc().clone();
                                            }
                                        } else if let Some((settings, _)) = idle_prefs {
                                            if !Arc::ptr_eq(&view.preferences, &settings) {
                                                if *view.preferences != *settings {
                                                    prefs_changed = true;
                                                }
                                                view.preferences = settings;
                                            }
                                        }
                                        if prefs_changed {
                                            interval = refresh_interval(
                                                view.preferences.updates_per_second,
                                            );
                                            apply_native_window(true);
                                        }
                                        let graph_changed = if let Some(active) = view.views.first()
                                        {
                                            if view.preferences.advanced.boss_gauge.visible
                                                && !active.bosses.is_empty()
                                            {
                                                let _ = crate::meter_boss::BossWindow::open(
                                                    view.controller.clone(),
                                                    active.id,
                                                    cx,
                                                );
                                            }
                                            if view.preferences.advanced.graph.enabled
                                                || view.preferences.appearance.show_graph
                                            {
                                                let now = std::time::SystemTime::now()
                                                    .duration_since(std::time::UNIX_EPOCH)
                                                    .unwrap_or_default()
                                                    .as_nanos()
                                                    / 100;
                                                view.graph.update(
                                                    &active.summary,
                                                    active.current_boss,
                                                    active.own_player,
                                                    active.enraged,
                                                    now.min(i64::MAX as u128) as i64,
                                                    &view.preferences.advanced.graph,
                                                )
                                            } else {
                                                view.graph.reset()
                                            }
                                        } else {
                                            let changed = view.graph.reset();
                                            if view.was_in_combat {
                                                view.was_in_combat = false;
                                                crate::meter_notify::Popup::clear(cx);
                                            }
                                            changed
                                        };
                                        if let Some(active) = view.views.first() {
                                            crate::meter_notify::Popup::sync_preferences(
                                                active.preferences.as_arc(),
                                                cx,
                                            );
                                            if active.reset_seq != view.last_reset_seq
                                                || (view.was_in_combat && !active.in_combat)
                                            {
                                                view.last_reset_seq = active.reset_seq;
                                                crate::meter_notify::Popup::clear(cx);
                                            }
                                            view.was_in_combat = active.in_combat;
                                            if view.preferences.advanced.copy_inspect {
                                                for name in pending_inspect {
                                                    cx.write_to_clipboard(
                                                        gpui::ClipboardItem::new_string(format!(
                                                            "/inspect {name}"
                                                        )),
                                                    );
                                                }
                                            }
                                            if let Some(resources) = resources {
                                                let mut popup_batch = Vec::new();
                                                for notification in
                                                    notifications.into_iter().take(8)
                                                {
                                                    if let Some(sound) = notification.sound.clone()
                                                    {
                                                        crate::meter_notify::play_in_background(
                                                            sound,
                                                            resources.clone(),
                                                            (*view.preferences).clone(),
                                                            view.controller.clone(),
                                                        );
                                                    }
                                                    if !notification.title.is_empty()
                                                        || !notification.body.is_empty()
                                                    {
                                                        popup_batch.push(notification);
                                                    }
                                                }
                                                if !popup_batch.is_empty() {
                                                    let _ = crate::meter_notify::Popup::show(
                                                        view.controller.clone(),
                                                        active.id,
                                                        &active.preferences,
                                                        popup_batch,
                                                        cx,
                                                    );
                                                }
                                            }
                                        }
                                        if views_changed || prefs_changed || graph_changed {
                                            cx.notify();
                                        }
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        })
                        .detach();
                    }
                    let initial_scale_bits = preferences.scale.to_bits();
                    Self {
                        controller,
                        views: Vec::new(),
                        preferences: Arc::new(preferences),
                        error: None,
                        hovered: false,
                        encounters_open: false,
                        show_time_left: false,
                        geometry_dirty: false,
                        rendered_size: (0., 0.),
                        _bounds: bounds,
                        graph: Default::default(),
                        keyboard,
                        last_reset_seq: 0,
                        was_in_combat: false,
                        geometry: Default::default(),
                        hover_leave: None,
                        measure_cache: std::collections::HashMap::new(),
                        measure_scale_bits: initial_scale_bits,
                        layout_cache: None,
                    }
                })
            },
        )?)
    }
    #[cfg(feature = "ui-verify")]
    pub fn render_fixture(&mut self, cx: &mut Context<Self>) {
        self.views = vec![Self::sample_view(&mut self.preferences)];
        self.hovered = true;
        if std::env::var_os("SHINRA_RENDER_EMPTY").is_some() {
            self.views.clear();
        }
        cx.notify();
    }
    #[cfg(feature = "ui-verify")]
    pub fn sample_view(preferences: &mut Arc<Preferences>) -> View {
        use toolbox_native::shinra::{
            aggregate::{PlayerSummary, Selection, Summary, Totals},
            entity::PlayerKey,
            EncounterView,
        };
        {
            let prefs = Arc::make_mut(preferences);
            prefs.appearance.hide_names = false;
            prefs.appearance.hide_general = false;
            prefs.appearance.dps_metrics = [
                Metric::Dps,
                Metric::DamagePerc,
                Metric::CritRate,
                Metric::Damage,
                Metric::Deaths,
            ];
            prefs.appearance.tank_metrics = prefs.appearance.dps_metrics;
            prefs.appearance.healer_metrics = prefs.appearance.dps_metrics;
        }
        let players = [
            (2, "Lancer", 700_000_000, 92),
            (6, "Archer", 450_000_000, 87),
            (7, "Priest", 50_000_000, 55),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (class, name, amount, crit))| PlayerSummary {
            key: PlayerKey {
                server: 1,
                player: i as u32 + 1,
            },
            name: name.into(),
            class,
            level: 70,
            damage: Totals {
                amount,
                direct_hits: 100,
                direct_critical_hits: crit,
                ..Default::default()
            },
            healing: Totals::default(),
            mana: Totals::default(),
            damage_received: Totals::default(),
            deaths: usize::from(i == 2),
            death_ticks: 0,
            aggro_ticks: 0,
            endurance_ticks: 0,
        })
        .collect();
        View {
            id: 1,
            game_pid: 0,
            server_name: "Asura".into(),
            me_name: "Lancer".into(),
            me_class: 2,
            me_level: 70,
            party_size: 1,
            bosses: vec![],
            paused: false,
            awaiting_map: false,
            overloaded: false,
            enraged: false,
            packets: 2400,
            errors: vec![],
            missing: vec![],
            current_boss: Some(10),
            boss_name: "Clawrider".into(),
            boss_area: "Synthetic layout fixture".into(),
            encounters: Arc::from([EncounterView {
                id: 10,
                name: "Clawrider".into(),
                area: "Synthetic layout fixture".into(),
            }]),
            own_player: Some(PlayerKey {
                server: 1,
                player: 1,
            }),
            preferences: toolbox_native::shinra::SharedPreferences(preferences.clone()),
            summary: Arc::new(Summary {
                selection: Selection::Target(10),
                total_damage: 1_200_000_000,
                begin: Some(10_000_000),
                end: Some(355_000_000),
                players,
                recorded_hits: 300,
            }),
            is_raid: false,
            reset_seq: 0,
            in_combat: true,
        }
    }
    fn control(&mut self, action: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.views.first().map_or(0, |view| view.id);
        match action {
            "close" => {
                window.remove_window();
                return;
            }
            "settings" => {
                self.error =
                    crate::meter_settings::MeterSettings::open(self.controller.clone(), id, cx)
                        .err()
                        .map(|e| format!("{e:#}"));
            }
            "details" => {
                if self.views.first().is_none_or(|view| {
                    view.current_boss.is_none()
                        && view.encounters.is_empty()
                        && view.summary.players.is_empty()
                }) {
                    return;
                }
                self.error =
                    crate::meter_encounter::EncounterWindow::open(self.controller.clone(), id, cx)
                        .err()
                        .map(|e| format!("{e:#}"));
            }
            "names" | "adds" => {
                let prefs = Arc::make_mut(&mut self.preferences);
                if action == "names" {
                    prefs.appearance.hide_names = !prefs.appearance.hide_names;
                } else {
                    prefs.appearance.show_adds = !prefs.appearance.show_adds;
                }
                self.error = self
                    .controller
                    .lock()
                    .unwrap()
                    .set_meter_preferences(id, (*self.preferences).clone())
                    .err()
                    .map(|e| format!("{e:#}"));
            }
            "pause" => {
                if let Some(view) = self.views.first() {
                    self.error = self
                        .controller
                        .lock()
                        .unwrap()
                        .meter_action(id, if view.paused { "resume" } else { "pause" })
                        .err()
                        .map(|e| format!("{e:#}"));
                }
            }
            _ => {}
        }
        cx.notify();
    }
    fn export(
        &mut self,
        id: u64,
        kind: toolbox_native::shinra::ExportKind,
        cx: &mut Context<Self>,
    ) {
        let task = self
            .controller
            .lock()
            .unwrap()
            .prepare_meter_export(id, kind);
        match task {
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                cx.notify();
            }
            Ok(task) => {
                cx.spawn(async move |view, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { task.execute() })
                        .await;
                    let _ = view.update(cx, |view, cx| {
                        view.error = Some(match result {
                            Ok(path) => format!("Saved {}", path.display()),
                            Err(error) => format!("{error:#}"),
                        });
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }
    fn shortcut(
        &mut self,
        id: u64,
        event: crate::meter_keyboard::Invocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use toolbox_native::shinra::hotkeys::Action;
        match event.action {
            Action::Reset | Action::ResetCurrent => {
                self.error = self
                    .controller
                    .lock()
                    .unwrap()
                    .meter_action(
                        id,
                        if event.action == Action::Reset {
                            "reset"
                        } else {
                            "reset-current"
                        },
                    )
                    .err()
                    .map(|error| format!("{error:#}"));
                crate::meter_notify::Popup::clear(cx);
            }
            Action::Topmost | Action::ClickThrough => {
                let prefs = Arc::make_mut(&mut self.preferences);
                if event.action == Action::Topmost {
                    prefs.topmost = !prefs.topmost;
                } else {
                    prefs.click_through = !prefs.click_through;
                }
                self.error = self
                    .controller
                    .lock()
                    .unwrap()
                    .set_meter_preferences(id, (*self.preferences).clone())
                    .err()
                    .map(|error| format!("{error:#}"));
            }
            Action::ExcelSave => self.export(id, toolbox_native::shinra::ExportKind::Excel, cx),
            Action::Paste => {
                if !self.preferences.advanced.no_paste {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        let delay = self.preferences.advanced.paste_delay_ms;
                        cx.background_executor()
                            .spawn(async move {
                                let _ = crate::meter_window::paste(event.pid, &text, delay);
                            })
                            .detach();
                    }
                }
            }
            Action::Copy(index) => {
                let result = self
                    .controller
                    .lock()
                    .unwrap()
                    .copy_meter(id, index, |text| {
                        let run = gpui::TextRun {
                            len: text.len(),
                            font: gpui::font("Trebuchet MS"),
                            color: rgb(0xffffff).into(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        f32::from(
                            window
                                .text_system()
                                .shape_line(text.to_owned().into(), px(12.), &[run], None)
                                .width,
                        ) as f64
                    });
                match result {
                    Err(error) => self.error = Some(format!("{error:#}")),
                    Ok(output) => {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(output.clipboard));
                        if !self.preferences.advanced.no_paste {
                            let delay = self.preferences.advanced.paste_delay_ms;
                            cx.background_executor()
                                .spawn(async move {
                                    let _ =
                                        crate::meter_window::paste(event.pid, &output.game, delay);
                                })
                                .detach();
                        }
                    }
                }
            }
            Action::SuppressAltEnter => {}
        }
        cx.notify();
    }
    fn icon_button(
        &self,
        id_prefix: &'static str,
        action: &'static str,
        glyph: &str,
        tint: u32,
        box_px: f32,
        glyph_px: f32,
        s: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id((gpui::ElementId::from(id_prefix), action))
            .size(px(box_px * s))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7. * s))
            .cursor_pointer()
            .when(
                action == "details"
                    && self.views.first().is_none_or(|view| {
                        view.current_boss.is_none()
                            && view.encounters.is_empty()
                            && view.summary.players.is_empty()
                    }),
                |element| element.opacity(0.25),
            )
            .hover(|style| style.bg(theme::alpha(0xffffff, 0.1)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(icon(glyph, glyph_px * s, tint))
            .on_click(cx.listener(move |view, _, window, cx| view.control(action, window, cx)))
    }
    fn button(
        &self,
        action: &'static str,
        glyph: &str,
        tint: u32,
        s: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.icon_button("footer", action, glyph, tint, 26., 16., s, cx)
    }
}
impl Render for MeterWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.preferences.clone();
        let click_allowed = self.keyboard.is_some()
            && self.views.iter().any(|view| view.game_pid != 0)
            && p.hotkeys.click_through.code() != 0;
        if let Err(error) = crate::meter_window::apply(window, &p, click_allowed) {
            self.error = Some(format!("{error:#}"));
        }
        let a = &p.appearance;
        let s = p.scale;
        let active = self.views.first();
        let empty =
            active.is_none_or(|view| view.summary.players.is_empty() && view.encounters.is_empty());
        let footer = self.hovered && !p.click_through;
        if s.to_bits() != self.measure_scale_bits || self.measure_cache.len() > 256 {
            self.measure_cache.clear();
            self.measure_cache.shrink_to(64);
            self.measure_scale_bits = s.to_bits();
        }
        if empty && !self.measure_cache.is_empty() {
            self.measure_cache.clear();
            self.measure_cache.shrink_to(64);
        }
        let mut measure_cached = |text: &str| -> f32 {
            if let Some(&w) = self.measure_cache.get(text) {
                return w;
            }
            let w = measure(window, text, s);
            self.measure_cache.insert(text.to_owned(), w);
            w
        };
        let players = active
            .map(|view| displayed_players(view, &p))
            .unwrap_or_default();
        let mut widths = [0f32; 5];
        let mut name_width = 90. * s;
        if let Some(view) = active {
            let cache_hit = self.layout_cache.as_ref().is_some_and(|cache| {
                cache.summary_owner.as_ptr() == Arc::as_ptr(&view.summary)
                    && cache.prefs_owner.as_ptr() == Arc::as_ptr(&p)
                    && cache.own_player == view.own_player
                    && cache.me_name == view.me_name
                    && cache.scale_bits == s.to_bits()
            });
            if cache_hit {
                let cache = self.layout_cache.as_ref().unwrap();
                name_width = cache.name_width;
                widths = cache.widths;
            } else {
                let mut metrics = Vec::with_capacity(players.len());
                for player in &players {
                    let display_name = if a.hide_names {
                        presentation::class_name(player.class)
                    } else {
                        &player.name
                    };
                    name_width =
                        name_width.max(measure_cached(display_name).min(180. * s) + 12. * s);
                    let mut row_metrics: [String; 5] = Default::default();
                    for (i, metric) in a.metrics(player.class).iter().enumerate() {
                        let text = presentation::metric_text(
                            *metric,
                            player,
                            &view.summary,
                            p.language == "ko-KR",
                        );
                        if !text.is_empty() {
                            widths[i] = widths[i].max(
                                measure_cached(&text)
                                    + if presentation::metric_icon(*metric).is_some() {
                                        27. * s
                                    } else if *metric == Metric::Dps {
                                        16. * s
                                    } else {
                                        4. * s
                                    },
                            );
                        }
                        if i < 5 {
                            row_metrics[i] = text;
                        }
                    }
                    metrics.push(row_metrics);
                }
                self.layout_cache = Some(RenderLayoutCache {
                    summary_owner: Arc::downgrade(&view.summary),
                    prefs_owner: Arc::downgrade(&p),
                    own_player: view.own_player,
                    me_name: view.me_name.clone(),
                    scale_bits: s.to_bits(),
                    name_width,
                    widths,
                    metrics,
                });
            }
        } else {
            self.layout_cache = None;
        }
        let cached_metrics = self.layout_cache.as_ref().map(|cache| &cache.metrics);
        let player_count = players.len();
        let time_left_ticks = active.and_then(|view| {
            if (p.advanced.show_time_left || self.show_time_left)
                && view.summary.total_damage > 0
                && view.summary.interval() > 0
            {
                view.current_boss
                    .and_then(|id| view.bosses.iter().find(|boss| boss.id == id))
                    .or_else(|| view.bosses.first())
                    .filter(|boss| boss.hp > 0)
                    .map(|boss| {
                        (view.summary.interval() as i128 * boss.hp as i128
                            / view.summary.total_damage) as i64
                    })
                    .filter(|ticks| *ticks > 0)
            } else {
                None
            }
        });
        let width = if empty {
            235. * s
        } else {
            (ROW_PAD * s + 25. * s + name_width + widths.iter().sum::<f32>() + 12. * s)
                .max(if !a.hide_general { 300. * s } else { 235. * s })
        };
        let mut content = div().relative().flex().flex_col();
        if empty {
            let status_text: String = active
                .map(|view| {
                    if !view.server_name.is_empty() {
                        format!("Connected · {}", view.server_name)
                    } else {
                        "Connected".to_owned()
                    }
                })
                .unwrap_or_else(|| "Not connected".to_owned());
            content = content.child(
                div()
                    .h(px(60. * s))
                    .pl(px(14. * s))
                    .pr(px(8. * s))
                    .flex()
                    .items_center()
                    .gap(px(8. * s))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2. * s))
                            .child(
                                div()
                                    .text_size(px(14. * s))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(if active.is_some() {
                                        theme::INK
                                    } else {
                                        theme::MUTED
                                    }))
                                    .child("Shinra Meter"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6. * s))
                                    .items_center()
                                    .text_size(px(12. * s))
                                    .text_color(rgb(theme::FAINT))
                                    .child(icon(
                                        if active.is_some() {
                                            "Svg.WifiOn"
                                        } else {
                                            "Svg.WifiOff"
                                        },
                                        14. * s,
                                        if active.is_some() {
                                            0xff000000 | theme::GOOD
                                        } else {
                                            0xff000000 | theme::FAINT
                                        },
                                    ))
                                    .child(div().truncate().child(status_text)),
                            ),
                    )
                    .when(p.click_through, |element| {
                        element.child(icon("Svg.MouseOff", 18. * s, 0xff000000 | theme::FAINT))
                    })
                    .when(!p.click_through, |element| {
                        element.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2. * s))
                                .child(self.icon_button(
                                    "empty",
                                    "settings",
                                    "Svg.Settings",
                                    0xff000000 | theme::MUTED,
                                    32.,
                                    17.,
                                    s,
                                    cx,
                                ))
                                .child(self.icon_button(
                                    "empty",
                                    "close",
                                    "Svg.Power",
                                    0xfff08080,
                                    32.,
                                    17.,
                                    s,
                                    cx,
                                )),
                        )
                    }),
            );
        } else if let Some(view) = active {
            let is_total = view.current_boss.is_none();
            let area_subtitle = if is_total {
                "Total damage".to_owned()
            } else {
                view.boss_area.clone()
            };
            let show_est = self.show_time_left && time_left_ticks.is_some();
            let estimating =
                show_est || (p.advanced.show_time_left && time_left_ticks.is_some());
            let timer_label = if let Some(ticks) = time_left_ticks.filter(|_| show_est) {
                format!("~{}", presentation::clock(ticks))
            } else {
                format!(
                    "{:02}:{:02}",
                    view.summary.interval() / 600_000_000 % 60,
                    view.summary.interval() / 10_000_000 % 60
                )
            };
            let emblem = if is_total { theme::MUTED } else { theme::ACCENT };
            // GPUI clips children to rectangles, not to the card's rounded
            // corners, so everything drawn into a corner carries the card's
            // radius itself (header tint, accent stripe, hover highlights,
            // and the last row's damage bar below).
            let corner = 10. * s;
            let mut header = div()
                .relative()
                .overflow_hidden()
                .rounded_t(px(corner))
                .h(px(36. * s))
                .flex()
                .items_center()
                .border_b_1()
                .border_color(theme::alpha(0xffffff, 0.07))
                .bg(linear_gradient(
                    90.,
                    gpui::linear_color_stop(theme::alpha(emblem, 0.2), 0.),
                    gpui::linear_color_stop(theme::alpha(emblem, 0.), 0.8),
                ))
                .child(
                    div()
                        .absolute()
                        .right(px(-18. * s))
                        .top(px(-44. * s))
                        .child(icon("Svg.HPBar", 124. * s, 0x12ffffff)),
                )
                // The accent stripe is the left border of a box with the card's
                // corner radius, so it bends with the corner instead of ending
                // in a square tip outside it.
                .child({
                    let mut stripe = div()
                        .absolute()
                        .inset_0()
                        .rounded_tl(px(corner))
                        .border_color(theme::alpha(emblem, 0.9));
                    stripe.style().border_widths.left = Some(px(3. * s).into());
                    stripe
                })
                .child(
                    div()
                        .id("encounter-select")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .rounded_tl(px(corner))
                        .when(a.hide_general, |select| select.rounded_tr(px(corner)))
                        .pl(px(6. * s))
                        .pr(px(8. * s))
                        .flex()
                        .items_center()
                        .gap(px(6. * s))
                        .cursor_pointer()
                        .hover(|style| style.bg(theme::alpha(0xffffff, 0.04)))
                        .child(
                            // 1 px short of the header's top edge, so the cropped
                            // emblem never reaches into the rounded corner.
                            div()
                                .w(px(26. * s))
                                .h(px(34. * s))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .child(div().ml(px(-20. * s)).mt(px(4. * s)).child(icon(
                                    "Svg.HPBar",
                                    50. * s,
                                    0xff000000 | emblem,
                                ))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(13.5 * s))
                                        .line_height(px(16. * s))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(if is_total {
                                            theme::MUTED
                                        } else {
                                            theme::INK
                                        }))
                                        .child(view.boss_name.clone()),
                                )
                                .child(
                                    div()
                                        .h(px(2. * s))
                                        .my(px(1. * s))
                                        .w(gpui::relative(0.85))
                                        .rounded(px(1. * s))
                                        .bg(linear_gradient(
                                            90.,
                                            gpui::linear_color_stop(theme::alpha(emblem, 0.9), 0.),
                                            gpui::linear_color_stop(theme::alpha(emblem, 0.), 1.),
                                        )),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(11. * s))
                                        .line_height(px(13. * s))
                                        .text_color(rgb(theme::FAINT))
                                        .child(area_subtitle),
                                ),
                        )
                        .child(theme::glyph(
                            if self.encounters_open {
                                "chevron-up"
                            } else {
                                "chevron-down"
                            },
                            14. * s,
                            theme::MUTED,
                        ))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.encounters_open = !view.encounters_open;
                            cx.notify();
                        })),
                );
            if !a.hide_general {
                header = header.child(
                    div()
                        .id("timer-toggle")
                        .h_full()
                        .rounded_tr(px(corner))
                        .px(px(10. * s))
                        .flex()
                        .items_center()
                        .gap(px(6. * s))
                        .border_l_1()
                        .border_color(theme::alpha(0xffffff, 0.07))
                        .cursor_pointer()
                        .hover(|style| style.bg(theme::alpha(0xffffff, 0.04)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.show_time_left = !view.show_time_left;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_size(px(16. * s))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(if show_est { theme::ACCENT } else { theme::INK }))
                                .child(timer_label),
                        )
                        .child(icon(
                            "Svg.Timer",
                            14. * s,
                            0xff000000 | if estimating { theme::ACCENT } else { theme::FAINT },
                        )),
                );
            }
            content = content.child(header);
            if self.encounters_open {
                let id = view.id;
                let current = view.current_boss.unwrap_or(0);
                let targets = std::iter::once((0, "Total encounter".to_owned()))
                    .chain(view.encounters.iter().map(|e| (e.id, e.name.clone())));
                let mut list = div()
                    .flex()
                    .flex_col()
                    .bg(theme::alpha(0xffffff, 0.03));
                for (target, name) in targets {
                    let selected = target == current;
                    list = list.child(
                        div()
                            .id(("target", target))
                            .h(px(28. * s))
                            .px(px(12. * s))
                            .flex()
                            .items_center()
                            .gap(px(8. * s))
                            .text_size(px(13. * s))
                            .text_color(rgb(if selected { theme::INK } else { theme::MUTED }))
                            .cursor_pointer()
                            .when(selected, |item| item.bg(theme::alpha(theme::ACCENT, 0.18)))
                            .when(!selected, |item| {
                                item.hover(|style| style.bg(theme::alpha(0xffffff, 0.06)))
                            })
                            .child(div().flex_1().min_w_0().truncate().child(name))
                            .when(selected, |item| {
                                item.child(theme::glyph("check", 13. * s, theme::ACCENT))
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.error = view
                                    .controller
                                    .lock()
                                    .unwrap()
                                    .meter_action(id, &format!("target:{target}"))
                                    .err()
                                    .map(|e| format!("{e:#}"));
                                view.encounters_open = false;
                                cx.notify();
                            })),
                    );
                }
                content = content.child(list);
            }
            if !a.hide_general {
                let upload_enabled = p.advanced.servers.iter().any(|srv| srv.enabled);
                let korean = p.language == "ko-KR";
                // The labels lead; the figures beside them stay plain.
                let stat_label = |text: &'static str| {
                    div()
                        .text_size(px(13.5 * s))
                        .line_height(px(18. * s))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(theme::INK))
                        .child(text)
                };
                let stat_value = |text: String| {
                    div()
                        .text_size(px(13. * s))
                        .line_height(px(18. * s))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::MUTED))
                        .child(text)
                };
                content = content.child(
                    div()
                        .h(px(30. * s))
                        .px(px(12. * s))
                        .flex()
                        .items_center()
                        .gap(px(14. * s))
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(5. * s))
                                .child(stat_label("Party DPS"))
                                .child(stat_value(
                                    format!(
                                        "{}/s",
                                        presentation::format_value(
                                            presentation::per_second(
                                                view.summary.total_damage,
                                                view.summary.interval()
                                            ),
                                            korean,
                                            false
                                        )
                                    ),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(5. * s))
                                .child(stat_label("Total"))
                                .child(stat_value(
                                    presentation::format_value(
                                        view.summary.total_damage,
                                        korean,
                                        false,
                                    ),
                                )),
                        )
                        .child(div().flex_1())
                        .when(p.click_through, |row| {
                            row.child(icon("Svg.MouseOff", 13. * s, 0xff000000 | theme::FAINT))
                        })
                        .child(icon(
                            if upload_enabled {
                                "Svg.CloudUpload"
                            } else {
                                "Svg.CloudOff"
                            },
                            15. * s,
                            if upload_enabled {
                                0xff000000 | theme::GOOD
                            } else {
                                0x55ffffff
                            },
                        ))
                        .when(view.overloaded, |row| {
                            row.child(theme::glyph("warning", 14. * s, theme::BAD))
                        }),
                );
            }
            // With nothing below it, the last row sits on the card's rounded
            // bottom corners.
            let rows_end_card = !((p.advanced.graph.enabled || a.show_graph) && self.graph.visible())
                && !(view.paused || view.awaiting_map)
                && self.error.is_none()
                && view.errors.is_empty();
            let last_row = players.len().saturating_sub(1);
            for (index, player) in players.iter().copied().enumerate() {
                let at_bottom = rows_end_card && index == last_row;
                let own = view.own_player == Some(player.key);
                let tint = a.role_color(player.class, own);
                let factor = if view.summary.total_damage == 0 {
                    0.
                } else {
                    player.damage.amount as f32 / view.summary.total_damage as f32
                };
                let id = view.id;
                let key = player.key;
                let mut row = div()
                    .id(("player", index))
                    .relative()
                    .flex()
                    .items_center()
                    .h(px(30. * s))
                    .w_full()
                    .text_size(px(13. * s))
                    .hover(|style| style.bg(theme::alpha(0xffffff, 0.06)))
                    .when(at_bottom, |row| row.rounded_b(px(corner)))
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(width * factor.clamp(0., 1.)))
                            .overflow_hidden()
                            // The damage bar is the bottom border of a full-width
                            // box cut to the player's share. On the last row the
                            // box has the card's corner radius, so the bar bends
                            // with the corner instead of poking out square.
                            .child({
                                let mut bar = div()
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .bottom_0()
                                    .w(px(width))
                                    .border_color(color(tint, 0.9))
                                    .when(at_bottom, |bar| bar.rounded_b(px(corner)));
                                bar.style().border_widths.bottom = Some(px(2. * s).into());
                                bar
                            }),
                    )
                    .child(div().w(px(ROW_PAD * s)))
                    .child(div().w(px(25. * s)).flex().justify_center().child(icon(
                        &format!("SvgClass{}", presentation::class_name(player.class)),
                        18. * s,
                        0xffdddddd,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(name_width))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap(px(3. * s))
                            .when(own, |name| name.font_weight(gpui::FontWeight::SEMIBOLD))
                            .child(if a.hide_names {
                                presentation::class_name(player.class).to_owned()
                            } else {
                                player.name.clone()
                            })
                            .when(player.class != 0 && player.level != 70, |element| {
                                element.child(
                                    div()
                                        .text_size(px(11. * s))
                                        .font_weight(gpui::FontWeight::NORMAL)
                                        .text_color(rgb(theme::FAINT))
                                        .child(player.level.to_string()),
                                )
                            }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |view, _, _, cx| {
                            cx.stop_propagation();
                            view.error = crate::meter_details::DetailsWindow::open_player(
                                view.controller.clone(),
                                id,
                                key.server,
                                key.player,
                                cx,
                            )
                            .err()
                            .map(|e| format!("{e:#}"));
                            cx.notify();
                        }),
                    );
                for (i, metric) in a.metrics(player.class).iter().enumerate() {
                    let text = cached_metrics
                        .and_then(|rows| rows.get(index))
                        .and_then(|row| row.get(i))
                        .cloned()
                        .unwrap_or_else(|| {
                            presentation::metric_text(
                                *metric,
                                player,
                                &view.summary,
                                p.language == "ko-KR",
                            )
                        });
                    let mut metric_view = div()
                        .w(px(widths[i]))
                        .flex()
                        .justify_end()
                        .items_center()
                        .px(px(2. * s))
                        .text_color(color(presentation::metric_color(*metric), 1.));
                    if let Some(glyph) = presentation::metric_icon(*metric).filter(|_| !text.is_empty()) {
                        metric_view = metric_view
                            .h(px(24. * s))
                            .child(icon(glyph, 12. * s, 0x77ffffff))
                            .gap(px(3. * s))
                            .px(px(6. * s));
                    }
                    row = row.child(metric_view.child(text));
                }
                content = content.child(row);
            }
            if (p.advanced.graph.enabled || a.show_graph) && self.graph.visible() {
                content = content.child(crate::meter_graph::render(&self.graph, &p, s, width));
            }
            if view.paused || view.awaiting_map {
                let (title, detail, tone) = if view.paused {
                    ("Paused", "After you resume, change map or relog.", theme::WARN)
                } else if view.overloaded {
                    ("Meter overloaded", "Change map or relog to resume.", theme::BAD)
                } else {
                    ("Waiting for a map change", "Change map or relog to resume.", theme::WARN)
                };
                content = content.child(
                    div()
                        .h(px(46. * s))
                        .px(px(12. * s))
                        .flex()
                        .flex_col()
                        .justify_center()
                        .border_t_1()
                        .border_color(theme::alpha(0xffffff, 0.07))
                        .text_size(px(12. * s))
                        .line_height(px(16. * s))
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(tone))
                                .child(title),
                        )
                        .child(div().truncate().text_color(rgb(theme::MUTED)).child(detail)),
                );
            }
        }
        let mut messages = Vec::new();
        if let Some(error) = &self.error {
            messages.push(error.clone());
        }
        if let Some(view) = active {
            messages.extend(view.errors.iter().cloned());
        }
        for error in &messages {
            content = content.child(
                div()
                    .px(px(12. * s)).py(px(8. * s))
                    .text_size(px(11. * s))
                    .text_color(rgb(theme::BAD))
                    .child(error.clone()),
            );
        }
        let main_height = if empty {
            60. * s
        } else {
            (36. + if a.hide_general { 0. } else { 30. }
                + player_count as f32 * 30.
                + if active.is_some_and(|v| v.paused || v.awaiting_map) {
                    46.
                } else {
                    0.
                })
                * s
        } + if (p.advanced.graph.enabled || a.show_graph) && self.graph.visible()
        {
            140. * s
        } else {
            0.
        } + messages.len() as f32 * 48. * s
            + if self.encounters_open {
                active.map_or(0, |v| v.encounters.len() + 1) as f32 * 28. * s
            } else {
                0.
            };
        // Keep the native hit area stable when hover merely reveals controls.
        // The reserved footer is transparent until hovered. Apply actual bounds
        // once from the timer, after rendering, rather than moving mid-paint.
        let height = main_height + if p.click_through { 0. } else { 35. * s };
        self.rendered_size = (width, height);
        let mut root = div()
            .id("shinra-overlay")
            .size_full()
            .flex()
            .flex_col()
            .text_color(rgb(0xffffff))
            .font_family("Segoe UI")
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(main_height))
                    .rounded(px(10. * s))
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .size_full()
                            .rounded(px(10. * s))
                            .border_1()
                            .border_color(color(a.border, a.main_opacity))
                            .bg(color(a.background, a.main_opacity)),
                    )
                    .child(content),
            );
        if footer {
            let tool = 0xff000000 | theme::MUTED;
            let paused = active.is_some_and(|v| v.paused);
            // With fight data the buttons spread evenly across the bar; while the
            // meter is still empty they sit together in the middle, evenly spaced.
            let mut footer_bar = div()
                .mt(px(4. * s))
                .w_full()
                .h(px(31. * s))
                .px(px(3. * s))
                .rounded(px(10. * s))
                .border_1()
                .border_color(color(a.border, a.main_opacity))
                .bg(color(a.background, a.main_opacity))
                .flex()
                .items_center()
                .when(empty, |bar| bar.justify_center().gap(px(8. * s)))
                .when(!empty, |bar| bar.justify_evenly())
                .child(self.button("names", "Svg.HideNames", tool, s, cx))
                .child(self.button(
                    "adds",
                    if a.show_adds {
                        "Svg.ShowAdds"
                    } else {
                        "Svg.OnlyBoss"
                    },
                    tool,
                    s,
                    cx,
                ));
            if !empty {
                footer_bar = footer_bar.child(self.button("details", "Svg.EntityStats", tool, s, cx));
            }
            footer_bar = footer_bar.child(self.button(
                "pause",
                if paused { "Svg.Play" } else { "Svg.Pause" },
                if paused { 0xff000000 | theme::ACCENT } else { tool },
                s,
                cx,
            ));
            if !empty {
                footer_bar = footer_bar
                    .child(self.button("settings", "Svg.Settings", tool, s, cx))
                    .child(self.button("close", "Svg.Power", 0xfff08080, s, cx));
            }
            root = root.child(footer_bar);
        }
        root.on_mouse_down(
            MouseButton::Left,
            cx.listener(|view, _, window, _| {
                if let Err(error) = crate::meter_window::start_drag(window) {
                    view.controller
                        .lock()
                        .unwrap()
                        .note("ERROR", format!("[Shinra] Moving compact meter: {error:#}"));
                }
            }),
        )
    }
}
fn apply_native_window(topmost: bool) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::{
            System::Threading::GetCurrentProcessId, UI::WindowsAndMessaging::*,
        };
        let title: Vec<u16> = format!("Shinra Meter Native {}", std::process::id())
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        let mut process = 0;
        if hwnd.is_null() {
            return;
        }
        GetWindowThreadProcessId(hwnd, &mut process);
        if process != GetCurrentProcessId() {
            return;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let desired = (style
            | WS_EX_NOACTIVATE as isize
            | if topmost {
                WS_EX_TOOLWINDOW as isize
            } else {
                WS_EX_APPWINDOW as isize
            })
            & !(if topmost {
                WS_EX_APPWINDOW as isize
            } else {
                WS_EX_TOOLWINDOW as isize
            });
        if desired != style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired);
        }
        if (style & WS_EX_TOPMOST as isize != 0) != topmost {
            SetWindowPos(
                hwnd,
                if topmost {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                },
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{has_nothing_to_show, refresh_interval, Preferences};
    use std::time::Duration;

    #[test]
    fn refresh_interval_defaults_to_one_second_and_honors_configured_rate() {
        assert_eq!(refresh_interval(0), Duration::from_millis(1000));
        assert_eq!(refresh_interval(1), Duration::from_millis(1000));
        assert_eq!(refresh_interval(2), Duration::from_millis(500));
        assert_eq!(refresh_interval(4), Duration::from_millis(250));
        assert_eq!(refresh_interval(60), Duration::from_millis(16));
        assert_eq!(refresh_interval(120), Duration::from_millis(16));
    }
    #[cfg(feature = "ui-verify")]
    #[test]
    fn the_meter_is_drawn_again_only_for_what_it_shows() {
        use super::{looks_the_same, MeterWindow, View};
        use std::sync::Arc;
        use toolbox_native::shinra::hud::Boss;
        let mut old = MeterWindow::sample_view(&mut Arc::default());
        old.bosses = vec![Boss { id: 10, name: "Clawrider".into(), hp: 5, max_hp: 9, enraged: false, remaining_enrage_ms: 0, runemarks: 0, buffs: vec![] }];
        let after = |change: fn(&mut View)| {
            let mut new = old.clone();
            change(&mut new);
            looks_the_same(&old, &new)
        };
        let hidden: [fn(&mut View); 4] = [
            |view| view.packets += 1,
            |view| view.summary = Arc::new((*view.summary).clone()),
            |view| view.bosses[0].remaining_enrage_ms = 900,
            |view| view.in_combat = false,
        ];
        assert!(hidden.into_iter().all(after));
        let shown: [fn(&mut View); 12] = [
            |view| view.game_pid = 7,
            |view| view.server_name.clear(),
            |view| view.me_name.clear(),
            |view| view.bosses[0].hp -= 1,
            |view| view.bosses.clear(),
            |view| view.paused = true,
            |view| view.overloaded = true,
            |view| Arc::make_mut(&mut view.summary).players[0].deaths += 1,
            |view| view.errors.push("error".into()),
            |view| view.current_boss = None,
            |view| view.own_player = None,
            |view| view.encounters = Arc::from([]),
        ];
        for (index, change) in shown.into_iter().enumerate() {
            assert!(!after(change), "{index}");
        }
    }
    #[test]
    fn without_a_fight_the_meter_hides_only_if_its_switches_say_so() {
        for (hide, always, nothing) in [(true, false, true), (true, true, false), (false, false, false), (false, true, false)] {
            let mut preferences = Preferences::default();
            preferences.advanced.invisible_when_no_stats = hide;
            preferences.advanced.always_visible = always;
            assert_eq!(has_nothing_to_show(None, &preferences), nothing, "{hide} {always}");
        }
    }
}
#[cfg(feature = "ui-verify")]
include!("meter_verify.rs");
