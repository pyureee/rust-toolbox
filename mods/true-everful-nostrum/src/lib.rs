//! Native port of Caali's True Everful Nostrum 2.2 (GPL-3.0). Uses the nostrum
//! and noctenium on the premium item bar again before their buffs run out.
use serde_json::{json, Value};

#[cfg(feature = "mod")]
mod engine;

pub const ID: &str = "true-everful-nostrum";

pub fn defaults() -> Value {
    json!({
        "enabled": true,
        // "power" or "crit". Not in the original.
        "multi_nostrum": "crit",
        // Not in the original either.
        "canephora": false,
        // Saved and shown by the original, but nothing in it ever reads this.
        "hide_duration": true,
        "hide_message": true,
        "keep_resurrection_invincibility": false,
        "dungeon_only": false,
        "civil_unrest": false,
        "interval": 1000,
    })
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("true-everful-nostrum", toolbox_plugin_true_everful_nostrum, engine::install);

#[cfg(test)]
mod tests {
    use super::*;
    use toolbox_native::settings::Settings;

    /// What `raw` becomes in memory and on disk when the mod loads it.
    fn load(raw: Option<Value>) -> Value {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("config.json");
        if let Some(raw) = raw {
            std::fs::write(&file, raw.to_string()).unwrap();
        }
        let settings = Settings::load(&file, ID).unwrap();
        settings.save().unwrap();
        let saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!((saved["version"].as_f64(), &saved["data"]), (Some(3.), &settings.data()));
        settings.data()
    }

    #[test]
    fn saved_settings_of_every_version_are_kept_like_in_the_original() {
        assert_eq!(load(None), defaults());
        let mine = json!({
            "enabled":false,"multi_nostrum":"power","canephora":true,"hide_duration":false,"hide_message":false,"keep_resurrection_invincibility":true,
            "dungeon_only":true,"civil_unrest":true,"interval":750
        });
        assert_eq!(load(Some(json!({"version":3,"data":mine}))), mine);
        // Files from before the choice and the potion get the usual ones, whatever their version.
        for version in 1..=3 {
            let mut old = mine.clone();
            old.as_object_mut().unwrap().retain(|key, _| !["multi_nostrum", "canephora"].contains(&key.as_str()));
            let loaded = load(Some(json!({"version":version,"data":old})));
            assert_eq!(
                (&loaded["multi_nostrum"], &loaded["canephora"], &loaded["interval"]),
                (&json!("crit"), &json!(false), &json!(750)),
                "{version}"
            );
        }
        // Newer switches start off, whatever an older file says about them.
        let mut second = mine.clone();
        second["civil_unrest"] = json!(false);
        assert_eq!(load(Some(json!({"version":2,"data":mine}))), second);
        let mut first = second.clone();
        first["dungeon_only"] = json!(false);
        assert_eq!(load(Some(json!({"version":1,"data":mine}))), first);
        // The oldest files have no version. What they don't say is filled in.
        let mut oldest = defaults();
        oldest["interval"] = json!(2000);
        oldest["hide_duration"] = json!(false);
        assert_eq!(load(Some(json!({"interval":2000,"hide_duration":false}))), oldest);
    }

    #[test]
    fn the_release_comes_with_the_original_settings() {
        let shipped: Value = serde_json::from_str(include_str!(
            "../../../release/modules/true-everful-nostrum/config.json"
        ))
        .unwrap();
        assert_eq!(shipped, json!({"version":3,"data":defaults()}));
    }
}
