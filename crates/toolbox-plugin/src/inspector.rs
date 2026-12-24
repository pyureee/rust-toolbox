//! For Packet Logger, whose window is in the app: a second way into its DLL, next to
//! [`export!`](crate::export). The window shows many packets and asks for them often, so they go
//! from one to the other as they are and not as JSON.
//!
//! This is not part of the kit's name. Raise [`VERSION`] after a change here: the app then asks for
//! an entry that older files don't have, and tells people to update the mod.
use crate::{caught, Dispatch};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{sync::Arc, time::Duration};

pub const VERSION: u32 = 1;

/// The name and the newest version of a message, without reading its definition. The mod asks for
/// every packet, and the kit only has a slower way.
pub type Newest = fn(&mut Dispatch, u16) -> Option<(&str, u32)>;

pub struct Inspector {
    /// The same sessions every time. Has to be called before the mod starts in a connection.
    pub open: fn(Newest) -> Arc<dyn Sessions>,
}
/// The connections in which the mod is on.
pub trait Sessions: Send + Sync {
    /// Another number after every change.
    fn generation(&self) -> u64;
    fn snapshot(&self) -> Vec<View>;
    /// Lets the connection do something, and waits for its answer.
    fn request(&self, id: u64, action: &str, args: Value, timeout: Duration) -> Result<Value>;
    /// Closes all of them.
    fn stop(&self);
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct View {
    pub id: u64,
    pub client: u64,
    pub label: String,
    pub state: Snapshot,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub packets: Vec<String>,
    pub rows: Vec<Row>,
    pub filters: Filters,
    pub paused: bool,
    pub log_server: bool,
    pub log_client: bool,
    pub max_log_size: usize,
    pub revision: u64,
    pub active: bool,
    pub open_requested: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    pub id: u64,
    pub name: String,
    pub fake: bool,
    pub timestamp: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Filters {
    pub allowlist: Vec<String>,
    pub blocklist: Vec<String>,
}

/// Keeps panics inside the DLL.
struct Contained(Arc<dyn Sessions>);
impl Sessions for Contained {
    fn generation(&self) -> u64 {
        caught(|| self.0.generation()).unwrap_or_default()
    }
    fn snapshot(&self) -> Vec<View> {
        caught(|| self.0.snapshot()).unwrap_or_default()
    }
    fn request(&self, id: u64, action: &str, args: Value, timeout: Duration) -> Result<Value> {
        caught(|| self.0.request(id, action, args, timeout)).unwrap_or_else(|panic| Err(anyhow!("panicked: {panic}")))
    }
    fn stop(&self) {
        let _ = caught(|| self.0.stop());
    }
}
#[doc(hidden)]
pub fn contained(sessions: Arc<dyn Sessions>) -> Arc<dyn Sessions> {
    Arc::new(Contained(sessions))
}
/// Makes this second way in. The name is `toolbox_inspector1_` and the ID, with `_` for every other
/// sign; see [`symbol`].
#[macro_export]
macro_rules! export_inspector {
    ($name:ident, $open:path) => {
        #[cfg_attr(not(test), no_mangle)]
        #[allow(non_upper_case_globals)]
        pub static $name: $crate::inspector::Inspector =
            $crate::inspector::Inspector { open: |newest| $crate::inspector::contained($open(newest)) };
        /// The same one, for running it without its DLL.
        pub use $name as INSPECTOR;
    };
}
pub fn symbol(id: &str) -> String {
    crate::symbol(id).replacen("toolbox_plugin_", &format!("toolbox_inspector{VERSION}_"), 1)
}
