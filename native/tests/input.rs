use toolbox_native::input::{chord, parse_key, Binding, Gesture, ALT, CTRL, SHIFT};
#[test]
fn key_bindings_preserve_source_modifier_order_and_mouse_aliases_without_sending_input() {
    let binding = Binding::parse("ctrl+shift+right-click").unwrap();
    assert_eq!(binding.source_name(), "+^RButton");
    assert_eq!(binding.modifiers, SHIFT | CTRL);
    assert_eq!(binding.key.code, 2);
    assert_eq!(
        Binding::from_source_name("+^RButton").unwrap().key,
        binding.key
    );
    assert_eq!(parse_key("XButton1").unwrap().code, 5);
    assert_eq!(parse_key("XButton2").unwrap().code, 6);
    for n in 1..=24 {
        assert_eq!(parse_key(&format!("f{n}")).unwrap().code, 111 + n);
    }
    assert!(parse_key("f25").is_err());
    assert!(Binding::parse("ctrl + a").is_err());
    assert_eq!(parse_key("numpad5").unwrap().code, 101);
    assert!(parse_key("right").unwrap().extended);
}
#[test]
fn chord_encoding_releases_only_synthetic_modifiers_and_handles_held_keys() {
    let binding = Binding::parse("ctrl+alt+q").unwrap();
    let events = chord(&binding, Gesture::Tap, CTRL);
    assert_eq!(
        events
            .iter()
            .map(|event| (event.key.code, event.down))
            .collect::<Vec<_>>(),
        [(18, true), (81, true), (81, false), (18, false)]
    );
    let held = chord(&binding, Gesture::Down, CTRL | ALT);
    assert_eq!(held.len(), 1);
    assert!(held[0].down);
    let release = chord(&binding, Gesture::Up, CTRL | ALT);
    assert!(!release[0].down);
}
