use serde_json::Value;
use toolbox_native::prediction::skills::table;
#[test]
fn every_class_table_and_both_plain_and_legacy_aes_formats_match_the_original_decoder() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-prediction-skill-tables-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    for case in reference["cases"].as_array().unwrap() {
        let text = case["hex"].as_str().unwrap();
        let bytes: Vec<_> = (0..text.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
            .collect();
        assert_eq!(
            table::parse(&bytes).unwrap(),
            case["value"],
            "Decoder format {}",
            case["kind"]
        );
    }
    let Some(root) = toolbox_native::test_env::reference_path("mods/ping-remover-legacy")
    else {
        return;
    };
    for case in reference["tables"].as_array().unwrap() {
        let path = root.join(case["file"].as_str().unwrap());
        let value = table::parse(&std::fs::read(&path).unwrap())
            .unwrap_or_else(|error| panic!("{}: {error:#}", path.display()));
        assert_eq!(
            value.as_object().unwrap().len() as u64,
            case["skills"].as_u64().unwrap(),
            "{}",
            path.display()
        );
    }
    for invalid in [
        b"".as_slice(),
        b"{};run()",
        b"[]",
        &[0; 16],
        b"not-a-cipher-table-1234567890",
    ] {
        assert!(table::parse(invalid).is_err());
    }
}
