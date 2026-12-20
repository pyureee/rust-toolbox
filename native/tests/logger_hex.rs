use serde_json::Value;
#[test]
fn native_hex_tool_matches_original_numeric_conversions_and_preserves_raw_utf16_units() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-logger-hex-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let actual = toolbox_native::logger::hex::read(case["input"].as_str().unwrap());
        assert_eq!(actual.value, case["value"], "Hex at {index}: {case}");
        assert_eq!(
            serde_json::json!(actual.string_units),
            case["stringUnits"],
            "Raw UTF16 at {index}"
        );
    }
    let (hex, ascii) = toolbox_native::logger::hex::view(&(0..=31).collect::<Vec<_>>());
    assert_eq!(
        hex,
        "00010203 04050607 08090a0b 0c0d0e0f 10111213 \n14151617 18191a1b 1c1d1e1f "
    );
    assert_eq!(ascii, "....................\n............");
}
