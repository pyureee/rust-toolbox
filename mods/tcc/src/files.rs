//! TCC's game files: copies of the game's own windows with nothing in them. They go into the game's
//! session folder when it starts and are gone when it closes (`tcc-launcher.js`).
use crate::FILE;
use std::path::Path;
use toolbox_tcc::settings::Settings;

type Wanted = fn(&Settings) -> bool;
macro_rules! windows { ($($name:literal: $on:expr,)*) => { &[$(($name, include_bytes!(concat!("../assets/", $name, ".gpk")), $on)),*] } }
/// Each package and when TCC replaces what it shows. They are part of the DLL, so updates and imports can't lose them.
pub const WINDOWS: &[(&str, &[u8], Wanted)] = windows! {
    "S1UI_CharacterWindow": |s| s.character_window_settings.enabled,
    "S1UI_TargetInfo": |s| s.npc_window_settings.enabled && s.npc_window_settings.hide_ingame_ui,
    "S1UI_GageBoss": |s| s.npc_window_settings.enabled && s.npc_window_settings.hide_ingame_ui,
    "S1UI_Abnormality": |s| s.buff_window_settings.enabled && s.buff_window_settings.hide_ingame_ui,
    "S1UI_PartyWindow": |s| s.group_window_settings.enabled && s.group_window_settings.hide_ingame_ui,
    "S1UI_PartyWindowRaidInfo": |s| s.group_window_settings.enabled && s.group_window_settings.hide_ingame_ui,
    "S1UI_ProgressBar": |s| s.flight_gauge_window_settings.enabled && s.flight_gauge_window_settings.hide_ingame_ui,
    "S1UI_PartyBoard": |s| s.lfg_window_settings.enabled,
    "S1UI_PartyBoardMemberInfo": |s| s.lfg_window_settings.enabled,
    "S1UI_Chat2": |s| s.chat_enabled(),
    "S1UI_DistributionWindow": |s| s.loot_distribution_window_settings.enabled && s.loot_distribution_window_settings.hide_ingame_ui,
};

/// What to hide in the game that starts now. Without saved settings: everything, like the original.
pub fn wanted(root: &Path) -> Vec<(&'static str, &'static [u8])> {
    let settings = Settings::load(&crate::folder(root).join(FILE)).ok();
    WINDOWS.iter().filter(|(_, _, on)| settings.as_ref().is_none_or(on)).map(|(name, file, _)| (*name, *file)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_app_knows_the_same_names() {
        assert_eq!(WINDOWS.iter().map(|(name, ..)| *name).collect::<Vec<_>>(), crate::WINDOWS);
        assert_eq!(FILE, toolbox_tcc::settings::FILE);
    }
    #[test]
    fn only_windows_tcc_replaces_are_hidden() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(wanted(root.path()).len(), 11, "no settings yet: everything");
        let folder = crate::folder(root.path());
        std::fs::create_dir_all(&folder).unwrap();
        let mut settings = Settings::default();
        settings.npc_window_settings.hide_ingame_ui = false;
        settings.flight_gauge_window_settings.enabled = false;
        std::fs::write(folder.join(FILE), serde_json::to_string(&settings).unwrap()).unwrap();
        let names: Vec<_> = wanted(root.path()).into_iter().map(|(name, _)| name).collect();
        for hidden in ["S1UI_TargetInfo", "S1UI_GageBoss", "S1UI_ProgressBar"] { assert!(!names.contains(&hidden), "{hidden}"); }
        assert!(names.contains(&"S1UI_CharacterWindow") && names.contains(&"S1UI_PartyWindow"));
        for (name, file, _) in WINDOWS { assert_eq!(file[..4], [0xc1, 0x83, 0x2a, 0x9e], "{name}"); }
    }
}
