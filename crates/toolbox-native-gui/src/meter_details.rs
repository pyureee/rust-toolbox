//! Player details following the recovered Skills.xaml templates.
use crate::meter::{color, icon, raster, skill_image};
use crate::meter_theme as theme;
use gpui::{
    div, prelude::*, px, relative, rgb, size, uniform_list, Bounds, Context, MouseButton, SharedString,
    Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::Duration,
};
use toolbox_native::{
    frontend::Controller,
    shinra::{
        aggregate::Totals,
        presentation,
        report::{PlayerReport, SkillGroup},
        DamageKind, Preferences, SessionPollKey,
    },
};
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Dps,
    Heal,
    Mana,
    Buff,
    Counter,
    Dealt,
    Received,
}
impl Tab {
    fn kind(self) -> Option<DamageKind> {
        match self {
            Self::Dps => Some(DamageKind::Damage),
            Self::Heal => Some(DamageKind::Heal),
            Self::Mana => Some(DamageKind::Mana),
            Self::Counter => Some(DamageKind::Counter),
            _ => None,
        }
    }
    fn tint(self) -> u32 {
        match self {
            Self::Dps => 0xffef5350,
            Self::Heal => 0xff66bb6a,
            Self::Mana => 0xff26c6da,
            Self::Counter => 0xffba68c8,
            _ => 0xffffd54f,
        }
    }
}
pub struct DetailsWindow {
    controller: Arc<Mutex<Controller>>,
    selected: Option<(u64, u32, u32)>,
    report: Option<PlayerReport>,
    preferences: Arc<Preferences>,
    tab: Tab,
    expanded: BTreeSet<String>,
    sort: usize,
    descending: bool,
    mask: u8,
    error: Option<String>,
    rendered_size: (f32, f32),
}
impl DetailsWindow {
    #[cfg(feature = "ui-verify")]
    pub fn render_fixture(&mut self, cx: &mut Context<Self>) {
        use toolbox_native::shinra::{
            aggregate::PlayerSummary, entity::PlayerKey, report::SkillRow,
        };
        let mut groups = Vec::new();
        for (id, name, amount, hits) in [
            (100, "Onslaught", 400_000_000, 40),
            (200, "Super Leap", 200_000_000, 20),
            (300, "Wallop", 100_000_000, 10),
        ] {
            let stats = Totals {
                amount,
                critical_amount: amount * 9 / 10,
                hits,
                critical_hits: hits * 9 / 10,
                highest_critical: 20_000_000,
                highest_normal: 4_000_000,
                ..Default::default()
            };
            groups.push(SkillGroup {
                name: name.into(),
                kind: DamageKind::Damage,
                stats: stats.clone(),
                variants: vec![SkillRow {
                    id,
                    name: name.into(),
                    detail: "Synthetic detail".into(),
                    icon: match name {
                        "Onslaught" => "icon_skills.screwthrough_tex",
                        "Wallop" => "icon_skills.overhelm_tex",
                        _ => "icon_skills.justiceleap_tex",
                    }
                    .into(),
                    periodic: false,
                    kind: DamageKind::Damage,
                    pet: None,
                    stats,
                }],
            });
        }
        let player = PlayerSummary {
            key: PlayerKey {
                server: 1,
                player: 1,
            },
            name: "Lancer".into(),
            class: 2,
            level: 70,
            damage: Totals {
                amount: 700_000_000,
                begin: Some(10_000_000),
                end: Some(355_000_000),
                ..Default::default()
            },
            healing: Totals::default(),
            mana: Totals::default(),
            damage_received: Totals::default(),
            deaths: 0,
            death_ticks: 0,
            aggro_ticks: 300_000_000,
            endurance_ticks: 0,
        };
        self.report = Some(PlayerReport {
            player,
            begin: 10_000_000,
            end: 355_000_000,
            aggro_count: 1,
            groups,
            buffs: vec![],
            dealt_count: 0,
            received_count: 0,
            dealt_types: [0; 4],
            received_types: [0; 4],
            dealt_begin: 0,
            received_begin: 0,
        });
        cx.notify();
    }
    pub fn open_player(
        controller: Arc<Mutex<Controller>>,
        id: u64,
        server: u32,
        player: u32,
        cx: &mut gpui::App,
    ) -> anyhow::Result<()> {
        Self::open_visible(controller, Some((id, server, player)), true, cx)?;
        Ok(())
    }
    pub fn open_visible(
        controller: Arc<Mutex<Controller>>,
        selected: Option<(u64, u32, u32)>,
        visible: bool,
        cx: &mut gpui::App,
    ) -> anyhow::Result<gpui::WindowHandle<Self>> {
        let (preferences, selected, report, initial_poll_key, initial_prefs_seq) = {
            let c = controller.lock().unwrap();
            let (preferences, prefs_seq) = c.meter_preferences_shared_with_seq()?;
            let selected = selected.or_else(|| {
                c.meters().first().and_then(|v| {
                    v.summary
                        .players
                        .first()
                        .map(|p| (v.id, p.key.server, p.key.player))
                })
            });
            let (report, poll_key) = match selected
                .and_then(|(id, s, p)| c.meter_report_with_key(id, s, p).ok())
            {
                Some((report, mut key)) => {
                    key.has_live_boss_timers = false;
                    (Some(report), Some(key))
                }
                None => (None, None),
            };
            (preferences, selected, report, poll_key, prefs_seq)
        };
        let scale = preferences.scale;
        Ok(cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(DETAILS_WIDTH * scale), px(DETAILS_HEIGHT * scale)),
                    cx,
                ))),
                titlebar: None,
                focus: false,
                show: visible,
                kind: WindowKind::PopUp,
                is_resizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Shinra Meter — player skills");
                cx.new(|cx: &mut Context<Self>| {
                    // The meter takes care of it while it runs, but it can be closed first.
                    cx.spawn(async move |view, cx| loop {
                        cx.background_executor().timer(Duration::from_millis(100)).await;
                        let followed = view.update(cx, |view, cx| {
                            let meter_runs = cx.try_global::<crate::meter_presence::MeterRunning>().is_some_and(|meter| meter.0);
                            if visible && !meter_runs {
                                crate::meter_window::follow_game(view.preferences.topmost, None);
                            }
                        });
                        if followed.is_err() {
                            break;
                        }
                    })
                    .detach();
                    let poll = controller.clone();
                    cx.spawn(async move |view, cx| {
                        let mut last_selected = selected;
                        let mut last_session_key: Option<SessionPollKey> = initial_poll_key;
                        let mut last_prefs_seq: Option<u64> = Some(initial_prefs_seq);
                        loop {
                            cx.background_executor().timer(Duration::from_secs(1)).await;
                            let Ok(selected) = view.read_with(cx, |view, _| view.selected) else {
                                break;
                            };
                            let Some((id, server, player)) = selected else {
                                continue;
                            };
                            let controller = poll.clone();
                            let prev_session_key = if last_selected == selected {
                                last_session_key
                            } else {
                                None
                            };
                            let prev_prefs_seq = last_prefs_seq;
                            let polled = cx
                                .background_executor()
                                .spawn(async move {
                                    let c = controller.lock().unwrap();
                                    let session_key = c.meter_session_poll_key(id).map(|mut k| {
                                        // DetailsWindow does not display wall-clock boss HUD timers.
                                        k.has_live_boss_timers = false;
                                        k
                                    });
                                    let prefs_seq = c.meter_prefs_seq();
                                    let report_changed = match (prev_session_key, session_key) {
                                        (Some(prev), Some(cur)) => prev != cur,
                                        (None, None) => false,
                                        _ => true,
                                    };
                                    let prefs_changed = prev_prefs_seq != Some(prefs_seq);
                                    if !report_changed && !prefs_changed {
                                        return None;
                                    }
                                    let report = report_changed.then(|| {
                                        c.meter_report_with_key(id, server, player).map(
                                            |(report, mut key)| {
                                                key.has_live_boss_timers = false;
                                                (report, key)
                                            },
                                        )
                                    });
                                    let preferences = prefs_changed
                                        .then(|| c.meter_preferences_shared_with_seq());
                                    Some((report, preferences))
                                })
                                .await;
                            let Some((report, preferences)) = polled else {
                                continue;
                            };
                            last_selected = selected;
                            let report_update = match report {
                                Some(Ok((report, key))) => {
                                    last_session_key = Some(key);
                                    Some(report)
                                }
                                Some(Err(_)) => {
                                    // Leave last_session_key cleared so transient empty/reset states recover cleanly.
                                    last_session_key = None;
                                    None
                                }
                                None => None,
                            };
                            let prefs_update = match preferences {
                                Some(Ok((prefs, seq))) => {
                                    last_prefs_seq = Some(seq);
                                    Some(prefs)
                                }
                                Some(Err(_)) | None => None,
                            };
                            if report_update.is_none() && prefs_update.is_none() {
                                continue;
                            }
                            if view
                                .update(cx, |view, cx| {
                                    let mut changed = false;
                                    if let Some(report) = report_update {
                                        view.report = Some(report);
                                        view.error = None;
                                        changed = true;
                                    }
                                    if let Some(p) = prefs_update {
                                        if !Arc::ptr_eq(&view.preferences, &p)
                                            && *view.preferences != *p
                                        {
                                            view.preferences = p;
                                            changed = true;
                                        } else {
                                            view.preferences = p;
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
                        }
                    })
                    .detach();
                    Self {
                        controller,
                        selected,
                        report,
                        preferences,
                        tab: Tab::Dps,
                        expanded: BTreeSet::new(),
                        sort: 0,
                        descending: true,
                        mask: 15,
                        error: None,
                        rendered_size: (0., 0.),
                    }
                })
            },
        )?)
    }
    fn sort(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.sort == index {
            self.descending = !self.descending;
        } else {
            self.sort = index;
            self.descending = true;
        }
        cx.notify();
    }
    fn cell(text: impl Into<SharedString>, width: f32, s: f32) -> gpui::Div {
        div()
            .w(px(width * s))
            .flex_shrink_0()
            .overflow_hidden()
            .text_right()
            .px(px(6. * s))
            .child(text.into())
    }
    fn columns(&self) -> Vec<&'static str> {
        match self.tab {
            Tab::Dps => vec![
                "Damage",
                "Share",
                "Crit",
                "Max crit",
                "Avg crit",
                "Avg white",
                "Average",
                "Hits",
                "Crits",
                "Hits/min",
            ],
            Tab::Heal => vec![
                "Healing",
                "Crit",
                "Max crit",
                "Max white",
                "Avg crit",
                "Avg white",
                "Average",
                "Hits",
                "Crits",
            ],
            Tab::Mana => vec!["Mana", "Hits"],
            Tab::Counter => vec!["Hits"],
            _ => vec![],
        }
    }
    fn numbers(&self, stats: &Totals, player_amount: i128, interval: i64) -> Vec<f64> {
        let hits = stats.hits.max(1) as i128;
        let crits = stats.critical_hits as i128;
        let normal = stats.hits.saturating_sub(stats.critical_hits) as i128;
        let crit_rate = (crits * 100 / hits) as f64;
        let avg_crit = if crits == 0 {
            0
        } else {
            stats.critical_amount / crits
        };
        let avg_normal = if normal == 0 {
            0
        } else {
            (stats.amount - stats.critical_amount) / normal
        };
        match self.tab {
            Tab::Dps => vec![
                stats.amount as f64,
                if player_amount == 0 {
                    0.
                } else {
                    (stats.amount * 100 / player_amount) as f64
                },
                crit_rate,
                stats.highest_critical as f64,
                avg_crit as f64,
                avg_normal as f64,
                (stats.amount / hits) as f64,
                stats.hits as f64,
                stats.critical_hits as f64,
                if interval == 0 {
                    0.
                } else {
                    stats.hits as f64 * 600_000_000. / interval as f64
                },
            ],
            Tab::Heal => vec![
                stats.amount as f64,
                crit_rate,
                stats.highest_critical as f64,
                stats.highest_normal as f64,
                avg_crit as f64,
                avg_normal as f64,
                (stats.amount / hits) as f64,
                stats.hits as f64,
                stats.critical_hits as f64,
            ],
            Tab::Mana => vec![stats.amount as f64, stats.hits as f64],
            Tab::Counter => vec![stats.hits as f64],
            _ => vec![],
        }
    }
    fn values(&self, stats: &Totals, player_amount: i128, interval: i64) -> Vec<String> {
        let f = |value: i128| {
            presentation::format_value(value, self.preferences.language == "ko-KR", false)
        };
        let hits = i128::from(stats.hits.max(1));
        let crits = i128::from(stats.critical_hits);
        let white = i128::from(stats.hits - stats.critical_hits);
        let avgcrit = if crits == 0 {
            0
        } else {
            stats.critical_amount / crits
        };
        let avgwhite = if white == 0 {
            0
        } else {
            (stats.amount - stats.critical_amount) / white
        };
        let crit = format!("{}%", crits * 100 / hits);
        match self.tab {
            Tab::Dps => vec![
                f(stats.amount),
                format!(
                    "{}%",
                    if player_amount == 0 {
                        0
                    } else {
                        stats.amount * 100 / player_amount
                    }
                ),
                crit,
                f(stats.highest_critical.into()),
                f(avgcrit),
                f(avgwhite),
                f(stats.amount / hits),
                stats.hits.to_string(),
                stats.critical_hits.to_string(),
                format!(
                    "{:.2}",
                    if interval == 0 {
                        0.
                    } else {
                        stats.hits as f64 * 600_000_000. / interval as f64
                    }
                ),
            ],
            Tab::Heal => vec![
                f(stats.amount),
                crit,
                f(stats.highest_critical.into()),
                f(stats.highest_normal.into()),
                f(avgcrit),
                f(avgwhite),
                f(stats.amount / hits),
                stats.hits.to_string(),
                stats.critical_hits.to_string(),
            ],
            Tab::Mana => vec![f(stats.amount), stats.hits.to_string()],
            Tab::Counter => vec![stats.hits.to_string()],
            _ => vec![],
        }
    }
    fn skill_table(
        &self,
        report: &PlayerReport,
        s: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let columns = self.columns();
        let mut header = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(px(40. * s))
            .px(px(10. * s))
            .border_b_1()
            .border_color(theme::alpha(0xffffff, 0.08))
            .text_size(px(12. * s))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(theme::FAINT))
            .child(
                div()
                    .w(px(265. * s))
                    .pl(px(25. * s))
                    .when(self.sort == usize::MAX, |cell| cell.text_color(rgb(theme::ACCENT)))
                    .child(format!(
                        "Skill{}",
                        if self.sort == usize::MAX {
                            if self.descending { " ↓" } else { " ↑" }
                        } else {
                            ""
                        }
                    ))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, _, _, cx| view.sort(usize::MAX, cx)),
                    ),
            );
        for (index, label) in columns.iter().enumerate() {
            header = header.child(
                Self::cell(
                    format!(
                        "{label}{}",
                        if self.sort == index {
                            if self.descending {
                                " ↓"
                            } else {
                                " ↑"
                            }
                        } else {
                            ""
                        }
                    ),
                    75.,
                    s,
                )
                .when(self.sort == index, |cell| cell.text_color(rgb(theme::ACCENT)))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |view, _, _, cx| view.sort(index, cx)),
                ),
            );
        }
        let mut body = div()
            .id("skill-table")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(header);
        let mut rows: Vec<&SkillGroup> = report
            .groups
            .iter()
            .filter(|group| Some(group.kind) == self.tab.kind())
            .collect();
        let amount = report.player.damage.amount;
        let interval = report.player.damage.interval();
        rows.sort_by(|a, b| {
            let order = if self.sort == 0 && matches!(self.tab, Tab::Dps | Tab::Heal | Tab::Mana) {
                a.stats.amount.cmp(&b.stats.amount)
            } else if self.sort == usize::MAX {
                a.name.cmp(&b.name)
            } else {
                let av = self
                    .numbers(&a.stats, amount, interval)
                    .get(self.sort)
                    .copied()
                    .unwrap_or(0.);
                let bv = self
                    .numbers(&b.stats, amount, interval)
                    .get(self.sort)
                    .copied()
                    .unwrap_or(0.);
                av.total_cmp(&bv)
            };
            if self.descending {
                order.reverse()
            } else {
                order
            }
        });
        for (index, group) in rows.iter().enumerate() {
            let key = format!("{:?}:{}", group.kind, group.name);
            let expanded = self.expanded.contains(&key);
            let mut row = div()
                .id(("skill-group", index))
                .flex()
                .flex_shrink_0()
                .items_center()
                .h(px(40. * s))
                .px(px(10. * s))
                .cursor_pointer()
                .when(expanded, |row| row.bg(theme::alpha(theme::ACCENT, 0.06)))
                .when(!expanded, |row| {
                    row.hover(|style| style.bg(theme::alpha(0xffffff, 0.05)))
                })
                .child(div().w(px(25. * s)).flex().items_center().child(theme::glyph(
                    if expanded { "chevron-up" } else { "chevron-down" },
                    14. * s,
                    if expanded { theme::ACCENT } else { theme::FAINT },
                )))
                .child(skill_image(
                    group
                        .variants
                        .iter()
                        .find(|variant| !variant.icon.is_empty())
                        .map_or("", |variant| variant.icon.as_str()),
                    30. * s,
                ))
                .child(
                    div()
                        .w(px(210. * s))
                        .pl(px(10. * s))
                        .truncate()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(group.name.clone())
                        .id(("skill-name", index))
                        .tooltip(crate::meter_tooltip::text(
                            group
                                .variants
                                .iter()
                                .map(|variant| variant.id.to_string())
                                .collect::<Vec<_>>()
                                .join(","),
                        )),
                );
            let share = if amount == 0 {
                0.
            } else {
                (group.stats.amount * 100 / amount) as f32 / 100.
            };
            for (column, value) in self.values(&group.stats, amount, interval).into_iter().enumerate() {
                row = row.child(match (self.tab, column) {
                    (_, 0) => Self::cell(value, 75., s).font_weight(gpui::FontWeight::SEMIBOLD),
                    (Tab::Dps, 1) => div()
                        .w(px(75. * s))
                        .flex_shrink_0()
                        .px(px(6. * s))
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6. * s))
                        .child(
                        div()
                            .w(px(26. * s))
                            .h(px(4. * s))
                            .rounded(px(2. * s))
                            .bg(theme::alpha(0xffffff, 0.12))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(share.clamp(0., 1.)))
                                    .rounded(px(2. * s))
                                    .bg(color(self.tab.tint(), 1.)),
                            ),
                    )
                        .child(value),
                    (Tab::Dps | Tab::Heal, column)
                        if columns.get(column).is_some_and(|label| *label == "Crit") =>
                    {
                        Self::cell(value, 75., s).text_color(rgb(0xf08080))
                    }
                    _ => Self::cell(value, 75., s),
                });
            }
            body = body.child(
                row.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !view.expanded.remove(&key) {
                            view.expanded.insert(key.clone());
                        }
                        cx.notify();
                    })),
            );
            if expanded {
                for (variant_index, variant) in group.variants.iter().enumerate() {
                    let mut row = div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .h(px(29. * s))
                        .px(px(10. * s))
                        .text_color(rgb(theme::MUTED))
                        .child(
                            div()
                                .w(px(265. * s))
                                .pl(px(65. * s))
                                .overflow_hidden()
                                .child(if variant.periodic {
                                    "DoT".to_owned()
                                } else if let Some(detail) = variant.detail.strip_prefix("[C] ") {
                                    format!("{detail} Chained")
                                } else {
                                    variant.detail.clone()
                                })
                                .id(("variant-name", index * 10000 + variant_index))
                                .tooltip(crate::meter_tooltip::text(variant.id.to_string())),
                        );
                    for value in self.values(&variant.stats, group.stats.amount, interval) {
                        row = row.child(Self::cell(value, 75., s));
                    }
                    body = body.child(row);
                }
            }
        }
        body
    }
    fn buffs(
        &self,
        report: &PlayerReport,
        s: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let mut body = div()
            .id("buff-table")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .h(px(40. * s))
                    .items_center()
                    .px(px(10. * s))
                    .border_b_1()
                    .border_color(theme::alpha(0xffffff, 0.08))
                    .text_size(px(12. * s))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::FAINT))
                    .child(Self::cell("Name", 365., s).text_left().pl(px(65. * s)))
                    .child(Self::cell("Class", 70., s))
                    .child(Self::cell("Duration", 70., s))
                    .child(Self::cell("Interval", 70., s))
                    .child(Self::cell("Uptime", 70., s)),
            );
        for buff in &report.buffs {
            let key = format!("buff:{}", buff.id);
            let expanded = self.expanded.contains(&key);
            let ratio = if buff.interval == 0 {
                0
            } else {
                buff.duration * 100 / buff.interval
            };
            body = body.child(
                div()
                    .id(("buff", buff.id as usize))
                    .h(px(40. * s))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px(px(10. * s))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme::alpha(0xffffff, 0.05)))
                    .child(div().w(px(25. * s)).flex().items_center().child(theme::glyph(
                        if expanded { "chevron-up" } else { "chevron-down" },
                        14. * s,
                        if expanded { theme::ACCENT } else { theme::FAINT },
                    )))
                    .child(skill_image(&buff.icon, 30. * s))
                    .child(
                        div()
                            .w(px(310. * s))
                            .pl(px(10. * s))
                            .truncate()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(buff.name.clone())
                            .id(("buff-name", buff.id as usize))
                            .tooltip(crate::meter_tooltip::text(buff.tooltip.clone())),
                    )
                    .child(Self::cell(
                        presentation::class_name(buff.caster_class),
                        70.,
                        s,
                    ))
                    .child(Self::cell(presentation::clock(buff.duration), 70., s))
                    .child(Self::cell(presentation::clock(buff.interval), 70., s))
                    .child(Self::cell(format!("{ratio}%"), 70., s))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !view.expanded.remove(&key) {
                            view.expanded.insert(key.clone());
                        }
                        cx.notify();
                    })),
            );
            if expanded {
                for stack in &buff.stacks {
                    body = body.child(
                        div()
                            .h(px(29. * s))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .text_color(rgb(theme::MUTED))
                            .child(
                                Self::cell(stack.stack.to_string(), 365., s)
                                    .text_left()
                                    .pl(px(65. * s)),
                            )
                            .child(Self::cell(
                                presentation::class_name(buff.caster_class),
                                70.,
                                s,
                            ))
                            .child(Self::cell(presentation::clock(stack.duration), 70., s))
                            .child(Self::cell(presentation::clock(buff.interval), 70., s))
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
        body
    }
    fn logs(
        &self,
        report: &PlayerReport,
        s: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let received = self.tab == Tab::Received;
        let counts = if received {
            report.received_types
        } else {
            report.dealt_types
        };
        let mask = self.mask;
        let count = counts
            .into_iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, count)| count)
            .sum();
        let mut switches = div()
            .h(px(40. * s))
            .flex_shrink_0()
            .px(px(10. * s))
            .flex()
            .items_center()
            .gap(px(6. * s))
            .border_b_1()
            .border_color(theme::alpha(0xffffff, 0.08));
        for (index, (name, tint)) in [
            ("DPS", 0xef5350),
            ("Heal", 0x66bb6a),
            ("Mana", 0x26c6da),
            ("Counter", 0xba68c8),
        ]
        .into_iter()
        .enumerate()
        {
            let on = mask & (1 << index) != 0;
            switches = switches.child(
                div()
                    .id(("log-filter", index))
                    .h(px(26. * s))
                    .px(px(10. * s))
                    .rounded(px(13. * s))
                    .flex()
                    .items_center()
                    .gap(px(6. * s))
                    .cursor_pointer()
                    .text_size(px(12.5 * s))
                    .border_1()
                    .when(on, |chip| {
                        chip.bg(theme::alpha(tint, 0.16))
                            .border_color(theme::alpha(tint, 0.5))
                            .text_color(rgb(theme::INK))
                    })
                    .when(!on, |chip| {
                        chip.border_color(theme::alpha(0xffffff, 0.12))
                            .text_color(rgb(theme::FAINT))
                    })
                    .child(
                        div()
                            .size(px(8. * s))
                            .rounded_full()
                            .bg(if on { theme::alpha(tint, 1.) } else { theme::alpha(0xffffff, 0.2) }),
                    )
                    .child(name)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.mask ^= 1 << index;
                        cx.notify();
                    })),
            );
        }
        let controller = self.controller.clone();
        let selected = self.selected;
        let begin = if received {
            report.received_begin
        } else {
            report.dealt_begin
        };
        div()
            .id("player-logs-root")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(switches)
            .child(
                uniform_list("player-skill-log", count, move |range, _, _| {
                    let rows = selected
                        .and_then(|(id, server, player)| {
                            controller
                                .lock()
                                .unwrap()
                                .meter_logs(
                                    id,
                                    server,
                                    player,
                                    received,
                                    range.start,
                                    range.len(),
                                    mask,
                                )
                                .ok()
                        })
                        .unwrap_or_default();
                    let expected = range.len();
                    let mut elements = rows
                        .into_iter()
                        .map(|row| {
                            let tint = match row.hit.kind() {
                                DamageKind::Damage => 0xef5350,
                                DamageKind::Heal => 0x66bb6a,
                                DamageKind::Mana => 0x26c6da,
                                DamageKind::Counter => 0xba68c8,
                            };
                            let direction = match row.hit.direction {
                                1 => "Back",
                                8 => "Side",
                                16 => "Front",
                                32 => match row.hit.kind() {
                                    DamageKind::Heal => "HoT",
                                    DamageKind::Mana => "MoT",
                                    DamageKind::Counter => "Counter",
                                    _ => "DoT",
                                },
                                64 => "Pet",
                                _ => "",
                            };
                            div()
                                .flex()
                                .items_center()
                                .h(px(44. * s))
                                .text_size(px(14. * s))
                                .child(div().mx(px(10. * s)).child(skill_image(&row.icon, 40. * s)))
                                .child(div().w(px(200. * s)).overflow_hidden().child(row.skill))
                                .child(
                                    Self::cell(row.hit.amount.to_string(), 100., s)
                                        .text_color(rgb(tint))
                                        .when(row.hit.critical(), |e| {
                                            e.font_weight(gpui::FontWeight::BOLD)
                                        }),
                                )
                                .child(Self::cell(direction, 75., s).text_color(rgb(tint)))
                                .child(
                                    Self::cell(
                                        if received { row.source } else { row.target },
                                        230.,
                                        s,
                                    )
                                    .text_color(rgb(theme::MUTED)),
                                )
                                .child(
                                    Self::cell(
                                        format!("{}s", (row.hit.time - begin) / 10_000_000),
                                        75.,
                                        s,
                                    )
                                    .text_color(rgb(theme::MUTED)),
                                )
                        })
                        .collect::<Vec<_>>();
                    elements.resize_with(expected, || div().h(px(44. * s)));
                    elements
                })
                .flex_1(),
            )
    }
}
fn badge(image: &str, label: &'static str, text: String, s: f32) -> gpui::Div {
    div()
        .h(px(30. * s))
        .rounded(px(8. * s))
        .bg(theme::alpha(0xffffff, 0.06))
        .px(px(10. * s))
        .flex()
        .items_center()
        .gap(px(6. * s))
        .text_size(px(12.5 * s))
        .child(raster(image, 14. * s))
        .child(div().text_color(rgb(theme::FAINT)).child(label))
        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(text))
}
impl Render for DetailsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = crate::meter_window::apply_overlay(window, false);
        crate::meter_window::register(window, self.preferences.topmost);
        let s = self.preferences.scale;
        // One size for every tab, so switching tabs or opening rows never resizes the window.
        let dimensions = (DETAILS_WIDTH * s, DETAILS_HEIGHT * s);
        if self.rendered_size != dimensions {
            self.rendered_size = dimensions;
            crate::meter_geometry::resize(window, size(px(dimensions.0), px(dimensions.1)), cx.foreground_executor());
        }
        let a = &self.preferences.appearance;
        let mut body = div()
            .id("player-detail")
            .size_full()
            .rounded(px(10. * s))
            .overflow_hidden()
            .bg(crate::meter::color(a.background, a.main_opacity))
            .border_1()
            .border_color(crate::meter::color(a.border, a.main_opacity))
            .text_color(rgb(theme::INK))
            .font_family("Segoe UI")
            .text_size(px(13. * s))
            .flex()
            .flex_col();
        if let Some(report) = &self.report {
            let class = presentation::class_name(report.player.class);
            body = body.child(
                div()
                    .h(px(58. * s))
                    .flex_shrink_0()
                    .pl(px(12. * s))
                    .pr(px(8. * s))
                    .flex()
                    .items_center()
                    .gap(px(10. * s))
                    .child(icon(&format!("SvgClass{class}"), 36. * s, 0xffffffff))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(18. * s))
                                    .line_height(px(22. * s))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(if self.preferences.appearance.hide_names {
                                        class.to_owned()
                                    } else {
                                        report.player.name.clone()
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12. * s))
                                    .text_color(rgb(theme::FAINT))
                                    .child(format!("{class} · Level {}", report.player.level)),
                            ),
                    )
                    .child(
                        div()
                            .ml(px(14. * s))
                            .flex()
                            .gap(px(6. * s))
                            .child(badge("skull.png", "Deaths", report.player.deaths.to_string(), s))
                            .child(badge(
                                "skull_time.png",
                                "Dead",
                                presentation::clock(report.player.death_ticks),
                                s,
                            ))
                            .child(badge("eye.png", "Aggro", report.aggro_count.to_string(), s))
                            .child(badge(
                                "eye_time.png",
                                "Held",
                                presentation::clock(report.player.aggro_ticks),
                                s,
                            )),
                    )
                    .child(div().flex_1())
                    .child(
                        theme::close_button("close-player", s)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            );
        } else {
            body = body.child(
                div()
                    .h(px(58. * s))
                    .flex_shrink_0()
                    .pl(px(16. * s))
                    .pr(px(8. * s))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(18. * s))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Player details"),
                    )
                    .child(
                        theme::close_button("close-player", s)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            );
        }
        let mut tabs = div()
            .h(px(32. * s))
            .flex_shrink_0()
            .px(px(8. * s))
            .flex()
            .border_b_1()
            .border_color(theme::alpha(0xffffff, 0.08));
        for (index, (tab, label)) in [
            (Tab::Dps, "DPS"),
            (Tab::Heal, "Heal"),
            (Tab::Mana, "Mana"),
            (Tab::Buff, "Buff"),
            (Tab::Counter, "Counter"),
            (Tab::Dealt, "Skills dealt"),
            (Tab::Received, "Skills received"),
        ]
        .into_iter()
        .enumerate()
        {
            tabs = tabs.child(
                div()
                    .id(("detail-tab", index))
                    .px(px(12. * s))
                    .h_full()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .border_b_2()
                    .when(self.tab == tab, |e| {
                        e.border_color(rgb(theme::ACCENT))
                            .text_color(rgb(theme::INK))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                    })
                    .when(self.tab != tab, |e| {
                        e.border_color(gpui::transparent_black())
                            .text_color(rgb(theme::FAINT))
                            .hover(|style| style.text_color(rgb(theme::MUTED)))
                    })
                    .child(label)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.tab = tab;
                        view.sort = 0;
                        view.descending = true;
                        cx.notify();
                    })),
            );
        }
        body = body.child(tabs);
        if let Some(report) = &self.report {
            body = body.child(match self.tab {
                Tab::Buff => self.buffs(report, s, cx),
                Tab::Dealt | Tab::Received => self.logs(report, s, cx),
                _ => self.skill_table(report, s, cx),
            });
        } else {
            body = body.child(
                div()
                    .p_4()
                    .text_color(rgb(if self.error.is_some() { theme::BAD } else { theme::MUTED }))
                    .child(
                        self.error
                            .clone()
                            .unwrap_or_else(|| "Waiting for player combat records".into()),
                    ),
            );
        }
        body.on_mouse_down(
            MouseButton::Left,
            cx.listener(|view, _, window, _| {
                if let Err(error) = crate::meter_window::start_drag(window) {
                    view.controller.lock().unwrap().note(
                        "ERROR",
                        format!("[Shinra] Moving player details: {error:#}"),
                    );
                }
            }),
        )
    }
}
/// The player details window's size at scale 1: wide enough for the DPS table,
/// tall enough for the header, the tabs and 500 px of rows.
const DETAILS_WIDTH: f32 = 1040.;
const DETAILS_HEIGHT: f32 = 590.;
