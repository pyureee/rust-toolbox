//! Owned packet/timer adapter shared by the compiled prediction plugins.
//! Preserve untouched typed fields (including NaNs and 64-bit IDs) when a
//! JSON-oriented source callback modifies only part of a packet.
use super::{kernel::Kernel, skills::evaluate::Evaluate};
use crate::runtime::{Owner, Runtime};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::sync::{Arc, Weak};
use toolbox_core::{
    CompiledFieldType, CowHookOutcome, Dispatch, FieldValue, FlatLayout, HookFilter, HookOptions,
    PacketView, SkillId,
};

#[derive(Clone)]
pub struct Host {
    pub kernel: Arc<Kernel>,
    pub runtime: Runtime,
    pub owner: Owner,
    timers: Arc<super::timers::Queue>,
}
#[derive(Clone)]
pub struct WeakHost {
    kernel: Weak<Kernel>,
    runtime: Runtime,
    owner: Owner,
    timers: Arc<super::timers::Queue>,
}
impl WeakHost {
    pub fn upgrade(&self) -> Result<Host> {
        Ok(Host {
            kernel: self
                .kernel
                .upgrade()
                .ok_or_else(|| anyhow::anyhow!("Prediction session is closed"))?,
            runtime: self.runtime.clone(),
            owner: self.owner.clone(),
            timers: self.timers.clone(),
        })
    }
}
pub fn options(order: f64, fake: Option<bool>, silenced: Option<bool>) -> HookOptions {
    HookOptions {
        order,
        filter: HookFilter {
            fake,
            silenced,
            ..Default::default()
        },
        once: false,
    }
}
pub fn id(value: &Value) -> u32 {
    let value = value.get("id").unwrap_or(value);
    value
        .as_u64()
        .map(|id| id as u32)
        .or_else(|| value.as_f64().map(|id| id as u32))
        .unwrap_or(0)
}
pub(super) fn numeric_u32(value: &Value) -> Option<u32> {
    let value = value.get("id").unwrap_or(value);
    if let Some(id) = value.as_u64() {
        return u32::try_from(id).ok();
    }
    if let Some(id) = value.as_f64() {
        return (id.is_finite() && id.fract() == 0.0 && id >= 0.0 && id <= u32::MAX as f64)
            .then_some(id as u32);
    }
    let text = value.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    let id = crate::js_number::number_string(text);
    (id.is_finite() && id.fract() == 0.0 && id >= 0.0 && id <= u32::MAX as f64)
        .then_some(id as u32)
}
pub fn number(value: &Value) -> f64 {
    if value.is_null() {
        f64::NAN
    } else {
        crate::js_number::number(value)
    }
}
pub fn apply_distance(location: &Value, heading: f64, distance: f64) -> Value {
    let mut location = location.clone();
    location["x"] = json!(number(&location["x"]) + heading.cos() * distance);
    location["y"] = json!(number(&location["y"]) + heading.sin() * distance);
    location
}
pub fn distance(left: &Value, right: &Value) -> f64 {
    (number(&left["x"]) - number(&right["x"])).hypot(number(&left["y"]) - number(&right["y"]))
}
pub fn flat_u64(ty: &CompiledFieldType, value: u64) -> Option<FieldValue> {
    Some(match ty {
        CompiledFieldType::UInt64 => FieldValue::UInt64(value),
        CompiledFieldType::Int64 => FieldValue::Int64(value as i64),
        CompiledFieldType::UInt32 => FieldValue::UInt32(value as u32),
        CompiledFieldType::Int32 => FieldValue::Int32(value as i32),
        CompiledFieldType::UInt16 => FieldValue::UInt16(value as u16),
        CompiledFieldType::Int16 => FieldValue::Int16(value as i16),
        CompiledFieldType::Byte => FieldValue::Byte(value as u8),
        CompiledFieldType::Bool => FieldValue::Bool(value != 0),
        _ => return None,
    })
}
pub fn flat_i64(ty: &CompiledFieldType, value: i64) -> Option<FieldValue> {
    Some(match ty {
        CompiledFieldType::Int64 => FieldValue::Int64(value),
        CompiledFieldType::UInt64 => FieldValue::UInt64(value as u64),
        CompiledFieldType::Int32 => FieldValue::Int32(value as i32),
        CompiledFieldType::UInt32 => FieldValue::UInt32(value as u32),
        CompiledFieldType::Int16 => FieldValue::Int16(value as i16),
        CompiledFieldType::UInt16 => FieldValue::UInt16(value as u16),
        CompiledFieldType::Byte => FieldValue::Byte(value as u8),
        _ => return None,
    })
}
pub fn flat_skill(ty: &CompiledFieldType, skill: SkillId) -> Option<FieldValue> {
    Some(match ty {
        CompiledFieldType::SkillId => FieldValue::SkillId(skill),
        CompiledFieldType::SkillId32 => FieldValue::SkillId32(skill),
        CompiledFieldType::UInt32 => FieldValue::UInt32(skill.id),
        CompiledFieldType::Int32 => FieldValue::Int32(skill.id as i32),
        _ => return None,
    })
}
pub fn delay(value: f64) -> u64 {
    if !value.is_finite() || value < 1. || value > 2147483647. {
        1
    } else {
        value.trunc() as u64
    }
}
impl Host {
    pub fn new(kernel: Arc<Kernel>, runtime: Runtime, owner: Owner) -> Self {
        let timers = super::timers::Queue::new(runtime.clone(), owner.clone(), kernel.wall.clone());
        Self {
            kernel,
            runtime,
            owner,
            timers,
        }
    }
    pub fn close_timers(&self) {
        self.timers.close();
    }
    pub fn downgrade(&self) -> WeakHost {
        WeakHost {
            kernel: Arc::downgrade(&self.kernel),
            runtime: self.runtime.clone(),
            owner: self.owner.clone(),
            timers: self.timers.clone(),
        }
    }
    pub fn evaluate<T>(&self, callback: impl FnOnce(Evaluate<'_>) -> Result<T>) -> Result<T> {
        let frame = self.kernel.frame()?;
        callback(Evaluate {
            tables: &self.kernel.tables,
            effects: &self.kernel.effects,
            frame: &frame,
            now: self.now(),
        })
    }
    pub fn now(&self) -> u64 {
        (self.kernel.wall)()
    }
    pub fn enabled(&self, skill: Option<u32>) -> Result<bool> {
        self.kernel.enabled(skill)
    }
    pub fn animation_length(&self, skill: u32, stage: usize, real: f64) -> Result<f64> {
        if let Some(length) = Evaluate::animation_length_non_dash(
            &self.kernel.tables,
            self.kernel.library.job(),
            skill,
            stage,
            real,
        )? {
            return Ok(length);
        }
        self.evaluate(|e| e.animation_length(skill, stage, real))
    }
    pub fn action_stage_delay(&self, skill: u32) -> u64 {
        if self.kernel.library.job() == 2 && [170100, 170200, 170300].contains(&skill) {
            30
        } else {
            0
        }
    }
    pub fn me(&self, event: &Value, key: &str) -> bool {
        event[key]
            .as_u64()
            .is_some_and(|id| self.kernel.library.is_me(id))
    }
    pub fn send(&self, dispatch: &mut Dispatch, name: &str, event: Value) -> Result<bool> {
        self.send_ref(dispatch, name, &event)
    }
    pub fn send_ref(&self, dispatch: &mut Dispatch, name: &str, event: &Value) -> Result<bool> {
        let version = self.kernel.library.packet.get(name, None)?;
        crate::packet::send_ref(dispatch, name, version, event)
    }
    pub fn send_flat<F>(
        &self,
        dispatch: &mut Dispatch,
        name: &str,
        outgoing: bool,
        mut field_fn: F,
    ) -> Result<Option<bool>>
    where
        F: FnMut(&str, &CompiledFieldType) -> Option<FieldValue>,
    {
        let version = self.kernel.library.packet.get(name, None)?;
        let Some(opcode) = dispatch.opcode_for_name(name) else {
            return Ok(None);
        };
        let (_, def) = dispatch.get_compiled_definition(name, Some(version))?;
        if let Some(raw) = def.write_flat_with(opcode, |k, ty| Ok(field_fn(k, ty)), |_| None)? {
            return Ok(Some(dispatch.write_raw_packet(outgoing, raw)?));
        }
        Ok(None)
    }
    pub fn instant(
        &self,
        dispatch: &mut Dispatch,
        location: Option<Value>,
        heading: Option<f64>,
    ) -> Result<()> {
        let (pos_loc, pos_w) = self.kernel.core.position_loc_w();
        let loc = location.unwrap_or_else(|| json!({"x": pos_loc.x, "y": pos_loc.y, "z": pos_loc.z}));
        self.send(
            dispatch,
            "S_INSTANT_MOVE",
            json!({"gameId": self.kernel.library.game_id(), "loc": loc, "w": heading.unwrap_or(pos_w)}),
        )?;
        Ok(())
    }
    pub fn end(
        &self,
        dispatch: &mut Dispatch,
        skill: u32,
        kind: i32,
        location: Option<toolbox_core::Vec3>,
        use_location: bool,
    ) -> Result<()> {
        let (action, _, (current, heading)) = self.kernel.core.eval_snap();
        let raw_gid = self.kernel.library.game_id();
        let game_id = if raw_gid == u64::MAX { 0 } else { raw_gid };
        let template_id = self.kernel.library.template_id() as i32;
        let stage_skill_raw = action.last_stage_skill_raw;
        let stage_id = action.last_stage_id;
        drop(action);
        super::skills::emit::send_end_direct(
            dispatch,
            &self.kernel.library.packet,
            game_id,
            template_id,
            current,
            heading,
            stage_skill_raw,
            stage_id,
            skill,
            kind,
            location,
            use_location,
        )
    }
    pub fn retry_params(&self, skill: u32) -> (u32, u64, bool) {
        let raw_job = self.kernel.library.job();
        let ctx = super::hardcoded::Context {
            job: if raw_job == u32::MAX { 0 } else { raw_job },
            active_skill: self.kernel.core.action_snap().last_stage_skill,
            stamina: self.kernel.library.stamina(),
            warrior_buff: self.kernel.effects.has_warrior_buff(),
            notimeline: self
                .kernel
                .tables
                .typed(skill)
                .is_some_and(|t| t.is_notimeline),
        };
        let count = ctx.retry_count(skill);
        (
            if count == -1 { 4 } else { count as u32 },
            ctx.retry_delay(skill),
            ctx.allow_future_retry(skill),
        )
    }
    pub fn timer<F>(&self, value: f64, callback: F) -> Result<u64>
    where
        F: Fn(&Host, &mut Dispatch) -> Result<()> + Send + Sync + 'static,
    {
        let host = self.clone();
        self.timers
            .set(value, move |dispatch| callback(&host, dispatch))?
            .context("Prediction timer scope is closed")
    }
    pub fn cancel(&self, timer: Option<u64>) {
        if let Err(error) = self.timers.cancel(timer) {
            self.runtime
                .record_error(format!("Prediction timer cancellation: {error:#}"));
        }
    }
    pub fn hook<F>(
        &self,
        dispatch: &mut Dispatch,
        name: &str,
        options: HookOptions,
        callback: F,
    ) -> Result<()>
    where
        F: Fn(&Host, &mut Dispatch, &mut Value, bool) -> Result<Option<bool>>
            + Send
            + Sync
            + 'static,
    {
        let name = name.to_owned();
        let packet_name = name.clone();
        let host = self.clone();
        let version = self.kernel.library.packet.get(&name, None)?;
        self.runtime.clone().hook_parsed_cow(
            &self.owner,
            dispatch,
            &name,
            version,
            options,
            move |dispatch, fields, fake, _| {
                let shared = crate::game_model::shared_packet(dispatch, version, fields);
                let mut event = (*shared).clone();
                let result: Result<CowHookOutcome> = (|| match callback(&host, dispatch, &mut event, fake)? {
                    Some(false) => Ok(CowHookOutcome::Silenced),
                    Some(true) => {
                        let mut updated = fields.clone();
                        let converted =
                            crate::packet::event(dispatch, &packet_name, version, &event)?;
                        for (key, value) in converted {
                            let unchanged = updated
                                .get(&key)
                                .map(crate::game_model::value)
                                .as_ref()
                                == event.get(&key);
                            if !unchanged {
                                updated.insert(key, value);
                            }
                        }
                        Ok(CowHookOutcome::Modified(updated))
                    }
                    None => Ok(CowHookOutcome::Pass),
                })();
                match result {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        CowHookOutcome::Pass
                    }
                }
            },
        )?;
        Ok(())
    }
    pub fn hook_cow<F>(
        &self,
        dispatch: &mut Dispatch,
        name: &str,
        options: HookOptions,
        callback: F,
    ) -> Result<()>
    where
        F: Fn(&Host, &mut Dispatch, &mut Arc<Value>, bool) -> Result<Option<bool>>
            + Send
            + Sync
            + 'static,
    {
        let name = name.to_owned();
        let packet_name = name.clone();
        let host = self.clone();
        let version = self.kernel.library.packet.get(&name, None)?;
        self.runtime.clone().hook_parsed_cow(
            &self.owner,
            dispatch,
            &name,
            version,
            options,
            move |dispatch, fields, fake, _| {
                let mut shared = crate::game_model::shared_packet(dispatch, version, fields);
                let result: Result<CowHookOutcome> = (|| match callback(&host, dispatch, &mut shared, fake)? {
                    Some(false) => Ok(CowHookOutcome::Silenced),
                    Some(true) => {
                        let mut updated = fields.clone();
                        let converted =
                            crate::packet::event(dispatch, &packet_name, version, &shared)?;
                        for (key, value) in converted {
                            let unchanged = updated
                                .get(&key)
                                .map(crate::game_model::value)
                                .as_ref()
                                == shared.get(&key);
                            if !unchanged {
                                updated.insert(key, value);
                            }
                        }
                        Ok(CowHookOutcome::Modified(updated))
                    }
                    None => Ok(CowHookOutcome::Pass),
                })();
                match result {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        CowHookOutcome::Pass
                    }
                }
            },
        )?;
        Ok(())
    }
    pub fn hook_cow_for_job<F>(
        &self,
        dispatch: &mut Dispatch,
        job: u32,
        name: &str,
        options: HookOptions,
        callback: F,
    ) -> Result<()>
    where
        F: Fn(&Host, &mut Dispatch, &mut Arc<Value>, bool) -> Result<Option<bool>>
            + Send
            + Sync
            + 'static,
    {
        let name = name.to_owned();
        let packet_name = name.clone();
        let host = self.clone();
        let version = self.kernel.library.packet.get(&name, None)?;
        self.runtime.clone().hook_lazy_cow(
            &self.owner,
            dispatch,
            &name,
            version,
            options,
            move |dispatch, view, fake, _| {
                if host.kernel.library.job() != job {
                    return CowHookOutcome::Pass;
                }
                let fields = match view.parsed(dispatch) {
                    Ok(fields) => fields,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        return CowHookOutcome::Pass;
                    }
                };
                let mut shared = crate::game_model::shared_packet(dispatch, version, fields);
                let result: Result<CowHookOutcome> = (|| match callback(&host, dispatch, &mut shared, fake)? {
                    Some(false) => Ok(CowHookOutcome::Silenced),
                    Some(true) => {
                        let mut updated = fields.clone();
                        let converted =
                            crate::packet::event(dispatch, &packet_name, version, &shared)?;
                        for (key, value) in converted {
                            let unchanged = updated
                                .get(&key)
                                .map(crate::game_model::value)
                                .as_ref()
                                == shared.get(&key);
                            if !unchanged {
                                updated.insert(key, value);
                            }
                        }
                        Ok(CowHookOutcome::Modified(updated))
                    }
                    None => Ok(CowHookOutcome::Pass),
                })();
                match result {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        CowHookOutcome::Pass
                    }
                }
            },
        )?;
        Ok(())
    }
    pub fn hook_cow_me<F>(
        &self,
        dispatch: &mut Dispatch,
        name: &str,
        me_key: &'static str,
        options: HookOptions,
        callback: F,
    ) -> Result<()>
    where
        F: Fn(&Host, &mut Dispatch, &mut Arc<Value>, bool) -> Result<Option<bool>>
            + Send
            + Sync
            + 'static,
    {
        let name = name.to_owned();
        let packet_name = name.clone();
        let host = self.clone();
        let version = self.kernel.library.packet.get(&name, None)?;
        let me_field = dispatch
            .flat_layout(&name, Some(version))?
            .and_then(|l| l.field(me_key));
        self.runtime.clone().hook_lazy_cow(
            &self.owner,
            dispatch,
            &name,
            version,
            options,
            move |dispatch, view, fake, _| {
                if let (Some(f), Some(r)) = (me_field, view.flat()) {
                    if !r.read_u64(f).is_some_and(|id| host.kernel.library.is_me(id)) {
                        return CowHookOutcome::Pass;
                    }
                }
                let fields = match view.parsed(dispatch) {
                    Ok(fields) => fields,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        return CowHookOutcome::Pass;
                    }
                };
                if !fields
                    .get(me_key)
                    .and_then(toolbox_core::FieldValue::as_u64)
                    .is_some_and(|id| host.kernel.library.is_me(id))
                {
                    return CowHookOutcome::Pass;
                }
                let mut shared = crate::game_model::shared_packet(dispatch, version, fields);
                let result: Result<CowHookOutcome> =
                    (|| match callback(&host, dispatch, &mut shared, fake)? {
                        Some(false) => Ok(CowHookOutcome::Silenced),
                        Some(true) => {
                            let mut updated = fields.clone();
                            let converted =
                                crate::packet::event(dispatch, &packet_name, version, &shared)?;
                            for (key, value) in converted {
                                let unchanged = updated
                                    .get(&key)
                                    .map(crate::game_model::value)
                                    .as_ref()
                                    == shared.get(&key);
                                if !unchanged {
                                    updated.insert(key, value);
                                }
                            }
                            Ok(CowHookOutcome::Modified(updated))
                        }
                        None => Ok(CowHookOutcome::Pass),
                    })();
                match result {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        CowHookOutcome::Pass
                    }
                }
            },
        )?;
        Ok(())
    }
    pub fn hook_ro_me<F>(
        &self,
        dispatch: &mut Dispatch,
        name: &str,
        me_key: &'static str,
        options: HookOptions,
        callback: F,
    ) -> Result<()>
    where
        F: Fn(&Host, &mut Dispatch, &Value, bool) -> Result<Option<bool>>
            + Send
            + Sync
            + 'static,
    {
        let name = name.to_owned();
        let packet_name = name.clone();
        let host = self.clone();
        let version = self.kernel.library.packet.get(&name, None)?;
        let me_field = dispatch
            .flat_layout(&name, Some(version))?
            .and_then(|l| l.field(me_key));
        self.runtime.clone().hook_lazy_readonly(
            &self.owner,
            dispatch,
            &name,
            version,
            options,
            move |dispatch, view, fake, _| {
                if let (Some(f), Some(r)) = (me_field, view.flat()) {
                    if !r.read_u64(f).is_some_and(|id| host.kernel.library.is_me(id)) {
                        return None;
                    }
                }
                let fields = match view.parsed(dispatch) {
                    Ok(fields) => fields,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        return None;
                    }
                };
                if !fields
                    .get(me_key)
                    .and_then(toolbox_core::FieldValue::as_u64)
                    .is_some_and(|id| host.kernel.library.is_me(id))
                {
                    return None;
                }
                let shared = crate::game_model::shared_packet(dispatch, version, fields);
                match callback(&host, dispatch, &shared, fake) {
                    Ok(Some(false)) => Some(false),
                    Ok(_) => None,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        None
                    }
                }
            },
        )?;
        Ok(())
    }
    pub fn hook_lazy_ro<F>(
        &self,
        dispatch: &mut Dispatch,
        name: &str,
        options: HookOptions,
        callback: F,
    ) -> Result<Option<Arc<FlatLayout>>>
    where
        F: Fn(&Host, &mut Dispatch, &mut PacketView<'_>, bool) -> Result<Option<bool>>
            + Send
            + Sync
            + 'static,
    {
        let name_owned = name.to_owned();
        let packet_name = name_owned.clone();
        let host = self.clone();
        let version = self.kernel.library.packet.get(&name_owned, None)?;
        let layout = dispatch.flat_layout(&name_owned, Some(version))?;
        self.runtime.clone().hook_lazy_readonly(
            &self.owner,
            dispatch,
            &name_owned,
            version,
            options,
            move |dispatch, view, fake, _| {
                match callback(&host, dispatch, view, fake) {
                    Ok(Some(false)) => Some(false),
                    Ok(_) => None,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        None
                    }
                }
            },
        )?;
        Ok(layout)
    }
    pub fn hook_lazy_cow<F>(
        &self,
        dispatch: &mut Dispatch,
        name: &str,
        options: HookOptions,
        callback: F,
    ) -> Result<Option<Arc<FlatLayout>>>
    where
        F: Fn(&Host, &mut Dispatch, &mut PacketView<'_>, bool) -> Result<CowHookOutcome>
            + Send
            + Sync
            + 'static,
    {
        let name_owned = name.to_owned();
        let packet_name = name_owned.clone();
        let host = self.clone();
        let version = self.kernel.library.packet.get(&name_owned, None)?;
        let layout = dispatch.flat_layout(&name_owned, Some(version))?;
        self.runtime.clone().hook_lazy_cow(
            &self.owner,
            dispatch,
            &name_owned,
            version,
            options,
            move |dispatch, view, fake, _| {
                match callback(&host, dispatch, view, fake) {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        CowHookOutcome::Pass
                    }
                }
            },
        )?;
        Ok(layout)
    }
    pub fn flat_layout(&self, dispatch: &mut Dispatch, name: &str) -> Result<Option<Arc<FlatLayout>>> {
        let version = self.kernel.library.packet.get(name, None)?;
        dispatch.flat_layout(name, Some(version))
    }
    pub fn hook_ro_shared<F>(
        &self,
        dispatch: &mut Dispatch,
        name: &str,
        options: HookOptions,
        callback: F,
    ) -> Result<()>
    where
        F: Fn(&Host, &mut Dispatch, &Arc<Value>, bool) -> Result<Option<bool>>
            + Send
            + Sync
            + 'static,
    {
        let name = name.to_owned();
        let packet_name = name.clone();
        let host = self.clone();
        let version = self.kernel.library.packet.get(&name, None)?;
        self.runtime.clone().hook_parsed_readonly(
            &self.owner,
            dispatch,
            &name,
            version,
            options,
            move |dispatch, fields, fake, _| {
                let shared = crate::game_model::shared_packet(dispatch, version, fields);
                match callback(&host, dispatch, &shared, fake) {
                    Ok(Some(false)) => Some(false),
                    Ok(_) => None,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        None
                    }
                }
            },
        )?;
        Ok(())
    }
    pub fn hook_ro<F>(
        &self,
        dispatch: &mut Dispatch,
        name: &str,
        options: HookOptions,
        callback: F,
    ) -> Result<()>
    where
        F: Fn(&Host, &mut Dispatch, &Value, bool) -> Result<Option<bool>>
            + Send
            + Sync
            + 'static,
    {
        let name = name.to_owned();
        let packet_name = name.clone();
        let host = self.clone();
        let version = self.kernel.library.packet.get(&name, None)?;
        self.runtime.clone().hook_parsed_readonly(
            &self.owner,
            dispatch,
            &name,
            version,
            options,
            move |dispatch, fields, fake, _| {
                let shared = crate::game_model::shared_packet(dispatch, version, fields);
                match callback(&host, dispatch, &shared, fake) {
                    Ok(Some(false)) => Some(false),
                    Ok(_) => None,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        None
                    }
                }
            },
        )?;
        Ok(())
    }
    pub fn hook_ro_for_job<F>(
        &self,
        dispatch: &mut Dispatch,
        job: u32,
        name: &str,
        options: HookOptions,
        callback: F,
    ) -> Result<()>
    where
        F: Fn(&Host, &mut Dispatch, &Value, bool) -> Result<Option<bool>>
            + Send
            + Sync
            + 'static,
    {
        let name = name.to_owned();
        let packet_name = name.clone();
        let host = self.clone();
        let version = self.kernel.library.packet.get(&name, None)?;
        self.runtime.clone().hook_lazy_readonly(
            &self.owner,
            dispatch,
            &name,
            version,
            options,
            move |dispatch, view, fake, _| {
                if host.kernel.library.job() != job {
                    return None;
                }
                let fields = match view.parsed(dispatch) {
                    Ok(fields) => fields,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        return None;
                    }
                };
                let shared = crate::game_model::shared_packet(dispatch, version, fields);
                match callback(&host, dispatch, &shared, fake) {
                    Ok(Some(false)) => Some(false),
                    Ok(_) => None,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        None
                    }
                }
            },
        )?;
        Ok(())
    }
    pub fn hook_for_job<F>(
        &self,
        dispatch: &mut Dispatch,
        job: u32,
        name: &str,
        options: HookOptions,
        callback: F,
    ) -> Result<()>
    where
        F: Fn(&Host, &mut Dispatch, &mut Value, bool) -> Result<Option<bool>>
            + Send
            + Sync
            + 'static,
    {
        let name = name.to_owned();
        let packet_name = name.clone();
        let host = self.clone();
        let version = self.kernel.library.packet.get(&name, None)?;
        self.runtime.clone().hook_lazy_cow(
            &self.owner,
            dispatch,
            &name,
            version,
            options,
            move |dispatch, view, fake, _| {
                if host.kernel.library.job() != job {
                    return CowHookOutcome::Pass;
                }
                let fields = match view.parsed(dispatch) {
                    Ok(fields) => fields,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        return CowHookOutcome::Pass;
                    }
                };
                let shared = crate::game_model::shared_packet(dispatch, version, fields);
                let mut event = (*shared).clone();
                let result: Result<CowHookOutcome> = (|| match callback(&host, dispatch, &mut event, fake)? {
                    Some(false) => Ok(CowHookOutcome::Silenced),
                    Some(true) => {
                        let mut updated = fields.clone();
                        let converted =
                            crate::packet::event(dispatch, &packet_name, version, &event)?;
                        for (key, value) in converted {
                            let unchanged = updated
                                .get(&key)
                                .map(crate::game_model::value)
                                .as_ref()
                                == event.get(&key);
                            if !unchanged {
                                updated.insert(key, value);
                            }
                        }
                        Ok(CowHookOutcome::Modified(updated))
                    }
                    None => Ok(CowHookOutcome::Pass),
                })();
                match result {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        CowHookOutcome::Pass
                    }
                }
            },
        )?;
        Ok(())
    }
    pub fn hook_readonly<F>(
        &self,
        dispatch: &mut Dispatch,
        name: &str,
        options: HookOptions,
        callback: F,
    ) -> Result<()>
    where
        F: Fn(&Host, &mut Dispatch, &mut Value, bool) -> Result<Option<bool>>
            + Send
            + Sync
            + 'static,
    {
        let name = name.to_owned();
        let packet_name = name.clone();
        let host = self.clone();
        let version = self.kernel.library.packet.get(&name, None)?;
        self.runtime.clone().hook_parsed_readonly(
            &self.owner,
            dispatch,
            &name,
            version,
            options,
            move |dispatch, fields, fake, _| {
                let shared = crate::game_model::shared_packet(dispatch, version, fields);
                let mut event = (*shared).clone();
                match callback(&host, dispatch, &mut event, fake) {
                    Ok(Some(false)) => Some(false),
                    Ok(_) => None,
                    Err(error) => {
                        host.runtime
                            .record_error(format!("PR {packet_name}: {error:#}"));
                        None
                    }
                }
            },
        )?;
        Ok(())
    }
    pub fn reset_hooks<F>(&self, dispatch: &mut Dispatch, callback: F) -> Result<()>
    where
        F: Fn(&Host, &mut Dispatch) -> Result<()> + Send + Sync + 'static,
    {
        let callback = Arc::new(callback);
        for name in ["S_LOGIN", "S_LOAD_TOPO", "S_RETURN_TO_LOBBY"] {
            let host = self.clone();
            let callback = callback.clone();
            self.runtime.clone().hook_event(
                &self.owner,
                dispatch,
                name,
                options(0., None, Some(false)),
                move |dispatch, _| {
                    if let Err(error) = callback(&host, dispatch) {
                        host.runtime.record_error(format!("PR reset: {error:#}"));
                    }
                    None
                },
            )?;
        }
        Ok(())
    }
}
