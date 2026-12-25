use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog, Vec3};
use toolbox_mod_ping_remover_legacy::{
    library::Packets,
    prediction::{
        effects::{Contracts, Effects},
        skills::{
            evaluate::{Evaluate, Frame},
            metadata::Tables,
            table,
        },
    },
};
use toolbox_native::{
    library_state::Library,
    plugins::host,
    runtime::{Runtime, Scope},
};
#[test]
fn predicted_stages_ends_arrows_geometry_and_effect_mutations_match_original_packet_bytes() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-prediction-skill-packets-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    assert_eq!(reference["cases"].as_array().unwrap().len(), 150);
    let now = reference["now"].as_u64().unwrap();
    let Some(root) = toolbox_native::test_env::reference_dir() else {
        return;
    };
    let source = root.join("mods/ping-remover-legacy");
    let catalog = Arc::new(ProtocolCatalog::load(&root.join("data"), "pc", 100).unwrap());
    let padding = Arc::new(
        PaddingTable::load_from_file(
            &root
                .join("node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json"),
        )
        .unwrap(),
    );
    let mut dispatch = Dispatch::new(catalog, padding, 376012, 100, 2, "pc", true);
    let mut runtime = Runtime::default();
    let owner = runtime.load("library", Scope::Network(1)).unwrap();
    let library =
        Library::install(&mut runtime, &owner, &mut dispatch, Arc::new(move || now)).unwrap();
    let tables = Arc::new(Tables::default());
    let definitions = tables.clone();
    let categories = tables.clone();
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
            passives: Arc::new(|| json!({})),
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
        if file != loaded {
            tables
                .replace(
                    table::parse(&std::fs::read(source.join(file)).unwrap()).unwrap(),
                    json!({}),
                )
                .unwrap();
            tables.clear_arrows();
            loaded = file.into();
        }
        let options = &case["options"];
        let skill = case["skill"].as_u64().unwrap() as u32;
        if options["hold"] == true {
            tables
                .edit(skill, |info| {
                    info["holdIfNotMoving"] = json!(true);
                    Ok(())
                })
                .unwrap();
        }
        if let Some(counter) = options["counter"].as_u64() {
            tables.restore_counter(counter);
        }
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
        let patch = options["patch"].as_u64().unwrap_or(100) as u32;
        let location = json!({"x":1,"y":2,"z":3});
        let action_effects = json!({"dist":0.5,"effectScale":1.1});
        let published = Arc::new(Mutex::new(action_effects.clone()));
        let frame = Frame {
            player: Arc::new(json!({"job":job,"templateId":10101+job,"gameId":111,"aspd":1.25,"stamina":500,"inven":{"weapon":true}})),
            action: json!({"inAction":options["inAction"]!=false,"lastStage":{"stage":0,"id":7,"skill":{"id":skill}},"speed":{"real":1.3,"stage":1.2,"projectile":1.4,"fixed":1,"not_fixed":1.3},"effects":action_effects}).into(),
            last: json!({"latest":{"loc":location,"w":1,"skill":{"id":skill}},"packet":{"C_START_INSTANCE_SKILL":{"skill":{"id":if options["endpoint"]==true{skill}else{0}},"endpoints":if options["endpoint"]==true{json!([{"x":9,"y":8,"z":7}])}else{json!([])}},"C_START_SKILL":{"moving":options["moving"]!=false}}}).into(),
            position: Arc::new(json!({"loc":{"x":50,"y":60,"z":70},"w":0.4})).into(),
            jitter: 10.,
            ping_avg: 50.,
            patch,
            toolbox: true,
            cooldown: Arc::new(|_, _| panic!("Packet emission must not query cast legality")),
            crowd_control: Arc::new(|_| panic!("Packet emission must not query crowd control")),
            shield_counter: Arc::new(|_| panic!("Packet emission must not query Shield Counter")),
            knockdown: Arc::new(|_| panic!("Packet emission must not query knockdown")),
        };
        effects.restore(json!({"abnormality":{},"serverAbnormality":{},"glyphs":{},"buffs":{},"talents":{},"skillPolishing":if options["polishing"]==true{json!({"16084501":true,"16084560":true})}else{json!({})},"category":{},"armorRolls":{}})).unwrap();
        let evaluate = Evaluate {
            tables: &tables,
            effects: &effects,
            frame: &frame,
            now,
        };
        let packets = Packets::new(patch).unwrap();
        let mut result = Value::Null;
        match case["op"].as_str().unwrap() {
            "stage" => {
                let updated = published.clone();
                evaluate
                    .send_stage(
                        &mut dispatch,
                        &packets,
                        skill,
                        options["continuation"] == true,
                        options["stage"].as_u64().map(|stage| stage as u32),
                        move |effects| {
                            *updated.lock().unwrap() = effects;
                            Ok(())
                        },
                    )
                    .unwrap_or_else(|error| panic!("Stage {index}: {error:#}"));
            }
            "end" => evaluate
                .send_end(
                    &mut dispatch,
                    &packets,
                    skill,
                    options["type"].as_i64().unwrap_or(0) as i32,
                    if options["location"] == true {
                        Some(Vec3 {
                            x: 9.,
                            y: 8.,
                            z: 7.,
                        })
                    } else {
                        None
                    },
                    options["useLocation"] == true,
                )
                .unwrap(),
            "arrow" => {
                result = json!(evaluate
                    .send_arrow(&mut dispatch, &packets, skill, options["byGrant"] == true)
                    .unwrap())
            }
            op => panic!("Unknown {op}"),
        };
        let sent: Vec<_> = dispatch
            .emitted_packets
            .drain(..)
            .map(|packet| {
                assert!(!packet.outgoing);
                packet
                    .data
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            })
            .collect();
        assert!(
            dispatch.hook_errors.is_empty(),
            "Emitter hooks at {index}: {:?}",
            dispatch.hook_errors
        );
        assert!(runtime.errors().is_empty());
        assert_eq!(
            json!(sent),
            case["sent"],
            "Skill packet at {index}: {file} {skill} {}",
            case["op"]
        );
        assert_eq!(result, case["result"], "Arrow result at {index}");
        assert_eq!(
            json!(tables.counter()),
            case["counter"],
            "Counter at {index}"
        );
        assert_eq!(
            *published.lock().unwrap(),
            case["effects"],
            "Effects alias at {index}"
        );
        assert_eq!(tables.arrows(), case["arrows"], "Arrows at {index}");
    }
    runtime.shutdown(&mut dispatch);
    assert_eq!(runtime.resource_counts(), (0, 0, 0, 0));
}
