use crate::ID;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering},
        Arc,
    },
};
use toolbox_plugin::{
    chat::Chat,
    game_model::Model,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
    Dispatch, FieldValue, HookOptions, Name,
};

const CLASS_NONE: u8 = 0;
const CLASS_SORCERER: u8 = 1;
const CLASS_ARCHER: u8 = 2;

const SORC_FUSION_SKILL_ID: u32 = 360_600;
const SORC_MAX_COUNT: u32 = 10;
const SORC_BANNER_COUNT: u32 = 7;
const SORC_RESET_GROUP: u32 = 34;

const ARCHER_COUNT_SKILL_ID: u32 = 80_611;
const ARCHER_MAX_COUNT: u32 = 20;
const ARCHER_RESET_SKILL_ID: u32 = 350_130;

const FONT_ARRAY: [&str; 20] = [
    "#ffb3b3", "#ffc6b3", "#ffd9b3", "#ffecb3", "#ffffb3", "#d9ffb3", "#b3ffb3", "#b3ffff",
    "#b3b3ff", "#ecb3ff", "#ecb3ff", "#ecb3ff", "#ecb3ff", "#ecb3ff", "#ecb3ff", "#ffb3b3",
    "#ffc6b3", "#ffd9b3", "#ffecb3", "#ffffb3",
];

struct FusionCounter {
    fusion_count: AtomicU32,
    class: AtomicU8,
    template_id: AtomicU32,
    enabled: AtomicBool,
    inchat: AtomicBool,
    popup: AtomicBool,
    last_settings_rev: AtomicU64,
    settings: Arc<Settings>,
    model: Arc<Model>,
    chat: Arc<Chat>,
    prefix: String,
    runtime: Runtime,
}

impl FusionCounter {
    fn refresh_character(&self) {
        let me = self.model.me.snapshot();
        let class = match me["class"].as_str() {
            Some("sorcerer") => CLASS_SORCERER,
            Some("archer") => CLASS_ARCHER,
            _ => CLASS_NONE,
        };
        let template_id = me["templateId"].as_u64().unwrap_or(0) as u32;
        self.class.store(class, Ordering::Release);
        self.template_id.store(template_id, Ordering::Release);
    }

    fn sync_settings(&self) {
        let rev = self.settings.revision();
        if self.last_settings_rev.swap(rev, Ordering::AcqRel) == rev {
            return;
        }
        let data = self.settings.data_shared();
        self.enabled
            .store(toolbox_plugin::settings::truthy(&data["enabled"]), Ordering::Release);
        self.inchat
            .store(toolbox_plugin::settings::truthy(&data["inchat"]), Ordering::Release);
        self.popup
            .store(toolbox_plugin::settings::truthy(&data["popup"]), Ordering::Release);
    }

    fn send_dungeon_message(&self, dispatch: &mut Dispatch, message: String) -> Result<()> {
        let fields = BTreeMap::from([
            (Name::from("message"), FieldValue::String(message)),
            (Name::from("type"), FieldValue::UInt32(51)),
            (Name::from("chat"), FieldValue::Bool(false)),
            (Name::from("channel"), FieldValue::UInt32(0)),
        ]);
        dispatch.write_message(false, "S_DUNGEON_EVENT_MESSAGE", Some(2), &fields)?;
        Ok(())
    }

    fn send_notification(
        &self,
        dispatch: &mut Dispatch,
        count: u32,
        max_count: u32,
        skill_id: u32,
    ) -> Result<()> {
        let color_index = (count.saturating_sub(1) as usize).min(FONT_ARRAY.len() - 1);
        let color = FONT_ARRAY[color_index];
        let count_text = if count != max_count {
            format!("{count}/{max_count}")
        } else {
            "perfect!".to_owned()
        };

        if self.inchat.load(Ordering::Acquire) {
            // `None` prefix matches JS `d.command.base.message(false, ...)`.
            self.chat.message(
                dispatch,
                None,
                &format!("<font color='{color}'>[Count] {count_text}</font>"),
            )?;
        }

        if self.popup.load(Ordering::Acquire) {
            let template_id = self.template_id.load(Ordering::Acquire);
            self.send_dungeon_message(
                dispatch,
                format!(
                    r#"<img src="img://skill__0__{template_id}__{skill_id}" width="48" height="48" vspace="-24"/><font size="24" color="{color}">&nbsp;{count_text}</font>"#
                ),
            )?;
        }
        Ok(())
    }

    fn on_action_stage(&self, dispatch: &mut Dispatch, game_id: u64, skill_id: u32) -> Result<()> {
        if !self.enabled.load(Ordering::Acquire) || !self.model.me.is(game_id) {
            return Ok(());
        }
        match self.class.load(Ordering::Acquire) {
            CLASS_SORCERER if skill_id == SORC_FUSION_SKILL_ID => {
                let count = self.fusion_count.fetch_add(1, Ordering::AcqRel) + 1;
                if count == SORC_BANNER_COUNT {
                    self.send_dungeon_message(
                        dispatch,
                        r##"<font size="60" color="#9589F2"> </font>"##.to_owned(),
                    )?;
                }
                self.send_notification(dispatch, count, SORC_MAX_COUNT, SORC_FUSION_SKILL_ID)?;
            }
            CLASS_ARCHER if skill_id == ARCHER_COUNT_SKILL_ID => {
                let count = self.fusion_count.fetch_add(1, Ordering::AcqRel) + 1;
                self.send_notification(dispatch, count, ARCHER_MAX_COUNT, ARCHER_COUNT_SKILL_ID)?;
            }
            _ => {}
        }
        Ok(())
    }

    #[inline]
    fn on_start_skill(&self, skill_id: u32) {
        if !self.enabled.load(Ordering::Acquire) {
            return;
        }
        match self.class.load(Ordering::Acquire) {
            CLASS_SORCERER if skill_id / 10_000 == SORC_RESET_GROUP => {
                self.fusion_count.store(0, Ordering::Release);
            }
            CLASS_ARCHER if skill_id == ARCHER_RESET_SKILL_ID => {
                self.fusion_count.store(0, Ordering::Release);
            }
            _ => {}
        }
    }

    fn command(&self, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        match args.first().map(String::as_str) {
            None => {
                let next = self.settings.toggle("enabled", true)?;
                self.enabled.store(next, Ordering::Release);
                self.last_settings_rev
                    .store(self.settings.revision(), Ordering::Release);
                self.chat.message(
                    dispatch,
                    Some(&self.prefix),
                    if next { "enabled" } else { "disabled" },
                )?;
            }
            Some("inchat" | "chat") => {
                let next = self.settings.toggle("inchat", true)?;
                self.inchat.store(next, Ordering::Release);
                self.last_settings_rev
                    .store(self.settings.revision(), Ordering::Release);
                self.chat.message(
                    dispatch,
                    Some(&self.prefix),
                    if next {
                        "chat log enabled"
                    } else {
                        "chat log disabled"
                    },
                )?;
            }
            Some("popup") => {
                let next = self.settings.toggle("popup", true)?;
                self.popup.store(next, Ordering::Release);
                self.last_settings_rev
                    .store(self.settings.revision(), Ordering::Release);
                self.chat.message(
                    dispatch,
                    Some(&self.prefix),
                    if next {
                        "popup enabled"
                    } else {
                        "popup disabled"
                    },
                )?;
            }
            _ => {}
        }
        Ok(())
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
        .context("sorc-fusion-counter requires native game state")?;
    let settings = services.settings.get(ID)?;
    let initial_rev = settings.revision();
    let data = settings.data_shared();

    let this = Arc::new(FusionCounter {
        fusion_count: AtomicU32::new(0),
        class: AtomicU8::new(CLASS_NONE),
        template_id: AtomicU32::new(0),
        enabled: AtomicBool::new(toolbox_plugin::settings::truthy(&data["enabled"])),
        inchat: AtomicBool::new(toolbox_plugin::settings::truthy(&data["inchat"])),
        popup: AtomicBool::new(toolbox_plugin::settings::truthy(&data["popup"])),
        last_settings_rev: AtomicU64::new(initial_rev),
        settings: settings.clone(),
        model,
        chat,
        prefix: services.label(ID, "sorc-fusion-counter"),
        runtime: runtime.clone(),
    });
    this.refresh_character();

    for signal in ["game.enter_game", "game.me.change_template"] {
        let weak = Arc::downgrade(&this);
        runtime.on(owner, signal, false, move |_, _, _| {
            if let Some(this) = weak.upgrade() {
                this.refresh_character();
            }
            Ok(())
        })?;
    }

    let weak = Arc::downgrade(&this);
    runtime.on(owner, "game.leave_game", false, move |_, _, _| {
        if let Some(this) = weak.upgrade() {
            this.class.store(CLASS_NONE, Ordering::Release);
            this.fusion_count.store(0, Ordering::Release);
        }
        Ok(())
    })?;

    let hook_opts = HookOptions {
        order: -9_999_999.0,
        ..Default::default()
    };

    // S_ACTION_STAGE (latest version): zero-allocation flat read of gameId and skill.
    let stage_ver = dispatch.latest_version("S_ACTION_STAGE")?;
    let stage_layout = dispatch
        .flat_layout("S_ACTION_STAGE", Some(stage_ver))
        .ok()
        .flatten();
    let f_stage_gid = stage_layout.as_ref().and_then(|l| l.field("gameId"));
    let f_stage_skill = stage_layout.as_ref().and_then(|l| l.field("skill"));
    let weak = Arc::downgrade(&this);
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "S_ACTION_STAGE",
        stage_ver,
        hook_opts,
        move |dispatch, view, _, _| {
            let Some(this) = weak.upgrade() else {
                return None;
            };
            if !this.enabled.load(Ordering::Acquire)
                || this.class.load(Ordering::Acquire) == CLASS_NONE
            {
                return None;
            }
            if let (Some(f_gid), Some(f_skill), Some(reader)) =
                (f_stage_gid, f_stage_skill, view.flat())
            {
                let gid = reader.read_u64(f_gid).unwrap_or(0);
                if !this.model.me.is(gid) {
                    return None;
                }
                if let Some(skill) = reader.read_skill(f_skill) {
                    if let Err(error) = this.on_action_stage(dispatch, gid, skill.id) {
                        this.runtime
                            .record_error(format!("sorc-fusion-counter: {error:#}"));
                    }
                    return None;
                }
            }
            if let Ok(event) = view.parsed(dispatch) {
                let gid = event.get("gameId").and_then(FieldValue::as_u64).unwrap_or(0);
                if let Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) = event.get("skill")
                {
                    if let Err(error) = this.on_action_stage(dispatch, gid, s.id) {
                        this.runtime
                            .record_error(format!("sorc-fusion-counter: {error:#}"));
                    }
                }
            }
            None
        },
    )?;

    // C_START_SKILL (latest version): zero-allocation flat read of skill.
    let start_ver = dispatch.latest_version("C_START_SKILL")?;
    let start_layout = dispatch
        .flat_layout("C_START_SKILL", Some(start_ver))
        .ok()
        .flatten();
    let f_start_skill = start_layout.as_ref().and_then(|l| l.field("skill"));
    let weak = Arc::downgrade(&this);
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "C_START_SKILL",
        start_ver,
        hook_opts,
        move |dispatch, view, _, _| {
            let Some(this) = weak.upgrade() else {
                return None;
            };
            if !this.enabled.load(Ordering::Acquire)
                || this.class.load(Ordering::Acquire) == CLASS_NONE
            {
                return None;
            }
            if let (Some(f_skill), Some(reader)) = (f_start_skill, view.flat()) {
                if let Some(skill) = reader.read_skill(f_skill) {
                    this.on_start_skill(skill.id);
                    return None;
                }
            }
            if let Ok(event) = view.parsed(dispatch) {
                if let Some(FieldValue::SkillId(s) | FieldValue::SkillId32(s)) = event.get("skill")
                {
                    this.on_start_skill(s.id);
                }
            }
            None
        },
    )?;

    let weak = Arc::downgrade(&this);
    runtime.register_command(owner, &["sfc"], move |_, dispatch, args| {
        if let Some(this) = weak.upgrade() {
            this.command(dispatch, args)?;
        }
        Ok(Value::Null)
    })?;

    let polled = this.clone();
    let saved = this.clone();
    let restored = this;
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: true,
        cleanup: None,
        poll: Some(Arc::new(move |_| {
            polled.sync_settings();
            Ok(())
        })),
        save_state: Some(Arc::new(move || {
            json!({"fusion_count": saved.fusion_count.load(Ordering::Acquire)})
        })),
        restore_state: Some(Arc::new(move |value| {
            let count = value["fusion_count"].as_u64().unwrap_or(0) as u32;
            restored.fusion_count.store(count, Ordering::Release);
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::AtomicU64, Mutex};
    use toolbox_core::{PaddingTable, ProtocolCatalog};
    use toolbox_native::{
        chat::Chat as NativeChat,
        client_data::ClientData,
        game::GameState as NativeGameState,
        game_model::Model as NativeModel,
        plugins::host,
        ports::{Services as NativeServices, Shared},
        query::Broker,
        runtime::{Runtime as NativeRuntime, Scope},
        settings::Bank,
    };

    struct Harness {
        _root: tempfile::TempDir,
        runtime: NativeRuntime,
        dispatch: toolbox_core::Dispatch,
        bank: Arc<Bank>,
        _port: Port,
        now: Arc<AtomicU64>,
    }

    impl Harness {
        fn new(class_name: &str, template_id: u32, inchat: bool, popup: bool) -> Self {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path().join("modules/sorc-fusion-counter");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("config.json"),
                json!({"version": 1, "data": {"enabled": true, "inchat": inchat, "popup": popup}})
                    .to_string(),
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
                                "id": template_id,
                                "class": class_name,
                                "race": "human",
                                "gender": "female"
                            }
                        }]
                    }),
                )
                .unwrap();
            data.poll().unwrap();

            let model = NativeModel::install(data, &mut runtime, &gs_owner, &mut dispatch, clock.clone()).unwrap();
            let owner = runtime.load(ID, Scope::Network(1)).unwrap();
            let native_services = NativeServices {
                shared: Arc::new(Shared::default()),
                wake: Default::default(),
                ping: Default::default(),
                tcp_stats: Default::default(),
                library: Default::default(),
                publisher: "eme".into(),
                game,
                model: Some(model),
                client: None,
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
                _port: port,
                now,
            };
            h.send_packet("S_LOGIN", 14, json!({"gameId": 10u64, "templateId": template_id}));
            h.send_packet("S_SPAWN_ME", 3, json!({"gameId": 10u64, "alive": true}));
            let now = h.now.fetch_add(2_100, Ordering::AcqRel) + 2_100;
            h.runtime.advance(&mut h.dispatch, now).unwrap();
            h.dispatch.emitted_packets.clear();
            h
        }

        fn send_packet(&mut self, name: &str, version: u32, data: Value) {
            let fields = toolbox_plugin::host::packet::event(&mut self.dispatch, name, version, &data).unwrap();
            let bytes = self.dispatch.write_packet_bytes(name, Some(version), &fields).unwrap();
            self.dispatch.handle(bytes, name.starts_with("S_"), false).unwrap();
            let now = self.now.load(Ordering::Acquire);
            self.runtime.advance(&mut self.dispatch, now).unwrap();
        }

        fn popups(&mut self) -> Vec<String> {
            let code = self.dispatch.opcode_for_name("S_DUNGEON_EVENT_MESSAGE").unwrap();
            let raw: Vec<Vec<u8>> = self
                .dispatch
                .emitted_packets
                .iter()
                .filter(|p| p.opcode == code)
                .map(|p| p.data.clone())
                .collect();
            raw.into_iter()
                .map(|bytes| {
                    let pkt = self
                        .dispatch
                        .parse_packet("S_DUNGEON_EVENT_MESSAGE", Some(2), &bytes)
                        .unwrap();
                    match pkt.get("message") {
                        Some(FieldValue::String(s)) => s.clone(),
                        _ => String::new(),
                    }
                })
                .collect()
        }

        fn chats(&mut self) -> Vec<String> {
            let code = self.dispatch.opcode_for_name("S_PRIVATE_CHAT").unwrap();
            let raw: Vec<Vec<u8>> = self
                .dispatch
                .emitted_packets
                .iter()
                .filter(|p| p.opcode == code)
                .map(|p| p.data.clone())
                .collect();
            raw.into_iter()
                .map(|bytes| {
                    let pkt = self
                        .dispatch
                        .parse_packet("S_PRIVATE_CHAT", Some(1), &bytes)
                        .unwrap();
                    match pkt.get("message") {
                        Some(FieldValue::String(s)) => s.clone(),
                        _ => String::new(),
                    }
                })
                .collect()
        }
    }

    #[test]
    fn sorcerer_counts_up_to_perfect_emits_7th_banner_and_resets_on_manaboost() {
        let mut h = Harness::new("sorcerer", 10105, true, true);

        // Other player's cast is ignored.
        h.send_packet("S_ACTION_STAGE", 9, json!({"gameId": 99u64, "skill": {"id": 360600, "type": 1}}));
        assert!(h.popups().is_empty() && h.chats().is_empty());

        for _ in 0..10 {
            h.send_packet("S_ACTION_STAGE", 9, json!({"gameId": 10u64, "skill": {"id": 360600, "type": 1}}));
        }
        let chats = h.chats();
        assert_eq!(chats.len(), 10);
        // Unprefixed chat output matches `d.command.base.message(false, ...)`.
        assert_eq!(chats[0], " <font color='#ffb3b3'>[Count] 1/10</font>");
        assert_eq!(chats[9], " <font color='#ecb3ff'>[Count] perfect!</font>");

        // 10 popups + 1 extra banner on the 7th cast = 11 dungeon event messages.
        let popups = h.popups();
        assert_eq!(popups.len(), 11);
        assert_eq!(popups[6], r##"<font size="60" color="#9589F2"> </font>"##);
        assert!(popups[0].contains("img://skill__0__10105__360600"));
        assert!(popups[10].contains("&nbsp;perfect!"));

        // Mana Boost (34xxxx) resets counter back to 0.
        h.dispatch.emitted_packets.clear();
        h.send_packet("C_START_SKILL", 7, json!({"skill": {"id": 340200, "type": 1}}));
        h.send_packet("S_ACTION_STAGE", 9, json!({"gameId": 10u64, "skill": {"id": 360600, "type": 1}}));
        assert_eq!(h.chats(), vec![" <font color='#ffb3b3'>[Count] 1/10</font>"]);
    }

    #[test]
    fn archer_counts_up_to_20_and_resets_on_350130() {
        let mut h = Harness::new("archer", 10106, true, true);
        for _ in 0..20 {
            h.send_packet("S_ACTION_STAGE", 9, json!({"gameId": 10u64, "skill": {"id": 80611, "type": 1}}));
        }
        let chats = h.chats();
        assert_eq!(chats.len(), 20);
        assert_eq!(chats[0], " <font color='#ffb3b3'>[Count] 1/20</font>");
        assert_eq!(chats[19], " <font color='#ffffb3'>[Count] perfect!</font>");
        // Archer does not emit the Sorcerer 7th-cast banner -> exactly 20 popups.
        assert_eq!(h.popups().len(), 20);
        assert!(h.popups()[0].contains("img://skill__0__10106__80611"));

        h.dispatch.emitted_packets.clear();
        h.send_packet("C_START_SKILL", 7, json!({"skill": {"id": 350130, "type": 1}}));
        h.send_packet("S_ACTION_STAGE", 9, json!({"gameId": 10u64, "skill": {"id": 80611, "type": 1}}));
        assert_eq!(h.chats(), vec![" <font color='#ffb3b3'>[Count] 1/20</font>"]);
    }

    #[test]
    fn sfc_commands_toggle_all_settings() {
        let mut h = Harness::new("sorcerer", 10105, false, true);
        h.runtime.execute(&mut h.dispatch, &["sfc".into(), "chat".into()]).unwrap();
        assert_eq!(h.bank.get(ID).unwrap().data()["inchat"], json!(true));
        h.runtime.execute(&mut h.dispatch, &["sfc".into(), "inchat".into()]).unwrap();
        assert_eq!(h.bank.get(ID).unwrap().data()["inchat"], json!(false));
        h.runtime.execute(&mut h.dispatch, &["sfc".into(), "popup".into()]).unwrap();
        assert_eq!(h.bank.get(ID).unwrap().data()["popup"], json!(false));
        h.runtime.execute(&mut h.dispatch, &["sfc".into()]).unwrap();
        assert_eq!(h.bank.get(ID).unwrap().data()["enabled"], json!(false));
    }
}
