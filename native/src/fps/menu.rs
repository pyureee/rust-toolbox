//! The in-game Fps Utils menu for the Toolbox settings page. Saved options
//! change exactly like the matching chat command; running games then show or
//! hide what is already on screen. Buttons that need a game run the command.
use super::engine::flag;
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
};

/// One settings button of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Mode(u8),
    Toggle(&'static str),
    Class(String),
    Role(String),
    Player { name: String, hide: bool },
    Npc { zone: String, template: String },
    Skill { class: String, id: String },
    /// Add or remove a number in `AbnormalitiesBlacklist` or `ProjectilesBlacklist`.
    Listed { list: &'static str, id: u32, add: bool },
}

impl Action {
    /// The action behind a command of the in-game menu. Commands that only make
    /// sense inside a running game, such as quick links, have none.
    pub fn from_command(command: &str) -> Option<Self> {
        const CLASSES: [&str; 13] = [
            "warrior", "lancer", "slayer", "berserker", "sorcerer", "archer", "priest", "mystic",
            "reaper", "gunner", "brawler", "ninja", "valkyrie",
        ];
        let words: Vec<_> = command.split(' ').collect();
        Some(match words.as_slice() {
            ["fps", "mode", mode] => Self::Mode(mode.parse().ok()?),
            ["fps", "hide" | "show", role @ ("tank" | "healer" | "dps" | "ranged")] => {
                Self::Role((*role).into())
            }
            ["fps", "hide" | "show", class] if CLASSES.contains(class) => {
                Self::Class((*class).into())
            }
            ["fps", way @ ("hide" | "show"), name] => {
                Self::Player { name: (*name).into(), hide: *way == "hide" }
            }
            ["fps", "npc", "hide", zone, template] => {
                Self::Npc { zone: (*zone).into(), template: (*template).into() }
            }
            ["fps", "skill", "class", class, id] => {
                Self::Skill { class: (*class).into(), id: (*id).into() }
            }
            ["fps", kind @ ("abn" | "proj"), "blacklist", way @ ("add" | "remv"), id] => {
                Self::Listed {
                    list: if *kind == "abn" { "AbnormalitiesBlacklist" } else { "ProjectilesBlacklist" },
                    id: id.parse().ok()?,
                    add: *way == "add",
                }
            }
            ["fps", rest @ ..] => Self::Toggle(match rest.join(" ").as_str() {
                "hit other" => "Hit_Other",
                "hit me" => "Hit_Me",
                "hit damage" => "Hit_Damage",
                "hit all" => "Hit_All",
                "style" => "ShowStyle",
                "guildlogo" => "Hideguildlogos",
                "fireworks" => "HideFireworks",
                "petspopup" => "HideServantBalloons",
                "hpnumbers" => "HideHpNumbers",
                "mpnumbers" => "HideMpNumbers",
                "summons me" => "HideMySummons",
                "summons" => "HideOthersSummons",
                "pet me" => "HideMyServants",
                "pet" => "HideOthersServants",
                "screenabns" => "HideOwnBlacklistedAbns",
                "monsterdeathani" => "HideMonsterDeathAnimation",
                "npczoom" => "ActionScripts",
                "npc" => "HideBlacklistedNpcs",
                "skill blacklist" => "HideBlacklistedSkills",
                "abn all" => "HideAllAbnormalities",
                "abn blacklist" => "HideBlacklistedAbnormalities",
                "proj all" => "HideAllProjectiles",
                "proj blacklist" => "HideBlacklistedProjectiles",
                "raid" => "RaidAutoChange",
                "party" => "OnlyParty",
                "dropitem" => "HideBlacklistedDrop",
                "pvptraps" => "PvpTraps",
                "guardian" => "GuardianAutoChange",
                "muteothers" => "MuteOthersVoice",
                "stream" => "StreamMode",
                _ => return None,
            }),
            _ => return None,
        })
    }
}

const HITS: [&str; 3] = ["Hit_Me", "Hit_Other", "Hit_Damage"];

fn list<'a>(cfg: &'a mut Value, key: &str) -> Result<&'a mut Vec<Value>> {
    cfg[key].as_array_mut().with_context(|| format!("The {key} list is damaged"))
}
fn is_mode_3(cfg: &Value) -> bool {
    super::ui::strict(&cfg["Mode"], &json!(3))
}
/// IDs of the classes with this name or role, in number order.
fn classes(cfg: &Value, arg: &str) -> Vec<String> {
    let arg = json!(arg);
    let mut found: Vec<_> = cfg["ClassesData"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, data)| data["name"] == arg || super::ui::includes(&data["role"], &arg))
        .map(|(id, _)| id.clone())
        .collect();
    found.sort_by_key(|id| id.parse::<u32>().unwrap_or(u32::MAX));
    found
}
/// Whether every class with this name or role is hidden.
pub fn class_hidden(cfg: &Value, arg: &str) -> bool {
    let found = classes(cfg, arg);
    !found.is_empty() && found.iter().all(|id| flag(&cfg["ClassesData"][id], "isHidden"))
}

fn set_class(cfg: &mut Value, arg: &str, role: bool) -> Result<()> {
    let found = classes(cfg, arg);
    ensure!(!found.is_empty(), "This class is not in your settings");
    let hide = !class_hidden(cfg, arg);
    let key = if role { "RolesBlacklist" } else { "ClassesBlacklist" };
    for id in found {
        let data = cfg["ClassesData"][&id].clone();
        if hide {
            // The chat command lists a role once for each class it hides.
            if !flag(&data, "isHidden") {
                list(cfg, key)?.push(json!(arg));
            }
        } else {
            // Nothing that covers this class is fully hidden any more.
            list(cfg, "ClassesBlacklist")?.retain(|name| *name != data["name"]);
            list(cfg, "RolesBlacklist")?
                .retain(|name| !super::ui::includes(&data["role"], name));
        }
        cfg["ClassesData"][&id]["isHidden"] = json!(hide);
    }
    Ok(())
}

pub fn apply(cfg: &mut Value, action: &Action) -> Result<()> {
    match action {
        Action::Mode(mode) => {
            ensure!(*mode <= 3, "Choose a mode from 0 to 3");
            cfg["Mode"] = json!(mode);
            cfg["HideAllAbnormalities"] = json!(*mode >= 2);
            cfg["HideAllProjectiles"] = json!(*mode >= 1);
            if !flag(cfg, "Hit_All") {
                cfg["Hit_Other"] = json!(*mode >= 1);
            }
            if *mode == 3 {
                cfg["OnlyParty"] = json!(false);
            }
        }
        Action::Toggle(key) => {
            ensure!(cfg.get(*key).is_some_and(Value::is_boolean), "Unknown settings field");
            ensure!(
                !(HITS.contains(key) && flag(cfg, "Hit_All")),
                "Turn off Hide All Hits first"
            );
            ensure!(!(*key == "OnlyParty" && is_mode_3(cfg)), "Choose mode 0, 1 or 2 first");
            if *key == "Hit_All" {
                for hit in HITS {
                    cfg[hit] = json!(false);
                }
            }
            cfg[*key] = json!(!flag(cfg, key));
        }
        Action::Class(name) => set_class(cfg, name, false)?,
        Action::Role(name) => set_class(cfg, name, true)?,
        Action::Player { name, hide } => {
            let name = name.trim().to_lowercase();
            ensure!(!name.is_empty() && !name.contains(char::is_whitespace), "Type one player name");
            let players = list(cfg, "PlayersBlacklist")?;
            let same = |entry: &Value| entry.as_str().is_some_and(|v| v.to_lowercase() == name);
            if !*hide {
                players.retain(|entry| !same(entry));
            } else if !players.iter().any(same) {
                players.push(json!(name));
            }
        }
        Action::Npc { zone, template } => {
            let same = |entry: &Value| entry["zone"] == *zone && entry["templateId"] == *template;
            let npcs = list(cfg, "NpcsBlacklist")?;
            if npcs.iter().any(same) {
                npcs.retain(|entry| !same(entry));
            } else {
                npcs.push(json!({"zone":zone,"templateId":template}));
            }
        }
        Action::Skill { class, id } => {
            let found = classes(cfg, class).into_iter().next().context("Unknown class")?;
            let skills = cfg["ClassesData"][&found]["CD_SkillsBlacklist"]
                .as_array_mut()
                .context("The skill list is damaged")?;
            if let Some(at) = skills.iter().position(|entry| entry == id) {
                skills.remove(at);
            } else {
                skills.push(json!(id));
            }
        }
        Action::Listed { list: key, id, add } => {
            ensure!(
                matches!(*key, "AbnormalitiesBlacklist" | "ProjectilesBlacklist"),
                "Unknown settings field"
            );
            let entry = json!(id);
            let values = list(cfg, key)?;
            if !*add {
                values.retain(|value| !super::ui::strict(value, &entry));
            } else if !values.iter().any(|value| super::ui::strict(value, &entry)) {
                values.push(entry);
            }
        }
    }
    Ok(())
}

/// The names the menu shows for skills and NPCs.
#[derive(Default)]
pub struct Names {
    /// Class, then its skills as (name, ID).
    pub skills: Vec<(String, Vec<(String, String)>)>,
    /// (zone, template, name)
    pub npcs: Vec<(String, String, String)>,
}
#[derive(Deserialize)]
struct Npc {
    #[serde(default, rename = "Hz")]
    zone: Value,
    #[serde(default, rename = "Ti")]
    template: Value,
    #[serde(default, rename = "Nm")]
    name: Value,
}
/// Takes the text out instead of copying it: there are 18,000 NPCs.
fn text(value: Value) -> String {
    match value {
        Value::String(text) => text,
        other => super::ui::string(&other),
    }
}
impl Names {
    pub fn load(root: &Path) -> Result<Self> {
        let folder = root.join("modules/fps-utils/lib/data");
        let read = |name: &str| {
            std::fs::read(folder.join(name)).with_context(|| format!("Reading {name}"))
        };
        type Skills = indexmap::IndexMap<String, indexmap::IndexMap<String, Value>>;
        let skills: Skills = serde_json::from_slice(&read("skillString.json")?)?;
        let npcs: Vec<Npc> = serde_json::from_slice(&read("npcData.json")?)?;
        Ok(Self {
            skills: skills
                .into_iter()
                .map(|(class, skills)| {
                    (class, skills.into_iter().map(|(name, id)| (name, text(id))).collect())
                })
                .collect(),
            npcs: npcs
                .into_iter()
                .map(|npc| (text(npc.zone), text(npc.template), text(npc.name)))
                .collect(),
        })
    }
}

/// What the page shows about one running game.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Game {
    pub id: u64,
    /// False at the login and character screens, where the menu can't be used.
    pub in_game: bool,
    pub character: String,
    pub players: Vec<String>,
    pub effect_log: bool,
    pub projectile_log: bool,
}
/// Kept by each running game. The page only looks at it while it is open.
pub(crate) struct Mailbox {
    pub game: Mutex<Game>,
    pub watched: AtomicBool,
    pub waiting: AtomicBool,
    pub commands: Mutex<Vec<Vec<String>>>,
}
#[derive(Default)]
pub(crate) struct Mail(Mutex<Vec<Weak<Mailbox>>>);
impl Mail {
    pub fn open(&self) -> Arc<Mailbox> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mailbox = Arc::new(Mailbox {
            game: Mutex::new(Game { id: NEXT.fetch_add(1, Ordering::Relaxed), ..Game::default() }),
            watched: AtomicBool::new(true),
            waiting: AtomicBool::new(false),
            commands: Mutex::default(),
        });
        let mut boxes = self.0.lock().unwrap();
        boxes.retain(|entry| entry.strong_count() > 0);
        boxes.push(Arc::downgrade(&mailbox));
        mailbox
    }
    /// The latest news from each game, and a request for the next.
    pub fn games(&self) -> Vec<Game> {
        let boxes: Vec<_> = self.0.lock().unwrap().iter().filter_map(Weak::upgrade).collect();
        boxes
            .iter()
            .map(|entry| {
                entry.watched.store(true, Ordering::Release);
                entry.game.lock().unwrap().clone()
            })
            .collect()
    }
    pub fn send(&self, game: u64, command: Vec<String>) -> Result<()> {
        let boxes: Vec<_> = self.0.lock().unwrap().iter().filter_map(Weak::upgrade).collect();
        let entry = boxes
            .iter()
            .find(|entry| entry.game.lock().unwrap().id == game)
            .context("This game is no longer running")?;
        entry.commands.lock().unwrap().push(command);
        entry.waiting.store(true, Ordering::Release);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_classes_and_roles_never_disagree() {
        let mut cfg = super::super::settings::defaults();
        let class = |name: &str| Action::Class(name.into());
        let role = |name: &str| Action::Role(name.into());
        apply(&mut cfg, &role("tank")).unwrap();
        assert!(class_hidden(&cfg, "lancer") && class_hidden(&cfg, "tank"));
        // Showing one of its classes also ends the role.
        apply(&mut cfg, &class("lancer")).unwrap();
        assert!(!class_hidden(&cfg, "lancer") && class_hidden(&cfg, "brawler"));
        assert!(!class_hidden(&cfg, "tank"));
        assert_eq!(cfg["RolesBlacklist"], json!([]));
        apply(&mut cfg, &role("tank")).unwrap();
        assert!(class_hidden(&cfg, "tank"));
        apply(&mut cfg, &role("tank")).unwrap();
        assert!(!class_hidden(&cfg, "lancer") && !class_hidden(&cfg, "brawler"));
        assert_eq!(cfg["RolesBlacklist"], json!([]));
        assert_eq!(cfg["ClassesBlacklist"], json!([]));
    }
}
