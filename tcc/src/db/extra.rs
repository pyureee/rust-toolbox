//! What TCC adds to the game's tables: its own effects and messages, corrected texts, and lists written into its code.
use super::*;
use crate::text::font;

/// `PassivityDatabase`: how many seconds a passive ability rests after it worked.
pub fn passivity_cooldown(id: u32) -> Option<u32> {
    match id {
        6001..=6004 | 6012 | 6013 | 6017 | 6018 | 15162 | 6040 | 6041 => Some(60),
        60029..=60032 => Some(120),
        13000..=13037 | 13040..=13077 | 13080..=13117 => Some(180),
        _ => None,
    }
}

/// `SkillsDatabase.IgnoredSkills`: plain attacks and other things nobody wants to watch.
pub(super) fn is_plain_attack(skill: &Skill) -> bool {
    let ignored: &[&str] = match skill.class {
        Class::Archer => &["arrowshot_tex", "webtrap_tex", "focusstance_moveslow_tex"],
        Class::Berserker => &["comboattack_tex", "weapondefence_tex"],
        Class::Brawler => &["comboattack01_tex", "comboattack02_tex", "comboattack03_tex", "comboattack04_tex", "smashattack01_tex", "smashattack02_tex",
            "smashattack03_tex", "smashattack04_tex", "pet_mushroom_tex", "rampage_tex"],
        Class::Gunner => &["cannonshot_tex", "gatlingshot_tex", "superrocketjump_tex", "command_electricballshot_tex"],
        Class::Lancer => &["comboattack_tex", "defence_tex", "backstep_tex"],
        Class::Mystic => &["elementalshot_tex", "mpsupplycharge_tex", "energiesofrestriction_tex", "energiesofquickness_tex", "energiesofwillpower_tex"],
        Class::Ninja => &["c12_meleecombo"],
        Class::Priest => &["magicshot_tex", "adventgoddess_tex"],
        Class::Reaper => &["comboattack2_tex", "shieldattack_tex", "tornadoprison_tex"],
        Class::Slayer => &["comboattack_tex"],
        Class::Sorcerer => &["fireball_tex", "tornadoprison_tex", "contractofquickness_tex"],
        Class::Valkyrie => &["combo_tex"],
        Class::Warrior => &["comboattack_tex", "twinswordsdefence_tex"],
        Class::Common | Class::None => &[],
    };
    skill.icon.strip_prefix("icon_skills.").is_some_and(|icon| ignored.contains(&icon))
}

/// Effects that are special without being a favourite.
pub(super) const SPECIAL: [u32; 3] = [10241024, 30082019, 11042024];
#[rustfmt::skip]
const EFFECTS: &[(u32, AbnormalityType, &str, &str, &str)] = &[
    (10241024, AbnormalityType::Special, "icon_items.bloodchipa_tex", "Foglio's aura", "Reduces your ping by $H_W_GOOD80$COLOR_END ms when one of $H_W_GOODFoglio$COLOR_END's characters is nearby.$BRDoes not stack with Skill prediction."),
    (30082019, AbnormalityType::Special, "icon_status.third_eye_ab", "Fear Inoculum", "New $H_W_GOODTool$COLOR_END album release provides the following effects:$BR - increases attack speed by $H_W_GOOD25%$COLOR_END $BR - increases skill damage by $H_W_GOOD100%$COLOR_END $BR - decreases skill cooldowns by $H_W_GOOD80%$COLOR_END $BR - increases drop rate in dungeons by $H_W_GOOD800%$COLOR_END $BR$BREffect only applies while Tool music is playing."),
    (10240001, AbnormalityType::Buff, "icon_status.yellowaura_tex", "Zona Terradrax", "Sei in <font color='#fcee49'>zona gialla</font>. $BRPuoi andare in dungeon che consentono il mantenimento della distanza minima di $H_W_GOODun metro$COLOR_END tra le persone. Permane l'obbligo di indossare Annihilation Mask o Dark Light Mask. $BR$BR<font color='#777777'>Questo è un friendly reminder per invitare le persone ad essere più responsabili. Se lo stai leggendo probabilmente stai già rimanendo a casa, bravo bimbo.</font>"),
    (10240002, AbnormalityType::Buff, "icon_status.orangeaura_tex", "Zona Ignidrax", "Sei in <font color='#ffa047'>zona arancione</font>. $BRSono consentiti gli spostamenti solo all'interno del proprio villaggio. Divieto di andare in $H_W_BADraid da 10$COLOR_END o più per evitare assembramenti. I merchant e gli speciality store sono aperti fino alle 21. $BR$BR<font color='#777777'>Questo è un friendly reminder per invitare le persone ad essere più responsabili. Se lo stai leggendo probabilmente stai già rimanendo a casa, bravo bimbo.</font>"),
    (10240003, AbnormalityType::Buff, "icon_status.redaura_tex", "Zona Umbradrax", "Sei in <font color='#f24141'>zona rossa</font>. $BRSono consentiti gli spostamenti solo per motivi di necessità. Si può andare in dungeon al massimo in $H_W_GOOD3 persone$COLOR_END. I merchant e gli speciality store restano chiusi, ma possono effettuare consegne a domicilio. $BR$BR<font color='#777777'>Questo è un friendly reminder per invitare le persone ad essere più responsabili. Se lo stai leggendo probabilmente stai già rimanendo a casa, bravo bimbo.</font>"),
    (11042024, AbnormalityType::Special, "icon_status.vault_boy_ab", "Rad-X", "Your resistance to radiation increases by $H_W_GOOD75%$COLOR_END."),
];
/// TCC's own effects, and texts that are wrong in the game's tables.
pub(super) fn abnormalities(all: &mut HashMap<u32, Arc<Abnormality>>) {
    for &(id, kind, icon, name, tooltip) in EFFECTS {
        all.insert(id, Arc::new(Abnormality { id, name: name.into(), tooltip: tooltip.into(), icon: icon.into(), is_buff: true, is_show: true, infinity: true, kind,
            ..Abnormality::default() }));
    }
    let mut change = |id: u32, change: &dyn Fn(&mut Abnormality)| if let Some(effect) = all.get_mut(&id) { change(Arc::make_mut(effect)) };
    change(781066, &|e| e.tooltip = e.tooltip.replace("60", "3"));
    change(44300011, &|e| e.tooltip = "Increases Physical and Magic Amplification by $H_W_GOOD250$COLOR_END per stack".into());
    change(44300080, &|e| e.tooltip = e.tooltip.replace("3s", "2s"));
    change(91100400, &|e| e.tooltip = "Reduces Endurance, Power and Movement Speed by $H_W_BAD4%$COLOR_END$BRReduces Attack Speed by $H_W_BAD3%$COLOR_END".into());
    change(777034, &|e| e.tooltip = "Boss HP 100%~30%$BR - Increases Physical and Magic Amplification by $H_W_GOOD7k$COLOR_END$BR - Reduces HP by $H_W_BAD3%$COLOR_END per 1s$BR$BRBoss HP 30%~0%$BR - Increases Physical and Magic Amplification by $H_W_GOOD7k$COLOR_END$BR - Reduces HP by $H_W_BAD2%$COLOR_END per 1s$BR - $H_W_BADCannot be cleansed$COLOR_END".into());
    // Corrupted Skynest's two, and Menma's one that isn't a buff.
    for id in [30260001, 30260002] { change(id, &|e| e.is_buff = true); }
    change(98200379, &|e| e.is_buff = false);
}
/// Items whose table entry lacks a cooldown or a name.
pub(super) fn items(all: &mut HashMap<u32, Item>) {
    for (id, name, grade, cooldown, icon) in [
        (149644, "Harrowhold Rejuvenation Potion", RareGrade::Uncommon, 30, "icon_items.potion1_tex"),
        (139520, "Minify", RareGrade::Common, 3, "icon_items.icon_janggoe_item_tex_minus"),
    ] { all.insert(id, Item { id, name: name.into(), grade, exp_id: 0, cooldown, icon: icon.into() }); }
}

const WORLD_BOSS: &str = "#fcb7ff";
const SUPERIOR: &str = "eebe00";
/// The game's text of a system message, with TCC's colours for world bosses.
pub(super) fn message(name: &str, text: &str) -> String {
    let text = text.replace("&#xA", "\n");
    if !matches!(name, "SMT_WORLDSPAWN_NOTIFY_SPAWN" | "SMT_WORLDSPAWN_NOTIFY_DESPAWN") { return text; }
    let marked = |what: &str| format!("</font><font color = '{WORLD_BOSS}'>{what}</font><font color = '#cccccc'>");
    let text = text.replace("<font color = '#ff3300'>{npcname}</font>", &marked("{npcname}")).replace("{RegionName}", &marked("{RegionName}"));
    format!("<font color='#cccccc'>{text}</font>")
}
/// Messages the game doesn't have, for things TCC notices by itself (`AddCustom`).
pub(super) fn messages(all: &mut HashMap<String, SystemMessageData>) {
    for (from, to) in [("SMT_GUILD_MEMBER_LOGON_NO_MESSAGE", "TCC_PARTY_MEMBER_LOGON"), ("SMT_GUILD_MEMBER_LOGOUT", "TCC_PARTY_MEMBER_LOGOUT")] {
        if let Some(template) = all.get(from).map(|m| m.template.clone()) { all.insert(to.into(), SystemMessageData { template, channel: ChatChannel::GroupAlerts.id() }); }
    }
    let gray = |text: &str| font(text, "cccccc");
    for (name, crit, source) in [("TCC_DAMAGE_RECEIVED", false, true), ("TCC_DAMAGE_RECEIVED_CRIT", true, true), ("TCC_DAMAGE_RECEIVED_UNKNOWN", false, false),
        ("TCC_DAMAGE_RECEIVED_UNKNOWN_CRIT", true, false)] {
        let mut text = [gray("Received "), font("{Amount}", ""), gray(" ("), font("{Perc}", ""), gray(")")].concat();
        if crit { text += &font(" crit", &format!("ff{SUPERIOR}")); }
        text += &if source { [gray(" damage from "), font("{Source}", ""), gray(".")].concat() } else { gray(" damage.") };
        all.insert(name.into(), SystemMessageData { template: text, channel: ChatChannel::Damage.id() });
    }
    if let Some(enchant) = all.get_mut("SMT_MAX_ENCHANT_SUCCEED") { enchant.template = font(&enchant.template, "c8c8b6"); }
    let bomb = [font("{UserName}", "ff5555"), font(" used ", ""), font("{ItemName}", SUPERIOR), font(".", "")].concat();
    all.insert("TCC_MT_USER_THROW_BOMB".into(), SystemMessageData { template: bomb, channel: ChatChannel::Group.id() });
}
