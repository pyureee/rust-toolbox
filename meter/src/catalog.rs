//! Region-specific labels. Stores typed data, without retaining parsed XML DOMs.
use crate::abnormality::SharedStr;
use anyhow::{Context, Result};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};
#[derive(Clone, Debug)]
pub struct Npc {
    pub zone: u32,
    pub template: u32,
    pub name: SharedStr,
    /// Left empty when identical to `Catalog::zones[&zone]` to avoid duplicating
    /// ~20,000 zone strings across NPC rows. Use `Catalog::npc_area()`.
    pub area: SharedStr,
    pub boss: bool,
    pub max_hp: i64,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SectionInfo {
    pub id: u32,
    pub name_id: u32,
    pub map_id: String,
    pub is_dungeon: bool,
    pub continent_id: Option<u32>,
    pub image: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuardInfo {
    pub id: u32,
    pub name_id: u32,
    pub map_id: String,
    pub continent_id: Option<u32>,
    pub sections: HashMap<u32, SectionInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorldInfo {
    pub id: u32,
    pub name_id: u32,
    pub map_id: String,
    pub guards: HashMap<u32, GuardInfo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SkillKey {
    pub race: u16,
    pub gender: u16,
    pub class: u16,
    pub id: u32,
}

#[derive(Default)]
pub struct Catalog {
    pub npcs: crate::table::Table<(u32, u32), Npc>,
    pub zones: HashMap<u32, String>,
    pub skills: HashMap<SkillKey, Skill>,
    skill_atoms: Vec<String>,
    skill_atom_ids: HashMap<String, u16>,
    skill_by_class: HashMap<(u16, u32), SkillKey>,
    text_intern: HashSet<Arc<str>>,
    pub hotdots: crate::abnormality::HotDots,
    pub servers: HashMap<u32, String>,
    pub server_regions: HashMap<u32, String>,
    pub default_region: String,
    pub regions: HashMap<u32, String>,
    pub worlds: HashMap<u32, WorldInfo>,
    pub section_images: HashMap<(u32, u32, u32), String>,
    continent_to_location: Vec<(u32, (u32, u32, u32))>,
    continent_index_built: bool,
}

impl Catalog {
    pub fn npc_area(&self, zone: u32, template: u32) -> &str {
        if let Some(npc) = self.npcs.get(&(zone, template)) {
            if !npc.area.is_empty() {
                return &npc.area;
            }
        }
        self.zones.get(&zone).map(String::as_str).unwrap_or("")
    }
    pub fn server_region(&self, server: u32) -> &str {
        self.server_regions
            .get(&server)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.default_region.as_str())
    }

    pub fn location_for_continent(&self, continent_id: u32) -> Option<(u32, u32, u32)> {
        if continent_id == 0 {
            return None;
        }
        if self.continent_index_built {
            return self
                .continent_to_location
                .binary_search_by_key(&continent_id, |&(cid, _)| cid)
                .ok()
                .map(|idx| self.continent_to_location[idx].1);
        }
        let mut exact: Option<(u32, u32, u32)> = None;
        let mut guard_match: Option<(u32, u32, u32)> = None;
        for world in self.worlds.values() {
            for guard in world.guards.values() {
                for section in guard.sections.values() {
                    if section.continent_id == Some(continent_id)
                        || (world.id == 9999 && section.id == continent_id)
                    {
                        let candidate = (world.id, guard.id, section.id);
                        if exact.is_none_or(|cur| candidate < cur) {
                            exact = Some(candidate);
                        }
                    }
                }
                if guard.continent_id == Some(continent_id) {
                    if let Some(&sec_id) = guard.sections.keys().min() {
                        let candidate = (world.id, guard.id, sec_id);
                        if guard_match.is_none_or(|cur| candidate < cur) {
                            guard_match = Some(candidate);
                        }
                    }
                }
            }
        }
        exact.or(guard_match)
    }

    pub fn rebuild_continent_index(&mut self) {
        let mut entries: Vec<(u32, u8, (u32, u32, u32))> = Vec::new();
        for world in self.worlds.values() {
            for guard in world.guards.values() {
                let mut min_sec: Option<u32> = None;
                for section in guard.sections.values() {
                    min_sec = Some(min_sec.map_or(section.id, |cur| cur.min(section.id)));
                    let candidate = (world.id, guard.id, section.id);
                    if let Some(cid) = section.continent_id.filter(|&cid| cid != 0) {
                        entries.push((cid, 0, candidate));
                    }
                    if world.id == 9999 && section.id != 0 {
                        entries.push((section.id, 0, candidate));
                    }
                }
                if let (Some(cid), Some(sec_id)) = (
                    guard.continent_id.filter(|&cid| cid != 0),
                    min_sec,
                ) {
                    entries.push((cid, 1, (world.id, guard.id, sec_id)));
                }
            }
        }
        entries.sort_unstable();
        entries.dedup_by_key(|entry| entry.0);
        let mut index = Vec::with_capacity(entries.len());
        index.extend(entries.into_iter().map(|(cid, _, loc)| (cid, loc)));
        self.continent_to_location = index;
        self.continent_index_built = true;
    }

    pub fn continent_index_capacity(&self) -> usize {
        self.continent_to_location.capacity()
    }

    pub fn section_name(&self, loc: (u32, u32, u32)) -> Option<&str> {
        let (world_id, guard_id, section_id) = loc;
        let world = self.worlds.get(&world_id)?;
        let guard = world.guards.get(&guard_id)?;
        let section = guard.sections.get(&section_id)?;
        let section_name = self
            .regions
            .get(&section.name_id)
            .map(String::as_str)
            .filter(|s| !s.is_empty());
        let guard_name = self
            .regions
            .get(&guard.name_id)
            .map(String::as_str)
            .filter(|s| !s.is_empty());
        section_name.or(guard_name)
    }

    pub fn section_full_name(&self, loc: (u32, u32, u32), server: u32) -> Option<String> {
        let base = self.section_name(loc)?.to_owned();
        let reg = self.server_region(server);
        if reg.is_empty() {
            Some(base)
        } else {
            Some(format!("{base} ({reg})"))
        }
    }

    pub fn section_image(&self, loc: (u32, u32, u32)) -> Option<&str> {
        let (world_id, guard_id, section_id) = loc;
        self.worlds
            .get(&world_id)
            .and_then(|w| w.guards.get(&guard_id))
            .and_then(|g| g.sections.get(&section_id))
            .and_then(|s| s.image.as_deref())
            .or_else(|| self.section_images.get(&loc).map(String::as_str))
            .filter(|s| !s.is_empty())
    }

    pub fn presence_location(&self, loc: (u32, u32, u32), server: u32) -> String {
        let (world, guard, section) = loc;
        let guard = self.worlds.get(&world).and_then(|world| world.guards.get(&guard));
        let guard_name = guard.and_then(|guard| self.regions.get(&guard.name_id));
        let section_name = guard.and_then(|guard| guard.sections.get(&section))
            .and_then(|section| self.regions.get(&section.name_id));
        let name = match (guard_name, section_name) {
            (Some(guard), Some(section)) => match section.strip_prefix(guard).unwrap_or(section) {
                "" => guard.clone(),
                suffix => format!("{guard} - {suffix}"),
            },
            (Some(guard), None) => format!("{guard} - "),
            (None, section) => section.cloned().unwrap_or_default(),
        };
        format!("{name} ({})", self.server_region(server))
    }

    fn load_world_data(&mut self, root: &Path, region: &str) {
        self.default_region = region.split('-').next().unwrap_or(region).trim().to_string();

        let servers_path = root.join("servers.txt");
        if servers_path.exists() {
            if let Ok(text) = std::fs::read_to_string(&servers_path) {
                for line in text.lines() {
                    let trimmed = line.trim_start_matches('\u{feff}').trim();
                    if trimmed.is_empty() || trimmed.starts_with('#') {
                        continue;
                    }
                    let Some((_, rest)) = trimmed.split_once(char::is_whitespace) else {
                        continue;
                    };
                    let rest = rest.trim_start();
                    let Some((srv_region, after_region)) = rest.split_once(char::is_whitespace)
                    else {
                        continue;
                    };
                    let after_region = after_region.trim_start();
                    let Some((id_str, name)) = after_region.split_once(char::is_whitespace) else {
                        continue;
                    };
                    if let Ok(id) = id_str.parse::<u32>() {
                        self.server_regions.insert(id, srv_region.trim().to_string());
                        self.servers.insert(id, name.trim().to_string());
                    }
                }
            }
            if self.server_regions.values().any(|r| r == "RU") {
                self.default_region = "RU".to_owned();
            }
        }

        let regions_path = root.join("regions").join(format!("regions-{region}.tsv"));
        if regions_path.exists() {
            if let Ok(text) = std::fs::read_to_string(&regions_path) {
                for line in text.lines() {
                    let trimmed = line.trim_start_matches('\u{feff}').trim_end();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let Some((id_str, name)) = trimmed.split_once('\t') else {
                        continue;
                    };
                    if let Ok(id) = id_str.trim().parse::<u32>() {
                        self.regions.insert(id, name.trim().to_string());
                    }
                }
            }
        }

        let images_path = root.join("section_images.tsv");
        if images_path.exists() {
            if let Ok(text) = std::fs::read_to_string(&images_path) {
                for line in text.lines() {
                    let trimmed = line.trim_start_matches('\u{feff}').trim();
                    if trimmed.is_empty() || trimmed.starts_with('#') {
                        continue;
                    }
                    let mut cols = trimmed.split('\t');
                    let (Some(w), Some(g), Some(s), Some(img)) =
                        (cols.next(), cols.next(), cols.next(), cols.next())
                    else {
                        continue;
                    };
                    if let (Ok(w), Ok(g), Ok(s)) = (
                        w.trim().parse::<u32>(),
                        g.trim().parse::<u32>(),
                        s.trim().parse::<u32>(),
                    ) {
                        let img = img.trim();
                        if !img.is_empty() {
                            self.section_images.insert((w, g, s), img.to_string());
                        }
                    }
                }
            }
        }

        let world_map_path = root
            .join("world_map")
            .join(format!("world_map-{region}.xml"));
        if world_map_path.exists() {
            if let Ok(xml) = std::fs::read_to_string(&world_map_path) {
                let xml = xml.trim_start_matches('\u{feff}');
                if let Ok(doc) = roxmltree::Document::parse(xml) {
                    for world_node in doc.descendants().filter(|n| n.has_tag_name("World")) {
                        let Ok(world_id) = world_node
                            .attribute("id")
                            .unwrap_or_default()
                            .parse::<u32>()
                        else {
                            continue;
                        };
                        let world_name_id = world_node
                            .attribute("nameId")
                            .and_then(|v| v.parse::<u32>().ok())
                            .unwrap_or(0);
                        let world_map_id = world_node
                            .attribute("mapId")
                            .unwrap_or_default()
                            .to_string();
                        let mut guards = HashMap::new();
                        for guard_node in
                            world_node.children().filter(|n| n.has_tag_name("Guard"))
                        {
                            let Ok(guard_id) = guard_node
                                .attribute("id")
                                .unwrap_or_default()
                                .parse::<u32>()
                            else {
                                continue;
                            };
                            let guard_name_id = guard_node
                                .attribute("nameId")
                                .and_then(|v| v.parse::<u32>().ok())
                                .unwrap_or(0);
                            let guard_map_id = guard_node
                                .attribute("mapId")
                                .unwrap_or_default()
                                .to_string();
                            let guard_continent = guard_node
                                .attribute("continentId")
                                .and_then(|v| v.parse::<u32>().ok());
                            let mut sections = HashMap::new();
                            for section_node in
                                guard_node.children().filter(|n| n.has_tag_name("Section"))
                            {
                                let Ok(section_id) = section_node
                                    .attribute("id")
                                    .unwrap_or_default()
                                    .parse::<u32>()
                                else {
                                    continue;
                                };
                                let section_name_id = section_node
                                    .attribute("nameId")
                                    .and_then(|v| v.parse::<u32>().ok())
                                    .unwrap_or(0);
                                let section_map_id = section_node
                                    .attribute("mapId")
                                    .unwrap_or_default()
                                    .to_string();
                                let is_dungeon = section_node.attribute("type") == Some("dungeon");
                                let section_continent = section_node
                                    .attribute("continentId")
                                    .and_then(|v| v.parse::<u32>().ok())
                                    .or_else(|| {
                                        section_node
                                            .children()
                                            .find(|n| n.has_tag_name("Npc"))
                                            .and_then(|npc| npc.attribute("continentId"))
                                            .and_then(|v| v.parse::<u32>().ok())
                                    });
                                let image = self
                                    .section_images
                                    .remove(&(world_id, guard_id, section_id));
                                sections.insert(
                                    section_id,
                                    SectionInfo {
                                        id: section_id,
                                        name_id: section_name_id,
                                        map_id: section_map_id,
                                        is_dungeon,
                                        continent_id: section_continent,
                                        image,
                                    },
                                );
                            }
                            guards.insert(
                                guard_id,
                                GuardInfo {
                                    id: guard_id,
                                    name_id: guard_name_id,
                                    map_id: guard_map_id,
                                    continent_id: guard_continent,
                                    sections,
                                },
                            );
                        }
                        self.worlds.insert(
                            world_id,
                            WorldInfo {
                                id: world_id,
                                name_id: world_name_id,
                                map_id: world_map_id,
                                guards,
                            },
                        );
                    }
                }
            }
        }
        self.rebuild_continent_index();
    }
}
#[derive(Clone, Debug)]
pub struct Skill {
    pub id: u32,
    pub name: SharedStr,
    pub chained: bool,
    pub detail: SharedStr,
    pub icon: SharedStr,
}
pub fn remove_level(name: &str) -> String {
    for level in [
        " I", " II", " III", " IV", " V", " VI", " VII", " VIII", " IX", " X", " XI", " XII",
        " XIII", " XIV", " XV", " XVI", " XVII", " XVIII", " XIX", " XX",
    ] {
        if name.ends_with(level)
            || name
                .match_indices(level)
                .any(|(i, _)| name.as_bytes().get(i + level.len()) == Some(&b' '))
        {
            return name.replace(level, "");
        }
    }
    name.into()
}
impl Catalog {
    fn intern_skill_atom(&mut self, text: &str) -> u16 {
        if let Some(&id) = self.skill_atom_ids.get(text) {
            return id;
        }
        let id = u16::try_from(self.skill_atoms.len()).expect("Skill atom table overflow");
        let owned = text.to_owned();
        self.skill_atoms.push(owned.clone());
        self.skill_atom_ids.insert(owned, id);
        id
    }
    pub fn insert_skill(
        &mut self,
        race: &str,
        gender: &str,
        class: &str,
        id: u32,
        skill: Skill,
    ) {
        let race = self.intern_skill_atom(race);
        let gender = self.intern_skill_atom(gender);
        let class = self.intern_skill_atom(class);
        let key = SkillKey {
            race,
            gender,
            class,
            id,
        };
        self.skills.entry(key).or_insert(skill);
        self.skill_by_class.entry((class, id)).or_insert(key);
    }
    pub fn skill_index_capacities(&self) -> (usize, usize, usize, usize) {
        (
            self.skill_atoms.capacity(),
            self.skill_atoms.iter().map(String::capacity).sum(),
            self.skill_atom_ids.capacity(),
            self.skill_by_class.capacity(),
        )
    }
    pub fn shrink_to_fit(&mut self) {
        self.npcs.shrink_to_fit();
        self.zones.shrink_to_fit();
        self.skills.shrink_to_fit();
        self.skill_atoms.shrink_to_fit();
        self.skill_atom_ids.shrink_to_fit();
        self.skill_by_class.shrink_to_fit();
        self.text_intern = HashSet::new();
        self.hotdots.shrink_to_fit();
        self.servers.shrink_to_fit();
        self.server_regions.shrink_to_fit();
        self.regions.shrink_to_fit();
        self.section_images.shrink_to_fit();
        self.continent_to_location.shrink_to_fit();
        self.worlds.shrink_to_fit();
        for world in self.worlds.values_mut() {
            world.guards.shrink_to_fit();
            for guard in world.guards.values_mut() {
                guard.sections.shrink_to_fit();
            }
        }
    }
    /// Every skill number of a class, with one of its records.
    pub fn class_skills(&self, class: &str) -> impl Iterator<Item = (u32, &Skill)> {
        let class = self.skill_atom_ids.get(class).copied();
        self.skill_by_class
            .iter()
            .filter(move |((of, _), _)| Some(*of) == class)
            .filter_map(|((_, id), key)| Some((*id, self.skills.get(key)?)))
    }
    pub fn skill_for_template(&self, template: u32, skill: u32) -> Option<&Skill> {
        let class = match template % 100 {
            1 => "Warrior",
            2 => "Lancer",
            3 => "Slayer",
            4 => "Berserker",
            5 => "Sorcerer",
            6 => "Archer",
            7 => "Priest",
            8 => "Mystic",
            9 => "Reaper",
            10 => "Gunner",
            11 => "Brawler",
            12 => "Ninja",
            13 => "Valkyrie",
            _ => "Common",
        };
        if template / 10000 != 1 {
            return self.skill("Common", "Common", class, skill);
        }
        let race = match ((template - 100) / 200) % 50 {
            0 => "Human",
            1 => "Highelf",
            2 => "Aman",
            3 => "Castanic",
            4 => "Popori",
            5 => "Baraka",
            _ => "Common",
        };
        let gender = if (template / 100) % 2 == 1 {
            "Male"
        } else {
            "Female"
        };
        self.skill(race, gender, class, skill)
    }
    pub fn monsters(&mut self, text: &str, overrides: bool) -> Result<()> {
        if !overrides && self.npcs.is_empty() {
            let est_lines = text.bytes().filter(|&b| b == b'\n').count();
            self.npcs.reserve(est_lines);
            self.zones.reserve((est_lines / 8).max(16));
        }
        let xml = roxmltree::Document::parse(text).context("Invalid monster database")?;
        for zone in xml.descendants().filter(|node| node.has_tag_name("Zone")) {
            let id: u32 = zone
                .attribute("id")
                .context("Monster zone ID missing")?
                .parse()?;
            let area = zone.attribute("name").unwrap_or("");
            if !area.is_empty() {
                self.zones.insert(id, area.into());
            }
            let zone_default = self.zones.get(&id).map(String::as_str).unwrap_or("");
            let custom_area: SharedStr = if area.is_empty() || area == zone_default {
                SharedStr::default()
            } else {
                SharedStr::intern(area, &mut self.text_intern)
            };
            for monster in zone.children().filter(|node| node.has_tag_name("Monster")) {
                let template = monster
                    .attribute("id")
                    .context("Monster ID missing")?
                    .parse()?;
                let key = (id, template);
                let mut value = if overrides {
                    let mut existing = self.npcs.get(&key).cloned().unwrap_or_else(|| Npc {
                        zone: id,
                        template,
                        name: SharedStr::from(format!("Npc {id} {template}")),
                        area: custom_area.clone(),
                        boss: false,
                        max_hp: 0,
                    });
                    if existing.area.is_empty() && !custom_area.is_empty() {
                        existing.area = custom_area.clone();
                    }
                    existing
                } else {
                    Npc {
                        zone: id,
                        template,
                        name: SharedStr::default(),
                        area: custom_area.clone(),
                        boss: false,
                        max_hp: 0,
                    }
                };
                if let Some(name) = monster.attribute("name") {
                    value.name = SharedStr::intern(name, &mut self.text_intern);
                }
                if let Some(boss) = monster.attribute("isBoss") {
                    value.boss = boss.eq_ignore_ascii_case("true");
                }
                if let Some(hp) = monster.attribute("hp") {
                    value.max_hp = hp.parse()?;
                }
                self.npcs.insert(key, value);
            }
        }
        Ok(())
    }
    pub fn skill_tsv(&mut self, text: &str) -> Result<()> {
        let est_lines = text.bytes().filter(|&b| b == b'\n').count();
        self.skills.reserve(est_lines);
        self.skill_by_class.reserve(est_lines);
        for (line_number, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let mut parts = line.split('\t');
            let (
                Some(f0),
                Some(f1),
                Some(f2),
                Some(f3),
                Some(f4),
                Some(f5),
                Some(f6),
                Some(f7),
            ) = (
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
            )
            else {
                anyhow::bail!(
                    "Skill TSV line {} has fewer than eight fields",
                    line_number + 1
                );
            };
            let id = f0.trim_start_matches('\u{feff}').parse()?;
            let name = SharedStr::intern(f4, &mut self.text_intern);
            let detail = SharedStr::intern(f6, &mut self.text_intern);
            let icon = SharedStr::intern(f7, &mut self.text_intern);
            self.insert_skill(
                f1,
                f2,
                f3,
                id,
                Skill {
                    id,
                    name,
                    chained: f5.eq_ignore_ascii_case("true"),
                    detail,
                    icon,
                },
            );
        }
        Ok(())
    }
    /// Fills in boss and area names that the monster database lacks, from an
    /// upload server's allowed-areas list: `[{AreaId, BossIds, BossNames, Hp, Note}]`.
    /// Names already in the database are kept; only blanks and `Npc zone id`
    /// placeholders are replaced.
    pub fn boss_names(&mut self, text: &str) -> Result<()> {
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(text).context("Invalid boss name list")?;
        let number = |value: &serde_json::Value| value.as_u64().and_then(|v| u32::try_from(v).ok());
        for row in &rows {
            let Some(zone) = number(&row["AreaId"]) else {
                continue;
            };
            if let Some(note) = row["Note"].as_str().filter(|note| !note.trim().is_empty()) {
                self.zones.entry(zone).or_insert_with(|| note.trim().to_owned());
            }
            let Some(ids) = row["BossIds"].as_array() else {
                continue;
            };
            for (index, template) in ids.iter().enumerate() {
                let Some(template) = number(template) else {
                    continue;
                };
                let Some(name) = row["BossNames"][index]
                    .as_str()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                else {
                    continue;
                };
                let hp = row["Hp"][index].as_i64().unwrap_or(0).max(0);
                let placeholder = format!("Npc {zone} {template}");
                match self.npcs.get_mut(&(zone, template)) {
                    Some(npc) => {
                        if npc.name.as_str().is_empty() || npc.name.as_str() == placeholder {
                            npc.name = SharedStr::intern(name, &mut self.text_intern);
                        }
                        if npc.max_hp == 0 {
                            npc.max_hp = hp;
                        }
                    }
                    None => {
                        let name = SharedStr::intern(name, &mut self.text_intern);
                        self.npcs.insert(
                            (zone, template),
                            Npc {
                                zone,
                                template,
                                name,
                                area: SharedStr::default(),
                                boss: true,
                                max_hp: hp,
                            },
                        );
                    }
                }
            }
        }
        Ok(())
    }
    pub fn load_region(root: &Path, region: &str) -> Result<Self> {
        anyhow::ensure!(
            !region.is_empty()
                && region
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-'),
            "Invalid meter region"
        );
        // Three separate sets of files, read side by side: logging in waits for this.
        std::thread::scope(|scope| {
            let hotdots = scope.spawn(|| Self::load_hotdots(root, region));
            let skills = scope.spawn(|| Self::load_skills(root, region));
            let mut value = Self::load_monsters(root, region)?;
            let joined = |_| anyhow::anyhow!("Meter data reader stopped");
            value.hotdots = hotdots.join().map_err(joined)??;
            let skills = skills.join().map_err(joined)??;
            value.skills = skills.skills;
            value.skill_atoms = skills.skill_atoms;
            value.skill_atom_ids = skills.skill_atom_ids;
            value.skill_by_class = skills.skill_by_class;
            value.shrink_to_fit();
            Ok(value)
        })
    }
    fn load_monsters(root: &Path, region: &str) -> Result<Self> {
        let mut value = Self::default();
        value.monsters(
            &std::fs::read_to_string(root.join(format!("monsters/monsters-{region}.xml")))?,
            false,
        )?;
        let overrides = root.join("monsters/monsters-override.xml");
        if overrides.exists() {
            value.monsters(&std::fs::read_to_string(overrides)?, true)?;
        }
        // Bosses that are newer than the monster database still get readable names.
        value.boss_names(include_str!("../assets/data/boss-whitelist.json"))?;
        value.npcs.shrink_to_fit();
        value.zones.shrink_to_fit();
        value.load_world_data(root, region);
        Ok(value)
    }
    fn load_hotdots(root: &Path, region: &str) -> Result<crate::abnormality::HotDots> {
        let mut value = crate::abnormality::HotDots::default();
        let mut intern = HashSet::new();
        let hotdots = root.join(format!("hotdot/hotdot-{region}.tsv"));
        if hotdots.exists() {
            value.load_tsv_with_intern(&std::fs::read_to_string(hotdots)?, &mut intern)?;
        }
        let short = root.join(format!("hotdot/hotdot-short-{region}.tsv"));
        if short.exists() {
            value.short_names_with_intern(&std::fs::read_to_string(short)?, &mut intern)?;
        }
        // Players know it by its short name.
        if let Some(buff) = value.entries.get_mut(&27120) {
            if buff.name.as_str() == "United Thrall of Protection" {
                buff.name = SharedStr::intern("Thrall of Protection", &mut intern);
                buff.short_name = buff.name.clone();
            }
        }
        Ok(value)
    }
    fn load_skills(root: &Path, region: &str) -> Result<Self> {
        let mut value = Self::default();
        let overrides = root.join(format!("skills/skills-override-{region}.tsv"));
        if overrides.exists() {
            value.skill_tsv(&std::fs::read_to_string(overrides)?)?;
        }
        value.skill_tsv(&std::fs::read_to_string(
            root.join(format!("skills/skills-{region}.tsv")),
        )?)?;
        for base in [51001, 51011, 51021] {
            if let Some(skill) = value.skill("Common", "Common", "Gunner", base).cloned() {
                for stacks in 1..=5 {
                    let name = if stacks == 5 {
                        SharedStr::intern(&format!("{}!", skill.name), &mut value.text_intern)
                    } else {
                        skill.name.clone()
                    };
                    let detail =
                        SharedStr::intern(&stacks.to_string(), &mut value.text_intern);
                    value.insert_skill(
                        "Common",
                        "Common",
                        "Gunner",
                        base + stacks,
                        Skill {
                            id: base + stacks,
                            name,
                            chained: false,
                            detail,
                            icon: skill.icon.clone(),
                        },
                    );
                }
            }
        }
        Ok(value)
    }
    pub fn skill(&self, race: &str, gender: &str, class: &str, id: u32) -> Option<&Skill> {
        let race_id = self.skill_atom_ids.get(race).copied();
        let gender_id = self.skill_atom_ids.get(gender).copied();
        let class_id = self.skill_atom_ids.get(class).copied();
        let common_id = self.skill_atom_ids.get("Common").copied();
        [
            (race_id, gender_id, class_id),
            (common_id, common_id, class_id),
            (race_id, gender_id, common_id),
            (race_id, common_id, common_id),
            (common_id, common_id, common_id),
        ]
        .into_iter()
        .find_map(|(race, gender, class)| {
            let key = SkillKey {
                race: race?,
                gender: gender?,
                class: class?,
                id,
            };
            self.skills.get(&key)
        })
        .or_else(|| {
            (class != "Common").then(|| {
                let class = class_id?;
                let key = self.skill_by_class.get(&(class, id))?;
                self.skills.get(key)
            })?
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boss_names_fill_only_missing_names_and_areas() {
        let mut catalog = Catalog::default();
        catalog
            .monsters(
                r#"<Zones><Zone id="710" name="Broken Prison"><Monster id="1000" name="Gorgoth" isBoss="True" hp="5" /><Monster id="2000" /></Zone></Zones>"#,
                false,
            )
            .unwrap();
        catalog
            .monsters(r#"<Zones><Zone id="710"><Monster id="4000" isBoss="True" /></Zone></Zones>"#, true)
            .unwrap();
        catalog
            .boss_names(
                r#"[{"AreaId":710,"BossIds":[1000,2000,4000],"BossNames":["Other","Molek","Veldeg"],"Hp":[1,2,3],"Note":"Ignored"},
                    {"AreaId":3105,"BossIds":[1000],"BossNames":["Rogash"],"Hp":[6573500000],"Note":"Fusion Laboratory"}]"#,
            )
            .unwrap();
        let name = |zone, id| catalog.npcs[&(zone, id)].name.as_str().to_owned();
        assert_eq!(name(710, 1000), "Gorgoth");
        assert_eq!(name(710, 2000), "Molek");
        assert_eq!(name(710, 4000), "Veldeg");
        assert_eq!(name(3105, 1000), "Rogash");
        assert_eq!(catalog.npcs[&(710, 1000)].max_hp, 5);
        assert_eq!(catalog.npcs[&(3105, 1000)].max_hp, 6_573_500_000);
        assert!(catalog.npcs[&(3105, 1000)].boss);
        assert_eq!(catalog.zones[&710], "Broken Prison");
        assert_eq!(catalog.npc_area(3105, 1000), "Fusion Laboratory");
    }

    #[test]
    fn bundled_boss_names_cover_bosses_missing_from_eu_en() {
        // SHINRA_DATA can point at an installed release's meter data folder.
        let Some(data) = std::env::var_os("SHINRA_DATA")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                toolbox_core::test_env::meter_parity_stage()
                    .map(|p| p.join("modules/shinra-meter-asura/resources/data"))
            })
        else {
            return;
        };
        if !data.join("monsters/monsters-EU-EN.xml").exists() {
            return;
        }
        let catalog = Catalog::load_region(&data, "EU-EN").unwrap();
        for (zone, id, boss) in [(3041, 2000, "Harnovog"), (3109, 1000, "Guardian Kethro"), (3401, 3000, "Imperator")] {
            assert_eq!(catalog.npcs[&(zone, id)].name.as_str(), boss);
        }
        assert_eq!(catalog.npc_area(3400, 1000), "Catalepticon (Easy)");
        assert_eq!(catalog.hotdots.get(27120).name.as_str(), "Thrall of Protection");
    }

    #[test]
    fn highwatch_section_full_name_resolves_ru_region() {
        let Some(stage) = toolbox_core::test_env::meter_parity_stage() else {
            return;
        };
        let data = stage.join("modules/shinra-meter-asura/resources/data");
        if !data.join("world_map/world_map-EU-EN.xml").exists() {
            return;
        }
        let catalog = Catalog::load_region(&data, "EU-EN").unwrap();
        assert_eq!(
            catalog
                .section_full_name((1, 24, 183001), 500)
                .as_deref(),
            Some("Highwatch (RU)")
        );
        assert_eq!(
            catalog.section_full_name((1, 24, 183001), 0).as_deref(),
            Some("Highwatch (RU)")
        );
    }

    #[test]
    fn continent_index_matches_linear_scan_exact_and_guard_precedence() {
        let mut catalog = Catalog::default();
        let mut g1_sections = HashMap::new();
        g1_sections.insert(
            20,
            SectionInfo {
                id: 20,
                continent_id: Some(7000),
                ..Default::default()
            },
        );
        g1_sections.insert(
            10,
            SectionInfo {
                id: 10,
                continent_id: None,
                ..Default::default()
            },
        );
        let mut w1_guards = HashMap::new();
        w1_guards.insert(
            5,
            GuardInfo {
                id: 5,
                continent_id: Some(7001),
                sections: g1_sections,
                ..Default::default()
            },
        );
        catalog.worlds.insert(
            1,
            WorldInfo {
                id: 1,
                guards: w1_guards,
                ..Default::default()
            },
        );
        let mut w9999_sections = HashMap::new();
        w9999_sections.insert(
            7001,
            SectionInfo {
                id: 7001,
                continent_id: None,
                ..Default::default()
            },
        );
        w9999_sections.insert(
            9001,
            SectionInfo {
                id: 9001,
                continent_id: Some(7000),
                ..Default::default()
            },
        );
        let mut w9999_guards = HashMap::new();
        w9999_guards.insert(
            1,
            GuardInfo {
                id: 1,
                continent_id: None,
                sections: w9999_sections,
                ..Default::default()
            },
        );
        catalog.worlds.insert(
            9999,
            WorldInfo {
                id: 9999,
                guards: w9999_guards,
                ..Default::default()
            },
        );
        // Linear scan before building index.
        let linear: Vec<_> = [0, 7000, 7001, 9001, 99999]
            .into_iter()
            .map(|cid| (cid, catalog.location_for_continent(cid)))
            .collect();
        assert_eq!(linear[0].1, None);
        assert_eq!(linear[1].1, Some((1, 5, 20))); // (1,5,20) < (9999,1,9001)
        assert_eq!(linear[2].1, Some((9999, 1, 7001))); // exact world 9999 beats guard match
        assert_eq!(linear[3].1, Some((9999, 1, 9001)));
        assert_eq!(linear[4].1, None);

        catalog.rebuild_continent_index();
        for (cid, expected) in linear {
            assert_eq!(catalog.location_for_continent(cid), expected);
        }
    }
}
