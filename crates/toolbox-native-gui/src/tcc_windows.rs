//! TCC draws its windows by itself, in its own file. The app only says when they may be there.
use anyhow::Result;
use std::{path::Path, sync::{Arc, Mutex}};
use toolbox_native::{frontend::Controller, plugins::{self, Windows}, tcc::ID};

/// The TCC whose windows were started, if any.
#[derive(Clone, Default)]
pub struct TccWindows(Arc<Mutex<Option<&'static Windows>>>);

impl TccWindows {
    /// Get TCC's windows ready. They show up by themselves when a game is there.
    pub fn start(&self, controller: &Arc<Mutex<Controller>>) -> Result<&'static Windows> {
        let root = controller.lock().unwrap().root().to_owned();
        let windows = plugins::windows(&root, ID)?;
        // Normally `renew` did this already. The app's window can't wait for it.
        if let Some(old) = self.outdated(windows) { std::thread::spawn(move || (old.end)()); }
        let log = Arc::downgrade(controller);
        (windows.start)(&root, Arc::new(move |error| if let Some(log) = log.upgrade() { log.lock().unwrap().note("ERR", error); }))?;
        *self.0.lock().unwrap() = Some(windows);
        Ok(windows)
    }
    /// `settings` or `dashboard`, with or without a game.
    pub fn open(&self, window: &str, controller: &Arc<Mutex<Controller>>) -> Result<()> {
        let windows = self.start(controller)?;
        anyhow::ensure!((windows.open)(window), "It couldn't start its windows. The Log page says more");
        Ok(())
    }
    /// TCC was switched off or the toolbox stopped: nothing of it may stay on the screen.
    pub fn stop(&self) { if let Some(windows) = *self.0.lock().unwrap() { (windows.rest)(true); } }
    /// After an update TCC is another file. The one before saves its settings and ends first, so that the
    /// new one reads them. Waits a moment for that.
    pub fn renew(&self, root: &Path) {
        if self.0.lock().unwrap().is_none() { return; }
        if let Some(old) = plugins::windows(root, ID).ok().and_then(|new| self.outdated(new)) { (old.end)(); }
    }
    /// The app closes. Waits a moment for TCC to end.
    pub fn end(&self) {
        let windows = self.0.lock().unwrap().take();
        if let Some(windows) = windows { (windows.end)(); }
    }
    fn outdated(&self, new: &'static Windows) -> Option<&'static Windows> {
        self.0.lock().unwrap().take_if(|old| !std::ptr::eq(*old, new))
    }
}
