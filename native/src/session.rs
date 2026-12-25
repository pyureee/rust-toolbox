//! Native network-module composition and owned teardown.
use crate::{
    chat::Chat,
    connection::GameConnection,
    ports::{Manager, Millis},
    profile::Profile,
    transport::ConnectionHandler,
};
use anyhow::Result;
use std::{
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use toolbox_core::{FieldValue, HookFilter, HookOptions, ParsedHookOutcome, ProxyConnection};
static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);
/// Tells the part of Toolbox inside the game how the camera may shake.
pub type ShakeCamera = Arc<dyn Fn(serde_json::Value) -> Result<()> + Send + Sync>;
#[derive(Clone)]
pub struct ClientServices {
    pub shared: Option<Arc<crate::ports::Shared>>,
    pub game_pid: u32,
    pub input: Option<Arc<dyn crate::input::Factory>>,
    /// Stands in for the internet in tests.
    pub web: Option<Arc<dyn toolbox_plugin::web::Web>>,
    pub external: Option<crate::external::Connection>,
    pub client_id: u64,
    pub server_id: serde_json::Value,
    pub server_name: String,
    pub language: String,
    pub queries: Arc<crate::query::Broker>,
    pub data: Option<Arc<crate::client_data::ClientData>>,
    pub settings: Arc<crate::settings::Bank>,
    pub random: crate::random::Random,
}
struct CompactOnDrop;
impl Drop for CompactOnDrop {
    fn drop(&mut self) {
        crate::compact_heap();
    }
}
pub struct ModSession {
    session_id: u64,
    pub shared: Arc<crate::ports::Shared>,
    wake: crate::transport::WakeSlot,
    bank: Arc<crate::settings::Bank>,
    pub ping: Arc<std::sync::Mutex<Option<Arc<crate::ping::Ping>>>>,
    tcp_stats: Arc<std::sync::Mutex<crate::tcp_stats::Sampler>>,
    pub library: Arc<std::sync::Mutex<Option<Arc<crate::library_state::Library>>>>,
    base: GameConnection,
    chat: Arc<Chat>,
    manager: Arc<Manager>,
    clock: Millis,
    pub model: Option<Arc<crate::game_model::Model>>,
    // Dropped last so the Windows process heap compacts after all session state is freed.
    _compact_on_drop: CompactOnDrop,
}
impl ModSession {
    pub fn new(
        root: &Path,
        profile: &Profile,
        connection: ProxyConnection,
        shake: ShakeCamera,
        publisher: &str,
        environment: &str,
    ) -> Result<Self> {
        let start = Instant::now();
        let clock: Millis = Arc::new(move || start.elapsed().as_millis() as u64);
        let wall: Millis = Arc::new(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64
        });
        Self::construct(
            root,
            profile,
            connection,
            shake,
            publisher,
            environment,
            clock,
            wall,
            None,
        )
    }
    pub fn new_with_services(
        root: &Path,
        profile: &Profile,
        connection: ProxyConnection,
        shake: ShakeCamera,
        publisher: &str,
        environment: &str,
        services: ClientServices,
    ) -> Result<Self> {
        let start = Instant::now();
        let clock: Millis = Arc::new(move || start.elapsed().as_millis() as u64);
        let wall: Millis = Arc::new(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64
        });
        Self::construct(
            root,
            profile,
            connection,
            shake,
            publisher,
            environment,
            clock,
            wall,
            Some(services),
        )
    }
    pub fn with_clock(
        root: &Path,
        profile: &Profile,
        connection: ProxyConnection,
        shake: ShakeCamera,
        publisher: &str,
        environment: &str,
        clock: Millis,
        wall: Millis,
    ) -> Result<Self> {
        Self::construct(
            root,
            profile,
            connection,
            shake,
            publisher,
            environment,
            clock,
            wall,
            None,
        )
    }
    pub fn with_clock_services(
        root: &Path,
        profile: &Profile,
        connection: ProxyConnection,
        shake: ShakeCamera,
        publisher: &str,
        environment: &str,
        clock: Millis,
        wall: Millis,
        services: ClientServices,
    ) -> Result<Self> {
        Self::construct(
            root,
            profile,
            connection,
            shake,
            publisher,
            environment,
            clock,
            wall,
            Some(services),
        )
    }
    fn construct(
        root: &Path,
        profile: &Profile,
        connection: ProxyConnection,
        shake: ShakeCamera,
        publisher: &str,
        environment: &str,
        clock: Millis,
        wall: Millis,
        services: Option<ClientServices>,
    ) -> Result<Self> {
        let mut base = GameConnection::new(connection, Arc::new(Instant::now))?;
        let mut runtime = base.runtime.clone();
        runtime.set_clock(clock.clone());
        let game = runtime
            .owner("tera-game-state", &crate::runtime::Scope::Network(1))
            .ok_or_else(|| anyhow::anyhow!("Root game-state owner is missing"))?;
        runtime.on(&game, crate::camera_control::SHAKE, false, move |_, _, how| shake(how.clone()))?;
        let model = if profile
            .modules
            .iter()
            .any(|module| module.enabled && module.id == "tera-game-state")
        {
            let data = services
                .as_ref()
                .and_then(|services| services.data.clone())
                .ok_or_else(|| anyhow::anyhow!("Native client data provider is unavailable"))?;
            let owner = runtime
                .owner("tera-game-state", &crate::runtime::Scope::Network(1))
                .ok_or_else(|| anyhow::anyhow!("Root game-state owner is missing"))?;
            let model = crate::game_model::Model::install(
                data,
                &mut runtime,
                &owner,
                base.dispatch_mut(),
                wall.clone(),
            )?;
            *model.me.server_id.lock().unwrap() = services
                .as_ref()
                .map(|services| services.server_id.clone())
                .unwrap_or(serde_json::Value::Null);
            Some(model)
        } else {
            None
        };
        let bank = services
            .as_ref()
            .map(|services| services.settings.clone())
            .unwrap_or_else(|| crate::settings::Bank::new(root));
        let settings = bank.get("command")?;
        let chat = Chat::install(
            &mut runtime,
            base.dispatch_mut(),
            settings,
            publisher,
            environment,
        )?;
        let library = Arc::new(std::sync::Mutex::new(None));
        let wake = Arc::new(std::sync::Mutex::new(None));
        let ping = Arc::new(std::sync::Mutex::new(None));
        let tcp_stats = Arc::new(std::sync::Mutex::new(crate::tcp_stats::Sampler::default()));
        let shared = services
            .as_ref()
            .and_then(|client| client.shared.clone())
            .unwrap_or_default();
        let session_id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
        {
            let options = HookOptions {
                order: -9998.0,
                filter: HookFilter {
                    fake: Some(false),
                    modified: None,
                    silenced: None,
                    incoming: Some(true),
                },
                once: false,
            };
            let dispatch = base.dispatch_mut();
            let login_version = if dispatch.major_patch_version >= 114 { 15 } else { 14 };
            let mut class_hooks = vec![("S_LOGIN", login_version)];
            if dispatch.major_patch_version >= 99 {
                class_hooks.push(("TTB_S_CHANGE_HERO", 1));
            }
            for (name, version) in class_hooks {
                if dispatch.opcode_for_name(name).is_some()
                    && dispatch.get_compiled_definition(name, Some(version)).is_ok()
                {
                    let shared = shared.clone();
                    runtime.hook_parsed(&game, dispatch, name, version, options, move |_, packet, _, _| {
                        if let Some(job) = packet
                            .get("templateId")
                            .and_then(FieldValue::as_u64)
                            .and_then(|tpl| tpl.checked_sub(10101))
                            .map(|offset| (offset % 100) as u32)
                        {
                            shared.set_logged_in_job(session_id, job);
                        }
                        ParsedHookOutcome::Pass
                    })?;
                }
            }
            for name in ["S_RETURN_TO_LOBBY", "S_EXIT"] {
                if dispatch.opcode_for_name(name).is_some() {
                    let shared = shared.clone();
                    runtime.hook_event(&game, dispatch, name, options, move |_, _| {
                        shared.clear_logged_in_job(session_id);
                        None
                    })?;
                }
            }
        }
        let available = profile
            .modules
            .iter()
            .map(|module| module.id.clone())
            .collect();
        let manager = Manager::new(
            root,
            available,
            profile
                .modules
                .iter()
                .map(|module| (module.id.clone(), module.dependencies.clone()))
                .collect(),
            runtime.clone(),
            chat.clone(),
            wall,
            crate::ports::Services {
                shared: shared.clone(),
                wake: wake.clone(),
                ping: ping.clone(),
                tcp_stats: tcp_stats.clone(),
                library: library.clone(),
                publisher: publisher.into(),
                game: base.game.clone(),
                model: model.clone(),
                client: services.clone(),
                settings: bank.clone(),
                random: services
                    .as_ref()
                    .map(|services| services.random.clone())
                    .unwrap_or_else(crate::random::system),
                labels: profile
                    .modules
                    .iter()
                    .map(|module| (module.id.clone(), module.command_prefix.clone()))
                    .collect(),
                reloadable: profile
                    .modules
                    .iter()
                    .filter(|module| module.reloadable)
                    .map(|module| module.id.clone())
                    .collect(),
                lancer_blocks_predicted: Default::default(),
                ping_cache: Default::default(),
            },
        );
        let weak = Arc::downgrade(&manager);
        chat.set_windows(&bank);
        chat.set_control(Arc::new(move |action, name, dispatch| {
            weak.upgrade()
                .map(|manager| manager.control(action, name, dispatch))
                .unwrap_or(Ok(false))
        }));
        if profile
            .modules
            .iter()
            .any(|module| module.enabled && module.id == "library")
        {
            manager.load("library", base.dispatch_mut())?;
        }
        let emulator = bank.emulator();
        for module in profile.modules.iter().filter(|module| {
            crate::plugins::emulators::is_on(module, emulator)
                && !matches!(
                    module.id.as_str(),
                    "command" | "tera-game-state" | "library"
                )
        }) {
            match manager.load(&module.id, base.dispatch_mut()) {
                // A mod without its downloaded files must not keep the others from working.
                Err(error) if crate::plugins::is_plugin(&module.id) || module.id == "shinra-meter-asura" => {
                    let message = format!("[mods] {} is off for now: {error:#}", crate::ports::label(&module.id));
                    chat.log(&message);
                    runtime.record_error(message);
                }
                result => {
                    result?;
                }
            }
        }
        // Dynamic Day is available as a live cosmetic setting. A legacy
        // profile's disabled flag must not require restarting the launcher.
        if profile.modules.iter().any(|module| module.id == "dynamic-day" && !module.enabled) {
            if let Err(error) = manager.load("dynamic-day", base.dispatch_mut()) {
                // Only someone who uses the effect wants to hear that its file is missing.
                if bank.get("dynamic-day").is_ok_and(|settings| settings.data_shared()["enabled"] == true) {
                    runtime.record_error(format!("[Dynamic Day] {error:#}"));
                }
            }
        }
        bank.track_session(&manager);
        Ok(Self {
            session_id,
            shared,
            wake,
            bank,
            ping,
            tcp_stats,
            library,
            base,
            chat,
            manager,
            clock,
            model,
            _compact_on_drop: CompactOnDrop,
        })
    }
    pub fn execute(&mut self, line: &str) -> Result<bool> {
        let args = crate::commands::parse_args(line)?;
        let chat = self.chat.clone();
        Ok(chat.execute(self.base.dispatch_mut(), &args)?.is_some())
    }
    pub fn active_modules(&self) -> Vec<String> {
        self.manager.active()
    }
    pub fn logs(&self) -> Vec<String> {
        self.chat.logs()
    }
    pub fn runtime_errors(&self) -> Vec<String> {
        self.base.runtime.errors()
    }
    pub fn module_settings(&self, id: &str) -> Result<serde_json::Value> {
        self.manager.settings(id)
    }
}
impl ConnectionHandler for ModSession {
    fn running(&mut self) -> Result<Vec<String>> {
        Ok(self
            .active_modules()
            .into_iter()
            .map(|id| format!("[modules] Applied {id} to server connection"))
            .collect())
    }
    fn has_console_logs(&self) -> bool {
        self.chat.has_console_logs()
    }
    fn diagnostics_generation(&mut self) -> Option<u64> {
        Some(
            self.base
                .runtime
                .error_generation()
                .wrapping_add(self.base.dispatch_mut().hook_error_seq),
        )
    }
    fn diagnostics(&mut self) -> Vec<String> {
        let mut errors = self.runtime_errors();
        errors.extend(self.base.dispatch_mut().hook_errors.clone());
        errors
    }
    fn take_console_logs(&mut self) -> Vec<crate::console::Line> {
        self.chat.take_console_logs()
    }
    fn set_waker(&mut self, wake: crate::transport::Wake) {
        *self.wake.lock().unwrap() = Some(wake.clone());
        self.bank.register_waker(&self.wake);
        wake();
    }
    fn connected(&mut self, server: &std::net::TcpStream) -> Result<()> {
        self.tcp_stats.lock().unwrap().attach(server)?;
        #[cfg(feature = "shinra-preview")]
        self.base.runtime.clone().emit(self.base.dispatch_mut(), "toolbox.connection.connected", &serde_json::Value::Null);
        Ok(())
    }
    fn connection(&mut self) -> &mut ProxyConnection {
        &mut self.base.proxy
    }
    fn tick(&mut self) -> Result<()> {
        self.manager.tick(self.base.dispatch_mut());
        self.base
            .runtime
            .clone()
            .advance(self.base.dispatch_mut(), (self.clock)())?;
        Ok(())
    }
    fn before_packet(&mut self) -> Result<()> {
        self.manager.tick(self.base.dispatch_mut());
        Ok(())
    }
    fn wait_duration(&self) -> std::time::Duration {
        self.base
            .runtime
            .wait_duration(std::time::Duration::from_millis(100))
    }
}
impl Drop for ModSession {
    fn drop(&mut self) {
        self.shared.clear_logged_in_job(self.session_id);
        let _ = self.manager.shutdown(self.base.dispatch_mut());
        let _ = self.chat.shutdown();
    }
}
