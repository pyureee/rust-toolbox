use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_mod_ping_remover_legacy::prediction::{
    effects::{Contracts, Effects},
    skills::{
        evaluate::{Evaluate, Frame, Request},
        metadata::{Arrow, Tables},
        overrides, table,
    },
};
use toolbox_native::{
    library_state::Library,
    plugins::host,
    runtime::{Runtime, Scope},
};
fn normal(value: Value) -> Value {
    match value {
        Value::Number(number) => {
            if let Some(value) = number.as_f64().filter(|value| {
                value.is_finite() && value.fract() == 0. && value.abs() <= 9007199254740991.
            }) {
                json!(value as i64)
            } else {
                Value::Number(number)
            }
        }
        Value::Array(values) => Value::Array(values.into_iter().map(normal).collect()),
        Value::Object(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, normal(value)))
                .collect(),
        ),
        value => value,
    }
}
fn request(overrides: &Value) -> Request {
    Request {
        by_grant: overrides["byGrant"] == true,
        press: Some(overrides["press"].as_bool().unwrap_or(true)),
        original: None,
    }
}
fn frame(job: u32, case: &Value, now: u64) -> Frame {
    let overrides = &case["overrides"];
    let current = case["current"].as_u64().unwrap();
    let age = case["age"].as_u64().unwrap();
    let start = now - age;
    let location = json!({"x":1,"y":2,"z":3});
    let scalar = |key: &str, default: f64| overrides[key].as_f64().unwrap_or(default);
    let cooldown = overrides["cooldown"] == true;
    let crowd = overrides["crowd"].as_i64().unwrap_or(0) as i32;
    let shield = overrides["shield"] == true;
    let knockdown = overrides["knockdown"] == true;
    Frame {
        player: Arc::new(json!({"job":job,"templateId":10101+job,"gameId":111,"aspd":scalar("aspd",1.25),"stamina":scalar("stamina",500.),"inven":{"weapon":overrides["weapon"]!=false}})),
        action: json!({"inAction":current!=0,"inSpecialAction":overrides["special"]==true,"lastStage":{"skill":{"id":current},"stage":overrides["stage"].as_i64().unwrap_or(0),"_time":start,"_stageTime":start,"loc":location,"w":1,"id":7},"serverStage":{"_time":overrides["serverTime"].as_u64().unwrap_or(start-1)},"speed":{"real":scalar("real",1.25),"stage":1.25,"projectile":1.25,"fixed":1,"not_fixed":1.25},"effects":{"dist":1,"effectScale":1},"keptMovingCharge":overrides["kept"].clone()}).into(),
        last: json!({"latest":{"skill":{"id":current},"loc":location,"dest":{"x":101,"y":202,"z":3},"w":1,"moving":true},"defendSuccess":{"_time":overrides["blockTime"].as_u64().unwrap_or(start-100)},"packet":{"C_START_SKILL":{"moving":true,"endpoints":[]},"C_START_INSTANCE_SKILL":{"moving":true,"endpoints":[]}}}).into(),
        position: Arc::new(json!({"loc":location,"w":1})).into(),
        jitter: scalar("jitter", 10.),
        ping_avg: scalar("pingAvg", scalar("ping", 50.)),
        patch: overrides["patch"].as_u64().unwrap_or(100) as u32,
        toolbox: true,
        cooldown: Arc::new(move |_, _| Ok(cooldown)),
        crowd_control: Arc::new(move |_| Ok(crowd)),
        shield_counter: Arc::new(move |_| shield),
        knockdown: Arc::new(move |_| knockdown),
    }
}
fn inspect(evaluate: &Evaluate, skill: u32) -> Value {
    let count = evaluate.stage_count(skill);
    json!({"count":count,"speed":evaluate.speed(skill).unwrap().value(),"animation":(0..count.max(1)).map(|stage|evaluate.animation_length(skill,stage,1.25).unwrap()).collect::<Vec<_>>(),"all":evaluate.animation_all(skill,1.25,None).unwrap(),"retry":evaluate.retry_count(skill),"retryDelay":evaluate.retry_delay(skill),"futureRetry":evaluate.allow_future_retry(skill),"supported":evaluate.supported(skill),"delayTrue":evaluate.skill_delay(skill,Request{press:Some(true),by_grant:false,original:None}).unwrap(),"delayFalse":evaluate.skill_delay(skill,Request{press:Some(false),by_grant:false,original:None}).unwrap(),"stageDelay":evaluate.action_stage_delay(skill),"cancel1":evaluate.cancel_with_type(skill,1),"cancel2":evaluate.cancel_with_type(skill,2)})
}
#[test]
fn resolver_speed_animation_and_cast_legality_match_source_across_all_race_tables() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-prediction-skills-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    assert_eq!(reference["cases"].as_array().unwrap().len(), 8430);
    assert_eq!(reference["sourceErrors"], json!([]));
    let now = reference["now"].as_u64().unwrap();
    let Some(root) = toolbox_native::test_env::reference_dir() else {
        return;
    };
    let source = root.join("mods/ping-remover-legacy");
    let config: Value =
        serde_json::from_slice(&std::fs::read(source.join("skills.json")).unwrap()).unwrap();
    let catalog = Arc::new(ProtocolCatalog::load(&root.join("data"), "pc", 100).unwrap());
    let mut dispatch = Dispatch::new(
        catalog,
        Arc::new(PaddingTable::default()),
        376012,
        100,
        2,
        "pc",
        true,
    );
    let mut runtime = Runtime::default();
    let owner = runtime.load("library", Scope::Network(1)).unwrap();
    let library =
        Library::install(&mut runtime, &owner, &mut dispatch, Arc::new(move || now)).unwrap();
    let tables = Arc::new(Tables::default());
    let definitions = tables.clone();
    let categories = tables.clone();
    let passives = Arc::new(Mutex::new(json!({})));
    let passive = passives.clone();
    let owner = runtime.load("effects", Scope::Network(1)).unwrap();
    let effects = Effects::install(
        &mut host::runtime(&runtime),
        &owner,
        &mut dispatch,
        library,
        Arc::new(move || now),
        Contracts {
            skill_effects: Arc::new(move |id| Ok(definitions.effects(id))),
            categories: Arc::new(move |id| Ok(categories.categories(id))),
            abnormal_data: Arc::new(|_| None),
            passives: Arc::new(move || passive.lock().unwrap().clone()),
            enabled: Arc::new(|| true),
        },
    )
    .unwrap();
    let classes = [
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
    let mut loaded = String::new();
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let file = case["file"].as_str().unwrap();
        let class = std::path::Path::new(file)
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .to_lowercase();
        let job = classes
            .iter()
            .position(|candidate| *candidate == class)
            .unwrap() as u32;
        if file != loaded {
            let table = table::parse(&std::fs::read(source.join(file)).unwrap()).unwrap();
            tables
                .replace(
                    table,
                    config.get(&class).cloned().unwrap_or_else(|| json!({})),
                )
                .unwrap();
            loaded = file.into();
        }
        let overrides = &case["overrides"];
        if overrides["priest"] == false {
            continue;
        }
        *passives.lock().unwrap() = overrides
            .get("passives")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let info=overrides.get("effects").cloned().unwrap_or_else(||json!({"abnormality":{},"serverAbnormality":{},"glyphs":{},"buffs":{},"talents":{},"skillPolishing":{},"category":{},"armorRolls":{}}));
        effects.restore(info).unwrap();
        if let Some(arrow) = overrides.get("arrow") {
            tables.set_arrow(
                arrow["input"].as_u64().unwrap() as u32,
                Arrow {
                    skill: arrow["skill"].as_u64().unwrap() as u32,
                    until: arrow["until"].as_u64().unwrap(),
                },
            );
        }
        let frame = frame(job, case, now);
        let evaluate = Evaluate {
            tables: &tables,
            effects: &effects,
            frame: &frame,
            now,
        };
        let skill = case["skill"].as_u64().unwrap() as u32;
        let actual = if case["op"] == "inspect" {
            inspect(&evaluate, skill)
        } else {
            let mut request = request(overrides);
            let plan = evaluate
                .new_skill(skill, request)
                .unwrap_or_else(|error| panic!("Resolver case {index}: {case}: {error:#}"));
            request.original = Some(skill);
            let value = plan.value();
            json!({"canCast":evaluate.can_cast(&value,request).unwrap(),"plan":value})
        };
        if normal(actual.clone()) != normal(case["expected"].clone()) {
            let failure = toolbox_native::test_env::docs_dir()
                .map(|d| d.join("native-prediction-skills-failure.json"))
                .unwrap_or_else(|| std::env::temp_dir().join("native-prediction-skills-failure.json"));
            std::fs::write(
                &failure,
                serde_json::to_vec_pretty(&json!({"index":index,"case":case,"actual":actual}))
                    .unwrap(),
            )
            .unwrap();
            panic!("Skill comparison mismatch at {index}: {file} {} skill {skill}; see {}",case["op"], failure.display());
        }
    }
    runtime.shutdown(&mut dispatch);
    assert_eq!(runtime.resource_counts(), (0, 0, 0, 0));
}
#[test]
fn every_bundled_class_override_matches_all_race_tables_and_both_server_modes() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-prediction-overrides-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    assert_eq!(reference["cases"].as_array().unwrap().len(), 198);
    let Some(root) = toolbox_native::test_env::reference_path("mods/ping-remover-legacy")
    else {
        return;
    };
    let classes = [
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
    for case in reference["cases"].as_array().unwrap() {
        let file = case["file"].as_str().unwrap();
        let class = std::path::Path::new(file)
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .to_lowercase();
        let job = classes
            .iter()
            .position(|candidate| *candidate == class)
            .unwrap() as u32;
        let original = table::parse(&std::fs::read(root.join(file)).unwrap()).unwrap();
        let tables = Tables::default();
        tables.replace(original.clone(), json!({})).unwrap();
        overrides::apply(
            &tables,
            job,
            case["menma"].as_bool().unwrap(),
        )
        .unwrap_or_else(|error| panic!("Override {file} mode {}: {error:#}", case["menma"]));
        let actual = tables.snapshot();
        for (id, value) in original.as_object().unwrap() {
            let expected = case["changed"].get(id).unwrap_or(value);
            assert_eq!(
                normal(actual[id].clone()),
                normal(expected.clone()),
                "Override {file}, skill {id}, MT {}",
                case["menma"]
            );
        }
    }
}
#[test]
fn metadata_overrides_commit_atomically_and_keep_counter_and_config_lifetimes_distinct() {
    let tables = Tables::default();
    tables
        .replace(
            json!({"10100":{"type":"normal"},"0010100":{"type":"ignored"},"20200":false}),
            json!({"1":{"0":false}}),
        )
        .unwrap();
    assert_eq!(tables.count(), 3);
    assert!(tables.disabled(10100));
    assert!(tables.info(20200).is_none());
    assert_eq!(tables.info(10100).unwrap()["type"], "normal");
    tables
        .edit(10100, |value| {
            assert!(tables.info(10100).is_some());
            value["type"] = json!("changed");
            Ok(())
        })
        .unwrap();
    assert_eq!(tables.info(10100).unwrap()["type"], "changed");
    tables.restore_counter(u32::MAX as u64);
    assert_eq!(tables.next_counter().unwrap(), 4294967296);
    tables.set_arrow(
        10100,
        Arrow {
            skill: 10200,
            until: 100,
        },
    );
    tables.clear();
    assert_eq!(tables.count(), 0);
    assert!(!tables.disabled(10100));
    assert_eq!(tables.counter(), 4294967296);
    assert_eq!(tables.arrow(10100).unwrap().skill, 10200);
    assert!(tables.edit(10100, |_| Ok(())).is_err());
}
