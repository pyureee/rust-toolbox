#![cfg(feature = "shinra-preview")]
#[test]
fn live_meter_settings_are_visible_before_persisting_and_survive_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("profile");
    toolbox_native::profile::init_demo(&root).unwrap();
    let controller = toolbox_native::frontend::Controller::open(&root).unwrap();
    let mut preferences = controller.meter_preferences().unwrap();
    preferences.scale = 1.7;
    preferences.advanced.graph.enabled = true;
    controller
        .update_meter_preferences(0, preferences.clone(), false)
        .unwrap();
    assert_eq!(controller.meter_preferences().unwrap().scale, 1.7);
    let path = root.join("modules/shinra-meter-asura/config.json");
    assert!(!path.exists());
    controller.set_meter_preferences(0, preferences).unwrap();
    drop(controller);
    let reopened = toolbox_native::frontend::Controller::open(&root).unwrap();
    assert_eq!(reopened.meter_preferences().unwrap().scale, 1.7);
    assert!(reopened.meter_preferences().unwrap().advanced.graph.enabled);
}
