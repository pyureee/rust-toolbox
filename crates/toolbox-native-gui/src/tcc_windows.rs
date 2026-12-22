//! TCC's windows inside the app: started when TCC is on or someone opens its settings or dashboard.
use gpui::App;
use std::{path::Path, sync::Arc};
use toolbox_native::tcc::{folder, Host};
use toolbox_tcc::WindowId;
use toolbox_tcc_gui::{hub::{self, Link}, input};

struct Started;
impl gpui::Global for Started {}

/// Start TCC's windows, once. They show up by themselves when a game is there.
pub fn start(host: &Arc<Host>, root: &Path, cx: &mut App) {
    if cx.has_global::<Started>() { return; }
    cx.set_global(Started);
    toolbox_tcc_gui::assets::set_icon_folder(Some(toolbox_native::tcc::data::icons(&folder(root))));
    host.go_online();
    let tcc = host.start(&folder(root));
    let actions = host.clone();
    let link = Link::new(tcc, move |action| actions.carry_out(action));
    let (windows, game) = (link.clone(), Arc::downgrade(host));
    host.on_change(Arc::new(move || windows.set_game(game.upgrade().map_or(0, |host| host.game()))));
    link.set_game(host.game());
    hub::start(link.clone(), cx);
    input::start(link, cx);
}
pub fn open(window: WindowId, host: &Arc<Host>, root: &Path, cx: &mut App) {
    start(host, root, cx);
    hub::show(window, cx);
    cx.activate(true);
}
/// TCC was switched off or the toolbox stopped: nothing of it may stay on the screen.
pub fn stop(cx: &mut App) { if cx.has_global::<Started>() { hub::rest(cx, true); } }
/// The toolbox runs again: TCC's windows may come back.
pub fn resume(cx: &mut App) { if cx.has_global::<Started>() { hub::rest(cx, false); } }
