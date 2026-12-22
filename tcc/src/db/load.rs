//! Reading the tables. They are big, so the largest are read side by side; whatever is missing or
//! broken is left out and reported, and the rest still works.
use super::*;
use std::path::Path;

/// One folder of tables in one language.
struct Source<'a> { folder: &'a Path, language: &'a str }
type Loaded<T> = (T, Vec<String>);

impl Db {
    /// Read every table of a language from `folder` (`<table>/<table>-<language>.<ext>`). Takes a moment: not for the packet thread.
    /// The second part says what is missing or broken, for the log.
    pub fn load(folder: &Path, language: &str) -> (Db, Vec<String>) {
        let source = &Source { folder, language };
        let mut db = Db { language: language.into(), folder: folder.into(), ..Db::default() };
        let mut problems = vec![];
        std::thread::scope(|scope| {
            let abnormalities = scope.spawn(|| source.abnormalities());
            let items = scope.spawn(|| source.items());
            let monsters = scope.spawn(|| source.monsters());
            let skills = scope.spawn(|| source.skills());
            let quests = scope.spawn(|| (source.names("quests"), source.messages(), source.achievements()));
            macro_rules! put { ($table:expr => $field:ident) => {{
                let (table, found) = $table;
                db.$field = table;
                problems.extend(found);
            }} }
            put!(source.map() => worlds);
            put!(source.dungeons() => dungeons);
            put!(source.item_exp() => item_exp);
            put!(source.names("regions") => regions);
            put!(source.names("social") => social);
            put!(source.names("guild_quests") => guild_quests);
            put!(source.names("acc_benefits") => benefits);
            put!(source.names("achi_grade") => achievement_grades);
            put!(source.servers() => servers);
            put!(abnormalities.join().unwrap_or_default() => abnormalities);
            put!(items.join().unwrap_or_default() => items);
            let ((monsters, zones, overrides), found) = monsters.join().unwrap_or_default();
            (db.monsters, db.zones, db.overrides) = (monsters, zones, overrides);
            problems.extend(found);
            put!(skills.join().unwrap_or_default() => skills);
            let (names, texts, achievements) = quests.join().unwrap_or_default();
            put!(names => quests);
            put!(texts => messages);
            let ((achievements, achievement_names), found) = achievements;
            (db.achievements, db.achievement_names) = (achievements, achievement_names);
            problems.extend(found);
        });
        (db, problems)
    }
}
fn number<T: std::str::FromStr>(text: &str) -> Option<T> { text.trim().parse().ok() }
/// `bool.Parse`.
fn truth(text: &str) -> Option<bool> { let text = text.trim(); if text.eq_ignore_ascii_case("true") { Some(true) } else { text.eq_ignore_ascii_case("false").then_some(false) } }
fn attribute<T: std::str::FromStr>(node: roxmltree::Node, name: &str) -> Option<T> { number(node.attribute(name)?) }
fn elements<'a, 'i: 'a>(node: roxmltree::Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = roxmltree::Node<'a, 'i>> { node.descendants().filter(move |n| n.has_tag_name(name)) }

impl Source<'_> {
    fn path(&self, table: &str, extension: &str) -> String { update::table_path(table, self.language, extension) }
    fn read(&self, relative: &str) -> Result<String, String> {
        let bytes = std::fs::read(self.folder.join(relative)).map_err(|error| format!("{relative}: {error}"))?;
        let text = String::from_utf8(bytes).unwrap_or_else(|broken| String::from_utf8_lossy(broken.as_bytes()).into_owned());
        Ok(match text.strip_prefix('\u{feff}') { Some(rest) => rest.to_owned(), None => text })
    }
    /// Go through a table line by line; `row` says `None` for a line it can't use.
    fn rows(&self, relative: &str, separator: char, mut row: impl FnMut(&[&str]) -> Option<()>) -> Vec<String> {
        let text = match self.read(relative) { Ok(text) => text, Err(problem) => return vec![problem] };
        let (mut broken, mut first) = (0, 0);
        let mut cells = vec![];
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() { continue; }
            cells.clear();
            cells.extend(line.split(separator));
            if row(&cells).is_none() { broken += 1; if broken == 1 { first = index + 1; } }
        }
        if broken == 0 { vec![] } else { vec![format!("{relative}: {broken} lines can't be read, the first is line {first}")] }
    }
    fn table(&self, table: &str, row: impl FnMut(&[&str]) -> Option<()>) -> Vec<String> { self.rows(&self.path(table, "tsv"), '\t', row) }
    fn xml(&self, relative: &str, read: impl FnOnce(roxmltree::Node)) -> Vec<String> {
        let text = match self.read(relative) { Ok(text) => text, Err(problem) => return vec![problem] };
        let document = roxmltree::Document::parse(&text);
        match document { Ok(document) => { read(document.root()); vec![] } Err(error) => vec![format!("{relative}: {error}")] }
    }

    /// Tables that are only a number and a name.
    fn names(&self, table: &str) -> Loaded<HashMap<u32, String>> {
        let mut all = HashMap::new();
        let problems = self.table(table, |s| { all.insert(number(s[0])?, (*s.get(1)?).to_owned()); Some(()) });
        (all, problems)
    }
    fn abnormalities(&self) -> Loaded<HashMap<u32, Arc<Abnormality>>> {
        let mut all: HashMap<u32, Abnormality> = HashMap::new();
        let problems = self.table("hotdot", |s| {
            if s.len() < 15 { return None; }
            let id = number(s[0])?;
            let mut effect = Abnormality { id, name: s[8].into(), tooltip: s[11].into(), icon: s[13].to_lowercase(), is_buff: truth(s[3])?, is_show: truth(s[14])?,
                infinity: s[5] == "0", kind: AbnormalityType::from_name(s[2])?, ..Abnormality::default() };
            if s[1].contains("Absorb") { (effect.is_shield, effect.shield_size) = (true, number::<f64>(s[7])? as u32); }
            // One line for each thing an effect does: the first counts, but a shield or a debuff among them is kept.
            match all.get_mut(&id) {
                Some(known) if known.is_shield || !effect.is_shield => {
                    if effect.kind == AbnormalityType::Debuff { known.kind = AbnormalityType::Debuff; }
                    known.is_buff &= effect.is_buff;
                }
                _ => { all.insert(id, effect); }
            }
            Some(())
        });
        let mut all = all.into_iter().map(|(id, effect)| (id, Arc::new(effect))).collect();
        extra::abnormalities(&mut all);
        (all, problems)
    }
    fn items(&self) -> Loaded<HashMap<u32, Item>> {
        let mut all = HashMap::new();
        let problems = self.table("items", |s| {
            // The column with the experience id is gone in newer tables.
            let (exp_id, rest) = if s.len() == 6 { (number(s[3])?, &s[4..]) } else { (0, s.get(3..)?) };
            let id = number(s[0])?;
            all.insert(id, Item { id, grade: RareGrade::from_i32(number(s[1])?).unwrap_or(RareGrade::Common), name: s[2].into(), exp_id, cooldown: number(rest.first()?)?,
                icon: rest.get(1)?.to_lowercase() });
            Some(())
        });
        extra::items(&mut all);
        (all, problems)
    }
    fn skills(&self) -> Loaded<HashMap<Class, BTreeMap<u32, Skill>>> {
        let mut all: HashMap<Class, BTreeMap<u32, Skill>> = Class::ALL.iter().map(|class| (*class, BTreeMap::new())).collect();
        let problems = self.table("skills", |s| {
            if s.len() < 8 { return None; }
            let (id, class) = (number(s[0])?, Class::from_name(s[3])?);
            all.entry(class).or_default().insert(id, Skill { detail: s[6].to_lowercase(), ..Skill::new(id, class, s[4], "", s[7]) });
            Some(())
        });
        (all, problems)
    }
    fn monsters(&self) -> Loaded<(HashMap<(u32, u32), Monster>, HashMap<u32, String>, BTreeMap<(u32, u32), Override>)> {
        let (mut monsters, mut zones, mut overrides) = (HashMap::new(), HashMap::new(), BTreeMap::new());
        let mut problems = self.xml(&self.path("monsters", "xml"), |root| for node in elements(root, "Zone") {
            let (Some(zone), Some(name)) = (attribute(node, "id"), node.attribute("name").filter(|name| !name.is_empty())) else { continue };
            zones.insert(zone, name.to_owned());
            for node in elements(node, "Monster") {
                let Some(template) = attribute(node, "id") else { continue };
                monsters.insert((zone, template), Monster { zone, template, name: node.attribute("name").unwrap_or("Unknown").into(), max_hp: attribute(node, "hp").unwrap_or(0),
                    is_boss: node.attribute("isBoss") == Some("True"), is_hidden: false,
                    species: attribute(node, "speciesId").and_then(Species::from_i32).unwrap_or(Species::Unknown) });
            }
        });
        problems.extend(self.xml(update::MONSTER_OVERRIDE, |root| for zone in elements(root, "Zone") {
            for node in elements(zone, "Monster") {
                let (Some(zone), Some(template)) = (attribute(zone, "id"), attribute(node, "id")) else { continue };
                let flag = |name| node.attribute(name).and_then(truth);
                let entry = Override { is_boss: flag("isBoss"), is_hidden: flag("isHidden"),
                    other: node.attributes().filter(|a| !matches!(a.name(), "id" | "isBoss" | "isHidden")).map(|a| (a.name().into(), a.value().into())).collect() };
                // Like TCC, only change monsters the language has; the others stay in the file.
                if let Some(monster) = monsters.get_mut(&(zone, template)) {
                    monster.is_boss = entry.is_boss.unwrap_or(monster.is_boss);
                    monster.is_hidden = entry.is_hidden.unwrap_or(monster.is_hidden);
                    if monster.name.is_empty() { monster.name = node.attribute("name").map_or_else(|| format!("Unknown {zone}.{template}"), str::to_owned); }
                }
                overrides.insert((zone, template), entry);
            }
        }));
        ((monsters, zones, overrides), problems)
    }
    fn map(&self) -> Loaded<BTreeMap<u32, World>> {
        let mut worlds = BTreeMap::new();
        fn id(node: roxmltree::Node, name: &str) -> u32 { attribute(node, name).unwrap_or(0) }
        fn size(node: roxmltree::Node, name: &str) -> f64 { attribute(node, name).unwrap_or(0.) }
        let problems = self.xml(&self.path("world_map", "xml"), |root| for node in elements(root, "World") {
            let mut world = World { id: id(node, "id"), name_id: id(node, "nameId"), guards: BTreeMap::new() };
            for node in elements(node, "Guard") {
                let sections = elements(node, "Section").map(|s| (id(s, "id"), Section { id: id(s, "id"), name_id: id(s, "nameId"), map: s.attribute("mapId").unwrap_or("").into(),
                    is_dungeon: s.attribute("type") == Some("dungeon"), top: size(s, "top"), left: size(s, "left"), width: size(s, "width"), height: size(s, "height") }));
                world.guards.insert(id(node, "id"), Guard { id: id(node, "id"), name_id: id(node, "nameId"), continent: id(node, "continentId"), sections: sections.collect() });
            }
            worlds.insert(world.id, world);
        });
        (worlds, problems)
    }
    fn dungeons(&self) -> Loaded<BTreeMap<u32, Dungeon>> {
        let mut all = BTreeMap::new();
        let mut problems = self.table("dungeons", |s| {
            let id = number(s[0])?;
            // Not every language has the costs yet.
            all.insert(id, Dungeon { cost: s.get(2).and_then(|cost| number(cost)).unwrap_or(0), ..Dungeon::new(id, s.get(1)?) });
            Some(())
        });
        // The player's own list counts once there is one; it is written with the first change.
        let list = if self.folder.join(update::DUNGEON_LIST).exists() { update::DUNGEON_LIST } else { update::DEFAULT_DUNGEON_LIST };
        problems.extend(self.rows(list, '\t', |s| {
            if s[0].starts_with('#') { return Some(()); }
            if s.len() < 6 { return None; }
            let Some(dungeon) = all.get_mut(&number(s[0])?) else { return Some(()) };
            (dungeon.doubles_on_elite, dungeon.index) = (truth(s[4])?, number(s[5])?);
            (dungeon.show, dungeon.has_def, dungeon.short_name) = (true, true, s[1].into());
            dungeon.reset_mode = if s.get(6).is_some_and(|mode| mode.trim() == "Weekly") { ResetMode::Weekly } else { ResetMode::Daily };
            if let Some(runs) = number::<i16>(s[2]) { dungeon.max_base_runs = runs.into(); }
            if let Some(level) = number(s[3]) { dungeon.item_level = level; }
            Some(())
        }));
        problems.extend(self.rows(update::SECTION_IMAGES, '\t', |s| {
            if let Some(dungeon) = all.get_mut(&number(s.get(2)?)?) { dungeon.icon = (*s.get(3)?).into(); }
            Some(())
        }));
        (all, problems)
    }
    fn item_exp(&self) -> Loaded<HashMap<u32, HashMap<i32, i32>>> {
        let mut all = HashMap::new();
        let problems = self.xml(&self.path("equip_exp", "xml"), |root| for node in elements(root, "EquipmentExp") {
            let steps = elements(node, "Exp").filter_map(|exp| Some((attribute(exp, "enchantStep")?, attribute(exp, "maxExp")?))).collect();
            if let Some(id) = attribute(node, "id") { all.insert(id, steps); }
        });
        (all, problems)
    }
    fn messages(&self) -> Loaded<HashMap<String, SystemMessageData>> {
        let mut all = HashMap::new();
        let problems = self.table("sys_msg", |s| {
            all.insert((*s.get(1)?).to_owned(), SystemMessageData { template: extra::message(s[1], s.get(2)?), channel: number(s[0])? });
            Some(())
        });
        extra::messages(&mut all);
        (all, problems)
    }
    fn achievements(&self) -> Loaded<(HashMap<u32, (u32, String)>, HashMap<u32, u32>)> {
        let (mut all, mut names) = (HashMap::new(), HashMap::new());
        let problems = self.table("achievements", |s| {
            let (id, name_id) = (number(s[0])?, number(s.get(1)?)?);
            all.insert(id, (name_id, (*s.get(2)?).to_owned()));
            names.insert(name_id, id);
            Some(())
        });
        ((all, names), problems)
    }
    /// `servers.txt`: address, region, number and name; servers without a number are only for finding a connection.
    fn servers(&self) -> Loaded<Vec<Server>> {
        let mut all = vec![];
        let problems = self.rows(update::SERVERS, '\n', |s| {
            let parts: Vec<_> = s[0].splitn(4, ' ').collect();
            let [_, region, id, name] = parts[..] else { return None };
            if !id.is_empty() { all.push(Server { id: number(id)?, name: name.trim().into(), region: region.into() }); }
            Some(())
        });
        (all, problems)
    }
}
