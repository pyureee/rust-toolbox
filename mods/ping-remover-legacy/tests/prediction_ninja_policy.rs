use serde_json::{json, Value};
use toolbox_mod_ping_remover_legacy::prediction::ninja_retry::{self, Mode};
#[test]
fn ninja_static_profiles_and_retry_policy_match_every_source_entry() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-prediction-ninja-policy-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    assert_eq!(ninja_retry::profiles().len(), 608);
    for case in reference["cases"].as_array().unwrap() {
        let skill = case["id"].as_u64().unwrap() as u32;
        let active = ninja_retry::enabled(skill, 11, true, true, false);
        let policy = ninja_retry::policy(
            skill,
            active,
            case["kind"].as_str().unwrap(),
            case["duration"].as_f64().unwrap(),
        );
        let actual=policy.map(|policy|if policy.mode==Mode::None{json!({"mode":"none","maximum":null,"lateWindow":null})}else{json!({"mode":match policy.mode{Mode::None=>"none",Mode::Fixed=>"fixed",Mode::Confirmation=>"confirmation"},"maximum":policy.maximum,"lateWindow":policy.late_window.map(|value|value as u32)})}).unwrap_or(Value::Null);
        assert_eq!(actual, case["result"], "Ninja policy {case}");
    }
    assert_eq!(
        ninja_retry::third_quartile(Some(&[50., f64::NAN, 70., 10., 90., -1.]), 50., 10.),
        70.
    );
    assert_eq!(ninja_retry::third_quartile(None, 50., 10.), 60.);
}
