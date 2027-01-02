use super::{
    damage::{number, Skill},
    id,
};
use toolbox_plugin::{query::Request, settings::truthy};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Id = u32;
type Rows<T> = BTreeMap<Id, T>;

#[derive(Default)]
pub(super) struct Catalog {
    pub cards: Rows<Card>,
    pub levels: Rows<Limits>,
    pub combinations: Rows<Combination>,
    pub passives: Rows<Passive>,
    pub abnormalities: Rows<Buff>,
    pub ignored_procs: BTreeSet<Id>,
    pub bosses: BTreeSet<(Id, Id)>,
    pub species: Rows<String>,
}
pub(super) struct Card {
    pub category: Id,
    pub property: Id,
    pub level: Id,
    pub cost: Id,
    pub activation: Id,
    pub passives: Vec<Id>,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Limits {
    pub slots: usize,
    pub duplicates: usize,
    pub cost: Id,
    pub combinations: usize,
}
pub(super) struct Combination {
    pub categories: Vec<Id>,
    pub passives: Vec<(Id, Id)>,
}
pub(super) struct Passive {
    pub kind: Id,
    pub method: Id,
    pub stat: Id,
    pub amount: f64,
    pub condition: Id,
    pub condition_value: f64,
    pub species: Id,
    pub size: String,
    pub probability: f64,
    /// Milliseconds until a temporary bonus can start again, when the client tells.
    pub cooldown: Option<f64>,
}
pub(super) struct Buff {
    pub kind: Id,
    pub duration: f64,
    pub effects: Vec<(Id, f64)>,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Npc {
    pub species: Id,
    pub size: String,
}

#[derive(Clone)]
pub(super) enum Query {
    Cards,
    Levels,
    Combinations,
    Passives(Vec<Id>),
    Buffs(Vec<Id>),
    Bosses,
    Species,
    Skills(Id),
    Npcs(Id),
    Dungeon(Id),
    BossTemplates(Id, Vec<Id>),
}
const NPC_FIELDS: &[&str] = &[
    "id",
    "speciesId",
    "size",
    "elite",
    "cameraPenetratable",
    "parentId",
    "basicActionId",
    "showAggroTarget",
    "invincible",
    "resourceSize",
    "resourceType",
    "showTargetInfo",
    "race",
    "villager",
    "isServant",
    "isObjectNpc",
    "isVehicleEx",
    "isHomunculus",
    "isSpirit",
];

impl Query {
    pub fn request(&self) -> Request {
        let (query, arguments, children, fields): (&str, Value, bool, &[&str]) = match self {
            Self::Cards => (
                "/CardTemplateData/CardTemplate",
                json!([]),
                true,
                &[
                    "id",
                    "category",
                    "property",
                    "level",
                    "cost",
                    "needAmountForActivation",
                ],
            ),
            Self::Levels => (
                "/CollectionBook/BookTypeList@type=?/BookLevelData/LevelData",
                json!(["card"]),
                false,
                &[
                    "level",
                    "maxCost",
                    "equipableCardAmount",
                    "duplicateEquipableCardPropertyAmount",
                    "combineListSelectAmount",
                ],
            ),
            Self::Combinations => (
                "/CardCombineList/CombineList",
                json!([]),
                true,
                &["id", "cardCategory", "allCardMinLevel"],
            ),
            Self::Passives(ids) => (
                "/Passivity/Passive@id=?",
                json!([ids]),
                false,
                &[
                    "id",
                    "kind",
                    "method",
                    "type",
                    "value",
                    "condition",
                    "conditionValue",
                    "targetSpeciesId",
                    "mobSize",
                    "prob",
                    "passivityCoolTime",
                    "name",
                ],
            ),
            Self::Buffs(ids) => (
                "/Abnormality/Abnormal@id=?",
                json!([ids]),
                true,
                &[
                    "id",
                    "kind",
                    "level",
                    "time",
                    "type",
                    "method",
                    "value",
                    "tickInterval",
                ],
            ),
            Self::Bosses => (
                "/BossGage/BossList/Boss",
                json!([]),
                false,
                &["huntingZoneId", "templateId"],
            ),
            Self::Species => (
                "/StrSheet_Species/String",
                json!([]),
                false,
                &["id", "name"],
            ),
            Self::Skills(template) => (
                "/SkillData@huntingZoneId=?/Skill@templateId=?",
                json!([0, template]),
                false,
                &[
                    "id",
                    "skillDamageType",
                    "physicalFactor",
                    "magicalFactor",
                    "totalAtk",
                ],
            ),
            Self::Npcs(zone) => (
                "/NpcData@huntingZoneId=?/Template@showAggroTarget=?",
                json!([zone, true]),
                false,
                NPC_FIELDS,
            ),
            Self::Dungeon(continent) => (
                "/ContinentData/Continent@id=?",
                json!([continent]),
                true,
                &["id", "channelType"],
            ),
            Self::BossTemplates(zone, ids) => (
                "/NpcData@huntingZoneId=?/Template@id=?",
                json!([zone, ids]),
                false,
                NPC_FIELDS,
            ),
        };
        Request {
            query: query.into(),
            arguments,
            find_all: true,
            children,
            attribute_filter: json!(fields),
        }
    }
}

pub(super) fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| {
            if value.is_object() {
                std::slice::from_ref(value)
            } else {
                &[]
            }
        })
        .iter()
}
fn children(node: &Value) -> impl Iterator<Item = &Value> {
    rows(&node["children"])
}
fn string(value: &Value, fallback: &str) -> String {
    value
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_ascii_lowercase()
}
fn valid_unsigned(value: &Value) -> Option<Id> {
    let n = number(value);
    (n >= 0. && n <= Id::MAX as f64 && n.fract() == 0.).then_some(n as Id)
}

/// Some clients give the cooldown only in the passive's internal name, as "쿨타임 30초".
fn cooldown(a: &Value) -> Option<f64> {
    let given = number(&a["passivityCoolTime"]);
    if given.is_finite() && given >= 0. {
        return Some(given);
    }
    a["name"].as_str()?.split("쿨타임").skip(1).find_map(|rest| {
        let (seconds, unit) = rest.trim_start().split_at_checked(
            rest.trim_start().find(|c: char| !c.is_ascii_digit())?,
        )?;
        let seconds: f64 = seconds.parse().ok()?;
        unit.trim_start().starts_with('초').then_some(seconds * 1000.)
    })
}

/// The zones of a continent, if it is a dungeon.
pub(super) fn dungeon_zones(value: &Value, continent: Id) -> BTreeSet<Id> {
    rows(value)
        .filter(|node| {
            id(&node["attributes"]["id"]) == continent
                && string(&node["attributes"]["channelType"], "") == "dungeon"
        })
        .flat_map(children)
        .filter(|n| n["name"] == "HuntingZone")
        .map(|n| id(&n["attributes"]["id"]))
        .filter(|&zone| zone > 0)
        .collect()
}

impl Catalog {
    pub fn load(&mut self, query: &Query, value: &Value) -> Result<()> {
        for node in rows(value) {
            let a = &node["attributes"];
            match query {
                Query::Cards => {
                    let card = Card {
                        category: id(&a["category"]),
                        property: id(&a["property"]),
                        level: valid_unsigned(&a["level"]).context("Missing card rarity")?,
                        cost: valid_unsigned(&a["cost"]).context("Missing card cost")?,
                        activation: id(&a["needAmountForActivation"]),
                        passives: children(node)
                            .filter(|n| n["name"] == "CardPassive")
                            .flat_map(children)
                            .filter(|n| n["name"] == "Passivity")
                            .map(|n| id(&n["attributes"]["id"]))
                            .collect(),
                    };
                    ensure!(
                        id(&a["id"]) > 0
                            && card.category > 0
                            && card.property > 0
                            && card.activation > 0,
                        "Invalid card record"
                    );
                    self.cards.insert(id(&a["id"]), card);
                }
                Query::Levels => {
                    let slots = id(&a["equipableCardAmount"]) as usize;
                    let duplicates = id(&a["duplicateEquipableCardPropertyAmount"]) as usize;
                    let cost = id(&a["maxCost"]);
                    ensure!(
                        slots > 0 && duplicates > 0 && cost > 0,
                        "Invalid collection book limits"
                    );
                    self.levels.insert(
                        id(&a["level"]),
                        Limits {
                            slots,
                            duplicates,
                            cost,
                            combinations: valid_unsigned(&a["combineListSelectAmount"])
                                .context("Missing collection effect limit")?
                                as usize,
                        },
                    );
                }
                Query::Combinations => {
                    let categories = a["cardCategory"]
                        .as_str()
                        .unwrap_or_default()
                        .split(',')
                        .filter_map(|s| s.trim().parse::<Id>().ok())
                        .filter(|&id| id > 0)
                        .collect();
                    let passives = children(node)
                        .filter(|n| n["name"] == "BasePassivity" || n["name"] == "BonusPassivity")
                        .map(|n| {
                            (
                                id(&n["attributes"]["id"]),
                                id(&n["attributes"]["allCardMinLevel"]),
                            )
                        })
                        .collect();
                    self.combinations.insert(
                        id(&a["id"]),
                        Combination {
                            categories,
                            passives,
                        },
                    );
                }
                Query::Passives(_) => {
                    let given_type = id(&a["type"]);
                    let passive = Passive {
                        kind: id(&a["kind"]),
                        method: id(&a["method"]),
                        stat: if given_type == 262 { 189 } else { given_type },
                        amount: number(&a["value"]),
                        condition: id(&a["condition"]),
                        condition_value: a
                            .get("conditionValue")
                            .filter(|v| !v.is_null())
                            .map_or(0., number),
                        species: id(&a["targetSpeciesId"]),
                        size: string(&a["mobSize"], "all"),
                        probability: a.get("prob").filter(|v| !v.is_null()).map_or(1., number),
                        cooldown: cooldown(a),
                    };
                    if matches!(passive.stat, 189 | 206) && passive.probability > 0. {
                        self.ignored_procs.insert(passive.amount as Id);
                    }
                    self.passives.insert(id(&a["id"]), passive);
                }
                Query::Buffs(_) => {
                    let effects = children(node)
                        .filter(|n| n["name"] == "AbnormalityEffect")
                        .map(|n| &n["attributes"])
                        .filter(|e| id(&e["method"]) == 2 && !truthy(&e["tickInterval"]))
                        .filter_map(|e| {
                            let amount = number(&e["value"]);
                            amount.is_finite().then_some((id(&e["type"]), amount))
                        })
                        .collect();
                    self.abnormalities.insert(
                        id(&a["id"]),
                        Buff {
                            kind: id(&a["kind"]),
                            duration: number(&a["time"]),
                            effects,
                        },
                    );
                }
                Query::Bosses => {
                    self.bosses
                        .insert((id(&a["huntingZoneId"]), id(&a["templateId"])));
                }
                Query::Species => {
                    if let Some(name) = a["name"].as_str() {
                        self.species.insert(id(&a["id"]), name.into());
                    }
                }
                Query::Skills(_)
                | Query::Npcs(_)
                | Query::Dungeon(_)
                | Query::BossTemplates(..) => {}
            }
        }
        Ok(())
    }

    pub fn passive_ids(&self) -> BTreeSet<Id> {
        self.cards
            .values()
            .flat_map(|card| card.passives.iter().copied())
            .chain(
                self.combinations
                    .values()
                    .flat_map(|c| c.passives.iter().map(|&(id, _)| id)),
            )
            .collect()
    }

    pub fn proc_ids(&self) -> BTreeSet<Id> {
        self.passives
            .values()
            .filter(|p| p.stat == 224 && p.method == 4 && p.probability > 0.)
            .map(|p| p.amount as Id)
            .collect()
    }
}

pub(super) fn skills(value: &Value) -> Vec<Skill> {
    rows(value)
        .map(|node| &node["attributes"])
        .filter_map(|a| {
            Some(Skill {
                id: id(&a["id"]),
                magical: match string(&a["skillDamageType"], "").as_str() {
                    "magical" => true,
                    "physical" => false,
                    _ => return None,
                },
                physical_factor: a
                    .get("physicalFactor")
                    .filter(|v| !v.is_null())
                    .map_or(1., number),
                magical_factor: a
                    .get("magicalFactor")
                    .filter(|v| !v.is_null())
                    .map_or(1., number),
                weight: number(&a["totalAtk"]),
            })
        })
        .collect()
}

fn flag(a: &Value, field: &str) -> bool {
    a[field] == true
        || a[field] == 1
        || a[field]
            .as_str()
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// Whether this is a creature to pick cards for. `boss` is set when it is surely one: then it
/// does not need the mark that the client gives most big monsters.
fn eligible(a: &Value, boss: bool, peers: &[&Value]) -> bool {
    if !boss && !flag(a, "showAggroTarget")
        || [
            "villager",
            "isServant",
            "isObjectNpc",
            "isVehicleEx",
            "isHomunculus",
            "isSpirit",
        ]
        .iter()
        .any(|field| flag(a, field))
    {
        return false;
    }
    let race = string(&a["race"], "");
    if race
        .split('_')
        .any(|kind| matches!(kind, "door" | "object" | "servant" | "vehicle"))
    {
        return false;
    }
    if flag(a, "invincible")
        && number(&a["resourceSize"]) == 0.
        && a["resourceType"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .is_empty()
        && !flag(a, "showTargetInfo")
    {
        return false;
    }
    let parent = id(&a["parentId"]);
    let action = id(&a["basicActionId"]);
    !(parent > 0
        && action > 0
        && !race.trim().is_empty()
        && !flag(a, "elite")
        && flag(a, "cameraPenetratable")
        && peers.iter().any(|peer| {
            flag(peer, "elite")
                && !flag(peer, "cameraPenetratable")
                && id(&peer["parentId"]) == parent
                && string(&peer["race"], "").trim() == race.trim()
                && id(&peer["basicActionId"]) > 0
                && id(&peer["basicActionId"]) != action
                && eligible(peer, false, &[])
        }))
}

/// The creatures to pick cards for. `bosses` are templates that have a boss bar.
pub(super) fn npcs(value: &Value, bosses: &[Id]) -> Rows<Npc> {
    let attributes: Vec<_> = rows(value).map(|node| &node["attributes"]).collect();
    attributes
        .iter()
        .copied()
        .filter(|a| eligible(a, bosses.contains(&id(&a["id"])), &attributes))
        .map(|a| {
            (
                id(&a["id"]),
                Npc {
                    species: id(&a["speciesId"]),
                    size: string(&a["size"], "all"),
                },
            )
        })
        .collect()
}
