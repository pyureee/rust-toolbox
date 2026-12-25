//! Embedded Gunner skill tables and config extracted from `ping-remover-asura` (`data/asura.dat` & `skills.json`).
use super::table;
use crate::compact_attributes::{Cell, Pool};
use anyhow::{Context, Result};
use flate2::read::ZlibDecoder;
use serde_json::Value;
use std::{
    collections::HashMap,
    io::Read,
    sync::{Arc, OnceLock},
};

const ASURA_GUNNER_ZLIB: &[u8] = include_bytes!("../../../assets/asura-gunner-skills.zlib");

static RAW_RACE_TABLES: OnceLock<HashMap<String, Vec<u8>>> = OnceLock::new();

fn race_tables() -> Result<&'static HashMap<String, Vec<u8>>> {
    if let Some(map) = RAW_RACE_TABLES.get() {
        return Ok(map);
    }
    let mut decoder = ZlibDecoder::new(ASURA_GUNNER_ZLIB);
    let mut inflated = Vec::new();
    decoder
        .read_to_end(&mut inflated)
        .context("Failed to inflate embedded Asura Gunner skill tables")?;
    let parsed: HashMap<String, Box<serde_json::value::RawValue>> =
        serde_json::from_slice(&inflated)
            .context("Failed to parse embedded Asura Gunner skill tables")?;
    let mut out = HashMap::with_capacity(parsed.len());
    for (key, raw) in parsed {
        out.insert(key, raw.get().as_bytes().to_vec());
    }
    let _ = RAW_RACE_TABLES.set(out);
    Ok(RAW_RACE_TABLES.get().unwrap())
}

/// Returns the raw JSON bytes for an Asura Gunner race table (e.g. `female`, `elin`).
pub fn raw_table_bytes(gender: &str, race: &str) -> Result<Option<&'static [u8]>> {
    let key = format!("{gender}/{race}/Gunner");
    Ok(race_tables()?.get(&key).map(Vec::as_slice))
}

/// Parses an embedded Asura Gunner race table directly into a compact `Pool`.
pub fn load_packed(gender: &str, race: &str) -> Result<(Arc<Pool>, Vec<(String, Cell)>)> {
    let bytes = raw_table_bytes(gender, race)?
        .with_context(|| format!("No embedded Asura Gunner skill table for {gender}/{race}"))?;
    table::parse_into_pool(bytes)
}

/// Parses an embedded Asura Gunner race table as a `serde_json::Value` (primarily for tests).
pub fn load_value(gender: &str, race: &str) -> Result<Value> {
    let bytes = raw_table_bytes(gender, race)?
        .with_context(|| format!("No embedded Asura Gunner skill table for {gender}/{race}"))?;
    table::parse(bytes)
}

/// Returns the Gunner entry from `ping-remover-asura/skills.json`.
pub fn skill_config() -> Value {
    const ENTRIES: &[(&str, &[&str])] = &[
        ("1", &["0", "1", "2", "20"]),
        ("2", &["0", "1", "20"]),
        ("3", &["0", "1", "2", "30"]),
        ("4", &["0", "1", "2", "3", "4", "30"]),
        ("5", &["0", "1", "10", "11", "20", "21", "31", "32"]),
        ("6", &["0", "1", "2", "20", "21", "22"]),
        (
            "7",
            &[
                "0", "1", "2", "3", "20", "21", "22", "30", "31", "32", "33", "50", "51", "52",
            ],
        ),
        (
            "9",
            &[
                "0", "10", "11", "12", "20", "21", "22", "23", "24", "25", "31", "32", "33", "34",
                "35",
            ],
        ),
        ("10", &["0", "1", "2", "20", "21", "22", "23", "24", "30"]),
        ("11", &["0", "1", "2", "30", "31"]),
        ("12", &["20"]),
        ("13", &["0", "1", "2", "20", "30"]),
        ("15", &["0", "1", "2", "30"]),
        ("18", &["0", "1", "2", "20", "21", "22", "31"]),
        ("19", &["0", "1", "2", "20", "21", "30"]),
        ("20", &["0"]),
        ("21", &["0"]),
        ("22", &["0"]),
        ("23", &["0", "1", "2"]),
        ("40", &["0", "1", "2", "31", "32"]),
        ("41", &["0", "1", "2", "30"]),
        ("42", &["1", "20", "21", "22"]),
        (
            "43",
            &[
                "0", "1", "3", "20", "21", "22", "30", "31", "40", "50", "51", "90",
            ],
        ),
        ("44", &["1", "20", "30"]),
        (
            "47",
            &[
                "0", "1", "2", "30", "40", "50", "51", "52", "53", "54", "55", "56", "57", "58",
                "59", "60", "61", "70",
            ],
        ),
        ("51", &["20"]),
        ("52", &["20"]),
        ("990", &["0", "1", "2", "3"]),
    ];
    let mut root = serde_json::Map::with_capacity(ENTRIES.len());
    for &(base, subs) in ENTRIES {
        let mut group = serde_json::Map::with_capacity(subs.len());
        for &sub in subs {
            group.insert(sub.to_owned(), Value::Bool(true));
        }
        root.insert(base.to_owned(), Value::Object(group));
    }
    Value::Object(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        compact_attributes::Cell,
        prediction::{
            data::{GunnerDataLoader, Records},
            hardcoded,
            skills::metadata::TypedSkill,
        },
    };
    use serde_json::json;
    use std::sync::Mutex;

    #[test]
    fn embedded_asura_gunner_tables_match_all_three_races_and_packed_parity() {
        let cfg = skill_config();
        assert_eq!(cfg["990"]["0"], json!(true));
        assert_eq!(cfg["43"]["90"], json!(true));

        for race in ["castanic", "elin", "highelf"] {
            let (pool, packed) = load_packed("female", race).unwrap();
            let value = load_value("female", race).unwrap();
            let obj = value.as_object().unwrap();
            assert_eq!(obj.len(), 758, "female/{race}/Gunner skill count");
            assert_eq!(packed.len(), 758);

            // Key Asura balance changes vs Legacy/100.dat:
            assert!(
                !crate::settings::truthy(&obj["150100"]["fixedSpeed"]),
                "Asura Replenishment scales with aspd"
            );
            assert_eq!(obj["20101"]["cooldown"]["cooltime"], json!(65000));
            assert_eq!(obj["410101"]["cooldown"]["cooltime"], json!(80000));
            assert!(obj["410101"]["abnormalityApply"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["id"] == 30021));
            assert_eq!(obj["470101"]["cooldown"]["cooltime"], json!(55000));
            assert!(obj["470101"]["abnormalityApply"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["id"] == 10152300));
            assert_eq!(obj["51010"]["animLength"], json!([500]));
            assert!(obj.contains_key("9909900") && obj.contains_key("9909903"));

            // Verify TypedSkill packed-vs-JSON parity across every skill in the race table.
            let packed_map: HashMap<&str, Cell> =
                packed.iter().map(|(k, c)| (k.as_str(), *c)).collect();
            for (k, v) in obj {
                let from_val = TypedSkill::from_value(v);
                let from_cell = TypedSkill::from_cell(&pool, packed_map[k.as_str()]);
                assert_eq!(from_val.asura_chains, from_cell.asura_chains, "{race}/{k}");
                assert_eq!(
                    from_val.cooldown_base.map(f64::to_bits),
                    from_cell.cooldown_base.map(f64::to_bits),
                    "{race}/{k}"
                );
                assert_eq!(from_val.apply_cooldown, from_cell.apply_cooldown, "{race}/{k}");
                assert_eq!(
                    from_val.abnormality_apply.len(),
                    from_cell.abnormality_apply.len(),
                    "{race}/{k}"
                );
                for (a, b) in from_val
                    .abnormality_apply
                    .iter()
                    .zip(from_cell.abnormality_apply.iter())
                {
                    assert_eq!(a.required_passivity, b.required_passivity, "{race}/{k}");
                }
            }
        }
    }

    #[test]
    fn asura_gunner_chains_and_hardcoded_policies_match_asura() {
        let value = load_value("female", "elin").unwrap();
        let pb = TypedSkill::from_value(&value["40801"]);
        assert_eq!(pb.asura_chain(&[91001]), Some(40830));
        assert_eq!(pb.asura_chain(&[12345]), None);

        let oblit = TypedSkill::from_value(&value["430101"]);
        assert_eq!(oblit.arrow_chain, Some(90));
        assert_eq!(oblit.asura_chain(&[9999]), Some(430130));
        assert_eq!(oblit.asura_chain(&[91043]), None);
        assert_eq!(oblit.asura_chain(&[91043, 10090]), Some(430190));

        let ctx = hardcoded::Context {
            job: 9,
            active_skill: 50101,
            stamina: 500.0,
            warrior_buff: false,
            notimeline: false,
        };
        assert_eq!(ctx.animation_length(210300), Some(1950.0));
        assert_eq!(ctx.skill_delay(90100), 0);
        assert_eq!(ctx.retry_count(10100), 0);
        assert_eq!(ctx.retry_count(430101), 0);
        assert_eq!(ctx.retry_count(50101), -1);
        assert_eq!(ctx.retry_delay(50101), 20);
        assert!(!ctx.allow_future_retry(50101));

        // Non-Gunner hardcoded rules stay intact.
        let warrior = hardcoded::Context {
            job: 0,
            active_skill: 10100,
            stamina: 500.0,
            warrior_buff: true,
            notimeline: false,
        };
        assert_eq!(warrior.retry_count(290100), 0);
        assert_eq!(warrior.retry_count(400100), 20);
    }

    #[test]
    fn gunner_lazy_datacenter_loader_populates_passivities_crystals_and_items_on_frozen_records() {
        let records = Records::from_profile_fixture(json!({
            "userData": {},
            "continentChannelType": {},
            "skillConfigInfo": {},
            "abnormality": {},
            "passivity": {},
            "ccInfo": {},
            "npcData": {},
            "knockdownInfo": {},
            "loaded": true
        }));
        records.freeze().unwrap();
        use toolbox_native::{
            plugins::host::Queries,
            query::Broker as NativeBroker,
            runtime::{Runtime, Scope},
        };
        let sent = Arc::new(Mutex::new(Vec::new()));
        let out = sent.clone();
        let native_broker = NativeBroker::new(
            Arc::new(move |_, _, payload| {
                out.lock().unwrap().push(payload);
                Ok(())
            }),
            Arc::new(|| 0),
        );
        let broker: Arc<crate::query::Broker> = Arc::new(Queries(native_broker.clone()));
        let mut runtime = Runtime::default();
        let owner = runtime.load("gunner-dc", Scope::Client(1)).unwrap();
        let mut loader = GunnerDataLoader::start(records.clone(), broker, 1, owner).unwrap();
        let replies = [
            // Passivity >= 100000
            json!([{"attributes":{"id":171005100,"type":71,"prob":1,"condition":0,"conditionCategory":"91004,91043","value":0.85},"children":[]}]),
            // Passivity < 100000
            json!([{"attributes":{"id":30007,"type":71,"prob":1,"condition":0,"conditionCategory":"0","value":0.9},"children":[]}]),
            // CustomizingItems
            json!({"children":[{"attributes":{"id":500,"passivityLink":"30007;171005100"}}]}),
            // customize_weapon
            json!([{"attributes":{"id":8001,"linkCustomizingId":500}}]),
            // customize_armor
            json!([]),
            // ItemData >= 100000
            json!([{"attributes":{"id":120001,"linkPassivityId":"30007"}}]),
            // ItemData < 100000
            json!([]),
        ];
        for (i, data) in replies.into_iter().enumerate() {
            assert!(!loader.poll().unwrap());
            let req = sent.lock().unwrap()[i].clone();
            native_broker
                .receive(1, json!({"id": req["id"], "success": true, "data": data}))
                .unwrap();
        }
        assert!(loader.poll().unwrap());
        assert!(records.gunner_data_loaded());
        assert_eq!(records.crystal_passivities(8001), vec![30007, 171005100]);
        assert_eq!(records.item_passivities(120001), vec![30007]);
        let p = records.passivity_shared(171005100).unwrap();
        assert_eq!(p["conditionCategory"], json!([91004, 91043]));
        assert_eq!(p["type"], json!(71));
        assert!(records.frozen());
    }
}
