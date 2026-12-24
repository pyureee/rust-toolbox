use indexmap::IndexMap;
use serde_json::Value;
#[test]
fn all_fps_game_menu_pages_match_source_with_flags_lists_and_dynamic_rows() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-fps-ui-reference.json")
    else {
        return;
    };
    let Some(root) =
        toolbox_native::test_env::reference_path("mods/fps-utils-master/lib/data")
    else {
        return;
    };
    let misc: Value =
        serde_json::from_slice(&std::fs::read(root.join("miscData.json")).unwrap()).unwrap();
    let skills: IndexMap<String, IndexMap<String, Value>> =
        serde_json::from_slice(&std::fs::read(root.join("skillString.json")).unwrap()).unwrap();
    let npcs: Vec<Value> =
        serde_json::from_slice(&std::fs::read(root.join("npcData.json")).unwrap()).unwrap();
    for case in reference["cases"].as_array().unwrap() {
        let users: IndexMap<String, Value> = case["users"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let view = toolbox_mod_fps_utils::ui::View {
            cfg: &case["config"],
            misc: &misc,
            users: &users,
            skills: &skills,
            npcs: &npcs,
            abn_debug: false,
            proj_debug: false,
        };
        let window = toolbox_mod_fps_utils::render(
            &view,
            case["page"].as_str().unwrap(),
            case["arg"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(
            window.title, case["window"]["title"],
            "title {} {}",
            case["variant"], case["page"]
        );
        assert_eq!(
            toolbox_mod_fps_utils::ui::body(&window),
            case["window"]["body"],
            "body {} {}",
            case["variant"],
            case["page"]
        );
    }
}
