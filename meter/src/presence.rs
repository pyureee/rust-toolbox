//! Discord activity rules from the installed Asura meter. Packet observations
//! and activity clocks are independent of the selected damage report.
use crate::{
    catalog::Catalog,
    entity::{Entity, EntityId, Kind},
    preferences::Advanced,
    presentation::class_name,
    TICKS_PER_MILLISECOND, UNIX_EPOCH_TICKS,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{borrow::Cow, collections::HashMap, sync::OnceLock};

type Template = (u32, u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Disconnected,
    CharacterSelect,
    InGame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Queue {
    Dungeon,
    Battleground,
}

#[derive(Default)]
pub struct State {
    pub phase: Phase,
    visited: Option<(u32, u32, u32)>,
    bosses: Vec<(EntityId, Template)>,
    damaged_hp: HashMap<EntityId, i64>,
    gauge_maxima: HashMap<Template, i64>,
    fight_started: Option<i64>,
    lfg: Option<(String, i64)>,
    matching: Option<(Queue, i64)>,
    last_visible_party: bool,
    pub show_party: bool,
}

pub struct Context<'a> {
    pub settings: &'a Advanced,
    pub system_ui_locale: &'a str,
    pub catalog: &'a Catalog,
    pub session_server: u32,
    pub server_name: &'a str,
    pub character: Option<&'a Entity>,
    pub party_size: usize,
    pub is_raid: bool,
}

impl State {
    pub fn connected(&mut self) {
        if self.phase == Phase::Disconnected {
            self.phase = Phase::CharacterSelect;
        }
    }

    pub fn enter_game(&mut self) {
        self.reset_zone();
        self.last_visible_party = false;
        self.phase = Phase::InGame;
    }

    pub fn return_to_lobby(&mut self) {
        if self.phase != Phase::Disconnected {
            self.reset_zone();
            self.last_visible_party = false;
            self.phase = Phase::CharacterSelect;
        }
    }

    pub fn reset_zone(&mut self) {
        self.visited = None;
        self.bosses.clear();
        self.damaged_hp.clear();
        self.fight_started = None;
        self.lfg = None;
        self.matching = None;
    }

    pub fn visit(&mut self, loc: (u32, u32, u32)) {
        self.visited = Some(loc);
    }

    pub fn matching(&mut self, queue: Option<Queue>, time: i64) {
        self.matching =
            queue.map(|kind| (kind, self.matching.map_or_else(|| unix_ms(time), |v| v.1)));
    }

    pub fn lfg(&mut self, message: Option<String>, time: i64) {
        self.lfg = message.map(|text| {
            let start = self.lfg.as_ref().map_or_else(|| unix_ms(time), |v| v.1);
            (text, start)
        });
    }

    pub fn party_changed(&mut self, count: usize, is_raid: bool) {
        let visible = self.show_party && count > 1;
        if (self.last_visible_party && !visible) || (visible && count == party_capacity(is_raid)) {
            self.lfg = None;
        }
        self.last_visible_party = visible;
    }

    pub fn gauge(&mut self, id: EntityId, template: Template, hp: i64, max: i64) {
        // Asura's gauge handler also updates the shared NPC template's maximum.
        self.gauge_maxima.insert(template, max);
        self.hp(id, hp, max);
    }

    pub fn is_boss(&self, template: Template, catalog: &Catalog, gauge_only: bool) -> bool {
        self.gauge_maxima.contains_key(&template)
            || (!gauge_only && catalog.npcs.get(&template).is_some_and(|entry| entry.boss))
    }

    pub fn hp(&mut self, id: EntityId, hp: i64, max: i64) {
        if hp > 0 && hp < max {
            self.damaged_hp.insert(id, hp);
        } else {
            self.damaged_hp.remove(&id);
        }
    }

    pub fn skill_target(&mut self, id: EntityId, template: Template, time: i64) {
        if self.phase == Phase::InGame && !self.bosses.iter().any(|&(other, _)| other == id) {
            self.bosses.push((id, template));
            self.fight_started.get_or_insert_with(|| unix_ms(time));
        }
    }

    pub fn remove_boss(&mut self, id: EntityId) {
        self.damaged_hp.remove(&id);
        self.bosses.retain(|&(boss, _)| boss != id);
        if self.bosses.is_empty() {
            self.fight_started = None;
        }
    }

    fn fight<'a>(&self, catalog: &'a Catalog, various: &'a str) -> (f32, Cow<'a, str>) {
        let name = |key: &Template| match catalog.npcs.get(key) {
            Some(npc) => Cow::Borrowed(npc.name.as_str()),
            None => Cow::Owned(format!("Npc {} {}", key.0, key.1)),
        };
        let first = self
            .bosses
            .first()
            .map_or(Cow::Borrowed(""), |(_, key)| name(key));
        let mut mixed = false;
        let (mut remaining, mut total) = (0i128, 1i128);
        for (id, template) in &self.bosses {
            mixed |= name(template) != first;
            let max = self
                .gauge_maxima
                .get(template)
                .copied()
                .unwrap_or_else(|| catalog.npcs.get(template).map_or(0, |npc| npc.max_hp));
            if let Some(hp) = self.damaged_hp.get(id).filter(|&&hp| hp < max) {
                total += i128::from(max);
                remaining += i128::from(*hp);
            }
        }
        (
            (remaining as f32 / total as f32) * 100.,
            if mixed { Cow::Borrowed(various) } else { first },
        )
    }

    pub fn activity(&self, ctx: Context<'_>) -> Option<Value> {
        let p = ctx.settings;
        // The original meter also hid this with its chat and notifications switch off.
        if !p.rich_presence || self.phase == Phase::Disconnected {
            return None;
        }
        let strings = Strings::get(&p.ui_language, ctx.system_ui_locale);
        let mut activity = json!({"assets":{"large_image":"tera_default"},"instance":false});
        let server_name = ctx
            .server_name
            .strip_suffix(" (ExitLag)")
            .unwrap_or(ctx.server_name)
            .trim();
        let server_name = if server_name.is_empty() {
            ctx.catalog
                .servers
                .get(&ctx.session_server)
                .map_or("", String::as_str)
        } else {
            server_name
        };
        if self.phase == Phase::CharacterSelect {
            activity["details"] = json!(if p.rich_status {
                &strings.char_select
            } else {
                &strings.playing
            });
            if p.rich_character && !server_name.is_empty() {
                activity["state"] = json!(server_name);
            }
            return Some(activity);
        }

        let (details, started) = if !p.rich_status {
            (strings.playing.clone(), None)
        } else if let Some(started) = self.fight_started {
            let (hp, name) = self.fight(ctx.catalog, &strings.various);
            (
                format!("{} | {hp:.0}% | {name} ", strings.fight),
                Some(started),
            )
        } else if let Some((message, started)) = &self.lfg {
            (format!("{} | {message}", strings.lfg), Some(*started))
        } else if let Some((kind, started)) = self.matching {
            (
                match kind {
                    Queue::Dungeon => strings.dungeon.clone(),
                    Queue::Battleground => strings.battleground.clone(),
                },
                Some(started),
            )
        } else {
            (strings.idle.clone(), None)
        };
        activity["details"] = json!(truncate_utf8(&details, 128).trim());
        if let Some(started) = started {
            activity["timestamps"] = json!({"start":started});
        }

        let mut state = String::new();
        if p.rich_party {
            state.push_str(if ctx.party_size <= 1 {
                &strings.solo
            } else if ctx.is_raid {
                &strings.raid
            } else {
                &strings.party
            });
            if ctx.party_size > 1 {
                activity["party"] = json!({"id":"none","privacy":0,"size":[ctx.party_size,party_capacity(ctx.is_raid)]});
            }
        }
        if p.rich_status {
            if let Some((kind, _)) = self.matching {
                state.push_str(" | ");
                state.push_str(match kind {
                    Queue::Dungeon => &strings.queue,
                    Queue::Battleground => &strings.bg_queue,
                });
            }
        }
        insert_text(&mut activity, "state", &state);

        let assets = &mut activity["assets"];
        if p.rich_location {
            if let Some(loc) = self.visited {
                if let Some(image) = ctx.catalog.section_image(loc) {
                    insert_text(assets, "large_image", image);
                }
                insert_text(
                    assets,
                    "large_text",
                    &ctx.catalog.presence_location(loc, ctx.session_server),
                );
            }
        }
        if p.rich_character {
            if let Some(character) = ctx.character {
                if let Kind::Player { key, class, .. } = character.kind {
                    let home = ctx
                        .catalog
                        .servers
                        .get(&key.server)
                        .cloned()
                        .unwrap_or_else(|| key.server.to_string());
                    insert_text(
                        assets,
                        "small_image",
                        &format!("class_{}", class_name(class).to_ascii_lowercase()),
                    );
                    insert_text(
                        assets,
                        "small_text",
                        &format!(
                            "{} {} {} ({home})",
                            strings.level, character.level, character.name
                        ),
                    );
                }
            }
        }
        Some(activity)
    }
}

fn insert_text(object: &mut Value, key: &str, text: &str) {
    let text = truncate_utf8(text.trim(), 128).trim_end();
    if !text.is_empty() {
        object[key] = json!(text);
    }
}

fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    let mut end = max_bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn unix_ms(ticks: i64) -> i64 {
    ticks.saturating_sub(UNIX_EPOCH_TICKS).max(0) / TICKS_PER_MILLISECOND
}

fn party_capacity(is_raid: bool) -> usize {
    if is_raid {
        30
    } else {
        5
    }
}

#[derive(Deserialize)]
struct Strings {
    #[serde(rename = "RpLevel")]
    level: String,
    #[serde(rename = "RpMultipleEnemies")]
    various: String,
    #[serde(rename = "RpPartyBg")]
    bg_queue: String,
    #[serde(rename = "RpPartyParty")]
    party: String,
    #[serde(rename = "RpPartyQueue")]
    queue: String,
    #[serde(rename = "RpPartyRaid")]
    raid: String,
    #[serde(rename = "RpPartySolo")]
    solo: String,
    #[serde(rename = "RpStatusBattlegroundMatch")]
    battleground: String,
    #[serde(rename = "RpStatusCharSelect")]
    char_select: String,
    #[serde(rename = "RpStatusDungeonMatch")]
    dungeon: String,
    #[serde(rename = "RpStatusFight")]
    fight: String,
    #[serde(rename = "RpStatusIdle")]
    idle: String,
    #[serde(rename = "RpStatusLfg")]
    lfg: String,
    #[serde(rename = "RpStatusPlaying")]
    playing: String,
}

impl Strings {
    fn get(configured: &str, system: &str) -> &'static Self {
        static LANGUAGES: OnceLock<HashMap<String, Strings>> = OnceLock::new();
        let table = LANGUAGES.get_or_init(|| {
            serde_json::from_str(include_str!("../reference/discord-presence/strings.json"))
                .expect("captured Asura presence resources")
        });
        let mut locale = if configured.eq_ignore_ascii_case("auto") {
            system
        } else {
            configured
        };
        loop {
            if let Some(value) = table
                .iter()
                .find_map(|(key, value)| key.eq_ignore_ascii_case(locale).then_some(value))
            {
                return value;
            }
            let Some((parent, _)) = locale.rsplit_once('-') else {
                return &table["en"];
            };
            locale = parent;
        }
    }
}
