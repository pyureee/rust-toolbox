//! Turns the numbers in the alert files into names, icons and sentences.
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};
use toolbox_native::shinra::{
    catalog::{remove_level, Catalog},
    events::{Notify, Rule, Sound, Target, Trigger},
};

/// What the picker lists, and what a chosen thing looks like.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry<K> {
    pub name: String,
    pub about: String,
    pub icon: String,
    /// Every number the game uses for it.
    pub keys: Vec<K>,
}
/// A dungeon, and one boss in it or -1 for all of them.
pub type Place = (u32, i64);
struct Buff {
    name: String,
    icon: String,
}
#[derive(Default)]
pub struct Names {
    buffs: HashMap<u32, Buff>,
    /// The buffs that the game shows, one entry for each name and icon.
    listed: Vec<Entry<u32>>,
    /// By class name. One entry for each skill and level.
    skills: BTreeMap<String, Vec<Entry<u32>>>,
    /// By class name. One entry for all levels of a skill, with the first number of each
    /// form it has: Blade Draw is another skill to the game during Deadly Gamble.
    families: BTreeMap<String, Vec<Entry<u32>>>,
    places: Vec<Entry<Place>>,
    place_names: HashMap<Place, String>,
}
impl Names {
    pub fn load(data: &Path, language: &str) -> anyhow::Result<Self> {
        let region = if language == "Auto" { "EU-EN" } else { language };
        Ok(Self::new(&Catalog::load_region(data, region)?))
    }
    fn new(catalog: &Catalog) -> Self {
        let mut names = Self::default();
        let mut listed: BTreeMap<(String, String), Entry<u32>> = BTreeMap::new();
        let mut entries: Vec<_> = Vec::with_capacity(catalog.hotdots.len());
        catalog.hotdots.for_each(|buff| entries.push(buff));
        entries.sort_by_key(|buff| buff.id);
        for buff in entries {
            let name = buff.name.trim().to_owned();
            let icon = buff.effect_icon.to_string();
            if name.is_empty() {
                continue;
            }
            names.buffs.insert(buff.id, Buff { name: name.clone(), icon: icon.clone() });
            if !buff.show {
                continue;
            }
            let entry = listed.entry((name.clone(), icon.clone())).or_insert_with(|| Entry {
                name,
                about: about(&buff.tooltip),
                icon,
                keys: Vec::new(),
            });
            entry.keys.push(buff.id);
        }
        names.listed = listed.into_values().collect();

        let mut skills: BTreeMap<(String, String), Entry<u32>> = BTreeMap::new();
        for class in 1..=13 {
            let class = toolbox_native::shinra::presentation::class_name(class);
            let mut families: BTreeMap<String, Entry<u32>> = BTreeMap::new();
            let mut all: Vec<_> = catalog.class_skills(class);
            all.sort_by_key(|(id, _)| *id);
            for (id, skill) in &all {
                let id = *id;
                let name = remove_level(skill.name.trim());
                if name.is_empty() {
                    continue;
                }
                let family = families.entry(name.clone()).or_insert_with(|| Entry {
                    name,
                    about: String::new(),
                    icon: skill.icon.to_string(),
                    keys: Vec::new(),
                });
                if family.keys.last().is_none_or(|last| last / 10000 != id / 10000) {
                    family.keys.push(id);
                }
            }
            names.families.insert(class.to_owned(), families.into_values().collect());
            for (id, skill) in all {
                let name = skill.name.trim();
                if name.is_empty() {
                    continue;
                }
                // The game counts the hits of a skill up from its own number.
                let entry = skills
                    .entry((class.to_owned(), name.to_owned()))
                    .or_insert_with(|| Entry {
                        name: name.to_owned(),
                        about: class.to_owned(),
                        icon: skill.icon.to_string(),
                        keys: vec![id],
                    });
                if id < entry.keys[0] {
                    entry.keys[0] = id;
                    entry.icon = skill.icon.to_string();
                }
            }
        }
        for ((class, _), entry) in skills {
            names.skills.entry(class).or_default().push(entry);
        }

        let mut places: BTreeMap<(String, String), Entry<Place>> = BTreeMap::new();
        let mut bosses = catalog.npcs.bosses();
        bosses.sort_by_key(|npc| (npc.zone, npc.template));
        for npc in bosses {
            let zone = catalog.zones.get(&npc.zone).map(|name| name.trim()).unwrap_or("");
            if zone.is_empty() {
                continue;
            }
            let mut add = |name: &str, about: &str, place: Place| {
                names.place_names.insert(place, name.to_owned());
                let entry = places
                    .entry((name.to_owned(), about.to_owned()))
                    .or_insert_with(|| Entry {
                        name: name.to_owned(),
                        about: about.to_owned(),
                        icon: String::new(),
                        keys: Vec::new(),
                    });
                if !entry.keys.contains(&place) {
                    entry.keys.push(place);
                }
            };
            add(zone, "Every boss there", (npc.zone, -1));
            if !npc.name.trim().is_empty() {
                add(npc.name.trim(), zone, (npc.zone, npc.template.into()));
            }
        }
        names.places = places.into_values().collect();
        names
    }
    pub fn buff_name(&self, id: u32) -> String {
        self.buffs.get(&id).map_or_else(|| format!("Buff {id}"), |buff| buff.name.clone())
    }
    /// The chosen buffs, with the ones that share a name taken together.
    pub fn chosen_buffs(&self, rule: &Rule) -> Vec<Entry<u32>> {
        let mut chosen: Vec<Entry<u32>> = Vec::new();
        for id in rule.ids.keys() {
            let name = self.buff_name(*id);
            if let Some(entry) = chosen.iter_mut().find(|entry| entry.name == name) {
                entry.keys.push(*id);
                continue;
            }
            chosen.push(Entry {
                name,
                about: String::new(),
                icon: self.buffs.get(id).map(|buff| buff.icon.clone()).unwrap_or_default(),
                keys: vec![*id],
            });
        }
        chosen
    }
    pub fn chosen_places(&self, rule: &Rule) -> Vec<Entry<Place>> {
        let mut chosen: Vec<Entry<Place>> = Vec::new();
        for place in &rule.blacklist {
            let name = self.place_names.get(place).cloned().unwrap_or_else(|| {
                let zone = self.place_names.get(&(place.0, -1)).cloned();
                let zone = zone.unwrap_or_else(|| format!("Dungeon {}", place.0));
                if place.1 < 0 { zone } else { format!("{zone}, boss {}", place.1) }
            });
            if let Some(entry) = chosen.iter_mut().find(|entry| entry.name == name) {
                entry.keys.push(*place);
                continue;
            }
            chosen.push(Entry { name, about: String::new(), icon: String::new(), keys: vec![*place] });
        }
        chosen
    }
    /// The skill's name and icon. The alert files of a class only know that class.
    pub fn skill(&self, class: &str, id: u32) -> (String, String) {
        if id == 0 {
            return ("any skill".into(), String::new());
        }
        self.skills
            .get(class)
            .into_iter()
            .chain(self.skills.values())
            .flatten()
            .find(|entry| entry.keys.contains(&id))
            .map_or_else(
                || (format!("Skill {id}"), String::new()),
                |entry| (entry.name.clone(), entry.icon.clone()),
            )
    }
    pub fn find_buffs(&self, text: &str) -> Vec<Entry<u32>> {
        let mut found = find(self.listed.iter(), text);
        // A number also finds the hidden ones.
        if let Some((id, buff)) = text.trim().parse().ok().and_then(|id| self.buffs.get_key_value(&id)) {
            found.insert(0, Entry {
                name: buff.name.clone(),
                about: format!("Number {id}"),
                icon: buff.icon.clone(),
                keys: vec![*id],
            });
        }
        found
    }
    pub fn find_skills(&self, class: &str, text: &str) -> Vec<Entry<u32>> {
        match self.skills.get(class) {
            Some(skills) => find(skills.iter(), text),
            None => find(self.skills.values().flatten(), text),
        }
    }
    /// Skills of a class without their levels.
    pub fn find_families(&self, class: &str, text: &str) -> Vec<Entry<u32>> {
        find(self.families.get(class).into_iter().flatten(), text)
    }
    /// The skill that has this number at any level.
    pub fn family(&self, class: &str, id: u32) -> Option<&Entry<u32>> {
        self.families.get(class)?.iter().find(|family| family.keys.iter().any(|key| key / 10000 == id / 10000))
    }
    pub fn buff_icon(&self, id: u32) -> &str {
        self.buffs.get(&id).map_or("", |buff| buff.icon.as_str())
    }
    pub fn find_places(&self, text: &str) -> Vec<Entry<Place>> {
        find(self.places.iter(), text)
    }
}
/// A buff's description without the sentences that only the game can fill in,
/// such as "Increases Power by $calcValue(multiple,3,0,3)."
fn about(tooltip: &str) -> String {
    let text = tooltip.split_whitespace().collect::<Vec<_>>().join(" ");
    let kept: Vec<_> = text.split_inclusive(". ").filter(|sentence| !sentence.contains('$')).collect();
    kept.concat().trim().to_owned()
}
/// Entries with every typed word in their name: names that start with the text come first.
fn find<'a, K: Clone + 'a>(entries: impl Iterator<Item = &'a Entry<K>>, text: &str) -> Vec<Entry<K>> {
    const MOST: usize = 40;
    let text = text.trim().to_lowercase();
    let words: Vec<_> = text.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<_> = entries
        .filter_map(|entry| {
            let name = entry.name.to_lowercase();
            words
                .iter()
                .all(|word| name.contains(word))
                .then(|| ((!name.starts_with(&text), name.len(), name), entry))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.into_iter().take(MOST).map(|(_, entry)| entry.clone()).collect()
}

/// The blanks a message can have: as saved, as shown, and what a sample says there.
pub const BLANKS: [(&str, &str, &str); 10] = [
    ("abnormality_name", "buff", ""),
    ("skill_name", "skill", ""),
    ("player_name", "player", "Player"),
    ("time_left", "time left", "10"),
    ("stack", "stacks", "1"),
    ("boss_hp", "boss HP %", "50"),
    ("next_hp", "boss HP % minus 10", "40"),
    ("skill_id", "skill number", "0"),
    ("afk_title", "what happened", "Whisper: Player"),
    ("afk_body", "details", "Hello!"),
];
/// A message the way the editor shows it: "{abnormality_name}" reads "{buff}".
pub fn to_shown(text: &str) -> String {
    BLANKS.iter().fold(text.to_owned(), |text, (saved, shown, _)| {
        text.replace(&format!("{{{saved}}}"), &format!("{{{shown}}}"))
    })
}
pub fn to_saved(text: &str) -> String {
    BLANKS.iter().fold(text.to_owned(), |text, (saved, shown, _)| {
        text.replace(&format!("{{{shown}}}"), &format!("{{{saved}}}"))
    })
}
/// The blanks that make sense for this alert, most useful first.
pub fn blanks_for(rule: &Rule) -> Vec<&'static str> {
    match rule.trigger {
        Trigger::Afk => vec!["what happened", "details"],
        Trigger::Cooldown => vec!["skill"],
        _ => {
            let mut blanks = vec!["buff"];
            if matches!(rule.target, Target::Party | Target::PartySelfExcluded) {
                blanks.push("player");
            }
            if rule.trigger.is_timed() {
                blanks.push("time left");
            }
            blanks.push("stacks");
            if matches!(rule.target, Target::Boss | Target::MyBoss) {
                blanks.push("boss HP %");
            }
            blanks
        }
    }
}
/// The message with every blank filled in, for a sample.
pub fn sample(text: &str, thing: &str) -> String {
    BLANKS.iter().fold(text.to_owned(), |text, (saved, _, says)| {
        let says = if says.is_empty() { thing } else { says };
        text.replace(&format!("{{{saved}}}"), says)
    })
}
/// Moves a message's main blank along when the alert starts to watch another kind of thing.
pub fn follow_trigger(rule: &mut Rule, trigger: Trigger) {
    let main = |trigger: &Trigger| match trigger {
        Trigger::Cooldown => "{skill_name}",
        Trigger::Afk => "{afk_title}",
        _ => "{abnormality_name}",
    };
    let (old, new) = (main(&rule.trigger), main(&trigger));
    if old != new {
        for action in &mut rule.actions {
            action.title = action.title.replace(old, new);
            action.body = action.body.replace(old, new);
            if let Some(Sound::Speech { text, .. }) = &mut action.sound {
                *text = text.replace(old, new);
            }
        }
    }
    if trigger.is_timed() {
        // Zero would remind every second.
        if rule.rewarn == 0 {
            rule.rewarn = 5;
        }
        // Nothing has less than zero seconds left.
        if trigger == Trigger::Ending && rule.remaining == 0 {
            rule.remaining = 10;
        }
    }
    rule.trigger = trigger;
}
/// The alert's things by name, and the first one's icon.
fn things(rule: &Rule, names: &Names, class: &str) -> (Vec<String>, String) {
    match rule.trigger {
        Trigger::Afk => (Vec::new(), String::new()),
        Trigger::Cooldown => {
            let (name, icon) = names.skill(class, rule.skill);
            (vec![name], icon)
        }
        _ => {
            let chosen = names.chosen_buffs(rule);
            let icon = chosen.first().map(|entry| entry.icon.clone()).unwrap_or_default();
            let mut all: Vec<String> = Vec::new();
            for name in chosen.iter().map(|entry| remove_level(&entry.name)).chain(kind_names(rule)) {
                if !all.contains(&name) {
                    all.push(name);
                }
            }
            (all, icon)
        }
    }
}
/// "CrystalBind" and "CCrystalBind" are the two kinds of the same thing.
pub fn kind_names(rule: &Rule) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for kind in &rule.types {
        let name = if matches!(kind.as_str(), "CrystalBind" | "CCrystalBind") {
            "Any crystal bind".to_owned()
        } else {
            format!("Any {kind} effect")
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}
pub struct Summary {
    pub title: String,
    pub icon: String,
    /// The short line in the list.
    pub short: String,
    /// The first buff's or skill's own name, for a sample.
    pub thing: String,
    /// The whole alert as a sentence.
    pub sentence: String,
}
pub fn summary(rule: &Rule, names: &Names, class: &str) -> Summary {
    let (things, icon) = things(rule, names, class);
    let joined = match things.as_slice() {
        [] => "a buff you pick".to_owned(),
        [one] => one.clone(),
        [one, two] => format!("{one} or {two}"),
        [one, two, rest @ ..] => format!("{one}, {two} or {} more", rest.len()),
    };
    let strength = dragon_strength(rule);
    let title = match (&rule.trigger, things.as_slice()) {
        (Trigger::Afk, _) => "Game in the background".to_owned(),
        (Trigger::Cooldown, _) if rule.skill == 0 => "Any skill".to_owned(),
        (_, []) => "New alert".to_owned(),
        (_, [one, ..]) => format!("{one}{}", strength.unwrap_or_default()),
    };
    use Target::*;
    let short = match (&rule.trigger, &rule.target) {
        (Trigger::Afk, _) => "Whispers, invites, ready checks",
        (Trigger::Cooldown, _) => "Cooldown is reset",
        (Trigger::Added, SelfPlayer) => "You get it",
        (Trigger::Added, Party | PartySelfExcluded) => "Your party gets it",
        (Trigger::Added, Boss | MyBoss) => "The boss gets it",
        (Trigger::Removed, SelfPlayer) => "You lose it",
        (Trigger::Removed, Party | PartySelfExcluded) => "Your party loses it",
        (Trigger::Removed, Boss | MyBoss) => "The boss loses it",
        (Trigger::MissingDuringFight, SelfPlayer) => "Missing on you",
        (Trigger::MissingDuringFight, Party | PartySelfExcluded) => "Missing on your party",
        (Trigger::MissingDuringFight, Boss | MyBoss) => "Missing on the boss",
        (Trigger::Ending, SelfPlayer) => "Running out on you",
        (Trigger::Ending, Party | PartySelfExcluded) => "Running out on your party",
        (Trigger::Ending, Boss | MyBoss) => "Running out on the boss",
    };
    let short = match things.len() {
        2.. if strength.is_none() => format!("{short} · and {} more", things.len() - 1),
        _ => short.to_owned(),
    };
    let who = match rule.target {
        SelfPlayer => "you",
        Party => "anyone in your party",
        PartySelfExcluded => "someone else in your party",
        Boss => "a boss",
        MyBoss => "the boss you are hitting",
    };
    let s = if rule.target == SelfPlayer { "" } else { "s" };
    let when = match rule.trigger {
        Trigger::Added => format!("When {who} get{s} {joined}"),
        Trigger::Removed => format!("When {who} lose{s} {joined}"),
        Trigger::MissingDuringFight if rule.remaining == 0 => {
            format!("In a fight, when {who} do{} not have {joined}", if s.is_empty() { "" } else { "es" })
        }
        Trigger::MissingDuringFight => format!(
            "In a fight, when {who} do{} not have {joined}, or it has less than {} s left",
            if s.is_empty() { "" } else { "es" },
            rule.remaining
        ),
        Trigger::Ending => {
            format!("In a fight, when {joined} on {who} has less than {} s left", rule.remaining)
        }
        Trigger::Cooldown if rule.only_reset => format!("When the cooldown of {joined} is reset"),
        Trigger::Cooldown => format!("When the cooldown of {joined} starts, changes or is reset"),
        Trigger::Afk => {
            "When you get a whisper, invite, ready check or trade offer while another window is open".to_owned()
        }
    };
    let thing = things.first().map_or("", String::as_str);
    let mut does: Vec<String> = Vec::new();
    for action in &rule.actions {
        if shows_message(action) {
            does.push("show a message".into());
        }
        match &action.sound {
            Some(Sound::Speech { text, .. }) if rule.trigger == Trigger::Afk && text.contains("{afk_") => {
                does.push("say what happened".into())
            }
            Some(Sound::Speech { text, .. }) => does.push(format!("say “{}”", sample(text, thing))),
            Some(Sound::Music { .. }) => does.push("play a sound file".into()),
            Some(Sound::Beeps(_)) => does.push("beep".into()),
            None => {}
        }
    }
    does.dedup();
    let does = match does.split_last() {
        None => "do nothing yet".to_owned(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    };
    Summary { title, icon, short, thing: thing.to_owned(), sentence: format!("{when}, {does}.") }
}
/// The three dragons give the same buff under different names, in two strengths of Crit Power.
fn dragon_strength(rule: &Rule) -> Option<&'static str> {
    let only = |ids: [u32; 3]| !rule.ids.is_empty() && rule.ids.keys().all(|id| ids.contains(id));
    if matches!(rule.trigger, Trigger::Cooldown | Trigger::Afk) || !rule.types.is_empty() {
        None
    } else if only([6001, 6003, 6012]) {
        Some(" +1.5")
    } else if only([6002, 6004, 6013]) {
        Some(" +2")
    } else {
        None
    }
}
pub fn shows_message(action: &Notify) -> bool {
    !action.title.is_empty() || !action.body.is_empty()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use toolbox_native::shinra::events::Rules;

    /// A few rows in the format of the real tables.
    pub fn write_data(data: &Path) {
        let buff = |id: u32, name: &str, icon: &str, shown: &str| {
            format!("{id}\tPower\tBuff\tTrue\tabs\t20000\t0\t1\t{name}\t\t\tMakes you strong.\t{icon}\t{icon}\t{shown}\n")
        };
        let hotdots = [
            buff(200700, "Adrenaline Rush I", "rush", "True"),
            buff(200701, "Adrenaline Rush", "rush", "True"),
            buff(6001, "Dragon Power", "dragon", "True"),
            buff(6002, "Ancient Dragon Power", "dragon", "True"),
            buff(800300, "Kaia's Shield", "kaia", "True"),
            buff(800301, "Kaia's Shield", "kaia", "True"),
            buff(800302, "Kaia's Shield", "kaia", "False"),
        ]
        .concat();
        let skills = "40800\tCommon\tCommon\tGunner\tPoint Blank I\tFalse\t\tblank\n\
                      40801\tCommon\tCommon\tGunner\tPoint Blank I\tFalse\thit 1\tblank\n\
                      10100\tCommon\tCommon\tMystic\tSharan Bolt I\tFalse\t\tbolt\n";
        let monsters = r#"<Zones><Zone id="713" name="Ghillieglade"><Monster id="81301" name="Banyaka" isBoss="True" hp="5" /></Zone><Zone id="813" name="Ghillieglade"><Monster id="1" name="Banyaka" isBoss="True" hp="5" /><Monster id="2" name="Rat" isBoss="False" hp="5" /></Zone></Zones>"#;
        for (file, text) in [
            ("hotdot/hotdot-EU-EN.tsv", hotdots.as_str()),
            ("skills/skills-EU-EN.tsv", skills),
            ("monsters/monsters-EU-EN.xml", monsters),
        ] {
            let file = data.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
    }
    fn names() -> Names {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let data = std::env::temp_dir().join(format!("toolbox-event-names-{}-{next}", std::process::id()));
        write_data(&data);
        let names = Names::load(&data, "Auto").unwrap();
        std::fs::remove_dir_all(data).unwrap();
        names
    }
    fn rules(name: &str) -> Vec<Rule> {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../release/modules/shinra-meter-asura/resources/config/events")
            .join(format!("events-{name}.xml"));
        Rules::parse(&std::fs::read_to_string(file).unwrap()).unwrap().rules
    }

    #[test]
    fn search_finds_names_numbers_and_dungeons() {
        let names = names();
        assert_eq!(names.find_buffs("  "), []);
        let kaia = names.find_buffs("shield kaia");
        assert_eq!(kaia.len(), 1);
        assert_eq!(kaia[0].keys, [800300, 800301], "The hidden helper stays out");
        assert_eq!(names.find_buffs("800302")[0].keys, [800302]);
        assert_eq!(names.find_buffs("adrenaline")[0].name, "Adrenaline Rush", "The shortest name comes first");
        assert_eq!(names.find_skills("Gunner", "blank")[0].keys, [40800]);
        assert!(names.find_skills("Mystic", "blank").is_empty());
        assert_eq!(names.find_skills("Common", "blank").len(), 1);
        let family = names.family("Gunner", 40930).unwrap();
        assert_eq!((family.name.as_str(), &family.keys[..]), ("Point Blank", &[40800][..]));
        assert_eq!(names.find_families("Gunner", "blank"), [family.clone()]);
        assert_eq!(names.skill("Gunner", 40800), ("Point Blank I".into(), "blank".into()));
        assert_eq!(names.find_places("ghillie")[0].keys, [(713, -1), (813, -1)]);
        assert_eq!(names.find_places("banyaka")[0].keys, [(713, 81301), (813, 1)]);
        let rats = names.find_places("rat");
        assert!(rats.iter().all(|entry| !entry.keys.contains(&(813, 2))), "Only bosses are listed");
        assert_eq!(about("Increases Power by $calcValue(multiple,3,0,3). Ends when  knocked down."), "Ends when knocked down.");
    }
    #[test]
    fn every_shipped_alert_reads_as_a_sentence() {
        let names = names();
        let common = rules("common");
        let first = summary(&common[0], &names, "Common");
        assert_eq!(first.title, "Adrenaline Rush");
        assert_eq!(first.icon, "rush");
        assert_eq!(first.sentence, "When you get Adrenaline Rush, say “Adrenaline Rush”.");
        let titles: Vec<_> = common.iter().map(|rule| summary(rule, &names, "Common").title).collect();
        assert!(titles.contains(&"Dragon Power +1.5".into()), "{titles:?}");
        assert!(titles.contains(&"Ancient Dragon Power +2".into()), "{titles:?}");
        let kaia = summary(&common[2], &names, "Common");
        assert!(!kaia.title.contains('+') && kaia.short.starts_with("You get it · and "), "{}", kaia.short);
        for class in 0..=13 {
            let class = toolbox_native::shinra::presentation::class_name(class);
            for rule in rules(&class.to_lowercase()) {
                let summary = summary(&rule, &names, class);
                assert_ne!(summary.title, "New alert");
                assert!(!summary.sentence.contains(['{', '}', '_']), "{}", summary.sentence);
                assert!(!summary.sentence.contains("nothing"), "{}", summary.sentence);
            }
        }
    }
    #[test]
    fn message_blanks_are_saved_the_way_the_meter_reads_them() {
        for (saved, shown, _) in BLANKS {
            let text = format!("a {{{saved}}} b");
            assert_eq!(to_shown(&text), format!("a {{{shown}}} b"));
            assert_eq!(to_saved(&to_shown(&text)), text);
        }
        assert_eq!(to_saved("{my own}"), "{my own}");
    }
    #[test]
    fn another_kind_of_alert_keeps_working_messages_and_times() {
        let mut rule = rules("common").remove(1);
        assert_eq!((rule.rewarn, rule.remaining), (0, 0));
        follow_trigger(&mut rule, Trigger::Cooldown);
        assert_eq!(rule.actions[0].title, "{skill_name} : on");
        follow_trigger(&mut rule, Trigger::Ending);
        assert_eq!(rule.actions[0].title, "{abnormality_name} : on");
        assert_eq!((rule.rewarn, rule.remaining), (5, 10));
    }
}
