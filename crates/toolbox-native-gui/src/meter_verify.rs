// Runtime checks against a hidden native window and the real GPUI pipeline.
pub async fn exercise_meter_geometry(
    handle: gpui::WindowHandle<MeterWindow>,
    output: &std::path::Path,
    cx: &mut gpui::AsyncApp,
) -> anyhow::Result<()> {
    use anyhow::ensure;
    async fn frame(
        handle: gpui::WindowHandle<MeterWindow>,
        cx: &mut gpui::AsyncApp,
    ) -> anyhow::Result<()> {
        cx.update_window(handle.into(), |_, window, cx| {
            let _ = window.draw(cx);
        })?;
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
        cx.update_window(handle.into(), |_, window, cx| {
            let _ = window.draw(cx);
        })?;
        Ok(())
    }
    let original_position = handle.update(cx, |view, window, cx| {
        ensure!(
            view.keyboard.is_none() && view.controller.lock().unwrap().snapshot().engine.is_none(),
            "Review must stay hidden and offline"
        );
        let prefs = std::sync::Arc::make_mut(&mut view.preferences);
        prefs.click_through = false;
        prefs.advanced.invisible_when_no_stats = false;
        prefs.advanced.always_visible = false;
        view.views.clear();
        view.hovered = false;
        view.geometry.review_at_edge(
            window,
            (235. * view.preferences.scale, 95. * view.preferences.scale),
            cx.foreground_executor(),
        )?;
        cx.notify();
        Ok::<_, anyhow::Error>((view.preferences.appearance.x, view.preferences.appearance.y))
    })??;
    frame(handle, cx).await?;
    let idle = handle.update(cx, |view, window, _| view.geometry.review_bounds(window))??;
    let work = idle.1;
    let mut samples = Vec::new();
    for cycle in 0..8 {
        for phase in [
            "idle",
            "hover-idle",
            "combat",
            "hover-combat",
            "idle-again",
            "hides",
            "hover-hides",
        ] {
            handle.update(cx, |view, _, cx| {
                std::sync::Arc::make_mut(&mut view.preferences)
                    .advanced
                    .invisible_when_no_stats = phase.contains("hides");
                if phase.contains("combat") {
                    view.render_fixture(cx);
                } else {
                    view.views.clear();
                }
                view.hovered = phase.starts_with("hover");
                ensure!(
                    has_nothing_to_show(view.views.first(), &view.preferences) == phase.contains("hides"),
                    "Wrong about having something to show during {phase}"
                );
                cx.notify();
                Ok(())
            })??;
            frame(handle, cx).await?;
            let (rect, current_work, dirty, position) =
                handle.update(cx, |view, window, _| {
                    let (rect, work) = view.geometry.review_bounds(window)?;
                    Ok::<_, anyhow::Error>((
                        rect,
                        work,
                        view.geometry_dirty,
                        (view.preferences.appearance.x, view.preferences.appearance.y),
                    ))
                })??;
            ensure!(
                current_work == work,
                "Automatic resize changed monitors during {phase}"
            );
            ensure!(
                rect.x >= work.x
                    && rect.y >= work.y
                    && rect.right() <= work.right()
                    && rect.bottom() <= work.bottom(),
                "Overlay exceeded its work area during {phase}: {rect:?}"
            );
            ensure!(
                !dirty && position == original_position,
                "Automatic growth overwrote the saved drag anchor"
            );
            if phase == "idle"
                || phase == "hover-idle"
                || phase == "idle-again"
                || phase.contains("hides")
            {
                ensure!(
                    rect == idle.0,
                    "Idle/hover bounds drifted in cycle {cycle}: {rect:?} vs {:?}",
                    idle.0
                );
            }
            if cycle == 0 {
                samples.push(serde_json::json!({"phase":phase,"rect":rect,"work":work}));
            }
        }
    }
    handle.update(cx, |view, _, cx| {
        std::sync::Arc::make_mut(&mut view.preferences)
            .advanced
            .invisible_when_no_stats = false;
        view.render_fixture(cx);
    })?;
    frame(handle, cx).await?;
    std::fs::write(
        output.with_extension("checks.json"),
        serde_json::to_vec_pretty(
            &serde_json::json!({"cycles":8,"transitions":56,"engine_started":false,"saved_position_unchanged":true,"samples":samples}),
        )?,
    )?;
    Ok(())
}
