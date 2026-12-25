//! The Library keeps the last skill of everyone in sight as a packet and only makes JSON of it for
//! those who ask. This compares it with JSON made for every packet, over a long random fight.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_native::{
    game_model, library_state::Library, packet,
    runtime::{Runtime, Scope},
};

const ME: u64 = 111;
struct Random(u64);
impl Random {
    fn below(&mut self, max: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % max
    }
    fn place(&mut self) -> Value {
        json!({"x": self.below(90_000) as f64 / 7. - 5000., "y": self.below(90_000) as f64 / 3., "z": self.below(4000)})
    }
    fn turn(&mut self) -> f64 {
        self.below(6283) as f64 / 1000. - 3.1415
    }
    fn parts(&mut self) -> Value {
        (0..self.below(4))
            .map(|_| json!({"duration": self.below(900), "xyRate": 1, "zRate": 1, "distance": self.below(3000) as f64 / 11.}))
            .collect()
    }
}
fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(f64::NAN)
}
fn at(loc: &Value, w: &Value) -> Value {
    let mut loc = loc.clone();
    loc["w"] = w.clone();
    loc
}
fn walk(loc: &mut Value, w: f64, distance: f64) {
    let (x, y) = (number(&loc["x"]), number(&loc["y"]));
    loc["x"] = json!(x + w.cos() * distance);
    loc["y"] = json!(y + w.sin() * distance);
}
/// Everyone in sight, worked out from the JSON of each packet.
#[derive(Default)]
struct Plain {
    all: BTreeMap<u64, Value>,
    spawned: HashSet<u64>,
    acted: HashSet<u64>,
}
impl Plain {
    fn packet(&mut self, name: &str, event: &Value) {
        let key = match name {
            "S_EACH_SKILL_RESULT" | "S_CREATURE_CHANGE_HP" | "S_CHANGE_RELATION" => "target",
            _ => "gameId",
        };
        let id = event[key].as_u64().unwrap();
        if id == ME && matches!(name, "S_ACTION_STAGE" | "S_ACTION_END" | "S_EACH_SKILL_RESULT") {
            return;
        }
        match name {
            "S_SPAWN_USER" | "S_SPAWN_NPC" => {
                self.spawned.insert(id);
                self.acted.remove(&id);
                let mob = name == "S_SPAWN_NPC";
                let template = number(&event["templateId"]) - 10101.;
                let kind = if !mob {
                    "players"
                } else if event["villager"] == true {
                    "npcs"
                } else if event["aggressive"] == true
                    || event["relation"] == 12
                    || (event["relation"] == 10 && event["spawnType"] == 1)
                {
                    "mobs"
                } else {
                    "unknown"
                };
                let place = at(&event["loc"], &event["w"]);
                let mut data = json!({"info":{},"job":template%100.,"race":(template/100.).floor(),"loc":place,"pos":place,"var":kind});
                let more: &[&str] = if mob { &[] } else { &["serverId", "playerId"] };
                for key in ["name", "relation", "huntingZoneId", "templateId", "gameId", "visible"].iter().chain(more) {
                    if let Some(value) = event.get(*key) {
                        data[*key] = value.clone();
                    }
                }
                for key in ["huntingZoneId", "templateId"] {
                    if let Some(value) = event.get(key) {
                        data["info"][key] = value.clone();
                    }
                }
                self.all.insert(id, data);
            }
            "S_DESPAWN_USER" | "S_DESPAWN_NPC" => {
                self.spawned.remove(&id);
                self.acted.remove(&id);
                self.all.remove(&id);
            }
            "S_USER_LOCATION" | "S_NPC_LOCATION" => {
                self.spawned.remove(&id);
                self.acted.remove(&id);
                if let Some(data) = self.all.get_mut(&id) {
                    data["pos"] = at(&event["dest"], &event["w"]);
                }
            }
            "S_CREATURE_ROTATE" => {
                if let Some(data) = self.all.get_mut(&id) {
                    data["pos"]["w"] = event["w"].clone();
                    if self.spawned.contains(&id) {
                        data["loc"]["w"] = event["w"].clone();
                    }
                    if self.acted.contains(&id) {
                        data["action"]["loc"]["w"] = event["w"].clone();
                    }
                }
            }
            "S_CREATURE_CHANGE_HP" => {
                if let Some(data) = self.all.get_mut(&id) {
                    data["curHp"] = event["curHp"].clone();
                    data["maxHp"] = event["maxHp"].clone();
                }
            }
            "S_CHANGE_RELATION" => {
                if let Some(data) = self.all.get_mut(&id) {
                    data["relation"] = event["relation"].clone();
                }
            }
            "S_EACH_SKILL_RESULT" => {
                if event["reaction"]["enable"] != true {
                    return;
                }
                if let Some(data) = self.all.get_mut(&id) {
                    let amount = event["reaction"]["animSeq"].as_array().into_iter().flatten().map(|seq| number(&seq["distance"])).sum::<f64>();
                    let w = number(&data["pos"]["w"]);
                    walk(&mut data["pos"], w, -amount);
                    if self.acted.contains(&id) {
                        data["action"]["loc"] = data["pos"].clone();
                    }
                    if self.spawned.contains(&id) {
                        data["loc"] = data["pos"].clone();
                    }
                }
            }
            "S_ACTION_STAGE" | "S_ACTION_END" => {
                self.spawned.remove(&id);
                self.acted.insert(id);
                if let Some(data) = self.all.get_mut(&id) {
                    let mut place = at(&event["loc"], &event["w"]);
                    let amount = event["movement"].as_array().into_iter().flatten().map(|seq| number(&seq["distance"])).sum::<f64>();
                    walk(&mut place, number(&event["w"]), amount);
                    let mut action = event.clone();
                    action["loc"] = place.clone();
                    action["_active"] = json!(name == "S_ACTION_STAGE");
                    data["pos"] = place;
                    data["action"] = action;
                }
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn last_skills_kept_as_packets_read_like_json_made_for_every_packet() {
    let Some(source) = toolbox_native::test_env::reference_dir() else {
        return;
    };
    let catalog = Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
    let mut dispatch = Dispatch::new(catalog, Arc::new(PaddingTable::default()), 376012, 100, 2, "pc", false);
    let mut runtime = Runtime::default();
    let owner = runtime.load("library", Scope::Network(1)).unwrap();
    let time = Arc::new(AtomicU64::new(1_700_000_000_000));
    let clock = time.clone();
    let library = Library::install(&mut runtime, &owner, &mut dispatch, Arc::new(move || clock.load(Ordering::Acquire))).unwrap();
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let mut plain = Plain::default();
    let send = |dispatch: &mut Dispatch, name: &str, data: Value| -> Value {
        let version = library.packet.get(name, None).unwrap();
        let fields = packet::event(dispatch, name, version, &data).unwrap();
        let bytes = dispatch.write_packet_bytes(name, Some(version), &fields).unwrap();
        let event = Value::Object(game_model::packet(&dispatch.parse_packet(name, Some(version), &bytes).unwrap()));
        dispatch.handle(bytes, true, false).unwrap();
        assert!(dispatch.hook_errors.is_empty(), "{:?}", dispatch.hook_errors);
        event
    };
    send(&mut dispatch, "S_LOGIN", json!({"gameId":ME,"templateId":10101,"serverId":1,"playerId":1,"name":"Me"}));
    for step in 0..30_000 {
        if step == 15_000 {
            // From here on every hook has to look up its definition, as in a session with mods.
            dispatch.add_definition("S_LIBRARY_ACTIONS_TEST", 1, "int32 value", false).unwrap();
        }
        time.fetch_add(random.below(300), Ordering::AcqRel);
        // Some of them were never seen to appear.
        let who = [ME, 201, 202, 203, 204, 901, 902, 903][random.below(8) as usize];
        let player = who < 900;
        let (loc, w) = (random.place(), random.turn());
        let skill = json!({"id": 10_000 + random.below(300) * 100, "type": 1});
        let (name, data) = match random.below(24) {
            0 | 1 if player => ("S_SPAWN_USER", json!({"gameId":who,"serverId":1,"playerId":who,"templateId":10101+random.below(1300),"name":format!("P{who}"),"loc":loc,"w":w,"relation":random.below(13),"alive":true,"visible":true})),
            0 | 1 => ("S_SPAWN_NPC", json!({"gameId":who,"templateId":1000,"huntingZoneId":3101,"loc":loc,"w":w,"relation":10+random.below(3),"spawnType":random.below(2),"aggressive":random.below(2)==1,"villager":random.below(4)==0,"npcName":(if random.below(2)==0 {""} else {"Boss"})})),
            2 if who == ME => continue,
            2 if player => ("S_DESPAWN_USER", json!({"gameId":who,"type":1})),
            2 => ("S_DESPAWN_NPC", json!({"gameId":who,"loc":loc,"type":1})),
            3..=5 if player => ("S_USER_LOCATION", json!({"gameId":who,"loc":loc,"dest":random.place(),"w":w,"speed":random.below(300)})),
            3..=5 => ("S_NPC_LOCATION", json!({"gameId":who,"loc":loc,"dest":random.place(),"w":w,"speed":random.below(300)})),
            6..=8 => ("S_CREATURE_ROTATE", json!({"gameId":who,"w":w,"time":random.below(500)})),
            9 | 10 => ("S_CREATURE_CHANGE_HP", json!({"target":who,"source":ME,"curHp":random.below(1<<40),"maxHp":1u64<<40})),
            11 => ("S_CHANGE_RELATION", json!({"target":who,"relation":random.below(13)})),
            12..=14 => ("S_EACH_SKILL_RESULT", json!({"source":ME,"target":who,"skill":skill,"value":5,"type":1,"reaction":{"enable":random.below(3)!=0,"loc":loc,"w":w,"skill":skill,"animSeq":random.parts()}})),
            15..=19 => ("S_ACTION_STAGE", json!({"gameId":who,"loc":loc,"w":w,"templateId":1000,"skill":skill,"stage":random.below(3),"speed":random.below(200) as f64/100.,"projectileSpeed":1,"id":step,"effectScale":1,"dest":random.place(),"target":ME,"animSeq":random.parts(),"movement":random.parts()})),
            _ => ("S_ACTION_END", json!({"gameId":who,"loc":loc,"w":w,"templateId":1000,"skill":skill,"type":random.below(60),"id":step})),
        };
        let event = send(&mut dispatch, name, data);
        plain.packet(name, &event);
        // Reading everything after every packet would never leave one behind that is still a packet.
        for id in [201, 202, 901, 902, ME, 999] {
            if random.below(5) == 0 {
                let expected = plain.all.get(&id);
                assert_eq!(library.entity_data(id).as_ref(), expected, "{step} {name} {id}");
                assert_eq!(library.entity_data(id).map(|data| data.to_string()), expected.map(Value::to_string));
            }
        }
        if step % 97 == 0 {
            for kind in ["players", "mobs", "npcs", "unknown"] {
                for (id, data) in library.group(kind).as_object().unwrap() {
                    assert_eq!(Some(data), plain.all.get(&id.parse().unwrap()), "{step} {kind} {id}");
                }
            }
        }
    }
    assert!(plain.all.values().filter(|data| data.get("action").is_some()).count() > 3);
    runtime.shutdown(&mut dispatch);
}
