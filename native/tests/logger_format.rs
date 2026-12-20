use serde_json::Value;
use toolbox_native::logger::format::{self, Packet};
fn bytes(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}
#[test]
fn original_logs_and_native_writes_preserve_the_flatbuffers_schema() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-logger-format-reference.json")
    else {
        return;
    };
    let Some(encoded) =
        toolbox_native::test_env::docs_json("native-logger-format-encoded.json")
    else {
        return;
    };
    let Some(interop) =
        toolbox_native::test_env::docs_json("native-logger-format-interop.json")
    else {
        return;
    };
    assert_eq!(interop["runtime"]["electron"], "16.0.2");
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let packets: Vec<Packet> = case["packets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| {
                let mut value = value.clone();
                if let Some(text) = value["timestamp"].as_str() {
                    value["timestamp"] = serde_json::json!(text.parse::<u64>().unwrap());
                }
                serde_json::from_value(value).unwrap()
            })
            .collect();
        assert_eq!(
            format::decode(&bytes(case["hex"].as_str().unwrap())).unwrap(),
            packets,
            "Source read at {index}"
        );
        let native = format::encode(&packets).unwrap();
        assert_eq!(
            native,
            bytes(encoded[index].as_str().unwrap()),
            "Independent source-reader qualified write at {index}"
        );
        assert_eq!(format::decode(&native).unwrap(), packets);
        assert_eq!(
            interop["nativeParsed"][index], case["sourceParsed"],
            "Original JS reader accepts native log at {index}"
        );
    }
    assert_ne!(reference["cases"][3]["sourceParsed"][0]["timestamp"].as_u64(),Some(4294967297),"Source high/low timestamp concatenation defect remains explicit; native reads the full uint64");
}
#[test]
fn corrupted_log_offsets_vectors_and_text_fail_without_unbounded_allocation() {
    let packet = Packet {
        code: 1,
        name: "Packet".into(),
        version: 1,
        fake: false,
        data: vec![1, 2, 3],
        timestamp: 1,
    };
    let valid = format::encode(&[packet]).unwrap();
    for length in 0..20 {
        assert!(format::decode(&valid[..length]).is_err());
    }
    for replacement in [[255, 255, 255, 255], [1, 0, 0, 0], [0, 0, 0, 0]] {
        let mut corrupt = valid.clone();
        corrupt[..4].copy_from_slice(&replacement);
        assert!(format::decode(&corrupt).is_err());
    }
    let mut corrupt = valid.clone();
    corrupt[4..6].copy_from_slice(&0u16.to_le_bytes());
    assert!(format::decode(&corrupt).is_err());
    let mut corrupt = valid.clone();
    let vector = 20;
    corrupt[vector..vector + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(format::decode(&corrupt).is_err());
    let name = valid.windows(6).position(|w| w == b"Packet").unwrap();
    let mut corrupt = valid.clone();
    corrupt[name] = 255;
    assert!(format::decode(&corrupt).is_err());
    let mut corrupt = valid;
    corrupt[name - 4..name].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(format::decode(&corrupt).is_err());
}
