use crate::meter::color;
use gpui::{
    canvas, div, fill, point, prelude::*, px, rgb, rgba, Bounds, PathBuilder, Pixels, Window,
};
use toolbox_native::shinra::{
    graph::{Chart, EnrageSection, Series},
    presentation, Preferences,
};
pub fn render(
    chart: &Chart,
    preferences: &std::sync::Arc<Preferences>,
    s: f32,
    width: f32,
) -> impl IntoElement {
    let series = chart.series.clone();
    let enrages = chart.enrage.clone();
    let prefs = preferences.clone();
    let animate_from = preferences
        .advanced
        .graph
        .animated
        .then_some(chart.last_sample_at)
        .flatten();
    let korean = preferences.language == "ko-KR";
    let maximum = series
        .iter()
        .flat_map(|series| series.points.iter().map(|point| point.y))
        .fold(0., f64::max)
        .max(1.);
    let begin = series
        .iter()
        .filter_map(|series| series.points.front().map(|point| point.x))
        .fold(f64::MAX, f64::min);
    let end = series
        .iter()
        .filter_map(|series| series.points.back().map(|point| point.x))
        .fold(0., f64::max);
    div()
        .id("meter-realtime-chart")
        .on_mouse_move(|_, window, _| window.refresh())
        .on_hover(|_, window, _| window.refresh())
        .h(px(140. * s))
        .w_full()
        .relative()
        .child(
            canvas(
                |bounds, _, _| bounds,
                move |_, bounds, window, cx| {
                    let progress = frame_progress(animate_from.map(|at| at.elapsed()));
                    if progress < 1. && series.iter().any(|s| s.points.len() > 1) {
                        window.request_animation_frame();
                    }
                    draw(
                        bounds,
                        &series,
                        &enrages,
                        &prefs.appearance,
                        s,
                        maximum,
                        begin,
                        end,
                        progress,
                        window,
                    );
                    draw_tooltip(
                        bounds,
                        &series,
                        &prefs.appearance,
                        korean,
                        s,
                        begin,
                        end,
                        window,
                        cx,
                    );
                },
            )
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .right(px(4. * s))
                .top(px(3. * s))
                .text_size(px(10. * s))
                .text_color(rgb(0x9aa4b1))
                .child(presentation::format_value(
                    maximum as i128,
                    preferences.language == "ko-KR",
                    false,
                )),
        )
        .child(
            div()
                .absolute()
                .left(px(4. * s))
                .bottom(px(2. * s))
                .text_size(px(10. * s))
                .text_color(rgb(0x9aa4b1))
                .child(presentation::clock((begin.max(0.) * 10_000_000.) as i64)),
        )
        .child(
            div()
                .absolute()
                .right(px(4. * s))
                .bottom(px(2. * s))
                .text_size(px(10. * s))
                .text_color(rgb(0x9aa4b1))
                .child(presentation::clock((end.max(0.) * 10_000_000.) as i64)),
        )
        .max_w(px(width))
}
fn draw(
    bounds: Bounds<Pixels>,
    series: &[Series],
    enrages: &[EnrageSection],
    appearance: &toolbox_native::shinra::presentation::Appearance,
    s: f32,
    max: f64,
    begin: f64,
    end: f64,
    progress: f64,
    window: &mut Window,
) {
    let left = f32::from(bounds.left()) + 4. * s;
    let top = f32::from(bounds.top()) + 5. * s;
    let width = (f32::from(bounds.size.width) - 8. * s).max(1.);
    let height = (f32::from(bounds.size.height) - 24. * s).max(1.);
    let x = |value: f64| {
        left + (((value - begin) / (end - begin).max(1.)).clamp(0., 1.) as f32) * width
    };
    let y = |value: f64| top + height - (value / max).clamp(0., 1.) as f32 * height;
    for section in enrages {
        let from = x(section.begin);
        let to = x(section.end);
        if to > from {
            window.paint_quad(fill(
                Bounds::from_corners(point(px(from), px(top)), point(px(to), px(top + height))),
                rgba(0xff333318),
            ));
        }
    }
    let line_h = 0.5 * s;
    for step in 0..=4 {
        let ypos = top + height * step as f32 / 4.;
        window.paint_quad(fill(
            Bounds::from_corners(
                point(px(left), px(ypos - line_h * 0.5)),
                point(px(left + width), px(ypos + line_h * 0.5)),
            ),
            rgba(0xffffff18),
        ));
    }
    for series in series {
        if series.points.len() < 2 {
            continue;
        }
        let tint = appearance.role_color(series.class, series.own);
        let mut line = PathBuilder::stroke(px(s));
        let mut area = PathBuilder::fill();
        let mut last_x = 0.;
        for (index, value) in series.points.iter().enumerate() {
            let (vx, vy) = if index + 1 == series.points.len() && index > 0 && progress < 1. {
                let previous = &series.points[index - 1];
                (
                    previous.x + (value.x - previous.x) * progress,
                    previous.y + (value.y - previous.y) * progress,
                )
            } else {
                (value.x, value.y)
            };
            last_x = x(vx);
            let p = point(px(last_x), px(y(vy)));
            if index == 0 {
                line.move_to(p);
                area.move_to(point(px(x(value.x)), px(top + height)));
                area.line_to(p);
            } else {
                line.line_to(p);
                area.line_to(p);
            }
        }
        area.line_to(point(px(last_x), px(top + height)));
        area.close();
        if let Ok(path) = area.build() {
            window.paint_path(
                path,
                gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(color(tint, 0.2), 0.),
                    gpui::linear_color_stop(color(tint, 0.), 1.),
                ),
            );
        }
        if let Ok(path) = line.build() {
            window.paint_path(path, color(tint, if series.own { 1. } else { 220. / 255. }));
        }
    }
}

fn frame_progress(elapsed: Option<std::time::Duration>) -> f64 {
    // Asura's Styles render GraphAnimation as a 100 ms transition (0 when disabled).
    elapsed.map_or(1., |t| (t.as_secs_f64() / 0.1).clamp(0., 1.))
}
#[cfg(test)]
mod tests {
    use super::*;
    use toolbox_native::shinra::{entity::PlayerKey, graph::Point};
    fn series(n: u32, samples: &[(f64, f64)]) -> Series {
        Series {
            key: PlayerKey {
                server: 1,
                player: n,
            },
            name: n.to_string(),
            class: 1,
            own: false,
            points: samples.iter().map(|&(x, y)| Point { x, y }).collect(),
        }
    }
    #[test]
    fn graph_hover_takes_top_five_at_one_actual_sample() {
        let mut data: Vec<_> = (1..=7)
            .map(|n| series(n, &[(1., n as f64), (8., n as f64 + 10.)]))
            .collect();
        data.push(series(8, &[(3., 99.)]));
        let values = top_at(&data, 7.);
        assert_eq!(
            values.iter().map(|(s, _)| s.key.player).collect::<Vec<_>>(),
            [7, 6, 5, 4, 3]
        );
        assert_eq!(values[0].1, 17.);
        assert_eq!(top_at(&data, 2.5).len(), 1);
        assert_eq!(top_at(&data, 2.).len(), 5); // at a tie prefer the earlier sample
        assert!(top_at(&[], 1.).is_empty());
    }
    #[test]
    fn graph_animation_faces_the_original_hundred_ms_limit_and_can_be_disabled() {
        use std::time::Duration;
        assert_eq!(frame_progress(None), 1.);
        assert_eq!(frame_progress(Some(Duration::ZERO)), 0.);
        assert_eq!(frame_progress(Some(Duration::from_millis(50))), 0.5);
        assert_eq!(frame_progress(Some(Duration::from_millis(100))), 1.);
        assert_eq!(frame_progress(Some(Duration::from_millis(200))), 1.);
    }
}

/// Choose one recorded time for all series; do not show made-up values for a player
/// who was absent at that sample. Match Asura's descending, top-five tooltip.
fn top_at(series: &[Series], cursor: f64) -> Vec<(&Series, f64)> {
    let mut nearest = None::<f64>;
    for line in series {
        let split = line.points.partition_point(|p| p.x < cursor);
        for idx in [split.checked_sub(1), Some(split)].into_iter().flatten() {
            if let Some(point) = line.points.get(idx) {
                if nearest.is_none_or(|old| {
                    (point.x - cursor).abs() < (old - cursor).abs()
                        || ((point.x - cursor).abs() == (old - cursor).abs() && point.x < old)
                }) {
                    nearest = Some(point.x);
                }
            }
        }
    }
    let Some(sample) = nearest else {
        return Vec::new();
    };
    let mut values: Vec<_> = series
        .iter()
        .filter_map(|line| {
            line.points
                .get(line.points.partition_point(|p| p.x < sample))
                .filter(|p| p.x == sample)
                .map(|p| (line, p.y))
        })
        .collect();
    values.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.name.cmp(&b.0.name)));
    values.truncate(5);
    values
}

fn draw_tooltip(
    bounds: Bounds<Pixels>,
    series: &[Series],
    a: &presentation::Appearance,
    korean: bool,
    s: f32,
    begin: f64,
    end: f64,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let pos = window.mouse_position();
    if !bounds.contains(&pos) || series.is_empty() || end < begin {
        return;
    }
    let left = f32::from(bounds.left()) + 4. * s;
    let right = f32::from(bounds.right()) - 4. * s;
    let cursor = (f32::from(pos.x) - left) / (right - left).max(1.);
    let rows = top_at(
        series,
        begin + (end - begin) * f64::from(cursor.clamp(0., 1.)),
    );
    if rows.is_empty() {
        return;
    }
    let h = 16. * s;
    let mut width: f32 = 0.;
    let style = window.text_style();
    let lines: Vec<_> = rows
        .into_iter()
        .map(|(line, value)| {
            let name = if a.hide_names {
                presentation::class_name(line.class)
            } else {
                &line.name
            };
            let text = format!(
                "{}  {}",
                name.chars().take(32).collect::<String>(),
                presentation::format_value(value as i128, korean, false)
            );
            let run = gpui::TextRun {
                len: text.len(),
                font: style.font(),
                color: rgb(0xf6f6f6).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped = window
                .text_system()
                .shape_line(text.into(), px(11. * s), &[run], None);
            width = width.max(f32::from(shaped.width));
            (a.role_color(line.class, line.own), shaped)
        })
        .collect();
    width = (width + 18. * s).min((right - left).max(1.));
    let height = h * lines.len() as f32 + 6. * s;
    let x = (f32::from(pos.x) + 10. * s).min(right - width).max(left);
    let y = (f32::from(pos.y) + 8. * s)
        .min(f32::from(bounds.bottom()) - height)
        .max(f32::from(bounds.top()));
    let box_bounds =
        Bounds::from_corners(point(px(x), px(y)), point(px(x + width), px(y + height)));
    window.paint_quad(fill(box_bounds, rgba(0x18181cf2)));
    window.with_content_mask(Some(gpui::ContentMask { bounds: box_bounds }), |window| {
        for (i, (tint, line)) in lines.into_iter().enumerate() {
            let yy = y + 3. * s + i as f32 * h;
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(px(x + 4. * s), px(yy + 5. * s)),
                    point(px(x + 9. * s), px(yy + 10. * s)),
                ),
                color(tint, 1.),
            ));
            let _ = line.paint(
                point(px(x + 13. * s), px(yy)),
                px(h),
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    });
}
