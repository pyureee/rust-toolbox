use serde_json::Value;
use toolbox_native::{const_data, input::Binding, macro_maker::definition::Definition};
#[test]
fn all_class_presets_and_example_config_are_literal_native_data_with_supported_keys() {
    let Some(root) = toolbox_native::test_env::reference_path("mods/macro-maker-master") else {
        return;
    };
    let mut count = 0;
    for file in std::fs::read_dir(root.join("macros")).unwrap() {
        let file = file.unwrap();
        if file
            .path()
            .extension()
            .is_some_and(|extension| extension == "js")
        {
            let value = const_data::object(&std::fs::read_to_string(file.path()).unwrap()).unwrap();
            let definition = Definition::compile(value)
                .unwrap_or_else(|error| panic!("{}: {error:#}", file.path().display()));
            for action in definition
                .hotkeys
                .values()
                .chain(definition.skills.values())
                .flatten()
            {
                definition.key_for(action).unwrap_or_else(|error| {
                    panic!("{}: {action}: {error:#}", file.path().display())
                });
            }
            count += 1;
        }
    }
    assert_eq!(count, 13);
    let example =
        const_data::object(&std::fs::read_to_string(root.join("Matt.js")).unwrap()).unwrap();
    Definition::compile(example).unwrap();
}
#[test]
fn aliases_duplicate_actions_and_modifier_normalization_follow_the_source_compiler() {
    let definition=Definition::compile(serde_json::json!({"enabled":true,"toggleRepeaterKey":"down","hotkeys":{"shift+q":{"enabled":true,"repeater":true,"onPress":{"action":"keyTap","key":"1"}}},"skills":{"10":{"enabled":true,"key":"shift+q","onPress":[{"action":"keyTap","key":"2"}],"onCast":{"action":"keyRepeat","skill":10,"duration":100,"interval":10}}}})).unwrap();
    assert_eq!(definition.hotkeys["+q"].len(), 2);
    assert_eq!(definition.skills["10"].len(), 1);
    assert_eq!(definition.repeaters.len(), 1);
    let key = definition
        .key_for(&definition.skills["10"][0])
        .unwrap()
        .unwrap();
    assert_eq!(key, Binding::parse("shift+q").unwrap());
    assert_eq!(definition.toggle.name, "down");
    assert!(definition.use_input);
    assert!(definition
        .key_for(&serde_json::json!({"action":"keyTap","key":Value::Null}))
        .unwrap()
        .is_none());
}

#[test]
fn macro_skill_switch_mutes_both_triggers_but_not_repeating_or_other_skills() {
    let mut data = serde_json::json!({"skills":{
        "1":{"enabled":true,"macroEnabled":false,"key":"q","repeater":true,
            "onCast":{"action":"keyTap","key":"2"},"onPress":{"action":"keyTap","key":"3"}},
        "2":{"enabled":true,"key":"e","onPress":{"action":"keyTap","key":"4"}}
    }});
    let off = Definition::compile(data.clone()).unwrap();
    assert_eq!(off.repeaters, vec![Binding::parse("q").unwrap()]);
    assert!(off.skills.is_empty() && !off.hotkeys.contains_key("q"));
    assert!(off.hotkeys.contains_key("e"));
    data["skills"]["1"]["macroEnabled"] = true.into();
    let on = Definition::compile(data).unwrap();
    assert_eq!(on.repeaters, off.repeaters);
    assert!(on.hotkeys.contains_key("q") && on.skills.contains_key("1"));
}

#[test]
fn repeater_only_keeps_disabled_skill_actions_dormant() {
    let definition = Definition::compile(serde_json::json!({"skills":{
        "1":{"enabled":false,"key":"q","repeater":true,"repeaterOnly":true,
            "onCast":{"action":"keyTap","key":"2"},"onPress":{"action":"keyTap","key":"3"}},
        "2":{"enabled":false,"key":"e","repeater":true}
    }})).unwrap();
    assert_eq!(definition.repeaters, vec![Binding::parse("q").unwrap()]);
    assert!(definition.skills.is_empty() && definition.hotkeys.is_empty());
}
