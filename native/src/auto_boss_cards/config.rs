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

pub const DETECTION_RANGE: u64 = 100;
pub const OPERATION_DELAY_MS: u64 = 120;
pub const ACK_TIMEOUT_MS: u64 = 5000;

pub fn defaults() -> Value {
    json!({
        "enabled": true,
        "healerMagicResist": 0,
        "fixedCollectionEffect": 0,
        "secondaryCollectionEffect": 0,
        "changeDeck": false
    })
}

#[derive(Clone, PartialEq)]
pub(super) struct Config {
    pub enabled: bool,
    /// Named differently from the old `manageCards`, which saved settings may
    /// still hold as true. Swapping the player's deck needs a fresh yes.
    pub change_deck: bool,
    pub healer_mresist: f64,
    pub fixed_collection_effect: Option<Id>,
    pub secondary_collection_effect: Option<Id>,
}

pub(super) struct Mode {
    pub fixed_collection_effect: Option<Id>,
    pub secondary_collection_effect: Option<Id>,
    pub magical: bool,
    pub healer_support: bool,
    pub primary_fallback: Stat,
}

impl Config {
    pub fn read(data: &Value) -> Self {
        let collection_id = |name: &str| {
            data.get(name)
                .and_then(Value::as_u64)
                .and_then(|id| Id::try_from(id).ok())
                .filter(|&id| id != 0)
        };
        let healer_mresist = data
            .get("healerMagicResist")
            .map(crate::js_number::number)
            .filter(|value| value.is_finite())
            .map_or(0., |value| value.max(0.));
        let fixed_collection_effect = collection_id("fixedCollectionEffect");
        let secondary_collection_effect = collection_id("secondaryCollectionEffect")
            .filter(|&id| Some(id) != fixed_collection_effect);
        Self {
            enabled: data.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            change_deck: data.get("changeDeck").and_then(Value::as_bool).unwrap_or(false),
            healer_mresist,
            fixed_collection_effect,
            secondary_collection_effect,
        }
    }

    pub fn mode(&self, job: usize) -> Option<Mode> {
        let default = *JOB_PRIORITIES.get(job)?;
        let healer = matches!(job, 6 | 7);
        Some(Mode {
            fixed_collection_effect: self.fixed_collection_effect,
            secondary_collection_effect: self.secondary_collection_effect,
            magical: healer || default.magical(),
            healer_support: healer,
            primary_fallback: if healer {
                Stat::MagicalDefense
            } else {
                Stat::Power
            },
        })
    }
}
