//! Helpers for tests: packets built from their real layouts, and a check on field names.
use crate::{packet::{Fields, Packet}, settings::Settings, Tcc};
use std::{cell::RefCell, collections::BTreeSet, path::PathBuf, sync::Arc};
use toolbox_core::codec::FieldValue;

thread_local! { static MISSING: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) }; }
#[cfg(debug_assertions)]
pub(crate) fn note_missing(packet: &str, field: &str) {
    MISSING.with(|missing| missing.borrow_mut().insert(format!("{packet}.{field}")));
}
/// Fields that were read since the last call but that their packet does not have.
pub fn missing() -> BTreeSet<String> { MISSING.with(|missing| std::mem::take(&mut *missing.borrow_mut())) }

/// What a test saves goes into a folder of its own, which is gone when the test ends.
struct Folder(PathBuf);
impl Drop for Folder { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
thread_local! {
    static FOLDER: Folder = {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Folder(std::env::temp_dir().join(format!("toolbox-tcc-test-{}-{number}", std::process::id())))
    };
}
/// A `Tcc` with default settings and no names loaded.
pub fn tcc() -> Tcc { Tcc::with(Settings::default(), Arc::new(crate::db::Db::default()), FOLDER.with(|folder| folder.0.clone()), 1_700_000_000_000) }
/// A packet with these fields.
pub fn packet(name: &'static str, time: i64, fields: impl IntoIterator<Item = (&'static str, FieldValue)>) -> Packet {
    Packet { name, time, fields: fields.into_iter().map(|(name, value)| (name.into(), value)).collect::<Fields>() }
}
/// One row of a list.
pub fn row(fields: impl IntoIterator<Item = (&'static str, FieldValue)>) -> FieldValue {
    FieldValue::Object(fields.into_iter().map(|(name, value)| (name.into(), value)).collect())
}

/// A packet filled in from its layout: every list has one row, every number is `number`, every text is "1".
pub fn from_layout(name: &'static str, layout: &str, number: u8) -> anyhow::Result<Packet> {
    use toolbox_core::codec::{compile_def_str, CompiledDefinition, CompiledFieldType as T, SkillId, Vec3};
    fn object(fields: &[(toolbox_core::codec::Name, T)], n: u8) -> Fields { fields.iter().filter_map(|(name, kind)| Some((name.clone(), value(kind, n)?))).collect() }
    fn value(kind: &T, n: u8) -> Option<FieldValue> {
        Some(match kind {
            T::RefArray | T::RefBytes | T::RefString => return None,
            T::Bool => FieldValue::Bool(n != 0), T::Byte => FieldValue::Byte(n), T::Int16 => FieldValue::Int16(n.into()), T::UInt16 => FieldValue::UInt16(n.into()),
            T::Int32 => FieldValue::Int32(n.into()), T::UInt32 => FieldValue::UInt32(n.into()), T::Int64 => FieldValue::Int64(n.into()), T::UInt64 => FieldValue::UInt64(n.into()),
            T::Float => FieldValue::Float(n.into()), T::Double => FieldValue::Double(n.into()), T::Angle => FieldValue::Angle(0.),
            T::Vec3 => FieldValue::Vec3(Vec3::new(0., 0., 0.)), T::Vec3fa => FieldValue::Vec3fa(Vec3::new(0., 0., 0.)),
            T::SkillId32 => FieldValue::SkillId32(SkillId::from_u32(n.into())), T::SkillId => FieldValue::SkillId(SkillId::from_u64(n.into())),
            T::Customize => FieldValue::Customize(toolbox_core::codec::Customize::from_u64(n.into())),
            T::String => FieldValue::String("1".into()), T::Bytes => FieldValue::Bytes(vec![n; 64]), T::Object(fields) => FieldValue::Object(object(fields, n)),
            T::Array { subtype: Some(kind), .. } => FieldValue::Array(vec![value(kind, n)?]),
            T::Array { fields, .. } => FieldValue::Array(vec![FieldValue::Object(object(fields, n))]),
        })
    }
    let CompiledDefinition::Standard { fields, .. } = compile_def_str(layout, false)? else { anyhow::bail!("{name} is not a plain layout") };
    Ok(Packet { name, time: 1_700_000_000_000, fields: object(&fields, number) })
}
