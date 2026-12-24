//! How a hook says what it wants to see and what happens to a packet. Downloaded mods use these
//! too (`crates/toolbox-plugin`): a change here means they all have to be built again.
use crate::codec::{FieldValue, Name};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HookFilter {
    pub fake: Option<bool>,
    pub incoming: Option<bool>,
    pub modified: Option<bool>,
    pub silenced: Option<bool>,
}

impl Default for HookFilter {
    fn default() -> Self {
        Self {
            fake: Some(false),
            incoming: None,
            modified: None,
            silenced: Some(false),
        }
    }
}

impl HookFilter {
    pub fn matches(&self, fake: bool, incoming: bool, modified: bool, silenced: bool) -> bool {
        if let Some(f) = self.fake {
            if f != fake {
                return false;
            }
        }
        if let Some(i) = self.incoming {
            if i != incoming {
                return false;
            }
        }
        if let Some(m) = self.modified {
            if m != modified {
                return false;
            }
        }
        if let Some(s) = self.silenced {
            if s != silenced {
                return false;
            }
        }
        true
    }
}

#[derive(Debug, Clone, Copy)]
pub struct HookOptions {
    pub order: f64,
    pub filter: HookFilter,
    pub once: bool,
}

impl Default for HookOptions {
    fn default() -> Self {
        Self {
            order: 0.0,
            filter: HookFilter::default(),
            once: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventMetadata {
    pub fake: bool,
    pub incoming: bool,
    pub modified: bool,
    pub silenced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawHookOutcome {
    Pass,
    Replaced(Vec<u8>),
    Silenced,
    Allowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParsedHookOutcome {
    Pass,
    Modified,
    Silenced,
}

#[derive(Debug, Clone)]
pub enum CowHookOutcome {
    Pass,
    Silenced,
    Modified(BTreeMap<Name, FieldValue>),
}
