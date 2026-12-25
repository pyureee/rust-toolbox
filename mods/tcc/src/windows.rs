//! TCC's windows, on a thread of their own with TCC's own GPUI. They come up by themselves when a
//! game is there, and the app says when they have to go.
use crate::{data, files, folder, host};
use anyhow::{anyhow, Result};
use futures::{channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender}, StreamExt};
use gpui::App;
use std::{path::{Path, PathBuf}, sync::{mpsc, Arc, Mutex}, time::Duration};
use toolbox_plugin::windows::{Own, Package, Say};
use toolbox_tcc::WindowId;
use toolbox_tcc_gui::{assets, hub::{self, Link}, input};

enum Order { Open(WindowId), Rest(bool), End }
struct Running { orders: UnboundedSender<Order>, /** Closed when the thread is done. */ ended: mpsc::Receiver<()> }
static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

pub struct Tcc;
impl Own for Tcc {
    fn start(root: &Path, say: Say) -> Result<()> {
        let mut running = RUNNING.lock().unwrap();
        if running.as_ref().is_some_and(|running| matches!(running.ended.try_recv(), Err(mpsc::TryRecvError::Empty))) { return Ok(()); }
        // Before a connection can start it without.
        host().go_online();
        let ((orders, waiting), (end, ended), folder) = (unbounded(), mpsc::channel::<()>(), folder(root));
        std::thread::Builder::new().name("tcc-windows".into()).spawn(move || {
            let _end = end;
            let result = toolbox_plugin::caught(|| run(folder, waiting)).unwrap_or_else(|panic| Err(anyhow!("panicked: {panic}")));
            if let Err(error) = result { say(format!("[TCC] Its windows could not start: {error:#}")); }
        })?;
        *running = Some(Running { orders, ended });
        Ok(())
    }
    fn open(window: &str) -> bool {
        let window = match window { "settings" => WindowId::Settings, "dashboard" => WindowId::Dashboard, _ => return false };
        order(Order::Open(window))
    }
    fn rest(resting: bool) { order(Order::Rest(resting)); }
    fn end() {
        order(Order::End);
        let running = RUNNING.lock().unwrap().take();
        if let Some(running) = running { let _ = running.ended.recv_timeout(Duration::from_secs(2)); }
        crate::host::end();
    }
    fn packages(root: &Path) -> Result<Vec<Package>> { Ok(files::wanted(root)) }
}
fn order(order: Order) -> bool {
    RUNNING.lock().unwrap().as_ref().is_some_and(|running| running.orders.unbounded_send(order).is_ok())
}

/// Returns once the windows have ended.
fn run(folder: PathBuf, waiting: UnboundedReceiver<Order>) -> Result<()> {
    #[cfg(windows)]
    let app = crate::apart::application()?;
    #[cfg(not(windows))]
    let app = gpui_platform::application();
    // Start headless so no second D3D11 device is created until the first TCC window opens.
    app.with_windowing(gpui::WindowingRequest::Headless)
        .with_assets(assets::TccAssets)
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run(move |cx| start(&folder, waiting, cx));
    Ok(())
}
fn start(folder: &Path, mut waiting: UnboundedReceiver<Order>, cx: &mut App) {
    // Ahead of the windows' own work: what is already waiting may say that none may come up.
    cx.spawn(async move |cx| while let Some(order) = waiting.next().await {
        cx.update(|cx| match order {
            Order::Open(window) => hub::show(window, cx),
            Order::Rest(resting) => hub::rest(cx, resting),
            Order::End => { input::stop(cx); hub::close_all(cx); cx.quit(); }
        });
    }).detach();
    let host = host();
    assets::set_icon_folder(Some(data::icons(folder)));
    let tcc = host.start(folder);
    let actions = host.clone();
    let link = Link::new(tcc, move |action| actions.carry_out(action));
    let (windows, game) = (link.clone(), Arc::downgrade(&host));
    host.on_change(Arc::new(move || windows.set_game(game.upgrade().map_or(0, |host| host.game()))));
    link.set_game(host.game());
    hub::start(link.clone(), cx);
    input::start(link, cx);
}
