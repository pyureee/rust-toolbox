use serde_json::{json, Value};
use std::{
    fs,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_native::{
    client_data::ClientData,
    game::{GameState, State},
    game_model::{Container, Model},
    query::Broker,
    runtime::{Runtime, Scope},
};
fn normalize(value: Value) -> Value {
    match value {
        Value::Number(number) => {
            if number
                .as_i64()
                .is_some_and(|number| number.unsigned_abs() > 9007199254740991)
                || number
                    .as_u64()
                    .is_some_and(|number| number > 9007199254740991)
            {
                json!(number.to_string())
            } else if let Some(value) = number
                .as_f64()
                .filter(|value| value.fract() == 0.0 && value.abs() <= 9007199254740991.0)
            {
                json!(value as i64)
            } else {
                Value::Number(number)
            }
        }
        Value::Array(values) => Value::Array(values.into_iter().map(normalize).collect()),
        Value::Object(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, normalize(value)))
                .collect(),
        ),
        _ => value,
    }
}
fn number(value: i128) -> Value {
    if value.unsigned_abs() <= 9007199254740991 {
        json!(value as i64)
    } else {
        json!(value.to_string())
    }
}
fn snapshot(game: &GameState, model: &Model) -> Value {
    let state = game.snapshot();
    let mut abnormalities = serde_json::Map::new();
    for id in model.me.abnormality_ids() {
        let (abnormality, remaining) = model.me.abnormality(id).unwrap();
        let data = model
            .me
            .data
            .get("abnormalities", u64::from(id))
            .map(|attributes| json!(&*attributes.lock().unwrap()))
            .unwrap_or(Value::Null);
        abnormalities.insert(id.to_string(),json!({"id":id,"stacks":abnormality.stacks,"until":number(abnormality.until),"remaining":number(remaining as i128),"data":data}));
    }
    let inventory = &model.inventory;
    let mut metadata = inventory.metadata();
    let items: Vec<_> = inventory
        .items(Container::All)
        .unwrap()
        .iter()
        .map(|item| {
            let item = item.lock().unwrap();
            let mut fields = item.fields.clone();
            if let Some(data) = &item.data {
                fields.insert("data".into(), json!(&*data.lock().unwrap()));
            }
            Value::Object(fields)
        })
        .collect();
    let metadata = metadata.as_object_mut().unwrap();
    metadata.insert("items".into(), json!(items));
    metadata.insert("weaponEquipped".into(), json!(inventory.weapon_equipped()));
    metadata.insert("crystals".into(), json!(inventory.equipment_crystals()));
    metadata.insert(
        "passivities".into(),
        json!(inventory.equipment_passivities()),
    );
    metadata.insert(
        "amount100".into(),
        json!(inventory.total(Container::All, &[100]).unwrap()),
    );
    metadata.insert(
        "bag100".into(),
        inventory
            .total(Container::Bag, &[100])
            .map(|amount| json!(amount))
            .unwrap_or(json!("not-ready")),
    );
    metadata.insert(
        "pockets100".into(),
        inventory
            .total(Container::Pockets, &[100])
            .map(|amount| json!(amount))
            .unwrap_or(json!("not-ready")),
    );
    let (id, kind) = model.contract.snapshot();
    normalize(
        json!({"state":match state.state{State::Invalid=>0,State::CharacterLobby=>1,State::Ingame=>2},"loading":state.loading,"isTBA":state.is_tba,
        "me":model.me.snapshot(),"flags":{"mounted":model.me.mounted(),"inCombat":model.me.in_combat(),"onPegasus":model.me.on_pegasus(),"inOpenWorld":model.me.in_open_world(),"inBattleground":model.me.in_battleground(),"inDungeon":model.me.in_dungeon(),"inCivilUnrest":model.me.in_civil_unrest()},"abnormalities":abnormalities,"inventory":metadata,"party":model.party.members(),"glyphs":model.glyphs.known(),"talents":model.talents.perks(),"contract":{"id":id,"type":kind,"active":model.contract.active()}}),
    )
}
fn client(reference: &Value) -> Arc<ClientData> {
    let requests = Arc::new(Mutex::new(vec![]));
    let sent = requests.clone();
    let broker = Broker::new(
        Arc::new(move |_, _, payload| {
            sent.lock().unwrap().push(payload);
            Ok(())
        }),
        Arc::new(|| 0),
    );
    let cache = ClientData::start(1, 100, broker.clone()).unwrap();
    let nodes = |table: &str| {
        Value::Array(
            reference["cache"][table]
                .as_array()
                .unwrap()
                .iter()
                .map(|attributes| json!({"attributes":attributes,"children":[]}))
                .collect(),
        )
    };
    for (index, data) in [
        nodes("users"),
        json!([]),
        nodes("continents"),
        nodes("items"),
        json!([]),
        nodes("abnormalities"),
        json!([]),
    ]
    .into_iter()
    .enumerate()
    {
        let request = requests.lock().unwrap()[index].clone();
        broker
            .receive(1, json!({"id":request["id"],"success":true,"data":data}))
            .unwrap();
        cache.poll().unwrap();
    }
    assert!(cache.ready());
    cache
}
#[test]
fn all_game_state_submodules_match_original_packet_states_and_synchronous_events() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-game-state-reference.json")
    else {
        return;
    };
    assert_eq!(reference["errors"], json!([]));
    let Some(source) = toolbox_native::test_env::reference_dir() else {
        return;
    };
    let catalog = Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap());
    let padding = Arc::new(
        PaddingTable::load_from_file(
            &source
                .join("node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json"),
        )
        .unwrap(),
    );
    let mut dispatch = Dispatch::new(catalog, padding, 376012, 100, 2, "pc", true);
    let mut runtime = Runtime::default();
    let owner = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
    let game = GameState::install(
        &mut runtime,
        &owner,
        &mut dispatch,
        Arc::new(std::time::Instant::now),
    )
    .unwrap();
    let clock = Arc::new(AtomicU64::new(1700000000000));
    let wall = clock.clone();
    let model = Model::install(
        client(&reference),
        &mut runtime,
        &owner,
        &mut dispatch,
        Arc::new(move || wall.load(Ordering::Acquire)),
    )
    .unwrap();
    for feature in [
        "inventory",
        "party",
        "glyphs",
        "talents",
        "contract",
        "me.abnormalities",
    ] {
        model.initialize(&mut dispatch, feature).unwrap();
    }
    let events = Arc::new(Mutex::new(vec![]));
    let probe = runtime.load("fixture-probe", Scope::Network(1)).unwrap();
    let names = [
        (
            "game",
            &[
                "enter_game",
                "leave_game",
                "enter_character_lobby",
                "leave_character_lobby",
                "enter_loading_screen",
                "leave_loading_screen",
            ][..],
        ),
        (
            "game.me",
            &[
                "change_template",
                "change_name",
                "change_level",
                "change_zone",
                "die",
                "resurrect",
                "mount",
                "dismount",
                "enter_combat",
                "leave_combat",
                "start_pegasus",
                "finish_pegasus",
            ][..],
        ),
        ("game.inventory", &["update"][..]),
        (
            "game.party",
            &["list", "member_leave", "member_kick", "leave"][..],
        ),
        ("game.glyphs", &["change"][..]),
        ("game.talents", &["change_perks"][..]),
        ("game.contract", &["begin", "end"][..]),
    ];
    for (prefix, names) in names {
        for name in names {
            let name = format!("{prefix}.{name}");
            let recorded = name.clone();
            let trace = events.clone();
            let game = game.clone();
            runtime.on(&probe,&name,false,move|_,_,args|{trace.lock().unwrap().push(json!({"event":recorded,"args":args,"state":match game.snapshot().state{State::Invalid=>0,State::CharacterLobby=>1,State::Ingame=>2}}));Ok(())}).unwrap();
        }
    }
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        events.lock().unwrap().clear();
        clock.store(case["time"].as_u64().unwrap(), Ordering::Release);
        let text = case["input"].as_str().unwrap();
        let bytes = (0..text.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
            .collect();
        dispatch
            .handle(
                bytes,
                case["name"].as_str().unwrap().starts_with("S_"),
                false,
            )
            .unwrap();
        assert!(
            dispatch.hook_errors.is_empty(),
            "Case {index} {} errors {:?}",
            case["name"],
            dispatch.hook_errors
        );
        let actual = snapshot(&game, &model);
        if actual != case["snapshot"] {
            let path = toolbox_native::test_env::docs_dir()
                .map(|d| d.join("game-state-parity-failure.json"))
                .unwrap_or_else(|| std::env::temp_dir().join("game-state-parity-failure.json"));
            fs::write(&path,serde_json::to_vec_pretty(&json!({"case":index,"name":case["name"],"expected":case["snapshot"],"actual":actual})).unwrap()).unwrap();
            panic!(
                "Game state mismatch at case {index} {}: {}",
                case["name"],
                path.display()
            );
        }
        assert_eq!(
            normalize(json!(*events.lock().unwrap())),
            case["events"],
            "Event order at case {index} {}",
            case["name"]
        );
    }
    runtime.shutdown(&mut dispatch);
}

#[test]
fn abnormality_begin_and_refresh_preserve_signed_duration_and_expiry() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-game-state-reference.json")
    else {
        return;
    };
    let Some(source) = toolbox_native::test_env::reference_dir() else {
        return;
    };
    let mut dispatch = Dispatch::new(
        Arc::new(ProtocolCatalog::load(&source.join("data"), "pc", 100).unwrap()),
        Arc::new(PaddingTable::default()),
        376012,
        100,
        2,
        "pc",
        false,
    );
    let mut runtime = Runtime::default();
    let owner = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
    let clock = Arc::new(AtomicU64::new(1700000000000));
    let wall = clock.clone();
    let model = Model::install(
        client(&reference),
        &mut runtime,
        &owner,
        &mut dispatch,
        Arc::new(move || wall.load(Ordering::Acquire)),
    )
    .unwrap();
    model.initialize(&mut dispatch, "me.abnormalities").unwrap();
    let fields = toolbox_native::packet::event(
        &mut dispatch,
        "S_LOGIN",
        14,
        &json!({"gameId":111,"templateId":10101,"name":"Fixture"}),
    )
    .unwrap();
    let raw = dispatch
        .write_packet_bytes("S_LOGIN", Some(14), &fields)
        .unwrap();
    dispatch.handle(raw, true, false).unwrap();
    for (name, version) in [("S_ABNORMALITY_BEGIN", 4), ("S_ABNORMALITY_REFRESH", 2)] {
        for duration in [i64::MIN, -1000, -1, 0, 1, 5000, 0x7fffffff, i64::MAX] {
            let fields = toolbox_native::packet::event(
                &mut dispatch,
                name,
                version,
                &json!({"target":111,"source":111,"id":12345,"duration":duration,"stacks":2}),
            )
            .unwrap();
            let raw = dispatch
                .write_packet_bytes(name, Some(version), &fields)
                .unwrap();
            assert_eq!(
                dispatch.handle(raw.clone(), true, false).unwrap(),
                Some(raw)
            );
            assert!(
                dispatch.hook_errors.is_empty(),
                "{name}, duration={duration}: {:?}",
                dispatch.hook_errors
            );
            let (abnormality, remaining) = model.me.abnormality(12345).unwrap();
            assert_eq!(abnormality.until, 1700000000000i128 + i128::from(duration));
            assert_eq!(remaining, i128::from(duration).max(0) as u128);
            assert_eq!(abnormality.stacks, 2);
        }
    }
    runtime.shutdown(&mut dispatch);
}
