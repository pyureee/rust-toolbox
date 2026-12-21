//! Shared live PR services with required class-policy bindings. Production
//! composition supplies the actual helper graph, never fixture callbacks.
use super::{
    command::Commands,
    data::Records,
    effects::{Contracts as EffectContracts, Effects},
    settings::FileSettings,
    skills::{
        evaluate::{ActionFrame, Evaluate, Frame, LastFrame, LiveSnap},
        manager::{Data, Manager as SkillManager, Templates},
        metadata::Tables,
    },
    state::{Contracts as CoreContracts, Core, PlayerSnap},
};
use crate::{
    chat::Chat,
    game_model::Model,
    library_state::Library,
    ping::Ping,
    ports::Millis,
    runtime::{Owner, Runtime},
};
use anyhow::{Context, Result};
use serde_json::Value;
use std::{
    path::Path,
    sync::{Arc, OnceLock, Weak},
};
use toolbox_core::Dispatch;
pub struct DataAccess {
    pub record: Arc<dyn Fn(&str, &str) -> Option<Value> + Send + Sync>,
    pub record_shared: Arc<dyn Fn(&str, &str) -> Option<Arc<Value>> + Send + Sync>,
    pub npc: Arc<dyn Fn(u32, u32) -> Option<super::data::PrNpcInfo> + Send + Sync>,
    pub ready: Arc<dyn Fn() -> bool + Send + Sync>,
    pub user: Arc<dyn Fn(u32) -> Option<Value> + Send + Sync>,
    pub error: Arc<dyn Fn() -> Option<String> + Send + Sync>,
    pub abnormal: Arc<dyn Fn(u32) -> Option<Arc<Value>> + Send + Sync>,
    pub passivity: Arc<dyn Fn(u32) -> Option<Arc<Value>> + Send + Sync>,
    pub crystal_passivities: Arc<dyn Fn(u32) -> Vec<u32> + Send + Sync>,
    pub item_passivities: Arc<dyn Fn(u32) -> Vec<u32> + Send + Sync>,
    pub knockdown: Arc<dyn Fn(u32, u32) -> bool + Send + Sync>,
}
impl DataAccess {
    pub fn from_records(records: Arc<Records>) -> Arc<Self> {
        let ready = records.clone();
        let user = records.clone();
        let error = records.clone();
        let abnormal = records.clone();
        let passivity = records.clone();
        let crystal = records.clone();
        let item = records.clone();
        let lookup = records.clone();
        let lookup_shared = records.clone();
        let npc = records.clone();
        Arc::new(Self {
            record: Arc::new(move |table, key| lookup.get(table, key)),
            record_shared: Arc::new(move |table, key| lookup_shared.get_shared(table, key)),
            npc: Arc::new(move |zone, template| npc.npc_info(zone, template)),
            ready: Arc::new(move || ready.loaded()),
            user: Arc::new(move |id| user.get("userData", &id.to_string())),
            error: Arc::new(move || error.error()),
            abnormal: Arc::new(move |id| {
                let mut buf = [0u8; 12];
                let mut n = id;
                let mut i = buf.len();
                if n == 0 {
                    i -= 1;
                    buf[i] = b'0';
                } else {
                    while n > 0 {
                        i -= 1;
                        buf[i] = b'0' + (n % 10) as u8;
                        n /= 10;
                    }
                }
                let key = std::str::from_utf8(&buf[i..]).unwrap();
                abnormal.get_shared("abnormality", key)
            }),
            passivity: Arc::new(move |id| passivity.passivity_shared(id)),
            crystal_passivities: Arc::new(move |id| crystal.crystal_passivities(id)),
            item_passivities: Arc::new(move |id| item.item_passivities(id)),
            knockdown: Arc::new(move |job, skill| records.is_knockdown(job, skill)),
        })
    }
}
pub struct Policies {
    pub menma: bool,
    pub shield_counter: Arc<dyn Fn(u32) -> bool + Send + Sync>,
}
struct Bindings {
    core: OnceLock<Weak<Core>>,
    effects: OnceLock<Weak<Effects>>,
    cooldown_fn: OnceLock<Arc<dyn Fn(u32, Option<u32>) -> Result<bool> + Send + Sync>>,
    crowd_control_fn: OnceLock<Arc<dyn Fn(u32) -> Result<i32> + Send + Sync>>,
    knockdown_fn: OnceLock<Arc<dyn Fn(u32) -> bool + Send + Sync>>,
    tables: Arc<Tables>,
    library: Arc<Library>,
    settings: Arc<FileSettings>,
    data: Arc<DataAccess>,
    ping: Arc<Ping>,
    policies: Policies,
    patch: u32,
}
impl Bindings {
    fn core(&self) -> Result<Arc<Core>> {
        self.core
            .get()
            .and_then(Weak::upgrade)
            .context("Prediction core binding is unavailable")
    }
    fn effects(&self) -> Result<Arc<Effects>> {
        self.effects
            .get()
            .and_then(Weak::upgrade)
            .context("Prediction effects binding is unavailable")
    }
    fn frame(&self) -> Result<Frame> {
        static NULL_PLAYER: OnceLock<Arc<Value>> = OnceLock::new();
        static EMPTY_LAST: OnceLock<LastFrame> = OnceLock::new();
        let core = self.core()?;
        anyhow::ensure!(
            self.effects
                .get()
                .is_some_and(|weak| weak.strong_count() > 0),
            "Prediction effects binding is unavailable"
        );
        let raw_gid = self.library.game_id();
        let raw_job = self.library.job();
        let player_snap = PlayerSnap {
            game_id: if raw_gid == u64::MAX { 0 } else { raw_gid },
            template_id: self.library.template_id(),
            job: if raw_job == u32::MAX { 0 } else { raw_job },
            aspd: self.library.aspd(),
            stamina: self.library.stamina(),
            has_weapon: self.library.has_weapon(),
        };
        let (action, last_snap, position) = core.eval_snap();
        let player = NULL_PLAYER
            .get_or_init(|| Arc::new(Value::Null))
            .clone();
        let last = EMPTY_LAST
            .get_or_init(|| LastFrame {
                latest: player.clone(),
                block: player.clone(),
                packets: Arc::new(std::collections::BTreeMap::new()),
            })
            .clone();
        Ok(Frame {
            player,
            action: ActionFrame::Live(LiveSnap {
                action,
                player: player_snap,
                last: last_snap,
            }),
            last,
            position: position.into(),
            jitter: self.ping.values().1,
            ping_avg: self.ping.avg(),
            patch: self.patch,
            toolbox: true,
            cooldown: self
                .cooldown_fn
                .get()
                .context("Prediction cooldown binding is unavailable")?
                .clone(),
            crowd_control: self
                .crowd_control_fn
                .get()
                .context("Prediction crowd-control binding is unavailable")?
                .clone(),
            shield_counter: self.policies.shield_counter.clone(),
            knockdown: self
                .knockdown_fn
                .get()
                .context("Prediction knockdown binding is unavailable")?
                .clone(),
        })
    }
}
pub struct Kernel {
    pub tables: Arc<Tables>,
    pub core: Arc<Core>,
    pub effects: Arc<Effects>,
    pub skills: Arc<SkillManager>,
    pub settings: Arc<FileSettings>,
    pub commands: Arc<Commands>,
    pub library: Arc<Library>,
    pub model: Arc<Model>,
    pub ping: Arc<Ping>,
    pub wall: Millis,
    bindings: Arc<Bindings>,
    owners: Vec<Owner>,
    runtime: Runtime,
}
impl Kernel {
    pub fn build(
        root: &Path,
        runtime: &mut Runtime,
        parent: &Owner,
        dispatch: &mut Dispatch,
        library: Arc<Library>,
        model: Arc<Model>,
        ping: Arc<Ping>,
        data: Arc<DataAccess>,
        templates: Arc<Templates>,
        chat: Arc<Chat>,
        prefix: &str,
        wall: Millis,
        policies: Policies,
    ) -> Result<Arc<Self>> {
        let mut owners = vec![];
        let result = (|| {
            let settings = FileSettings::open(&root.join("config.json"));
            if let Some(error) = &settings.load_error {
                chat.log(&format!(
                    "[PR] Could not read config.json. Keeping the file for repair. {error}"
                ));
            }
            let tables = Arc::new(Tables::default());
            #[cfg(feature="memory-profile")]
            crate::memory_profile::register(&tables);
            let bindings = Arc::new(Bindings {
                core: OnceLock::new(),
                effects: OnceLock::new(),
                cooldown_fn: OnceLock::new(),
                crowd_control_fn: OnceLock::new(),
                knockdown_fn: OnceLock::new(),
                tables: tables.clone(),
                library: library.clone(),
                settings: settings.clone(),
                data: data.clone(),
                ping: ping.clone(),
                policies,
                patch: dispatch.major_patch_version,
            });
            let owner = runtime.load("ping-remover-legacy/core", parent.scope.clone())?;
            owners.push(owner.clone());
            let keep = tables.clone();
            let speed = bindings.clone();
            let effects_view = bindings.clone();
            let stack = tables.clone();
            let core = Core::install(
                runtime,
                &owner,
                dispatch,
                library.clone(),
                wall.clone(),
                CoreContracts {
                    keep_moving_charge: Arc::new(move |id| {
                        keep.typed(id).is_some_and(|typed| typed.keep_moving_charge)
                    }),
                    speed: Arc::new(move |id| {
                        let effects = speed.effects()?;
                        let aspd_atomic = speed.library.aspd();
                        let aspd = if aspd_atomic.is_finite() {
                            aspd_atomic
                        } else {
                            speed
                                .library
                                .player_shared()
                                .get("aspd")
                                .map(crate::js_number::number)
                                .unwrap_or(f64::NAN)
                        };
                        Ok(Evaluate::speed_for(
                            &speed.tables,
                            &effects,
                            speed.patch,
                            speed.library.job(),
                            aspd,
                            id,
                        )?
                        .value())
                    }),
                    effects: Arc::new(move |id| effects_view.effects()?.applied(id)),
                    max_stack: Arc::new(move |id| {
                        Ok(stack
                            .typed(id)
                            .map(|typed| typed.cooldown_max_stack)
                            .unwrap_or(f64::NAN))
                    }),
                },
            )?;
            bindings
                .core
                .set(Arc::downgrade(&core))
                .map_err(|_| anyhow::anyhow!("Duplicate core binding"))?;
            let owner = runtime.load("ping-remover-legacy/effects", parent.scope.clone())?;
            owners.push(owner.clone());
            let definitions = tables.clone();
            let categories = tables.clone();
            let abnormal = data.clone();
            let passives = bindings.clone();
            let enabled = bindings.clone();
            let effects = Effects::install(
                runtime,
                &owner,
                dispatch,
                library.clone(),
                wall.clone(),
                EffectContracts {
                    skill_effects: Arc::new(move |id| Ok(definitions.effects(id))),
                    categories: Arc::new(move |id| Ok(categories.categories(id))),
                    abnormal_data: Arc::new(move |id| (abnormal.abnormal)(id)),
                    passives: Arc::new(move || {
                        passives
                            .core()
                            .expect("PR core must be bound before effects run")
                            .passives()
                    }),
                    enabled: Arc::new(move || {
                        enabled.settings.flag("enabled")
                            && enabled.tables.count() != 0
                    }),
                },
            )?;
            bindings
                .effects
                .set(Arc::downgrade(&effects))
                .map_err(|_| anyhow::anyhow!("Duplicate effects binding"))?;
            {
                let typed_eff = Arc::downgrade(&effects);
                core.bind_typed_effects(Arc::new(move |id| {
                    typed_eff
                        .upgrade()
                        .context("Prediction effects binding is unavailable")?
                        .applied_typed(id)
                }));
                let shared_eff = Arc::downgrade(&effects);
                core.bind_shared_effects(Arc::new(move |id| {
                    shared_eff
                        .upgrade()
                        .context("Prediction effects binding is unavailable")?
                        .applied_shared(id)
                }));
                let speed_eff = Arc::downgrade(&effects);
                let speed_tables = tables.clone();
                let speed_lib = library.clone();
                let speed_patch = dispatch.major_patch_version;
                core.bind_speed_typed(Arc::new(move |id| {
                    let effects = speed_eff
                        .upgrade()
                        .context("Prediction effects binding is unavailable")?;
                    let raw_job = speed_lib.job();
                    let job = if raw_job == u32::MAX { 0 } else { raw_job };
                    Evaluate::speed_for(
                        &speed_tables,
                        &effects,
                        speed_patch,
                        job,
                        speed_lib.aspd(),
                        id,
                    )
                }));
            }
            effects.bind_gunner_data(
                data.passivity.clone(),
                data.crystal_passivities.clone(),
                data.item_passivities.clone(),
            );
            {
                let passives_core = Arc::downgrade(&core);
                let passives_set_core = Arc::downgrade(&core);
                let key_core = Arc::downgrade(&core);
                let key_tables = tables.clone();
                let key_data = data.clone();
                effects.bind_fast_cache(
                    Arc::new(move || {
                        passives_core
                            .upgrade()
                            .map(|core| core.passives_shared())
                            .unwrap_or_else(|| Arc::new(serde_json::json!({})))
                    }),
                    Arc::new(move || {
                        passives_set_core
                            .upgrade()
                            .map(|core| core.passives_set_shared())
                            .unwrap_or_else(|| Arc::new(std::collections::HashSet::new()))
                    }),
                    tables.clone(),
                    Arc::new(move || {
                        let core = key_core.upgrade()?;
                        let ready_bit = if (key_data.ready)() { 1u64 << 48 } else { 0 };
                        Some((
                            core.passives_version(),
                            key_tables.version() | ready_bit,
                        ))
                    }),
                );
            }
            {
                let cooldown_core = Arc::downgrade(&core);
                let _ = bindings.cooldown_fn.set(Arc::new(move |id, original| {
                    cooldown_core
                        .upgrade()
                        .context("Prediction core binding is unavailable")?
                        .is_on_cooldown(id, original)
                }));
                let kd_library = library.clone();
                let kd_data = data.clone();
                let _ = bindings.knockdown_fn.set(Arc::new(move |id| {
                    (kd_data.knockdown)(kd_library.job(), id)
                }));
                let cc_core = Arc::downgrade(&core);
                let cc_effects = Arc::downgrade(&effects);
                let cc_tables = tables.clone();
                let cc_library = library.clone();
                let cc_data = data.clone();
                let _ = bindings.crowd_control_fn.set(Arc::new(move |id| {
                    let crowd = cc_core
                        .upgrade()
                        .context("Prediction core binding is unavailable")?;
                    let effects = cc_effects
                        .upgrade()
                        .context("Prediction effects binding is unavailable")?;
                    let kind = cc_tables.type_id(id);
                    let abnorm_cc = if effects.has_active_abnormalities() {
                        let derived = effects.derived();
                        if kind == 27 {
                            derived.cc_retaliate
                        } else {
                            derived.cc_normal
                        }
                    } else {
                        Ok(0)
                    };
                    if let Err(msg) = abnorm_cc {
                        return Err(anyhow::anyhow!(msg));
                    }
                    if let Ok(code) = abnorm_cc {
                        if code != 0 {
                            return Ok(code);
                        }
                    }
                    let job = cc_library.job();
                    let active = crowd.action_snap().last_stage_skill;
                    crowd.crowd_control_fast(kind, abnorm_cc, (cc_data.knockdown)(job, active))
                }));
            }
            let owner = runtime.load("ping-remover-legacy/command", parent.scope.clone())?;
            owners.push(owner.clone());
            let commands = Commands::install(runtime, &owner, dispatch, chat.clone(), prefix)?;
            commands.settings(settings.clone());
            let owner = runtime.load("ping-remover-legacy/skills", parent.scope.clone())?;
            owners.push(owner.clone());
            let ready = data.clone();
            let user = data.clone();
            let errors = data.clone();
            let logger = chat.clone();
            let skills = SkillManager::install(
                root,
                tables.clone(),
                library.clone(),
                Data {
                    ready: Arc::new(move || (ready.ready)()),
                    user: Arc::new(move |id| (user.user)(id)),
                    error: Arc::new(move || (errors.error)()),
                },
                templates,
                runtime,
                &owner,
                dispatch,
                Arc::new(move |message| logger.log(message)),
            )?;
            let owner =
                runtime.load("ping-remover-legacy/table-overrides", parent.scope.clone())?;
            owners.push(owner.clone());
            let changed = tables.clone();
            let player = library.clone();
            let menma = bindings.policies.menma;
            runtime.on(&owner, "prediction.skills.loaded", false, move |_, _, _| {
                let job = player.player_shared()["job"]
                    .as_f64()
                    .context("Missing class for table overrides")? as u32;
                super::skills::overrides::apply(&changed, job, menma)
            })?;
            Ok((tables, core, effects, skills, settings, commands, bindings))
        })();
        match result {
            Ok((tables, core, effects, skills, settings, commands, bindings)) => {
                let kernel = Arc::new(Self {
                    tables,
                    core,
                    effects,
                    skills,
                    settings,
                    commands,
                    library,
                    model,
                    ping,
                    wall,
                    bindings,
                    owners,
                    runtime: runtime.clone(),
                });
                let weak = Arc::downgrade(&kernel);
                kernel.core.bind_enabled(Arc::new(move || {
                    weak.upgrade()
                        .is_some_and(|kernel| kernel.enabled(None).unwrap_or(false))
                }));
                Ok(kernel)
            }
            Err(error) => {
                for owner in owners.iter().rev() {
                    runtime.unload(owner, dispatch);
                }
                Err(error)
            }
        }
    }
    pub fn frame(&self) -> Result<Frame> {
        self.bindings.frame()
    }
    pub fn record(&self, table: &str, key: &str) -> Option<Value> {
        (self.bindings.data.record)(table, key)
    }
    pub fn record_shared(&self, table: &str, key: &str) -> Option<Arc<Value>> {
        (self.bindings.data.record_shared)(table, key)
    }
    pub fn npc_info(&self, zone: u32, template: u32) -> Option<super::data::PrNpcInfo> {
        (self.bindings.data.npc)(zone, template)
    }
    pub fn is_knockdown(&self, skill: u32) -> bool {
        (self.bindings.data.knockdown)(self.library.job(), skill)
    }
    pub fn enabled(&self, skill: Option<u32>) -> Result<bool> {
        if !self.settings.flag("enabled") || self.tables.count() == 0 {
            return Ok(false);
        }
        let Some(skill) = skill else { return Ok(true) };
        let job = self.library.job();
        if matches!((job, skill / 10000), (10, 17) | (8, 15)) {
            return Ok(false);
        }
        Ok(!self.tables.disabled(skill) && self.tables.typed(skill).is_some())
    }
    pub fn can_cast(&self) -> bool {
        !self.model.me.mounted()
    }
    pub fn packet_buffer(&self, extra: f64) -> f64 {
        let (ping, jitter) = self.ping.values();
        ping + jitter + 100. + extra
    }
    pub fn hydrate_if_logged_in(&self, dispatch: &mut Dispatch) -> Result<()> {
        if self.library.game_id() == u64::MAX {
            return Ok(());
        }
        self.core.seed_position_from_library();
        self.core.start_position()?;
        self.effects.armor_rolls();
        self.skills.refresh(dispatch)?;
        Ok(())
    }
    pub fn poll(&self, dispatch: &mut Dispatch) -> Result<()> {
        self.skills.poll(dispatch)
    }
    pub fn close(&self, dispatch: &mut Dispatch) -> Result<()> {
        self.skills.close();
        for owner in self.owners.iter().rev() {
            self.runtime.clone().unload(owner, dispatch);
        }
        self.settings.save()?;
        Ok(())
    }
}
