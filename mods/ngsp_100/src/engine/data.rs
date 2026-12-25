//! Patch 100 resource loading and NGSP's ordered skill override lookup.
use anyhow::{Context, Result};
use flate2::read::DeflateDecoder;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::Read;

const ASSET_LIMIT: u64 = 16 * 1024 * 1024;
/// The skills of every template, each packed on its own, as only one character's are needed at a time.
/// First how many there are, then the template and the packed size of each (all u32, little endian),
/// then the packed ones in that order.
const SKILLS: &[u8] = include_bytes!("../../assets/skills.res");

fn number(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize)
}
/// Where each template is in `SKILLS`.
fn templates() -> Option<HashMap<u32, &'static [u8]>> {
    let count = number(SKILLS, 0)?;
    let mut from = 4 + count * 8;
    (0..count).map(|index| {
        let (template, size) = (number(SKILLS, 4 + index * 8)?, number(SKILLS, 8 + index * 8)?);
        let packed = SKILLS.get(from..from + size)?;
        from += size;
        Some((template as u32, packed))
    }).collect()
}

fn unpack<T: DeserializeOwned>(bytes: &[u8], name: &str) -> Result<T> {
    let mut json = Vec::new();
    DeflateDecoder::new(bytes)
        .take(ASSET_LIMIT + 1)
        .read_to_end(&mut json)
        .with_context(|| format!("Unpacking NGSP {name}"))?;
    anyhow::ensure!(json.len() as u64 <= ASSET_LIMIT, "NGSP {name} is too large");
    serde_json::from_slice(&json).with_context(|| format!("Reading NGSP {name}"))
}

macro_rules! resource {
    ($file:literal) => {
        unpack(include_bytes!(concat!("../../assets/", $file)), $file)?
    };
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Denylist {
    shared_skills: HashSet<u32>,
    force_skill_exclude: HashMap<u32, HashMap<u32, bool>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Notice {
    pub abnormies: Vec<u32>,
    pub check_interval: u64,
    #[serde(default)]
    pub min_level: u64,
    pub message: String,
    /// Classes that never get this reminder.
    #[serde(default)]
    pub exclude_jobs: Vec<u32>,
}

#[derive(Deserialize)]
struct BaseData {
    continents: HashMap<u32, String>,
}

pub(super) struct Rules {
    // Only the active character's template is unpacked, at login.
    templates: HashMap<u32, &'static [u8]>,
    overrides: Value,
    preset: Value,
    denylist: Denylist,
    pub effects: Value,
    pub notices: HashMap<String, Vec<Notice>>,
    base: BaseData,
}

pub(super) struct SkillBook {
    pub template: u32,
    pub job: u32,
    race: String,
    skills: HashMap<u32, Value>,
}

impl Rules {
    pub fn load() -> Result<Self> {
        let mut preset: Value =
            serde_json::from_str(include_str!("../../assets/emulation-tera.json"))?;
        // These pairs are adjusted by State.LoadData after loading the preset.
        if preset["4"]["4"] != true || preset["4"]["33"] != true {
            preset["4"]["4"] = false.into();
            preset["4"]["33"] = false.into();
        }
        preset["9"]["43"] = true.into();

        let mut effects = resource!("effects.res");
        merge_effects(&mut effects, resource!("effects-override.res"));
        Ok(Self {
            templates: templates().context("Reading NGSP skills.res")?,
            overrides: resource!("skills-override.res"),
            preset,
            denylist: resource!("denylistData.res"),
            effects,
            notices: resource!("battleNotifications.res"),
            base: resource!("baseData.res"),
        })
    }

    pub fn in_dungeon(&self, zone: u32) -> bool {
        self.base
            .continents
            .get(&zone)
            .is_some_and(|kind| kind == "dungeon")
    }

    pub fn for_template(&self, template: u32) -> Result<Option<SkillBook>> {
        let Some(data) = self.templates.get(&template) else {
            return Ok(None);
        };
        let Some(offset) = template.checked_sub(10101) else {
            return Ok(None);
        };
        let job = offset % 100;
        if self.preset[job.to_string()]["enabled"] != true {
            return Ok(None);
        }
        Ok(Some(SkillBook {
            template,
            job,
            race: (offset / 100).to_string(),
            skills: unpack(data, "skills.res")
                .with_context(|| format!("Reading NGSP skill template {template}"))?,
        }))
    }

    pub fn skill(&self, book: &SkillBook, skill: u32) -> Option<Value> {
        let base = (skill / 10000).to_string();
        let job = book.job.to_string();
        if self.denylist.shared_skills.contains(&skill)
            || self
                .denylist
                .force_skill_exclude
                .get(&book.job)
                .and_then(|entries| entries.get(&skill))
                == Some(&true)
            || (self.preset[&job][&base] != true && self.preset["*"][&base] != true)
        {
            return None;
        }
        let meta = book.skills.get(&skill)?;
        let job_rules = &self.overrides[&job];
        let base_rules = &job_rules[&base];
        let sub_rules = &base_rules[(skill % 100).to_string()];
        if !toolbox_plugin::settings::truthy(sub_rules) {
            return None;
        }
        let level = (((skill / 100) % 100) as i32 - 1).to_string();
        let mut merged = meta.as_object()?.clone();
        for layer in [&job_rules["*"], &base_rules["*"], sub_rules] {
            let race = &layer["race"][&book.race];
            for patch in [layer, &layer["level"][&level], race, &race["level"][&level]] {
                if let Some(fields) = patch.as_object() {
                    merged.extend(fields.clone());
                }
            }
        }
        merged.remove("race");
        merged.remove("level");
        (!toolbox_plugin::settings::truthy(merged.get("disabled").unwrap_or(&Value::Null)))
            .then_some(Value::Object(merged))
    }
}

fn merge_effects(target: &mut Value, patch: Value) {
    match (target, patch) {
        (Value::Object(target), Value::Object(patch)) => {
            for (key, value) in patch {
                merge_effects(target.entry(key).or_insert(Value::Null), value);
            }
        }
        (Value::Array(target), Value::Array(patch)) => target.extend(patch),
        (target, patch) => *target = patch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_100_rules_apply_template_race_and_skill_preset() {
        let rules = Rules::load().unwrap();
        let human_warrior = rules.for_template(10101).unwrap().unwrap();
        let other_warrior = rules.for_template(10501).unwrap().unwrap();
        let human = rules.skill(&human_warrior, 10100).unwrap();
        let other = rules.skill(&other_warrior, 10100).unwrap();
        assert_eq!(human["distance"], 47.534);
        assert_eq!(other["distance"], 35.4914246);
        assert_eq!(human["length"], 566.4);
        assert_eq!(human["realType"], "combo");
        assert!(rules.skill(&human_warrior, 130100).is_none());
        assert!(rules.skill(&human_warrior, 190039).is_none());
        assert!(rules.skill(&human_warrior, u32::MAX).is_none());
        assert!(rules.for_template(42).unwrap().is_none());
    }

    /// The same 99 templates and as many bytes as when they were packed all together.
    #[test]
    fn every_template_unpacks() {
        let templates = templates().unwrap();
        let sizes = templates.values().map(|packed| {
            let mut text = String::new();
            DeflateDecoder::new(*packed).read_to_string(&mut text).unwrap()
        });
        assert_eq!((templates.len(), sizes.sum::<usize>()), (99, 6_911_435));
        let rules = Rules::load().unwrap();
        for template in templates.keys() { rules.for_template(*template).unwrap(); }
    }
}
