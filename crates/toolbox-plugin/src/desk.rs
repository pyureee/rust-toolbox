//! What a running mod shares with its page or window in the app: the mod lays out a view, the
//! app sends orders. Both are JSON, so that a mod can be newer than the app.
//!
//! The mod gets its side from [`Bank::open_desk`](crate::api::Bank::open_desk). This is the app's.
use crate::{api, transport::Wake};
use serde_json::Value;
use std::{
    any::Any,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, Weak,
    },
};

/// Rings when there is something new. Does nothing until someone listens.
#[derive(Default)]
pub struct Bell(Mutex<Option<Wake>>);
impl Bell {
    pub fn listen(&self, wake: Wake) {
        *self.0.lock().unwrap() = Some(wake);
    }
    pub fn ring(&self) {
        let wake = self.0.lock().unwrap().clone();
        if let Some(wake) = wake {
            wake();
        }
    }
}

/// One mod in one connection.
pub struct Desk {
    /// The mod.
    pub id: String,
    /// The game, as the mod names it.
    pub game: u64,
    /// Rings when there is a new view.
    pub bell: Bell,
    view: Mutex<Arc<Value>>,
    orders: Mutex<Vec<Value>>,
    on_order: Mutex<Option<Wake>>,
    /// Lets every connection look for orders.
    wake: Wake,
    page: Mutex<Option<Arc<dyn Any + Send + Sync>>>,
    open: AtomicBool,
}
impl Desk {
    pub fn new(id: &str, game: u64, wake: Wake) -> Arc<Self> {
        Arc::new(Self {
            id: id.to_owned(),
            game,
            bell: Bell::default(),
            view: Mutex::default(),
            orders: Mutex::default(),
            on_order: Mutex::default(),
            wake,
            page: Mutex::new(None),
            open: AtomicBool::new(true),
        })
    }
    /// The mod's side. The desk closes when the mod lets go of it.
    pub fn seat(self: &Arc<Self>) -> Arc<dyn api::Desk> {
        Arc::new(Seat(self.clone()))
    }
    pub fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }
    /// The same one until the mod shows another.
    pub fn view(&self) -> Arc<Value> {
        self.view.lock().unwrap().clone()
    }
    pub fn send(&self, order: Value) {
        self.orders.lock().unwrap().push(order);
        let own = self.on_order.lock().unwrap().clone();
        own.as_ref().unwrap_or(&self.wake)();
    }
    /// What the app made of this desk: the same one until the mod leaves.
    pub fn page<T: Send + Sync + 'static>(&self, make: impl FnOnce() -> Arc<T>) -> Arc<T> {
        let mut page = self.page.lock().unwrap();
        let known = page.clone().and_then(|page| page.downcast::<T>().ok());
        known.unwrap_or_else(|| {
            let new = make();
            // A page often holds its desk, so they have to let go of each other in the end.
            if self.is_open() {
                *page = Some(new.clone());
            }
            new
        })
    }
}
struct Seat(Arc<Desk>);
impl api::Desk for Seat {
    fn show(&self, view: Value) {
        *self.0.view.lock().unwrap() = Arc::new(view);
        self.0.bell.ring();
    }
    fn orders(&self) -> Vec<Value> {
        std::mem::take(&mut self.0.orders.lock().unwrap())
    }
    fn on_order(&self, wake: Wake) {
        *self.0.on_order.lock().unwrap() = Some(wake);
    }
}
impl Drop for Seat {
    fn drop(&mut self) {
        self.0.open.store(false, Ordering::Release);
        *self.0.on_order.lock().unwrap() = None;
        let page = self.0.page.lock().unwrap().take();
        drop(page);
        self.0.bell.ring();
    }
}

/// The desks of all mods.
#[derive(Default)]
pub struct Desks(Mutex<Vec<Weak<Desk>>>);
impl Desks {
    pub fn add(&self, desk: &Arc<Desk>) {
        let mut desks = self.0.lock().unwrap();
        desks.retain(|desk| desk.upgrade().is_some_and(|desk| desk.is_open()));
        desks.push(Arc::downgrade(desk));
    }
    /// The desks of one mod, one for each running game.
    pub fn of(&self, id: &str) -> Vec<Arc<Desk>> {
        let desks = self.0.lock().unwrap();
        desks.iter().filter_map(Weak::upgrade).filter(|desk| desk.id == id && desk.is_open()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn a_desk_carries_views_and_orders_until_the_mod_leaves() {
        let (desks, woken) = (Desks::default(), Arc::new(AtomicUsize::new(0)));
        let count = woken.clone();
        let desk = Desk::new("a", 7, Arc::new(move || drop(count.fetch_add(1, Ordering::Relaxed))));
        desks.add(&desk);
        let seat = desk.seat();
        let page = desks.of("a").remove(0);
        assert!(desks.of("b").is_empty() && page.view().is_null());
        seat.show(1.into());
        assert_eq!(*page.view(), 1);
        page.send(2.into());
        page.send(3.into());
        assert_eq!((seat.orders(), woken.load(Ordering::Relaxed)), (vec![2.into(), 3.into()], 2));
        assert!(seat.orders().is_empty());
        let name = page.page(|| Arc::new("page".to_owned()));
        assert!(Arc::ptr_eq(&name, &desk.page(|| Arc::new(String::new()))));
        drop(seat);
        // The app may still hold it.
        assert!(!page.is_open() && desks.of("a").is_empty());
        let late = desk.page(|| Arc::new("late".to_owned()));
        assert_eq!((Arc::strong_count(&name), Arc::strong_count(&late)), (1, 1));
    }
}
