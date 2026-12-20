use serde_json::Value;
use toolbox_native::logger::format::{encode, Packet};
fn main() {
    let docs = std::env::var_os("RUST_TOOLBOX_DOCS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs"));
    let reference: Value = serde_json::from_str(
        &std::fs::read_to_string(docs.join("native-logger-format-reference.json")).unwrap(),
    )
    .unwrap();
    let files: Vec<String> = reference["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|case| {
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
            encode(&packets)
                .unwrap()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        })
        .collect();
    println!("{}", serde_json::to_string(&files).unwrap());
}
