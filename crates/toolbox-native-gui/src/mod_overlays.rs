//! Keeps the mods' windows over the game in step with the games that are running.
use crate::{edge_window::EdgeWindow, preset_switch::Presets};
use gpui::*;
use std::sync::Arc;
use toolbox_native::{edge_ui, frontend::ModScreens, preset_switch, screens::Bell};

struct Edge {
    screen: Arc<edge_ui::Screen>,
    window: WindowHandle<EdgeWindow>,
}
#[derive(Default)]
struct Open {
    edges: Vec<Edge>,
    presets: Vec<Entity<Presets>>,
}
impl Global for Open {}

/// Calls `heard` in the app every time the mod rings, until it returns false.
fn listen(bell: &Bell, cx: &mut App, heard: impl Fn(&mut App) -> bool + 'static) {
    let (ring, rang) = async_channel::bounded(1);
    bell.listen(Arc::new(move || {
        let _ = ring.try_send(());
    }));
    cx.spawn(async move |cx| {
        while rang.recv().await.is_ok() && cx.update(|cx| heard(cx)) {}
    })
    .detach();
}
/// Opens the windows that games want now, and closes the ones of games that are gone.
pub fn sync(wanted: ModScreens, cx: &mut App) {
    let mut open = std::mem::take(cx.default_global::<Open>());
    open.edges.retain(|edge| {
        let keep = edge.screen.now().open && wanted.edges.iter().any(|screen| Arc::ptr_eq(screen, &edge.screen));
        if !keep {
            let _ = edge.window.update(cx, |view, window, _| view.close(window));
        }
        // Gone if the player closed the window.
        keep && edge.window.update(cx, |_, _, _| ()).is_ok()
    });
    for screen in wanted.edges.iter().filter(|screen| screen.now().open) {
        if open.edges.iter().any(|edge| Arc::ptr_eq(&edge.screen, screen)) {
            continue;
        }
        match EdgeWindow::open(screen.clone(), true, cx) {
            Ok(window) => {
                listen(&screen.desk.bell, cx, move |cx| window.update(cx, |view, window, cx| view.refresh(window, cx)).is_ok());
                open.edges.push(Edge { screen: screen.clone(), window });
            }
            Err(error) => {
                eprintln!("Warrior Edge UI: {error:#}");
                screen.closed();
            }
        }
    }
    open.presets.retain(|presets| {
        let keep = wanted.presets.iter().any(|screen| Arc::ptr_eq(screen, &presets.read(cx).screen));
        if !keep {
            presets.update(cx, |presets, cx| presets.close(cx));
        }
        keep
    });
    for screen in &wanted.presets {
        if let Some(known) = open.presets.iter().find(|presets| Arc::ptr_eq(&presets.read(cx).screen, screen)) {
            known.clone().update(cx, |presets, cx| presets.refresh(cx));
            continue;
        }
        let presets = Presets::new(screen.clone(), true, cx);
        presets.update(cx, |presets, cx| presets.refresh(cx));
        let weak = presets.downgrade();
        listen(&screen.desk.bell, cx, move |cx| weak.update(cx, |presets, cx| presets.refresh(cx)).is_ok());
        open.presets.push(presets);
    }
    cx.set_global(open);
}
/// Nothing may stay on the screen once Toolbox stops.
pub fn close(cx: &mut App) {
    sync(ModScreens::default(), cx);
}
/// Opens Preset Switch's window for every running game. False if there is none.
pub fn open_presets(wanted: &ModScreens) -> bool {
    for screen in &wanted.presets {
        screen.send(preset_switch::Action::OpenManager);
    }
    !wanted.presets.is_empty()
}

/// Presets to look at, without a game.
#[cfg(any(all(feature = "ui-verify", feature = "shinra-preview"), all(test, feature = "ui-verify")))]
pub fn sample_presets() -> preset_switch::View {
    use preset_switch::{Current, Learned, Preset, Scope, Thing, View};
    let thing = |place: &str, name: &str, here| Thing { place: place.into(), name: name.into(), here };
    let tank = Preset {
        name: "tank".into(),
        icon: "shield".into(),
        on_bar: true,
        parts: [true; 7],
        matches: [Some(true); 7],
        active: true,
        hotkey: "Ctrl+Alt+1".into(),
        equip: Some(vec![thing("weapon", "Dark Glaive", true), thing("chest", "Guile Hauberk", false)]),
        costume: vec![thing("costume", "Black Suit", true)],
        servants: vec![thing("pet", "Terron", true)],
        card_preset: Some(0),
        talents: Some(1),
        crests: Some(14),
        polish: Some(22),
        ..Default::default()
    };
    let dps = Preset {
        name: "dps".into(),
        icon: "sword".into(),
        active: false,
        hotkey: String::new(),
        parts: [true, true, true, true, true, false, true],
        matches: [Some(false), Some(true), None, Some(true), Some(false), Some(true), Some(true)],
        missing: vec!["talent page 3".into()],
        ..tank.clone()
    };
    let shared = Preset {
        name: "heal".into(),
        icon: "heal".into(),
        scope: Scope::Shared,
        unsaved: true,
        characters: vec!["Mystic".into()],
        on_bar: true,
        parts: [true; 7],
        ..Default::default()
    };
    View {
        character: Some("Sample".into()),
        current: Current { equip: Some(16), card_preset: Some(0), talents: Some(1), crests: Some(14), polish: Some(22) },
        presets: vec![tank, dps, shared],
        learned: Learned { pages: 2, page_template: true, polish: 9, polish_template: false },
        ..Default::default()
    }
}
/// Opens one of the windows for a picture: `edge:10`, `bar`, `manager:look`, `manager:edit:tank`.
#[cfg(all(feature = "ui-verify", feature = "shinra-preview"))]
pub fn preview(root: &std::path::Path, page: &str, cx: &mut App) -> anyhow::Result<AnyWindowHandle> {
    let settings = |id: &str| toolbox_native::settings::Settings::load(&root.join("modules").join(id).join("config.json"), id);
    if let Some(edge) = page.strip_prefix("edge:") {
        let screen = edge_ui::Screen::sample(settings(edge_ui::ID)?, root, edge.parse()?);
        return Ok(EdgeWindow::open(screen, false, cx)?.into());
    }
    let screen = preset_switch::Screen::sample(settings(preset_switch::ID)?, sample_presets());
    let presets = Presets::new(screen, false, cx);
    presets.update(cx, |presets, cx| presets.refresh(cx));
    let (bar, manager) = presets.read(cx).windows();
    let window = match page.strip_prefix("manager:") {
        Some(page) => {
            let scroll = std::env::var("OVERLAY_SCROLL").ok().and_then(|scroll| scroll.parse().ok()).unwrap_or(0.);
            presets.update(cx, |presets, cx| presets.preview(page, scroll, cx));
            manager
        }
        None => bar,
    };
    // Keep it for as long as the picture takes.
    cx.default_global::<Open>().presets.push(presets);
    window.ok_or_else(|| anyhow::anyhow!("The window didn't open"))
}
