//! Draws windows into picture files without showing anything.
use crate::{assets, hub, windows};
use gpui::*;
use std::{path::PathBuf, time::Duration};
use toolbox_tcc::{testing, Shared, WindowId};

/// Draw each window with a scene of it into `<folder>/<window>-<scene>.png`.
pub fn take(folder: PathBuf, wanted: Vec<(WindowId, String)>, scale: Option<f64>) {
    gpui_platform::application().with_assets(assets::TccAssets).run(move |cx| {
        cx.text_system().add_fonts(assets::fonts()).unwrap();
        hub::install(hub::Link::new(Shared::new(testing::tcc()), |_| {}), true, cx);
        cx.spawn(async move |cx| {
            for (id, scene) in wanted {
                let window = cx.update(|cx| {
                    let mut t = testing::tcc();
                    t.visibility.force_visible = true;
                    windows::scene(id, &mut t, &scene);
                    if let Some((window, scale)) = t.window_mut(id).zip(scale) { window.scale = scale; }
                    *hub::lock(&hub::shared(cx)) = t;
                    windows::open(id, cx).unwrap().unwrap()
                });
                // The windows stay open until the end: closing the last one would end the app.
                // Pictures load in the background and the window takes its size in a second draw.
                for _ in 0..4 {
                    cx.background_executor().timer(Duration::from_millis(120)).await;
                    let _ = cx.update_window(window.handle, |_, window, cx| { window.refresh(); let _ = window.draw(cx); });
                }
                let file = folder.join(format!("{id:?}-{scene}.png").replace(['(', ')'], ""));
                let saved = cx.update_window(window.handle, |_, window, cx| { let _ = window.draw(cx); window.render_to_image()?.save(&file)?; anyhow::Ok(()) });
                match saved { Ok(Ok(())) => println!("{}", file.display()), other => println!("{id:?} {scene}: {other:?}") }
            }
            cx.update(|cx| cx.quit());
        }).detach();
    });
}
