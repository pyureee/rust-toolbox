use std::time::Duration;
use toolbox_native::{frontend::Controller, profile, transport::FastConnectConfig};

#[test]
fn auto_never_stops_at_a_zero_or_positive_rtt() {
    let mut config = FastConnectConfig::default();
    config.target_rtt_ms = 0;
    assert!(!config.target_met(Duration::ZERO));
    assert!(!config.target_met(Duration::from_millis(25)));
    config.target_rtt_ms = 160;
    assert!(config.target_met(Duration::from_millis(160)));
    assert!(!config.target_met(Duration::from_millis(161)));
}

#[test]
fn edits_persist_reload_and_keep_advanced_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("profile");
    profile::init_demo(&root).unwrap();
    let path = root.join("fast-connect.json");
    let original = r#"{"enabled":false,"targetRttMs":155,"maxAttempts":4,"futureField":"keep"}"#;
    std::fs::write(&path, original).unwrap();
    {
        let controller = Controller::open(&root).unwrap();
        assert_eq!(controller.fast_connect_settings().0.target_rtt_ms, 155);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        let cfg = controller.update_fast_connect(Some(true), Some(0)).unwrap();
        assert!(cfg.enabled);
        assert_eq!(cfg.max_attempts, 4);
        assert_eq!(cfg.target_rtt_ms, 0);
    }
    let controller = Controller::open(&root).unwrap();
    assert_eq!(controller.fast_connect_settings().0.target_rtt_ms, 0);
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["futureField"], "keep");
    controller.update_fast_connect(None, Some(200)).unwrap();
    assert!(controller.fast_connect_settings().0.enabled);
    assert_eq!(controller.fast_connect_settings().0.target_rtt_ms, 200);
}

#[test]
fn malformed_existing_file_is_not_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("profile");
    profile::init_demo(&root).unwrap();
    let path = root.join("fast-connect.json");
    std::fs::write(&path, "{not json").unwrap();
    let controller = Controller::open(&root).unwrap();
    assert!(controller.fast_connect_settings().1.is_some());
    assert!(controller.update_fast_connect(Some(false), None).is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "{not json");
}
