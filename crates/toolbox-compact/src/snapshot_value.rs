//! Immutable snapshots without copying the JSON tree on every read. Writers
//! detach only if an evaluator still holds a previous snapshot.
use serde::{Serialize, Serializer};
use serde_json::Value;
use std::{
    ops::{Deref, DerefMut},
    sync::Arc,
};
pub struct SnapshotValue(Arc<Value>);
impl From<Value> for SnapshotValue {
    fn from(value: Value) -> Self {
        Self(Arc::new(value))
    }
}
impl Deref for SnapshotValue {
    type Target = Value;
    fn deref(&self) -> &Value {
        &self.0
    }
}
impl DerefMut for SnapshotValue {
    fn deref_mut(&mut self) -> &mut Value {
        Arc::make_mut(&mut self.0)
    }
}
impl Serialize for SnapshotValue {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(s)
    }
}
impl SnapshotValue {
    pub fn shared(&self) -> Arc<Value> {
        self.0.clone()
    }
    pub fn owned(&self) -> Value {
        self.0.as_ref().clone()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn shared_reads_reuse_the_tree_and_reentrant_writes_preserve_old_frames() {
        let mut value =
            SnapshotValue::from(json!({"aspd":2.611111111111111,"inven":{"items":[1,2,3]}}));
        let before = value.shared();
        let same = value.shared();
        assert!(Arc::ptr_eq(&before, &same));
        value["aspd"] = json!(2.2);
        assert_eq!(before["aspd"], json!(2.611111111111111));
        let after = value.shared();
        assert!(!Arc::ptr_eq(&before, &after));
        assert_eq!(after["aspd"], json!(2.2));
        assert_eq!(value.owned()["inven"], before["inven"]);
    }
}
