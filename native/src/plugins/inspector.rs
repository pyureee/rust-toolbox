//! The app's end of Packet Logger: `crates/toolbox-plugin/src/inspector.rs`.
use crate::logger::View;
use anyhow::{Context as _, Result};
use serde_json::Value;
use std::{path::Path, sync::{Arc, Mutex}, time::Duration};
use toolbox_plugin::{api, host::connection, inspector::{symbol, Inspector, Sessions}};

/// The sessions of one run of the engine. Empty until a connection has the mod on.
#[derive(Default)]
pub struct Logger(Mutex<Option<Arc<dyn Sessions>>>);
impl Logger {
    pub(super) fn open(&self, root: &Path, id: &str) -> Result<()> {
        let inspector: &Inspector = unsafe { super::further(root, id, &symbol(id)) }?;
        *self.0.lock().unwrap() = Some((inspector.open)(newest));
        Ok(())
    }
    fn sessions(&self) -> Option<Arc<dyn Sessions>> {
        self.0.lock().unwrap().clone()
    }
    pub fn generation(&self) -> u64 {
        self.sessions().map_or(0, |sessions| sessions.generation())
    }
    pub fn snapshot(&self) -> Vec<View> {
        self.sessions().map(|sessions| sessions.snapshot()).unwrap_or_default()
    }
    pub fn request(&self, id: u64, action: &str, args: Value) -> Result<Value> {
        self.sessions()
            .context("Packet Logger session is unavailable")?
            .request(id, action, args, Duration::from_secs(2))
    }
    /// The mod's file stays loaded and may already serve the next run, so this only counts once.
    pub fn stop(&self) {
        let sessions = self.0.lock().unwrap().take();
        if let Some(sessions) = sessions {
            sessions.stop();
        }
    }
}
/// See [`toolbox_plugin::inspector::Newest`].
#[doc(hidden)]
pub fn newest(dispatch: &mut api::Dispatch, code: u16) -> Option<(&str, u32)> {
    let (name, version) = connection(dispatch).resolve_message_ref(code)?;
    Some((name.as_ref(), version))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn without_the_mod_the_window_gets_an_empty_list_and_a_clear_answer() {
        let logger = Logger::default();
        assert_eq!((logger.generation(), logger.snapshot()), (0, vec![]));
        let error = logger.request(1, "pause", Value::Null).unwrap_err();
        assert_eq!(error.to_string(), "Packet Logger session is unavailable");
        logger.stop();
    }
}
