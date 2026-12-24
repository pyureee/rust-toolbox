//! Tests run the downloaded mods without their DLLs. With `TOOLBOX_TEST_DLLS=<folder>`, the
//! output of `scripts/make-mods.ps1`, they run the DLLs instead.
use toolbox_native::plugins::{load, use_built_in, IDS};

pub fn use_mods() {
    if let Some(folder) = std::env::var_os("TOOLBOX_TEST_DLLS") {
        let folder = std::path::PathBuf::from(folder);
        for id in IDS {
            let kit = toolbox_plugin::KIT;
            let file = std::fs::read_dir(&folder).unwrap().flatten().map(|file| file.path()).find(|path| {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let version = name.strip_prefix(id).and_then(|name| name.strip_prefix('-')?.strip_suffix(&format!("-{kit}.dll")));
                version.is_some_and(|version| version.starts_with(|sign: char| sign.is_ascii_digit()))
            });
            use_built_in(&[load(&file.unwrap_or_else(|| panic!("{id} has no file for this kit")), id).unwrap()]);
        }
        return;
    }
    use_built_in(&[
        &toolbox_mod_achievement_tracker::PLUGIN,
        &toolbox_mod_afker::PLUGIN,
        &toolbox_mod_anti_bodyblock::PLUGIN,
        &toolbox_mod_anywhere::PLUGIN,
        &toolbox_mod_auto_banker::PLUGIN,
        &toolbox_mod_auto_boss_cards::PLUGIN,
        &toolbox_mod_auto_cutscene::PLUGIN,
        &toolbox_mod_auto_loot::PLUGIN,
        &toolbox_mod_auto_negotiate::PLUGIN,
        &toolbox_mod_auto_pet::PLUGIN,
        &toolbox_mod_auto_pot::PLUGIN,
        &toolbox_mod_auto_vanguard::PLUGIN,
        &toolbox_mod_auto_wine::PLUGIN,
        &toolbox_mod_backstabs_manager::PLUGIN,
        &toolbox_mod_barsetrum_js::PLUGIN,
        &toolbox_mod_battle_notify::PLUGIN,
        &toolbox_mod_broker_watcher::PLUGIN,
        &toolbox_mod_card_fusion::PLUGIN,
        &toolbox_mod_dynamic_day::PLUGIN,
        &toolbox_mod_fps_utils::PLUGIN,
        &toolbox_mod_friendlist_fix::PLUGIN,
        &toolbox_mod_generic_box_opener_item_user::PLUGIN,
        &toolbox_mod_instant_everything::PLUGIN,
        &toolbox_mod_itemcachelight::PLUGIN,
        &toolbox_mod_justspamf::PLUGIN,
        &toolbox_mod_lotus_cycle::PLUGIN,
        &toolbox_mod_no_more_delayed_buffs::PLUGIN,
        &toolbox_mod_no_more_motes::PLUGIN,
        &toolbox_mod_nomoreinventorylag_master::PLUGIN,
        &toolbox_mod_party_deaths_notifier::PLUGIN,
        &toolbox_mod_pinger_js::PLUGIN,
        &toolbox_mod_preset_switch::PLUGIN,
        &toolbox_mod_resistance_tracker::PLUGIN,
        &toolbox_mod_salt_remover::PLUGIN,
        &toolbox_mod_tera_swear_words::PLUGIN,
        &toolbox_mod_translate_chat::PLUGIN,
        &toolbox_mod_true_everful_nostrum::PLUGIN,
        &toolbox_mod_warrior_edge_ui::PLUGIN,
        &toolbox_mod_warrior_scythe_counter::PLUGIN,
        &toolbox_mod_yarm::PLUGIN,
    ]);
}
