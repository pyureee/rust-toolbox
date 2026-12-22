use crate::meter_theme as theme;
use gpui::{
    div, point, prelude::*, px, rgb, size, Bounds, Context, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use toolbox_native::{
    frontend::Controller,
    shinra::{HistoryEntry, Preferences},
};
pub struct History {
    controller: Arc<Mutex<Controller>>,
    id: u64,
    preferences: Preferences,
    entries: Vec<HistoryEntry>,
    read_error: Option<String>,
    geometry_dirty: bool,
    _bounds: gpui::Subscription,
}
impl History {
    pub fn open(controller: Arc<Mutex<Controller>>, cx: &mut gpui::App) -> anyhow::Result<()> {
        let (history_path, preferences, id) = {
            let c = controller.lock().unwrap();
            (
                c.meter_history_path(),
                c.meter_preferences()?,
                c.meters().first().map_or(0, |view| view.id),
            )
        };
        let status = &preferences.advanced.history;
        let mut bounds = Bounds::centered(
            None,
            size(px(900. * status.scale), px(500. * status.scale)),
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
        cx.open_window(
            WindowOptions {
                display_id: crate::meter_window::display_for(bounds, cx),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Shinra Meter — export history");
                cx.new(|cx: &mut Context<Self>| {
                    // Check metadata first; load only new/changed data and keep I/O off the UI thread.
                    cx.spawn(async move |view, cx| {
                        let mut stamp = None;
                        loop {
                            let path = history_path.clone();
                            let update = cx
                                .background_executor()
                                .spawn(async move { history_changes(&path, stamp) })
                                .await;
                            if view
                                .update(cx, |view, cx| match update {
                                    Ok(Some((next, entries))) => {
                                        stamp = next;
                                        view.entries = entries;
                                        view.read_error = None;
                                        cx.notify();
                                    }
                                    Ok(None) => {
                                        if view.read_error.take().is_some() {
                                            cx.notify();
                                        }
                                    }
                                    Err(error) => {
                                        let error = error.to_string();
                                        if view.read_error.as_ref() != Some(&error) {
                                            view.read_error = Some(error);
                                            cx.notify();
                                        }
                                    }
                                })
                                .is_err()
                            {
                                break;
                            }
                            cx.background_executor().timer(Duration::from_secs(1)).await;
                        }
                    })
                    .detach();
                    let bounds_sub = cx.observe_window_bounds(window, |view, window, _| {
                        let origin = window.bounds().origin;
                        let (x, y) = (f32::from(origin.x) as f64, f32::from(origin.y) as f64);
                        if x.is_finite()
                            && y.is_finite()
                            && (view.preferences.advanced.history.x != x
                                || view.preferences.advanced.history.y != y)
                        {
                            view.preferences.advanced.history.x = x;
                            view.preferences.advanced.history.y = y;
                            view.geometry_dirty = true;
                        }
                    });
                    cx.spawn(async move |view, cx| loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(300))
                            .await;
                        if view
                            .update(cx, |view, _| {
                                if !view.geometry_dirty {
                                    return;
                                }
                                let (x, y) = (
                                    view.preferences.advanced.history.x,
                                    view.preferences.advanced.history.y,
                                );
                                let c = view.controller.lock().unwrap();
                                if let Ok(mut prefs) = c.meter_preferences() {
                                    prefs.advanced.history.x = x;
                                    prefs.advanced.history.y = y;
                                    if c.set_meter_preferences(view.id, prefs).is_ok() {
                                        view.geometry_dirty = false;
                                    }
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
                        preferences,
                        entries: Vec::new(),
                        read_error: None,
                        geometry_dirty: false,
                        _bounds: bounds_sub,
                    }
                })
            },
        )?;
        Ok(())
    }
}
type HistoryStamp = Option<(u64, SystemTime)>;

fn history_changes(
    path: &Path,
    previous: HistoryStamp,
) -> anyhow::Result<Option<(HistoryStamp, Vec<HistoryEntry>)>> {
    let stamp = match std::fs::metadata(path) {
        Ok(meta) => Some((meta.len(), meta.modified()?)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err.into()),
    };
    if stamp == previous {
        return Ok(None);
    }
    let entries = if stamp.is_some() {
        serde_json::from_slice(&std::fs::read(path)?)?
    } else {
        Vec::new()
    };
    Ok(Some((stamp, entries)))
}

fn successful_report(entry: &HistoryEntry) -> bool {
    entry.status == "Uploaded"
        && (entry.path.starts_with("https://") || entry.path.starts_with("http://"))
}
fn saved_export(entry: &HistoryEntry) -> bool {
    let path = Path::new(&entry.path);
    entry.status == "Saved"
        && path.is_absolute()
        && matches!(
            path.extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("xlsx" | "csv" | "7z" | "jsonl")
        )
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;
    use toolbox_native::shinra::ExportKind;
    #[test]
    fn history_observes_creation_change_and_removal_without_reading_unchanged_files() {
        let path = std::env::temp_dir().join(format!(
            "shinra-history-test-{}-{}.json",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        assert!(history_changes(&path, None).unwrap().is_none());
        std::fs::write(&path, b"[]").unwrap();
        let (stamp, entries) = history_changes(&path, None).unwrap().unwrap();
        assert!(entries.is_empty());
        assert!(history_changes(&path, stamp).unwrap().is_none());
        let row = HistoryEntry {
            time: "date".into(),
            boss: "A".into(),
            path: "https://example.test/report".into(),
            kind: ExportKind::Json,
            status: "Uploaded".into(),
        };
        std::fs::write(&path, serde_json::to_vec(&[row]).unwrap()).unwrap();
        let (new, entries) = history_changes(&path, stamp).unwrap().unwrap();
        assert!(successful_report(&entries[0]));
        std::fs::write(&path, b"{").unwrap();
        assert!(history_changes(&path, new).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(history_changes(&path, new).unwrap().unwrap().1.is_empty());
    }
    #[test]
    fn history_failed_or_unexpected_targets_do_not_open() {
        let mut row = HistoryEntry {
            time: String::new(),
            boss: String::new(),
            path: "https://example.test/endpoint".into(),
            kind: ExportKind::Json,
            status: "Timeout".into(),
        };
        assert!(!successful_report(&row) && !saved_export(&row));
        row.status = "Uploaded".into();
        row.path = "file://example.invalid/test".into();
        assert!(!successful_report(&row));
        row.status = "Saved".into();
        row.path = std::env::temp_dir()
            .join("export.csv")
            .to_string_lossy()
            .into_owned();
        assert!(saved_export(&row));
        row.path.push_str(".exe");
        assert!(!saved_export(&row));
    }
}
impl Render for History {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let _ = crate::meter_window::apply_interactive(window, true);
        let a = &self.preferences.appearance;
        let column = |width: f32| div().w(px(width)).flex_shrink_0().truncate();
        let mut rows = div()
            .id("meter-history")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if let Some(error) = &self.read_error {
            rows = rows.child(
                div()
                    .px_4()
                    .py_3()
                    .text_color(rgb(theme::BAD))
                    .child(format!("Could not refresh history: {error}")),
            );
        } else if self.entries.is_empty() {
            rows = rows.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .py(px(60.))
                    .child(theme::glyph("save", 28., theme::FAINT))
                    .child(
                        div()
                            .mt_2()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("No exports or uploads yet"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(theme::FAINT))
                            .child("Saved Excel files and uploaded reports will show up here."),
                    ),
            );
        }
        for (index, entry) in self.entries.iter().rev().enumerate() {
            let path = entry.path.clone();
            let report = successful_report(entry);
            let file = saved_export(entry);
            let ok = report || file;
            let (fill, ink) = if ok {
                (theme::alpha(theme::GOOD, 0.14), theme::GOOD)
            } else {
                (theme::alpha(theme::BAD, 0.14), theme::BAD)
            };
            rows = rows.child(
                div()
                    .id(("history", index))
                    .h(px(48.))
                    .flex_shrink_0()
                    .px_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .border_b_1()
                    .border_color(theme::alpha(0xffffff, 0.06))
                    .hover(|row| row.bg(theme::alpha(0xffffff, 0.04)))
                    .child(column(140.).text_color(rgb(theme::MUTED)).child(entry.time.clone()))
                    .child(
                        column(180.)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(entry.boss.clone()),
                    )
                    .child(column(70.).text_color(rgb(theme::MUTED)).child(format!("{:?}", entry.kind)))
                    .child(
                        div().w(px(90.)).flex_shrink_0().flex().child(
                            theme::chip(fill, ink, 1.).child(entry.status.clone()),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(theme::FAINT))
                            .child(entry.path.clone()),
                    )
                    .when(ok, |row| {
                        row.child(
                            theme::quiet_button(("history-open", index), 1.)
                                .child(if report { "Open report" } else { "Open file" })
                                .on_click(move |_, _, cx| {
                                    if report {
                                        cx.open_url(&path);
                                    } else {
                                        cx.open_with_system(Path::new(&path));
                                    }
                                }),
                        )
                    }),
            );
        }
        div()
            .size_full()
            .bg(crate::meter::color(a.background, a.main_opacity))
            .text_color(rgb(theme::INK))
            .font_family("Segoe UI")
            .text_size(px(13.))
            .flex()
            .flex_col()
            .border_1()
            .border_color(theme::alpha(0xffffff, 0.1))
            .child(theme::title_bar("close-history", "Export history", 1.))
            .child(
                div()
                    .h(px(36.))
                    .flex_shrink_0()
                    .px_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .border_b_1()
                    .border_color(theme::alpha(0xffffff, 0.08))
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::FAINT))
                    .child(column(140.).child("Time"))
                    .child(column(180.).child("Boss"))
                    .child(column(70.).child("Type"))
                    .child(column(90.).child("Status"))
                    .child(div().flex_1().child("Location")),
            )
            .child(rows)
    }
}
