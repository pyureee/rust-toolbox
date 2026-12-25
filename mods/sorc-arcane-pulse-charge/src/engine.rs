use crate::{parse_hotkey, DEFAULT_KEY, ID};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{hash_map::Entry, HashMap},
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_input::{self as input, Binding, Gesture, Session};
use toolbox_plugin::{
    chat::Chat,
    game::{GameState, State as GameStateKind},
    game_model::Model,
    library_state::Library,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
    transport::WakeSlot,
    Dispatch, FieldValue, HookFilter, HookOptions,
};

const SKILL_ID: u32 = 4;
const FINAL_STAGE: i32 = 2;
const PRESS_TIMEOUT_MS: u64 = 2_000;

struct State {
    key_display: String,
    binding: Binding,
    input: Option<Arc<dyn Session>>,
    held: bool,
    press_timer: Option<u64>,
    release_timer: Option<u64>,
    release_after_end: Option<u64>,
    emulated_skills: HashMap<u32, bool>,
    destroyed: bool,
}

struct ArcanePulseCharge {
    state: Mutex<State>,
    runtime: Runtime,
    owner: Owner,
    settings: Arc<Settings>,
    enabled: AtomicBool,
    is_sorcerer: AtomicBool,
    last_settings_rev: AtomicU64,
    model: Arc<Model>,
    library: Arc<Library>,
    game: Arc<GameState>,
    chat: Arc<Chat>,
    prefix: String,
    pid: u32,
    factory: Arc<dyn input::Factory>,
    wake: WakeSlot,
}

impl ArcanePulseCharge {
    fn message(&self, dispatch: &mut Dispatch, text: &str) -> Result<()> {
        self.chat
            .message(dispatch, Some(&self.prefix), &format!("[奥术脉冲] {text}"))
    }

    fn refresh_class(&self) -> bool {
        let sorc = self.model.me.snapshot()["class"].as_str() == Some("sorcerer");
        self.is_sorcerer.store(sorc, Ordering::Release);
        sorc
    }

    #[inline]
    fn active(&self, game_id: u64) -> bool {
        self.enabled.load(Ordering::Acquire)
            && self.is_sorcerer.load(Ordering::Acquire)
            && self.model.me.is(game_id)
    }

    fn sync_settings(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let rev = self.settings.revision();
        if self.last_settings_rev.swap(rev, Ordering::AcqRel) == rev {
            return Ok(());
        }
        let data = self.settings.data_shared();
        let next_enabled = toolbox_plugin::settings::truthy(&data["enabled"]);
        let prev_enabled = self.enabled.swap(next_enabled, Ordering::AcqRel);
        if let Some(raw_key) = data.get("key").and_then(Value::as_str) {
            if let Some((display, binding)) = parse_hotkey(raw_key) {
                let changed = self.state.lock().unwrap().key_display != display;
                if changed {
                    self.release();
                    let mut state = self.state.lock().unwrap();
                    state.key_display = display;
                    state.binding = binding;
                }
            }
        }
        if next_enabled != prev_enabled {
            if next_enabled {
                if self.game.snapshot().state == GameStateKind::Ingame {
                    self.enter_game(dispatch)?;
                }
            } else {
                self.cancel_release();
                self.stop_input();
            }
        }
        Ok(())
    }

    fn enter_game(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let sorc = self.refresh_class();
        if self.enabled.load(Ordering::Acquire) && sorc {
            self.start_input(dispatch)?;
        }
        Ok(())
    }

    fn leave_game(&self) {
        self.is_sorcerer.store(false, Ordering::Release);
        self.cancel_release();
        self.stop_input();
        self.state.lock().unwrap().emulated_skills.clear();
    }

    fn start_input(&self, dispatch: &mut Dispatch) -> Result<()> {
        {
            let state = self.state.lock().unwrap();
            if state.destroyed || state.input.is_some() {
                return Ok(());
            }
        }
        let session = match self.factory.open(self.pid, self.wake.clone()) {
            Ok(session) => session,
            Err(error) => {
                self.runtime
                    .record_error(format!("sorc-arcane-pulse-charge: {error:#}"));
                return Ok(());
            }
        };
        let keep = {
            let mut state = self.state.lock().unwrap();
            if state.destroyed
                || !self.enabled.load(Ordering::Acquire)
                || self.game.snapshot().state != GameStateKind::Ingame
                || !self.is_sorcerer.load(Ordering::Acquire)
            {
                false
            } else if state.input.is_some() {
                false
            } else {
                state.input = Some(session.clone());
                true
            }
        };
        if keep {
            self.message(dispatch, "已加载，原生输入已就绪。")?;
        } else {
            session.close();
        }
        Ok(())
    }

    fn stop_input(&self) {
        let session = self.state.lock().unwrap().input.take();
        if let Some(session) = session {
            session.close();
        }
    }

    fn press(self: &Arc<Self>, timeout_ms: u64) {
        let (session, binding) = {
            let mut state = self.state.lock().unwrap();
            state.press_timer = None;
            if state.destroyed || state.held || !self.enabled.load(Ordering::Acquire) {
                return;
            }
            let Some(session) = state.input.clone() else {
                return;
            };
            (session, state.binding.clone())
        };
        match session.send(&binding, Gesture::Down) {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                self.runtime
                    .record_error(format!("sorc-arcane-pulse-charge: {error:#}"));
                return;
            }
        }
        let prev_timer = {
            let mut state = self.state.lock().unwrap();
            if state.destroyed {
                drop(state);
                let _ = session.send(&binding, Gesture::Up);
                return;
            }
            state.held = true;
            state.release_timer.take()
        };
        if let Some(id) = prev_timer {
            self.runtime.clone().cancel_timer(id);
        }
        let weak = Arc::downgrade(self);
        match self
            .runtime
            .clone()
            .timer(&self.owner, timeout_ms.max(1), None, move |_, _, _| {
                if let Some(this) = weak.upgrade() {
                    this.release();
                }
                Ok(())
            }) {
            Ok(id) => {
                let replaced = {
                    let mut state = self.state.lock().unwrap();
                    if state.held && !state.destroyed {
                        state.release_timer.replace(id)
                    } else {
                        Some(id)
                    }
                };
                if let Some(cancel) = replaced {
                    self.runtime.clone().cancel_timer(cancel);
                }
            }
            Err(error) => {
                self.runtime
                    .record_error(format!("sorc-arcane-pulse-charge: {error:#}"));
                self.release();
            }
        }
    }

    fn release(&self) {
        let (press_timer, release_timer, release_action) = {
            let mut state = self.state.lock().unwrap();
            let press_timer = state.press_timer.take();
            let release_timer = state.release_timer.take();
            let release_action = if state.held {
                state.held = false;
                state
                    .input
                    .clone()
                    .map(|session| (session, state.binding.clone()))
            } else {
                None
            };
            (press_timer, release_timer, release_action)
        };
        if let Some(id) = press_timer {
            self.runtime.clone().cancel_timer(id);
        }
        if let Some(id) = release_timer {
            self.runtime.clone().cancel_timer(id);
        }
        if let Some((session, binding)) = release_action {
            if let Err(error) = session.send(&binding, Gesture::Up) {
                self.runtime
                    .record_error(format!("sorc-arcane-pulse-charge: {error:#}"));
            }
        }
    }

    fn cancel_release(&self) {
        let end_timer = self.state.lock().unwrap().release_after_end.take();
        if let Some(id) = end_timer {
            self.runtime.clone().cancel_timer(id);
        }
        self.release();
    }

    fn on_action_stage(self: &Arc<Self>, game_id: u64, skill_id: u32, stage: i32, fake: bool) {
        if !self.active(game_id) {
            return;
        }
        let (matched, has_input) = {
            let mut state = self.state.lock().unwrap();
            let matched = match state.emulated_skills.entry(skill_id) {
                Entry::Vacant(slot) => {
                    slot.insert(fake);
                    true
                }
                Entry::Occupied(slot) => *slot.get() == fake,
            };
            (matched, state.input.is_some())
        };
        if !matched || skill_id / 10_000 != SKILL_ID {
            return;
        }
        if stage == FINAL_STAGE {
            self.release();
        }
        if !has_input || stage != 0 {
            return;
        }

        let (prev_press, prev_end) = {
            let mut state = self.state.lock().unwrap();
            (state.press_timer.take(), state.release_after_end.take())
        };
        if let Some(id) = prev_press {
            self.runtime.clone().cancel_timer(id);
        }
        if let Some(id) = prev_end {
            self.runtime.clone().cancel_timer(id);
        }

        let weak = Arc::downgrade(self);
        match self.runtime.clone().timer(&self.owner, 0, None, move |_, _, _| {
            if let Some(this) = weak.upgrade() {
                this.press(PRESS_TIMEOUT_MS);
            }
            Ok(())
        }) {
            Ok(id) => {
                let replaced = {
                    let mut state = self.state.lock().unwrap();
                    if state.destroyed {
                        Some(id)
                    } else {
                        state.press_timer.replace(id)
                    }
                };
                if let Some(cancel) = replaced {
                    self.runtime.clone().cancel_timer(cancel);
                }
            }
            Err(error) => {
                self.runtime
                    .record_error(format!("sorc-arcane-pulse-charge: {error:#}"));
            }
        }
    }

    fn on_action_end(self: &Arc<Self>, game_id: u64, skill_id: u32, fake: bool) {
        if !self.active(game_id) {
            return;
        }
        let matched = {
            let mut state = self.state.lock().unwrap();
            match state.emulated_skills.entry(skill_id) {
                Entry::Vacant(slot) => {
                    slot.insert(fake);
                    true
                }
                Entry::Occupied(slot) => *slot.get() == fake,
            }
        };
        if !matched || skill_id / 10_000 != SKILL_ID {
            return;
        }
        let prev = self.state.lock().unwrap().release_after_end.take();
        if let Some(id) = prev {
            self.runtime.clone().cancel_timer(id);
        }
        let aspd = self.library.aspd();
        let aspd = if aspd.is_finite() && aspd > 0.0 {
            aspd
        } else {
            1.0
        };
        let delay = toolbox_plugin::js_number::timeout(100.0 / aspd);
        let weak = Arc::downgrade(self);
        match self
            .runtime
            .clone()
            .timer(&self.owner, delay, None, move |_, _, _| {
                if let Some(this) = weak.upgrade() {
                    this.state.lock().unwrap().release_after_end = None;
                    this.release();
                }
                Ok(())
            }) {
            Ok(id) => {
                let replaced = {
                    let mut state = self.state.lock().unwrap();
                    if state.destroyed {
                        Some(id)
                    } else {
                        state.release_after_end.replace(id)
                    }
                };
                if let Some(cancel) = replaced {
                    self.runtime.clone().cancel_timer(cancel);
                }
            }
            Err(error) => {
                self.runtime
                    .record_error(format!("sorc-arcane-pulse-charge: {error:#}"));
            }
        }
    }

    fn set_key(&self, dispatch: &mut Dispatch, value: Option<&str>) -> Result<()> {
        let Some((display, binding)) = value.and_then(parse_hotkey) else {
            return self.message(
                dispatch,
                "用法: !ap key 2（也支持 ctrl+2、shift+f1、LButton）",
            );
        };
        self.release();
        {
            let mut state = self.state.lock().unwrap();
            state.key_display = display.clone();
            state.binding = binding;
        }
        self.settings.change("key", json!(display), true)?;
        self.last_settings_rev
            .store(self.settings.revision(), Ordering::Release);
        self.message(dispatch, &format!("奥术脉冲蓄力键已设为: {display}"))
    }

    fn command(self: &Arc<Self>, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        let first = args.first().map(String::as_str);
        match first.map(str::to_ascii_lowercase).as_deref() {
            Some("key") => self.set_key(dispatch, args.get(1).map(String::as_str)),
            Some("status") => {
                let enabled = self.enabled.load(Ordering::Acquire);
                let (key, ready) = {
                    let state = self.state.lock().unwrap();
                    (state.key_display.clone(), state.input.is_some())
                };
                self.message(
                    dispatch,
                    &format!(
                        "状态: {}，按键: {key}，输入: {}",
                        if enabled { "开启" } else { "关闭" },
                        if ready { "就绪" } else { "未启动" }
                    ),
                )
            }
            Some(_) => self.set_key(dispatch, first),
            None => {
                let next = !self.enabled.load(Ordering::Acquire);
                self.enabled.store(next, Ordering::Release);
                self.settings.change("enabled", json!(next), true)?;
                self.last_settings_rev
                    .store(self.settings.revision(), Ordering::Release);
                if next {
                    if self.game.snapshot().state == GameStateKind::Ingame {
                        self.enter_game(dispatch)?;
                    }
                } else {
                    self.cancel_release();
                    self.stop_input();
                }
                self.message(
                    dispatch,
                    &format!(
                        "奥术脉冲自动蓄力已{}。",
                        if next { "开启" } else { "关闭" }
                    ),
                )
            }
        }
    }

    fn poll(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        self.sync_settings(dispatch)?;
        let session = self.state.lock().unwrap().input.clone();
        if let Some(session) = session {
            // Drains queued hook events and triggers automatic stuck-key release on focus loss.
            let _ = session.poll();
            if !session.focused() {
                self.state.lock().unwrap().held = false;
            }
        }
        Ok(())
    }

    fn close(&self) {
        self.state.lock().unwrap().destroyed = true;
        self.cancel_release();
        self.stop_input();
    }
}

pub fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let model = services
        .model
        .clone()
        .context("sorc-arcane-pulse-charge requires native game state")?;
    model.initialize(dispatch, "me.abnormalities")?;
    let library = (services.library)()
        .context("sorc-arcane-pulse-charge requires native Library")?;
    let settings = services.settings.get(ID)?;
    let initial_rev = settings.revision();
    let data = settings.data_shared();
    let initial_enabled = toolbox_plugin::settings::truthy(&data["enabled"]);
    let (key_display, binding) = data
        .get("key")
        .and_then(Value::as_str)
        .and_then(parse_hotkey)
        .unwrap_or_else(|| parse_hotkey(DEFAULT_KEY).expect("default hotkey is valid"));

    let this = Arc::new(ArcanePulseCharge {
        state: Mutex::new(State {
            key_display,
            binding,
            input: None,
            held: false,
            press_timer: None,
            release_timer: None,
            release_after_end: None,
            emulated_skills: HashMap::new(),
            destroyed: false,
        }),
        runtime: runtime.clone(),
        owner: owner.clone(),
        settings: settings.clone(),
        enabled: AtomicBool::new(initial_enabled),
        is_sorcerer: AtomicBool::new(false),
        last_settings_rev: AtomicU64::new(initial_rev),
        model,
        library,
        game: services.game.clone(),
        chat,
        prefix: services.label(ID, "sorc-arcane-pulse-charge"),
        pid: services.client.as_ref().map_or(0, |c| c.game_pid),
        factory: input::factory(&services.wake),
        wake: services.wake.clone(),
    });
    this.refresh_class();

    let weak = Arc::downgrade(&this);
    runtime.on(owner, "game.enter_game", false, move |_, dispatch, _| {
        if let Some(this) = weak.upgrade() {
            this.enter_game(dispatch)?;
        }
        Ok(())
    })?;

    let weak = Arc::downgrade(&this);
    runtime.on(owner, "game.leave_game", false, move |_, _, _| {
        if let Some(this) = weak.upgrade() {
            this.leave_game();
        }
        Ok(())
    })?;

    let weak = Arc::downgrade(&this);
    runtime.on(owner, "game.me.change_template", false, move |_, dispatch, _| {
        if let Some(this) = weak.upgrade() {
            let sorc = this.refresh_class();
            if sorc && this.enabled.load(Ordering::Acquire) && this.game.snapshot().state == GameStateKind::Ingame {
                this.start_input(dispatch)?;
            } else if !sorc {
                this.cancel_release();
                this.stop_input();
            }
        }
        Ok(())
    })?;

    // Direct character relog without returning to lobby (same order as macro-maker).
    let weak = Arc::downgrade(&this);
    runtime.hook_event(
        owner,
        dispatch,
        "S_LOGIN",
        HookOptions {
            order: -9999.5,
            ..Default::default()
        },
        move |dispatch, _| {
            if let Some(this) = weak.upgrade() {
                if this.game.snapshot().state == GameStateKind::Ingame {
                    this.cancel_release();
                    this.stop_input();
                    this.state.lock().unwrap().emulated_skills.clear();
                    if let Err(error) = this.enter_game(dispatch) {
                        this.runtime
                            .record_error(format!("sorc-arcane-pulse-charge: {error:#}"));
                    }
                }
            }
            None
        },
    )?;

    // Startup check for mid-session reload.
    let weak = Arc::downgrade(&this);
    runtime.timer(owner, 1000, None, move |_, dispatch, _| {
        if let Some(this) = weak.upgrade() {
            if this.game.snapshot().state == GameStateKind::Ingame {
                this.enter_game(dispatch)?;
            }
        }
        Ok(())
    })?;

    let any_fake = HookOptions {
        order: f64::NEG_INFINITY,
        filter: HookFilter {
            fake: None,
            ..Default::default()
        },
        once: false,
    };
    let real_first = HookOptions {
        order: f64::NEG_INFINITY,
        ..Default::default()
    };

    // S_ACTION_STAGE v9: flat zero-allocation reads of gameId, skill, stage.
    let stage_layout = dispatch.flat_layout("S_ACTION_STAGE", Some(9)).ok().flatten();
    let f_stage_gid = stage_layout.as_ref().and_then(|l| l.field("gameId"));
    let f_stage_skill = stage_layout.as_ref().and_then(|l| l.field("skill"));
    let f_stage_num = stage_layout.as_ref().and_then(|l| l.field("stage"));
    let weak = Arc::downgrade(&this);
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "S_ACTION_STAGE",
        9,
        any_fake,
        move |dispatch, view, fake, _| {
            let Some(this) = weak.upgrade() else {
                return None;
            };
            if !this.enabled.load(Ordering::Acquire) || !this.is_sorcerer.load(Ordering::Acquire) {
                return None;
            }
            if let (Some(f_gid), Some(f_skill), Some(f_stage), Some(reader)) =
                (f_stage_gid, f_stage_skill, f_stage_num, view.flat())
            {
                if let (Some(gid), Some(skill), Some(stage)) = (
                    reader.read_u64(f_gid),
                    reader.read_skill(f_skill),
                    reader.read_i32(f_stage),
                ) {
                    this.on_action_stage(gid, skill.id, stage, fake);
                    return None;
                }
            }
            if let Ok(event) = view.parsed(dispatch) {
                let gid = event.get("gameId").and_then(FieldValue::as_u64).unwrap_or(0);
                let skill_id = match event.get("skill") {
                    Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.id,
                    _ => return None,
                };
                let stage = event.get("stage").and_then(FieldValue::as_u64).unwrap_or(0) as i32;
                this.on_action_stage(gid, skill_id, stage, fake);
            }
            None
        },
    )?;

    // S_ACTION_END v5: flat zero-allocation reads of gameId and skill.
    let end_layout = dispatch.flat_layout("S_ACTION_END", Some(5)).ok().flatten();
    let f_end_gid = end_layout.as_ref().and_then(|l| l.field("gameId"));
    let f_end_skill = end_layout.as_ref().and_then(|l| l.field("skill"));
    let weak = Arc::downgrade(&this);
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "S_ACTION_END",
        5,
        any_fake,
        move |dispatch, view, fake, _| {
            let Some(this) = weak.upgrade() else {
                return None;
            };
            if !this.enabled.load(Ordering::Acquire) || !this.is_sorcerer.load(Ordering::Acquire) {
                return None;
            }
            if let (Some(f_gid), Some(f_skill), Some(reader)) =
                (f_end_gid, f_end_skill, view.flat())
            {
                if let (Some(gid), Some(skill)) =
                    (reader.read_u64(f_gid), reader.read_skill(f_skill))
                {
                    this.on_action_end(gid, skill.id, fake);
                    return None;
                }
            }
            if let Ok(event) = view.parsed(dispatch) {
                let gid = event.get("gameId").and_then(FieldValue::as_u64).unwrap_or(0);
                let skill_id = match event.get("skill") {
                    Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.id,
                    _ => return None,
                };
                this.on_action_end(gid, skill_id, fake);
            }
            None
        },
    )?;

    // C_PRESS_SKILL v4/v5: release immediately if player manually releases Arcane Pulse.
    let press_version = if dispatch.major_patch_version() >= 114 { 5 } else { 4 };
    let press_layout = dispatch
        .flat_layout("C_PRESS_SKILL", Some(press_version))
        .ok()
        .flatten();
    let f_press_flag = press_layout.as_ref().and_then(|l| l.field("press"));
    let f_press_skill = press_layout.as_ref().and_then(|l| l.field("skill"));
    let weak = Arc::downgrade(&this);
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "C_PRESS_SKILL",
        press_version,
        real_first,
        move |dispatch, view, _, _| {
            let Some(this) = weak.upgrade() else {
                return None;
            };
            if !this.enabled.load(Ordering::Acquire) {
                return None;
            }
            if let (Some(f_press), Some(f_skill), Some(reader)) =
                (f_press_flag, f_press_skill, view.flat())
            {
                if let (Some(press), Some(skill)) =
                    (reader.read_bool(f_press), reader.read_skill(f_skill))
                {
                    if !press && skill.id / 10_000 == SKILL_ID {
                        this.release();
                    }
                    return None;
                }
            }
            if let Ok(event) = view.parsed(dispatch) {
                let press = matches!(event.get("press"), Some(FieldValue::Bool(true)));
                let skill_id = match event.get("skill") {
                    Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) => s.id,
                    _ => return None,
                };
                if !press && skill_id / 10_000 == SKILL_ID {
                    this.release();
                }
            }
            None
        },
    )?;

    // S_CANNOT_START_SKILL v4 & C_CANCEL_SKILL v3: cancel pending release timers and release held key.
    for (name, version) in [("S_CANNOT_START_SKILL", 4), ("C_CANCEL_SKILL", 3)] {
        let layout = dispatch.flat_layout(name, Some(version)).ok().flatten();
        let f_skill = layout.as_ref().and_then(|l| l.field("skill"));
        let weak = Arc::downgrade(&this);
        runtime.hook_lazy_readonly(
            owner,
            dispatch,
            name,
            version,
            real_first,
            move |dispatch, view, _, _| {
                let Some(this) = weak.upgrade() else {
                    return None;
                };
                if !this.enabled.load(Ordering::Acquire) {
                    return None;
                }
                if let (Some(f_skill), Some(reader)) = (f_skill, view.flat()) {
                    if let Some(skill) = reader.read_skill(f_skill) {
                        if skill.id / 10_000 == SKILL_ID {
                            this.cancel_release();
                        }
                        return None;
                    }
                }
                if let Ok(event) = view.parsed(dispatch) {
                    if let Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) =
                        event.get("skill")
                    {
                        if s.id / 10_000 == SKILL_ID {
                            this.cancel_release();
                        }
                    }
                }
                None
            },
        )?;
    }

    let weak = Arc::downgrade(&this);
    runtime.register_command(owner, &["ap"], move |_, dispatch, args| {
        if let Some(this) = weak.upgrade() {
            this.command(dispatch, args)?;
        }
        Ok(Value::Null)
    })?;

    let cleanup = this.clone();
    let polled = this;
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: true,
        cleanup: Some(Arc::new(move || cleanup.close())),
        poll: Some(Arc::new(move |dispatch| polled.poll(dispatch))),
        save_state: None,
        restore_state: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;
    use toolbox_core::{PaddingTable, ProtocolCatalog};
    use toolbox_native::{
        chat::Chat as NativeChat,
        client_data::ClientData,
        game::GameState as NativeGameState,
        game_model::Model as NativeModel,
        library_state::Library as NativeLibrary,
        plugins::host,
        ports::{Services as NativeServices, Shared},
        query::Broker,
        runtime::{Runtime as NativeRuntime, Scope},
        session::ClientServices,
        settings::Bank,
    };

    #[derive(Default)]
    struct RecordedInput {
        sent: Mutex<Vec<(String, Gesture)>>,
        focused: AtomicBool,
        closed: AtomicBool,
    }
    impl Session for RecordedInput {
        fn poll(&self) -> Vec<input::Event> {
            Vec::new()
        }
        fn send(&self, binding: &Binding, gesture: Gesture) -> Result<bool> {
            if !self.focused.load(Ordering::Acquire) {
                return Ok(false);
            }
            self.sent
                .lock()
                .unwrap()
                .push((binding.source_name(), gesture));
            Ok(true)
        }
        fn physical_down(&self, _: u16) -> bool {
            false
        }
        fn focused(&self) -> bool {
            self.focused.load(Ordering::Acquire)
        }
        fn close(&self) {
            self.closed.store(true, Ordering::Release);
        }
    }

    struct MockFactory {
        sessions: Mutex<Vec<Arc<RecordedInput>>>,
    }
    impl input::Factory for MockFactory {
        fn open(&self, _pid: u32, _wake: WakeSlot) -> Result<Arc<dyn Session>> {
            let session = Arc::new(RecordedInput {
                sent: Mutex::new(Vec::new()),
                focused: AtomicBool::new(true),
                closed: AtomicBool::new(false),
            });
            self.sessions.lock().unwrap().push(session.clone());
            Ok(session)
        }
    }

    struct Harness {
        _root: tempfile::TempDir,
        runtime: NativeRuntime,
        dispatch: toolbox_core::Dispatch,
        bank: Arc<Bank>,
        port: Port,
        now: Arc<AtomicU64>,
        factory: Arc<MockFactory>,
    }

    impl Harness {
        fn new(class_name: &str, key: &str) -> Self {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path().join("modules/sorc-arcane-pulse-charge");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("config.json"),
                json!({"version": 1, "data": {"enabled": true, "key": key}}).to_string(),
            )
            .unwrap();
            let data_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/data");
            let catalog = Arc::new(ProtocolCatalog::load(&data_dir, "pc", 100).unwrap());
            let mut dispatch = toolbox_core::Dispatch::new(
                catalog,
                Arc::new(PaddingTable::default()),
                376012,
                100,
                2,
                "pc",
                false,
            );
            let mut runtime = NativeRuntime::default();
            let now = Arc::new(AtomicU64::new(1_000_000));
            let clock_ref = now.clone();
            let clock: Millis = Arc::new(move || clock_ref.load(Ordering::Acquire));
            runtime.set_clock(clock.clone());

            let bank = Bank::new(root.path());
            let cmd_settings = bank.get("command").unwrap();
            let chat = NativeChat::install(&mut runtime, &mut dispatch, cmd_settings, "eme", "live").unwrap();
            let gs_owner = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
            let game = NativeGameState::install(
                &mut runtime,
                &gs_owner,
                &mut dispatch,
                Arc::new(std::time::Instant::now),
            )
            .unwrap();

            let sent_queries = Arc::new(Mutex::new(Vec::<Value>::new()));
            let q_sink = sent_queries.clone();
            let broker = Broker::new(
                Arc::new(move |_, _, payload| {
                    q_sink.lock().unwrap().push(payload);
                    Ok(())
                }),
                clock.clone(),
            );
            let data = ClientData::start(1, 100, broker.clone()).unwrap();
            let qid = sent_queries.lock().unwrap()[0]["id"].clone();
            broker
                .receive(
                    1,
                    json!({
                        "id": qid,
                        "success": true,
                        "data": [{
                            "attributes": {
                                "id": 10105,
                                "class": class_name,
                                "race": "human",
                                "gender": "female"
                            }
                        }]
                    }),
                )
                .unwrap();
            data.poll().unwrap();

            let model = NativeModel::install(data.clone(), &mut runtime, &gs_owner, &mut dispatch, clock.clone()).unwrap();
            let lib_owner = runtime.load("library", Scope::Network(1)).unwrap();
            let library = NativeLibrary::install(&mut runtime, &lib_owner, &mut dispatch, clock.clone()).unwrap();

            let wake: WakeSlot = Default::default();
            let factory = Arc::new(MockFactory {
                sessions: Mutex::new(Vec::new()),
            });
            input::use_instead(&wake, factory.clone());

            let owner = runtime.load(ID, Scope::Network(1)).unwrap();
            let native_services = NativeServices {
                shared: Arc::new(Shared::default()),
                wake,
                ping: Default::default(),
                tcp_stats: Default::default(),
                library: Arc::new(Mutex::new(Some(library))),
                publisher: "eme".into(),
                game,
                model: Some(model),
                client: Some(ClientServices {
                    shared: None,
                    game_pid: 4242,
                    input: None,
                    web: None,
                    external: None,
                    client_id: 1,
                    server_id: json!(1),
                    server_name: "test".into(),
                    language: "en".into(),
                    queries: broker,
                    data: Some(data),
                    settings: bank.clone(),
                    random: Arc::new(|| 0.0),
                }),
                settings: bank.clone(),
                random: Arc::new(|| 0.0),
                labels: Default::default(),
                reloadable: Default::default(),
                lancer_blocks_predicted: Default::default(),
                ping_cache: Default::default(),
            };
            let offered = host::services(ID, &native_services);
            let mut plugin_runtime = host::runtime(&runtime);
            let port = install(
                root.path(),
                &mut plugin_runtime,
                &owner,
                &mut dispatch,
                chat,
                clock,
                &offered,
            )
            .unwrap();

            let mut h = Self {
                _root: root,
                runtime,
                dispatch,
                bank,
                port,
                now,
                factory,
            };
            h.send_packet("S_LOGIN", 14, json!({"gameId": 1u64, "templateId": 10105}), false);
            h.send_packet("S_SPAWN_ME", 3, json!({"gameId": 1u64, "alive": true}), false);
            h.advance(2_100);
            h.dispatch.emitted_packets.clear();
            h
        }

        fn send_packet(&mut self, name: &str, version: u32, data: Value, fake: bool) {
            let fields = toolbox_plugin::host::packet::event(&mut self.dispatch, name, version, &data).unwrap();
            let bytes = self.dispatch.write_packet_bytes(name, Some(version), &fields).unwrap();
            self.dispatch.handle(bytes, name.starts_with("S_"), fake).unwrap();
            let now = self.now.load(Ordering::Acquire);
            self.runtime.advance(&mut self.dispatch, now).unwrap();
        }

        fn advance(&mut self, ms: u64) {
            let now = self.now.fetch_add(ms, Ordering::AcqRel) + ms;
            self.runtime.advance(&mut self.dispatch, now).unwrap();
        }

        fn events(&self) -> Vec<(String, Gesture)> {
            self.factory
                .sessions
                .lock()
                .unwrap()
                .last()
                .map(|s| s.sent.lock().unwrap().clone())
                .unwrap_or_default()
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            if let Some(cleanup) = &self.port.cleanup {
                cleanup();
            }
        }
    }

    #[test]
    fn hotkey_validation_matches_original_rules() {
        let (disp, b) = parse_hotkey("ctrl+2").unwrap();
        assert_eq!(disp, "ctrl+2");
        assert_eq!(b.source_name(), "^2");
        assert!(parse_hotkey("2").is_some());
        assert!(parse_hotkey("shift+f1").is_some());
        assert!(parse_hotkey("LButton").is_some());
        assert!(parse_hotkey("left-click").is_some());
        assert!(parse_hotkey("2{Enter}").is_none());
        assert!(parse_hotkey("meta+2").is_none());
        assert!(parse_hotkey("").is_none());
    }

    #[test]
    fn charges_on_stage_zero_and_releases_on_stage_two_with_emulated_dedup() {
        let mut h = Harness::new("sorcerer", "2");
        assert_eq!(h.factory.sessions.lock().unwrap().len(), 1);

        // Stage 0 (real) schedules 0ms press -> sends Down.
        h.send_packet("S_ACTION_STAGE", 9, json!({"gameId": 1u64, "skill": {"id": 40000, "type": 1}, "stage": 0}), false);
        assert_eq!(h.events(), vec![("2".into(), Gesture::Down)]);

        // Duplicate stage 2 from fake packet is ignored because 40000 was first seen as real.
        h.send_packet("S_ACTION_STAGE", 9, json!({"gameId": 1u64, "skill": {"id": 40000, "type": 1}, "stage": 2}), true);
        assert_eq!(h.events(), vec![("2".into(), Gesture::Down)]);

        // Stage 2 (real) releases immediately.
        h.send_packet("S_ACTION_STAGE", 9, json!({"gameId": 1u64, "skill": {"id": 40000, "type": 1}, "stage": 2}), false);
        assert_eq!(
            h.events(),
            vec![("2".into(), Gesture::Down), ("2".into(), Gesture::Up)]
        );
    }

    #[test]
    fn releases_after_action_end_timeout_cancel_and_manual_press_up() {
        let mut h = Harness::new("sorcerer", "ctrl+2");

        // 1) Action end releases after 100 / aspd ms (default aspd=1 -> 100ms).
        h.send_packet("S_ACTION_STAGE", 9, json!({"gameId": 1u64, "skill": {"id": 40100, "type": 1}, "stage": 0}), false);
        h.send_packet("S_ACTION_END", 5, json!({"gameId": 1u64, "skill": {"id": 40100, "type": 1}}), false);
        h.advance(99);
        assert_eq!(h.events().len(), 1);
        h.advance(1);
        assert_eq!(h.events().len(), 2);
        assert_eq!(h.events()[1], ("^2".into(), Gesture::Up));

        // 2) Manual C_PRESS_SKILL(press=false) releases immediately.
        h.send_packet("S_ACTION_STAGE", 9, json!({"gameId": 1u64, "skill": {"id": 40100, "type": 1}, "stage": 0}), false);
        h.send_packet("C_PRESS_SKILL", 4, json!({"skill": {"id": 40100, "type": 1}, "press": false}), false);
        assert_eq!(h.events().len(), 4);

        // 3) Safety 2000ms release timeout.
        h.send_packet("S_ACTION_STAGE", 9, json!({"gameId": 1u64, "skill": {"id": 40100, "type": 1}, "stage": 0}), false);
        h.advance(1999);
        assert_eq!(h.events().len(), 5);
        h.advance(1);
        assert_eq!(h.events().len(), 6);

        // 4) C_CANCEL_SKILL releases immediately.
        h.send_packet("S_ACTION_STAGE", 9, json!({"gameId": 1u64, "skill": {"id": 40100, "type": 1}, "stage": 0}), false);
        h.send_packet("C_CANCEL_SKILL", 3, json!({"skill": {"id": 40100, "type": 1}, "type": 0}), false);
        assert_eq!(h.events().len(), 8);
    }

    #[test]
    fn non_sorcerer_does_not_open_input_and_commands_update_state() {
        let mut h = Harness::new("warrior", "2");
        assert!(h.factory.sessions.lock().unwrap().is_empty());

        // Commands update key and toggle enabled.
        h.runtime
            .execute(&mut h.dispatch, &["ap".into(), "key".into(), "shift+f1".into()])
            .unwrap();
        assert_eq!(h.bank.get(ID).unwrap().data()["key"], json!("shift+f1"));

        h.runtime.execute(&mut h.dispatch, &["ap".into()]).unwrap();
        assert_eq!(h.bank.get(ID).unwrap().data()["enabled"], json!(false));
    }
}
