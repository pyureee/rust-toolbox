use super::{catalog::Id, damage::Stat};
use serde_json::{json, Value};

pub const JOB_PRIORITIES: [Stat; 13] = [
    Stat::PhysicalCrit,
    Stat::PhysicalCrit,
    Stat::PhysicalCrit,
    Stat::PhysicalCrit,
    Stat::MagicalCrit,
    Stat::PhysicalCrit,
    Stat::MagicalDefense,
    Stat::MagicalDefense,
    Stat::MagicalCrit,
    Stat::MagicalCrit,
    Stat::PhysicalCrit,
    Stat::MagicalCrit,
    Stat::PhysicalCrit,
];

pub fn defaults() -> Value {
    let mut data = json!({
        "enabled": true, "optimizePower": true, "healerMagicResist": 0,
        "priority": "class", "secondary": "none",
        "collectionPriority": "cards", "collectionSecondary": "auto", "useSpecies": true,
        "fixedCollectionEffect": 0, "noSpeciesCollectionEffect": 0,
        "detectOnSpawn": true, "includeBams": true, "detectionRange": 100,
        "manageCards": false, "manageCombines": true, "dryRun": false, "notifications": true, "debug": false,
        "operationDelay": 120, "acknowledgementTimeout": 5000
    });
    for (job, stat) in JOB_PRIORITIES.iter().enumerate() {
        data[format!("job{job}")] = json!(stat.name());
    }
    data
}

#[derive(Clone, PartialEq)]
pub(super) struct Config {
    pub enabled: bool,
    pub optimize: bool,
    pub healer_mresist: f64,
    pub priority: Option<Stat>,
    pub secondary: Option<Stat>,
    pub collection_priority: Option<Stat>,
    pub collection_secondary: Option<Stat>,
    pub collection_fallback: bool,
    pub fixed_collection_effect: Option<Id>,
    pub no_species_collection_effect: Option<Id>,
    pub species: bool,
    pub detect: bool,
    pub bams: bool,
    pub range: u64,
    pub manage_cards: bool,
    pub collections: bool,
    pub preview: bool,
    pub notify: bool,
    pub debug: bool,
    pub delay: u64,
    pub timeout: u64,
    pub jobs: [Stat; 13],
}

pub(super) struct Mode {
    pub metrics: [Option<Stat>; 2],
    pub collection_metrics: [Option<Stat>; 2],
    pub separate_collections: bool,
    pub fixed_collection_effect: Option<Id>,
    pub no_species_collection_effect: Option<Id>,
    pub damage: bool,
    pub magical: bool,
    pub healer_support: bool,
}

impl Config {
    pub fn read(data: &Value) -> Self {
        let flag = |name: &str, default| data[name].as_bool().unwrap_or(default);
        let stat = |name: &str| data[name].as_str().and_then(Stat::parse);
        let collection_id = |name: &str| {
            data[name]
                .as_u64()
                .and_then(|id| Id::try_from(id).ok())
                .filter(|&id| id != 0)
        };
        let duration = |name: &str, default: f64, min, max| {
            let value = data
                .get(name)
                .map(crate::js_number::number)
                .unwrap_or(default);
            (if value.is_finite() { value } else { default })
                .round()
                .clamp(min, max) as u64
        };
        let healer_mresist = data
            .get("healerMagicResist")
            .map(crate::js_number::number)
            .filter(|value| value.is_finite())
            .map_or(0., |value| value.max(0.));
        Self {
            enabled: flag("enabled", true),
            optimize: flag("optimizePower", true),
            healer_mresist,
            priority: stat("priority"),
            secondary: stat("secondary"),
            collection_priority: stat("collectionPriority"),
            collection_secondary: stat("collectionSecondary"),
            collection_fallback: data["collectionSecondary"] != "none"
                && stat("collectionSecondary").is_none(),
            fixed_collection_effect: collection_id("fixedCollectionEffect"),
            no_species_collection_effect: collection_id("noSpeciesCollectionEffect"),
            species: flag("useSpecies", true),
            detect: flag("detectOnSpawn", true),
            bams: flag("includeBams", true),
            range: duration("detectionRange", 100., 10., 300.),
            manage_cards: flag("manageCards", false),
            collections: flag("manageCombines", true),
            preview: flag("dryRun", false),
            notify: flag("notifications", true),
            debug: flag("debug", false),
            delay: duration("operationDelay", 120., 50., 2000.),
            timeout: duration("acknowledgementTimeout", 5000., 1000., 30000.),
            jobs: std::array::from_fn(|job| {
                stat(&format!("job{job}")).unwrap_or(JOB_PRIORITIES[job])
            }),
        }
    }

    pub fn mode(&self, job: usize) -> Option<Mode> {
        let default = *JOB_PRIORITIES.get(job)?;
        let chosen = self.priority.unwrap_or(self.jobs[job]);
        let healer = matches!(job, 6 | 7);
        let healer_support = healer && chosen == Stat::MagicalDefense;
        let healer_offense = healer && chosen.offensive();
        let damage = self.optimize && (chosen.offensive() || healer_support);
        let metrics = [
            Some(chosen),
            if healer_offense { None } else { self.secondary },
        ];
        let cu = self
            .collection_priority
            .filter(|_| !damage)
            .unwrap_or(chosen);
        let cs = if damage || self.collection_fallback {
            metrics[1].or(match cu {
                Stat::PhysicalCrit => Some(Stat::PhysicalAttack),
                Stat::MagicalCrit => Some(Stat::MagicalAttack),
                _ => None,
            })
        } else {
            self.collection_secondary
        };
        let separate_collections =
            !damage && !healer_support && !healer_offense && self.collection_priority.is_some();
        Some(Mode {
            metrics,
            damage,
            healer_support,
            separate_collections,
            fixed_collection_effect: self.fixed_collection_effect,
            no_species_collection_effect: self.no_species_collection_effect,
            magical: if chosen == Stat::Power {
                healer || default.magical()
            } else {
                chosen.magical()
            },
            collection_metrics: if healer_support || healer_offense {
                metrics
            } else {
                [Some(cu), cs.filter(|&s| s != cu)]
            },
        })
    }
}
