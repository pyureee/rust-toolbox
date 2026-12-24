//! The mod's end of the desk: which windows are open and what they show, and what they ask for.
use super::hotkeys::Hotkeys;
use crate::screen::{shown, Action, Order, View, Windows};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use toolbox_plugin::{api::Desk, settings::Bank};

pub(super) struct Stage {
    /// Until the mod stops.
    desk: Mutex<Option<Arc<dyn Desk>>>,
    view: Mutex<Arc<View>>,
    windows: Mutex<Windows>,
    inbox: Mutex<Vec<Action>>,
    /// Whether a character is in the world, and which one.
    pub(super) player: Mutex<(bool, Option<String>)>,
    pub(super) hotkeys: Mutex<Option<Hotkeys>>,
    /// The manager is on the screen, not just open.
    manager_seen: AtomicBool,
    bank: Arc<Bank>,
}
impl Stage {
    pub(super) fn new(desk: Arc<dyn Desk>, bank: Arc<Bank>) -> Arc<Self> {
        Arc::new(Self {
            desk: Mutex::new(Some(desk)),
            view: Mutex::default(),
            windows: Mutex::default(),
            inbox: Mutex::default(),
            player: Mutex::default(),
            hotkeys: Mutex::default(),
            manager_seen: AtomicBool::new(false),
            bank,
        })
    }
    pub(super) fn belongs_to(&self, bank: &Arc<Bank>) -> bool {
        Arc::as_ptr(&self.bank).cast::<()>() == Arc::as_ptr(bank).cast::<()>()
    }
    pub(super) fn view(&self) -> Arc<View> {
        self.view.lock().unwrap().clone()
    }
    pub(super) fn windows(&self) -> Windows {
        self.windows.lock().unwrap().clone()
    }
    /// The bar is only for the world, not for the character selection.
    pub(super) fn in_game(&self) -> bool {
        self.player.lock().unwrap().0
    }
    /// For what doesn't come from a window.
    pub(super) fn send(&self, action: Action) {
        self.inbox.lock().unwrap().push(action);
        self.bank.wake_all();
    }
    /// Gets what the windows asked for since the last time.
    pub(super) fn take_actions(&self) -> Vec<Action> {
        std::mem::take(&mut *self.collect())
    }
    fn collect(&self) -> std::sync::MutexGuard<'_, Vec<Action>> {
        let mut inbox = self.inbox.lock().unwrap();
        let orders = self.desk.lock().unwrap().as_ref().map(|desk| desk.orders());
        for order in orders.into_iter().flatten() {
            match serde_json::from_value(order) {
                Ok(Order::Do(action)) => inbox.push(action),
                Ok(Order::ManagerSeen(seen)) => self.manager_seen.store(seen, Ordering::Release),
                Err(_) => {}
            }
        }
        inbox
    }
    pub(super) fn is_manager_seen(&self) -> bool {
        drop(self.collect());
        self.manager_seen.load(Ordering::Acquire) && self.windows.lock().unwrap().manager
    }
    /// Lays everything on the desk, and rings for the windows.
    pub(super) fn publish(&self) {
        // Another connection may close these windows, so one after the other.
        if let Some(desk) = &*self.desk.lock().unwrap() {
            desk.show(shown(&self.view(), &self.windows(), self.in_game()));
        }
    }
    pub(super) fn change_windows(&self, change: impl FnOnce(&mut Windows)) {
        change(&mut self.windows.lock().unwrap());
        self.publish();
        self.bank.wake_windows();
    }
    pub(super) fn show(&self, mut view: View) {
        {
            let mut shown = self.view.lock().unwrap();
            view.number = shown.number + 1;
            *shown = Arc::new(view);
        }
        self.publish();
    }
    /// Closes the windows and gives the keys back.
    pub(super) fn close(&self) {
        *self.hotkeys.lock().unwrap() = None;
        self.change_windows(|windows| (windows.bar, windows.manager) = (false, false));
    }
    /// The mod stops.
    pub(super) fn leave(&self) {
        self.close();
        *self.desk.lock().unwrap() = None;
        self.bank.wake_windows();
    }
}
