use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};
use toolbox_mod_ping_remover_legacy::prediction::{command::Commands, settings::FileSettings};
use toolbox_native::{
    chat::Chat,
    plugins::host,
    runtime::{Runtime, Scope},
    settings::Bank,
};
#[test]
fn nested_commands_hidden_names_case_rules_and_settings_toggles_match_source_without_retain_cycles()
{
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-prediction-command-reference.json")
    else {
        return;
    };
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.json");
    std::fs::write(&path, serde_json::to_vec(&reference["initial"]).unwrap()).unwrap();
    std::fs::create_dir_all(directory.path().join("modules/command")).unwrap();
    std::fs::write(directory.path().join("modules/command/config.json"),serde_json::to_vec(&json!({"version":3,"data":{"silent_mode":true,"login_message":false,"hide_module_names":true,"private_channel_name":"Toolbox","public_enable":true}})).unwrap()).unwrap();
    let Some(root) = toolbox_native::test_env::reference_dir() else {
        return;
    };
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
    let chat = Chat::install(
        &mut runtime,
        &mut dispatch,
        Bank::new(directory.path()).get("command").unwrap(),
        "eme",
        "live",
    )
    .unwrap();
    let packet = toolbox_native::packet::event(&mut dispatch, "S_SPAWN_ME", 3, &json!({})).unwrap();
    let bytes = dispatch
        .write_packet_bytes("S_SPAWN_ME", Some(3), &packet)
        .unwrap();
    dispatch.handle(bytes, true, false).unwrap();
    runtime.advance(&mut dispatch, 0).unwrap();
    runtime.advance(&mut dispatch, 2000).unwrap();
    let owner = runtime
        .load("prediction-command", Scope::Network(1))
        .unwrap();
    let commands = Commands::install(
        &mut host::runtime(&runtime),
        &owner,
        &mut dispatch,
        chat.clone(),
        "ping-remover-legacy",
    )
    .unwrap();
    let settings = FileSettings::open(&path);
    commands.settings(settings.clone());
    let calls = Arc::new(Mutex::new(vec![]));
    let recorded = calls.clone();
    let global = runtime.load("global", Scope::Network(1)).unwrap();
    runtime
        .register_command(&global, &["other"], move |_, _, args| {
            let mut call = vec!["other".to_owned()];
            call.extend_from_slice(args);
            recorded.lock().unwrap().push(call);
            Ok(Value::Null)
        })
        .unwrap();
    let mut duplicates = 0;
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let args = || {
            case["args"]
                .as_array()
                .map(|args| {
                    args.iter()
                        .map(|value| value.as_str().unwrap().to_owned())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        match case["kind"].as_str() {
            Some("add") => {
                let name = case["name"].as_str().unwrap().to_owned();
                let command = name.clone();
                let recorded = calls.clone();
                if commands.add(
                    &name,
                    Arc::new(move |_, args| {
                        let mut call = vec![command.clone()];
                        call.extend_from_slice(args);
                        recorded.lock().unwrap().push(call);
                        Ok(())
                    }),
                ) {
                    duplicates += 1;
                }
            }
            Some("remove") => commands.remove(case["name"].as_str().unwrap()),
            Some("exec") => {
                commands.exec(&mut dispatch, &args()).unwrap();
            }
            None => {
                let mut input = vec!["pr".to_owned()];
                input.extend(args());
                runtime.execute(&mut dispatch, &input).unwrap();
            }
            kind => panic!("Unknown {kind:?}"),
        };
        assert_eq!(
            json!(chat.logs()),
            case["messages"],
            "Command messages at {index}"
        );
        assert_eq!(
            json!(*calls.lock().unwrap()),
            case["calls"],
            "Command callbacks at {index}"
        );
        assert_eq!(
            json!(commands.names()),
            case["names"],
            "Command names at {index}"
        );
        let mut actual: Value =
            serde_json::from_str(&serde_json::to_string(&settings.data()).unwrap()).unwrap();
        if let Some(delay) = actual["delay"]
            .as_f64()
            .filter(|delay| delay.fract() == 0. && delay.abs() <= 9007199254740991.)
        {
            actual["delay"] = json!(delay as i64);
        }
        assert_eq!(actual, case["settings"], "Command settings at {index}");
        assert_eq!(duplicates, case["debug"].as_array().unwrap().len());
    }
    let weak = Arc::downgrade(&commands);
    runtime.shutdown(&mut dispatch);
    drop(commands);
    assert!(
        weak.upgrade().is_none(),
        "Self-referencing command callbacks retained the whole session"
    );
    assert!(runtime.errors().is_empty());
    assert!(dispatch.hook_errors.is_empty());
}
