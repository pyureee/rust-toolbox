use toolbox_meter::hotkeys::*;
#[test]
fn original_hotkey_xml_retains_bindings_and_copy_presets() {
    let Some(path) = toolbox_core::test_env::reference_path(
        "mods/shinra-meter-asura/resources/config/hotkeys.xml",
    ) else {
        return;
    };
    let text = std::fs::read_to_string(path).unwrap();
    let keys = Hotkeys::import_xml(&text).unwrap();
    assert_eq!(keys.actions(46, 0), vec![Action::Reset]);
    assert_eq!(keys.actions(46, CTRL), vec![Action::ResetCurrent]);
    assert_eq!(keys.actions(33, CTRL), vec![Action::ClickThrough]);
    assert_eq!(keys.actions(34, CTRL), vec![Action::ExcelSave]);
    assert_eq!(keys.actions(35, SHIFT), vec![Action::Copy(1)]);
    assert_eq!(keys.copies.len(), 2);
    assert_eq!(keys.copies[0].order_by, "hits_received");
    assert_eq!(keys.copies[1].limit_name_length, 10);
    assert!(keys.actions(46, ALT).is_empty());
}
#[test]
fn modifier_matching_is_exact_and_disabled_keys_never_trigger() {
    let keys = Hotkeys::default();
    assert!(keys.actions(0, 0).is_empty());
    assert!(keys.actions(46, CTRL | SHIFT).is_empty());
    assert_eq!(Hotkey::new("F12", CTRL).code(), 123);
    assert_eq!(Hotkey::new("PageUp", CTRL).label(), "Ctrl+PageUp");
    assert_eq!(
        Hotkeys::import_xml("<hotkeys><reset><key>BadKey</key></reset></hotkeys>").is_err(),
        true
    );
}
