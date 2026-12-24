//! A made-up game with two effects that this mod fits, for its own tests and the Ninja mod's.
use super::*;
use crate::SETTINGS;
use toolbox_gpk::MAGIC;

pub fn package(fill: u8) -> Vec<u8> {
    let mut bytes = MAGIC.to_le_bytes().to_vec();
    bytes.extend(900u16.to_le_bytes());
    bytes.resize(40, fill);
    bytes
}

/// Two small effects in a made-up game folder, with both looks in the profile.
pub fn small(root: &Path, cooked: &Path) -> PriestColors {
    let module = root.join("modules").join(ID);
    fs::create_dir_all(module.join("data")).unwrap();
    fs::create_dir_all(cooked).unwrap();
    fs::write(module.join("config.json"), SETTINGS).unwrap();
    let (gold, sakura) = (package(1), package(2));
    fs::write(module.join("data/celestial-gold.gpk"), &gold).unwrap();
    fs::write(module.join("data/sakura.gpk"), &sakura).unwrap();
    fs::write(cooked.join("big_1.gpk"), b"..heal....").unwrap();
    fs::write(cooked.join("big_2.gpk"), b"smite").unwrap();
    let entry = |name: &str, group: &str, offset: u64, original: &[u8], at: usize| Entry {
        name: format!("FX_Priest.{name}"),
        key: format!("k_{name}.{name}_dup"),
        package: format!("k_{name}"),
        original: Original { group: group.into(), offset, size: original.len(), sha256: sha256(original) },
        gold: Span { offset: at, size: 20 },
        sakura: Span { offset: at, size: 20 },
    };
    PriestColors {
        module,
        pending: Default::default(),
        routed: Default::default(),
        index: Index {
            entries: vec![entry("Heal", "big_1", 2, b"heal", 0), entry("Smite", "big_2", 0, b"smite", 20)],
            palettes: [("celestial-gold", &gold), ("sakura", &sakura)]
                .map(|(name, bytes)| (name.to_owned(), Package { sha256: sha256(bytes) }))
                .into(),
        },
    }
}
pub const CPM: &str = "big_1?k_Heal.Heal_dup,k_Heal,2,4,|k_Other.Other_dup,k_Other,6,4,|!big_2?k_Smite.Smite_dup,k_Smite,0,5,|!";
pub const PM: &str = "FX_Priest.Heal,k_Heal.Heal_dup|FX_Priest.Smite,k_Smite.Smite_dup|FX.Other,k_Other.Other_dup|";
pub const ROUTED: &str = "PriestColors?k_Heal.Heal_dup,k_Heal,0,20,|k_Smite.Smite_dup,k_Smite,20,20,|!";
