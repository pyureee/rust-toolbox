//! What a mod in a running game shares with its window over the game.
use crate::transport::Wake;
use std::sync::{Arc, Mutex, Weak};

/// The open connections' ends of one mod's windows. One disappears with its connection.
pub struct Screens<T>(Mutex<Vec<Weak<T>>>);
impl<T> Default for Screens<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}
impl<T> Screens<T> {
    pub(crate) fn add(&self, screen: &Arc<T>) {
        let mut screens = self.0.lock().unwrap();
        screens.retain(|screen| screen.strong_count() > 0);
        screens.push(Arc::downgrade(screen));
    }
    pub fn all(&self) -> Vec<Arc<T>> {
        self.0.lock().unwrap().iter().filter_map(Weak::upgrade).collect()
    }
}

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
