use indexmap::IndexMap;
use serde_json::{json, Value};
use std::collections::HashMap;
pub const CLASSES: [&str; 13] = [
    "warrior",
    "lancer",
    "slayer",
    "berserker",
    "sorcerer",
    "archer",
    "priest",
    "mystic",
    "reaper",
    "gunner",
    "brawler",
    "ninja",
    "valkyrie",
];
pub const ENRAGE: u32 = 8888888;
/// What `packet` reads from S_SPAWN_USER.
pub const SPAWN_USER_FIELDS: &[&str] = &["gameId", "name", "templateId", "alive"];
#[derive(Clone, Default)]
pub struct Entity {
    pub name: Option<String>,
    pub class: Option<String>,
    pub dead: bool,
    pub boss: bool,
    pub combat: bool,
    pub enraged: bool,
    pub hp: Option<i128>,
    pub next_enrage: Option<i128>,
    pub target: Option<u64>,
}
#[derive(Clone)]
pub struct Abnormal {
    pub id: u32,
    pub icon: String,
    pub added: Option<i128>,
    pub refreshed: Option<i128>,
    pub removed: Option<i128>,
    pub expires: Option<i128>,
    pub stacks: Option<u32>,
}
impl Abnormal {
    pub fn new(id: u32) -> Self {
        Self {
            id,
            icon: if id == ENRAGE {
                "<img src='img://item__8626' width='48' height='48' vspace='-7' />".into()
            } else {
                format!("<img src='img://abonormality__{id}' width='48' height='48' vspace='-7' />")
            },
            added: None,
            refreshed: None,
            removed: None,
            expires: None,
            stacks: None,
        }
    }
}
#[derive(Clone)]
pub struct Cooldown {
    pub skill: Option<u32>,
    pub item: Option<u32>,
    pub icon: String,
    pub expires: Option<f64>,
    pub reset: Option<f64>,
}
pub struct State {
    pub me: u64,
    pub name: String,
    pub class: String,
    pub template: u32,
    pub entities: HashMap<u64, Entity>,
    pub abnormalities: HashMap<(u64, u32), Abnormal>,
    pub abnormal_enrage: HashMap<u64, bool>,
    pub skills: HashMap<u32, Cooldown>,
    pub items: HashMap<u32, Cooldown>,
    pub party: IndexMap<u32, u64>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            me: u64::MAX,
            name: "Default.Name".into(),
            class: "Default.Class".into(),
            template: 11006,
            entities: HashMap::new(),
            abnormalities: HashMap::new(),
            abnormal_enrage: HashMap::new(),
            skills: HashMap::new(),
            items: HashMap::new(),
            party: IndexMap::new(),
        }
    }
}
pub fn id(value: &Value) -> u64 {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|v| v.parse().ok()))
        .unwrap_or(0)
}
pub fn n(value: &Value) -> f64 {
    toolbox_plugin::js_number::number(value)
}
pub fn skill_icon(template: u32, id: u32) -> String {
    format!("<img src='img://skill__0__{template}__{id}' width='48' height='48' vspace='-7' />")
}
impl State {
    pub fn entity(&mut self, id: u64) -> &mut Entity {
        self.entities.entry(id).or_default()
    }
    pub fn abnormal(&mut self, target: u64, id: u32) -> &mut Abnormal {
        self.abnormalities
            .entry((target, id))
            .or_insert_with(|| Abnormal::new(id))
    }
    pub fn skill(&mut self, id: u32) -> &mut Cooldown {
        let template = self.template;
        self.skills.entry(id / 10000).or_insert_with(|| Cooldown {
            skill: Some(id),
            item: None,
            icon: skill_icon(template, id),
            expires: None,
            reset: None,
        })
    }
    pub fn item(&mut self, id: u32) -> &mut Cooldown {
        self.items.entry(id).or_insert_with(|| Cooldown {
            skill: None,
            item: Some(id),
            icon: format!("<img src='img://item__{id}' width='48' height='48' vspace='-7' />"),
            expires: None,
            reset: None,
        })
    }
    pub fn abnormal_raw(
        &mut self,
        name: &str,
        target: u64,
        id: u32,
        duration: u64,
        stacks: u32,
        now: u64,
    ) {
        let now128 = i128::from(now);
        let a = self.abnormal(target, id);
        match name {
            "S_ABNORMALITY_BEGIN" => {
                a.added = Some(now128);
                a.refreshed = None;
                a.removed = None;
                a.expires = Some(now128 + i128::from(duration));
                a.stacks = Some(stacks);
            }
            "S_ABNORMALITY_REFRESH" => {
                if a.added.is_none_or(|v| v == 0) {
                    a.added = Some(now128);
                }
                a.refreshed = Some(now128);
                a.removed = None;
                a.expires = Some(now128 + i128::from(duration));
                a.stacks = Some(stacks);
            }
            _ => {
                a.removed = Some(now128);
                a.added = None;
                a.refreshed = None;
                a.expires = None;
                a.stacks = None;
            }
        }
    }
    pub fn skill_result_raw(&mut self, source: u64, target: u64) {
        if self.entity(target).boss {
            self.entity(source).target = Some(target);
        }
    }
    pub fn change_hp_raw(&mut self, target: u64, cur_hp: u64, max_hp: u64) -> anyhow::Result<()> {
        anyhow::ensure!(max_hp != 0, "Battle Notify HP division by zero");
        self.entity(target).hp = Some(i128::from(cur_hp) * 100 / i128::from(max_hp));
        Ok(())
    }
    pub fn creature_life_raw(&mut self, game_id: u64, alive: bool) {
        self.entity(game_id).dead = !alive;
    }
    pub fn npc_status_raw(
        &mut self,
        game: u64,
        enraged: bool,
        remaining_enrage_time: u64,
        now: u64,
    ) {
        let previous = self.abnormal_enrage.get(&game).copied().unwrap_or(false);
        if enraged && !previous {
            self.abnormal_raw("S_ABNORMALITY_BEGIN", game, ENRAGE, remaining_enrage_time, 1, now);
        } else if !enraged && previous {
            self.abnormal_raw("S_ABNORMALITY_END", game, ENRAGE, 0, 0, now);
        }
        self.abnormal_enrage.insert(game, enraged);
        let e = self.entity(game);
        if !enraged && e.enraged {
            if let Some(hp) = e.hp.filter(|hp| *hp > 0) {
                e.next_enrage = Some((hp - 10).max(0));
            }
        }
        e.enraged = enraged;
    }
    pub fn despawn_npc_raw(&mut self, game_id: u64, kind: u64) {
        if matches!(kind, 3 | 5) {
            self.entity(game_id).dead = true;
        }
    }
    fn abnormal_event(&mut self, name: &str, event: &Value, now: i128) {
        let a = self.abnormal(id(&event["target"]), id(&event["id"]) as u32);
        match name {
            "S_ABNORMALITY_BEGIN" => {
                a.added = Some(now);
                a.refreshed = None;
                a.removed = None;
                a.expires = Some(now + i128::from(id(&event["duration"])));
                a.stacks = Some(id(&event["stacks"]) as u32);
            }
            "S_ABNORMALITY_REFRESH" => {
                if a.added.is_none_or(|v| v == 0) {
                    a.added = Some(now);
                }
                a.refreshed = Some(now);
                a.removed = None;
                a.expires = Some(now + i128::from(id(&event["duration"])));
                a.stacks = Some(id(&event["stacks"]) as u32);
            }
            _ => {
                a.removed = Some(now);
                a.added = None;
                a.refreshed = None;
                a.expires = None;
                a.stacks = None;
            }
        }
    }
    pub fn packet(&mut self, name: &str, event: &Value, now: u64) -> anyhow::Result<()> {
        let now128 = i128::from(now);
        match name {
            "S_LOGIN" => {
                self.template = id(&event["templateId"]) as u32;
                self.me = id(&event["gameId"]);
                self.name = event["name"].as_str().unwrap_or("").into();
                self.class = CLASSES
                    .get((self.template.saturating_sub(10101) % 100) as usize)
                    .unwrap_or(&"Default.Class")
                    .to_string();
                self.skills.clear();
                self.items.clear();
                let (me, name, class) = (self.me, self.name.clone(), self.class.clone());
                let e = self.entity(me);
                e.name = Some(name);
                e.class = Some(class);
                e.dead = event["alive"] != true;
            }
            "S_LOAD_TOPO" => {
                self.abnormalities.clear();
                self.abnormal_enrage.clear();
                self.entities.clear();
            }
            "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" | "S_ABNORMALITY_END" => {
                self.abnormal_event(name, event, now128)
            }
            "S_START_COOLTIME_SKILL" | "S_DECREASE_COOLTIME_SKILL" => {
                self.skill(id(&event["skill"]["id"]) as u32).expires =
                    Some(now as f64 + n(&event["cooldown"]));
            }
            "S_START_COOLTIME_ITEM" => {
                self.item(id(&event["item"]) as u32).expires =
                    Some(now as f64 + n(&event["cooldown"]) * 1000.);
            }
            "S_CREST_MESSAGE" if event["type"] == 6 => {
                let skill = self.skill(id(&event["skill"]) as u32);
                skill.expires = Some(now as f64);
                skill.reset = Some(now as f64);
            }
            "S_BOSS_GAGE_INFO" => {
                let boss = id(&event["id"]);
                let entity = self.entity(boss);
                entity.boss = true;
                if entity.name.as_ref().is_none_or(String::is_empty) {
                    entity.name = Some(format!(
                        "{{@Creature:{}#{}}}",
                        id(&event["huntingZoneId"]),
                        id(&event["templateId"])
                    ));
                }
                let me = self.me;
                let player = self.entity(me);
                if player.target.is_none_or(|id| id == 0) {
                    player.target = Some(boss);
                }
            }
            "S_EACH_SKILL_RESULT" => {
                let target = id(&event["target"]);
                if self.entity(target).boss {
                    self.entity(id(&event["source"])).target = Some(target);
                }
            }
            "S_CREATURE_CHANGE_HP" => {
                let hp = i128::from(id(&event["curHp"]));
                let max = i128::from(id(&event["maxHp"]));
                anyhow::ensure!(max != 0, "Battle Notify HP division by zero");
                self.entity(id(&event["target"])).hp = Some(hp * 100 / max);
            }
            "S_CREATURE_LIFE" => self.entity(id(&event["gameId"])).dead = event["alive"] != true,
            "S_NPC_STATUS" => {
                let game = id(&event["gameId"]);
                let enraged = event["enraged"] == true;
                let previous = self.abnormal_enrage.get(&game).copied().unwrap_or(false);
                if enraged && !previous {
                    self.abnormal_event("S_ABNORMALITY_BEGIN",&json!({"target":game,"id":ENRAGE,"duration":id(&event["remainingEnrageTime"]),"stacks":1}),now128);
                } else if !enraged && previous {
                    self.abnormal_event(
                        "S_ABNORMALITY_END",
                        &json!({"target":game,"id":ENRAGE}),
                        now128,
                    );
                }
                self.abnormal_enrage.insert(game, enraged);
                let e = self.entity(game);
                if !enraged && e.enraged {
                    if let Some(hp) = e.hp.filter(|hp| *hp > 0) {
                        e.next_enrage = Some((hp - 10).max(0));
                    }
                }
                e.enraged = enraged;
            }
            "S_DESPAWN_NPC" => {
                if matches!(id(&event["type"]), 3 | 5) {
                    self.entity(id(&event["gameId"])).dead = true;
                }
            }
            "S_SPAWN_ME" => {
                let (name, class) = (self.name.clone(), self.class.clone());
                let e = self.entity(id(&event["gameId"]));
                e.name = Some(name);
                e.class = Some(class);
                e.dead = event["alive"] != true;
            }
            "S_SPAWN_USER" => {
                let e = self.entity(id(&event["gameId"]));
                e.name = event["name"].as_str().map(str::to_owned);
                e.class = CLASSES
                    .get((id(&event["templateId"]).saturating_sub(10101) % 100) as usize)
                    .map(|s| s.to_string());
                e.dead = event["alive"] != true;
            }
            "S_USER_STATUS" => self.entity(id(&event["gameId"])).combat = event["status"] == 1,
            "S_LOGOUT_PARTY_MEMBER" => {
                self.party.shift_remove(&(id(&event["playerId"]) as u32));
            }
            _ => {}
        }
        Ok(())
    }
    pub fn party_list(&mut self, members: &[Value]) {
        self.party.clear();
        for member in members {
            let cid = id(&member["gameId"]);
            if cid != 0 {
                self.entity(cid).name = member["name"].as_str().map(str::to_owned);
            }
            self.party.insert(id(&member["playerId"]) as u32, cid);
        }
    }
}
