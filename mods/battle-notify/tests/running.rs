//! The whole mod in a connection without a game.
use serde_json::{json, Value};
use std::{
    fs,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_mod_battle_notify::{config::ID, PLUGIN};
use toolbox_native::{chat::Chat, client_data::ClientData, game::GameState, game_model::Model, runtime::Runtime, settings::Bank};
use toolbox_plugin::{api, runtime::Scope};

struct Game {
    dispatch: Dispatch,
    runtime: Runtime,
    port: api::Port,
    time: Arc<AtomicU64>,
}
impl Game {
    fn open(root: &std::path::Path, bank: &Arc<Bank>) -> Option<Self> {
        let reference = toolbox_native::test_env::reference_dir()?;
        let catalog = Arc::new(ProtocolCatalog::load(&reference.join("data"), "pc", 100).unwrap());
        let mut dispatch = Dispatch::new(catalog, Arc::new(PaddingTable::default()), 376012, 100, 2, "pc", true);
        let mut runtime = Runtime::default();
        let time = Arc::new(AtomicU64::new(10_000));
        let now = time.clone();
        let clock: api::Millis = Arc::new(move || now.load(Ordering::Acquire));
        runtime.set_clock(clock.clone());
        let chat = Chat::install(&mut runtime, &mut dispatch, bank.get("command").unwrap(), "gf", "live").unwrap();
        let state = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
        let game = GameState::install(&mut runtime, &state, &mut dispatch, Arc::new(std::time::Instant::now)).unwrap();
        let broker = toolbox_native::query::Broker::new(Arc::new(|_, _, _| Ok(())), clock.clone());
        let data = ClientData::start(1, 100, broker).unwrap();
        let model = Model::install(data, &mut runtime, &state, &mut dispatch, clock.clone()).unwrap();
        let services = api::Services {
            wake: Default::default(),
            publisher: "gf".into(),
            settings: bank.clone(),
            random: Arc::new(|| 0.5),
            game,
            model: Some(Arc::new(api::Model {
                me: model.me.clone(),
                inventory: model.inventory.clone(),
                party: model.party.clone(),
                glyphs: model.glyphs.clone(),
                talents: model.talents.clone(),
                contract: model.contract.clone(),
                start: Arc::new(|_, _| Ok(())),
            })),
            client: None,
            ping: Arc::new(|| None),
            library: Arc::new(|| None),
            labels: Default::default(),
            lancer_blocks_predicted: Default::default(),
        };
        let owner = runtime.load(ID, Scope::Network(1)).unwrap();
        let mut kit = toolbox_native::plugins::host::runtime(&runtime);
        let port = (PLUGIN.install)(root, &mut kit, &owner, &mut dispatch, chat, clock, &services).unwrap();
        Some(Self { dispatch, runtime, port, time })
    }
    fn packet(&mut self, name: &str, version: u32, value: Value) {
        let fields = toolbox_native::packet::event(&mut self.dispatch, name, version, &value).unwrap();
        let raw = self.dispatch.write_packet_bytes(name, Some(version), &fields).unwrap();
        self.dispatch.handle(raw, true, false).unwrap();
    }
    fn gain(&mut self) {
        self.packet("S_ABNORMALITY_BEGIN", 4, json!({"target":"42","id":100100,"duration":"60000","stacks":1}));
    }
    /// What it says in the chat in the next 1.2 seconds.
    fn step(&mut self) -> Vec<String> {
        for _ in 0..2 {
            let now = self.time.fetch_add(600, Ordering::AcqRel) + 600;
            (self.port.poll.as_ref().unwrap())(&mut self.dispatch).unwrap();
            self.runtime.advance(&mut self.dispatch, now).unwrap();
        }
        // The app's own game state misses the game's files here; this mod doesn't need them.
        let errors = self.runtime.errors().into_iter().chain(self.dispatch.hook_errors.iter().map(ToString::to_string));
        let errors: Vec<_> = errors.filter(|error| !error.starts_with("game state ")).collect();
        assert!(errors.is_empty(), "{errors:?}");
        let mut said = vec![];
        for packet in std::mem::take(&mut self.dispatch.emitted_packets) {
            if self.dispatch.name_for_opcode(packet.opcode) == Some("S_CHAT") {
                let fields = self.dispatch.parse_packet("S_CHAT", Some(3), &packet.data).unwrap();
                said.push(toolbox_native::game_model::value(&fields["message"]).as_str().unwrap().to_owned());
            }
        }
        said
    }
}
#[test]
fn it_uses_changed_alerts_right_away_without_repeating_old_news() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("modules/battle-notify/config");
    fs::create_dir_all(&folder).unwrap();
    let alert = |message: &str| json!([{"type":"Added","target":"Self","abnormalities":[100100],"message":message}]);
    fs::write(folder.join("warrior.json"), "[]").unwrap();
    fs::write(folder.join("common.json"), alert("first").to_string()).unwrap();
    fs::write(folder.join("common_styling.json"), "\"{chat}{white}\"").unwrap();
    let bank = Bank::new(temp.path());
    let Some(mut game) = Game::open(temp.path(), &bank) else { return };
    game.packet("S_LOGIN", 14, json!({"gameId":"42","templateId":10101,"name":"Me","alive":true}));
    game.step();
    game.gain();
    let said = game.step();
    assert!(said.len() == 1 && said[0].contains("first"), "{said:?}");

    fs::write(folder.join("common.json"), alert("second").to_string()).unwrap();
    bank.bump_mod_config(ID);
    assert_eq!(game.step(), [""; 0], "The buff started before the change");
    game.gain();
    let said = game.step();
    assert!(said.len() == 1 && said[0].contains("second"), "{said:?}");

    // After a reload in the game it still knows who you are.
    let saved = (game.port.save_state.as_ref().unwrap())();
    assert_eq!(
        saved,
        json!({"me":42,"name":"Me","class":"warrior","template":10101,"party":{}})
    );

    let mut off = alert("second");
    off[0]["enabled"] = json!(false);
    fs::write(folder.join("common.json"), off.to_string()).unwrap();
    bank.bump_mod_config(ID);
    game.step();
    game.gain();
    assert_eq!(game.step(), [""; 0]);

    fs::write(folder.join("common.json"), alert("third").to_string()).unwrap();
    bank.bump_mod_config(ID);
    game.step();
    (game.port.cleanup.as_ref().unwrap())();
    game.gain();
    assert_eq!(game.step(), [""; 0], "Stopped");
}
