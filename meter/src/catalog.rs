//! Region-specific labels. Stores typed data, without retaining parsed XML DOMs.
use crate::abnormality::SharedStr;
use anyhow::{Context, Result};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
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

#[inline]
fn bit_get(bits: &[u8], idx: usize) -> bool {
    bits.get(idx >> 3).is_some_and(|&b| (b & (1 << (idx & 7))) != 0)
}
#[inline]
fn bit_set(bits: &mut [u8], idx: usize) {
    bits[idx >> 3] |= 1 << (idx & 7);
}

fn encode_npc(npc: &Npc, out: &mut Vec<u8>) {
    use crate::archive::{write_i64, write_str, write_u8};
    write_str(out, &npc.name);
    write_str(out, &npc.area);
    write_u8(out, u8::from(npc.boss));
    write_i64(out, npc.max_hp);
}

fn decode_npc(zone: u32, template: u32, data: &[u8]) -> Option<Npc> {
    let mut r = crate::archive::Reader::new(data);
    let name = SharedStr::new(r.read_str()?);
    let area = SharedStr::new(r.read_str()?);
    let boss = r.read_u8()? != 0;
    let max_hp = r.read_i64()?;
    Some(Npc {
        zone,
        template,
        name,
        area,
        boss,
        max_hp,
    })
}

#[derive(Default)]
pub struct NpcTable {
    unsealed: crate::table::Table<(u32, u32), Npc>,
    archive: crate::archive::BlockArchive<(u32, u32)>,
    boss_bits: Box<[u8]>,
    hot: Mutex<indexmap::IndexMap<(u32, u32), Npc>>,
}

impl NpcTable {
    pub fn insert(&mut self, key: (u32, u32), value: Npc) {
        self.unsealed.insert(key, value);
    }
    pub fn get(&self, key: &(u32, u32)) -> Option<Cow<'_, Npc>> {
        if let Some(npc) = self.unsealed.get(key) {
            return Some(Cow::Borrowed(npc));
        }
        if !self.archive.is_empty() {
            {
                let hot = self.hot.lock().unwrap();
                if let Some(npc) = hot.get(key) {
                    return Some(Cow::Owned(npc.clone()));
                }
            }
            if let Some(npc) = self
                .archive
                .get(key, |bytes| decode_npc(key.0, key.1, bytes))
            {
                let mut hot = self.hot.lock().unwrap();
                if hot.len() >= 64 {
                    hot.shift_remove_index(0);
                }
                hot.insert(*key, npc.clone());
                return Some(Cow::Owned(npc));
            }
        }
        None
    }
    #[inline]
    pub fn is_boss(&self, key: &(u32, u32)) -> bool {
        if let Some(npc) = self.unsealed.get(key) {
            return npc.boss;
        }
        self.archive
            .find(key)
            .is_some_and(|idx| bit_get(&self.boss_bits, idx))
    }
    pub fn get_mut(&mut self, key: &(u32, u32)) -> Option<&mut Npc> {
        self.unsealed.get_mut(key)
    }
    pub fn reserve(&mut self, more: usize) {
        self.unsealed.reserve(more);
    }
    pub fn shrink_to_fit(&mut self) {
        self.unsealed.shrink_to_fit();
    }
    pub fn len(&self) -> usize {
        if self.archive.is_empty() {
            self.unsealed.len()
        } else if self.unsealed.is_empty() {
            self.archive.len()
        } else {
            let extra = self
                .unsealed
                .values()
                .filter(|npc| self.archive.find(&(npc.zone, npc.template)).is_none())
                .count();
            self.archive.len() + extra
        }
    }
    pub fn is_empty(&self) -> bool {
        self.unsealed.is_empty() && self.archive.is_empty()
    }
    pub fn seal(&mut self) {
        if self.unsealed.is_empty() {
            return;
        }
        let mut rows: Vec<((u32, u32), Npc)> = std::mem::take(&mut self.unsealed)
            .into_values()
            .map(|npc| ((npc.zone, npc.template), npc))
            .collect();
        rows.sort_unstable_by_key(|(k, _)| *k);
        let mut boss_bits = vec![0u8; rows.len().div_ceil(8)].into_boxed_slice();
        for (idx, (_, npc)) in rows.iter().enumerate() {
            if npc.boss {
                bit_set(&mut boss_bits, idx);
            }
        }
        self.archive = crate::archive::BlockArchive::from_sorted(&rows, encode_npc);
        self.boss_bits = boss_bits;
        self.hot.lock().unwrap().clear();
    }
    /// Returns every boss NPC, only decompressing blocks that contain at least one boss.
    pub fn bosses(&self) -> Vec<Npc> {
        let mut out = Vec::new();
        if self.archive.is_empty() {
            out.extend(self.unsealed.values().filter(|npc| npc.boss).cloned());
            return out;
        }
        self.archive.for_each_matching(
            |idx| bit_get(&self.boss_bits, idx),
            |bytes| Some(bytes.to_vec()),
            |_, &(zone, template), raw| {
                if let Some(override_npc) = self.unsealed.get(&(zone, template)) {
                    if override_npc.boss {
                        out.push(override_npc.clone());
                    }
                } else if let Some(npc) = decode_npc(zone, template, &raw) {
                    out.push(npc);
                }
            },
        );
        for npc in self.unsealed.values() {
            if npc.boss && self.archive.find(&(npc.zone, npc.template)).is_none() {
                out.push(npc.clone());
            }
        }
        out
    }
    pub fn heap_bytes(&self) -> usize {
        let (idx_cap, row_cap) = self.unsealed.capacities();
        let unsealed_bytes = idx_cap * (std::mem::size_of::<((u32, u32), u32)>() + 1)
            + row_cap * std::mem::size_of::<Npc>()
            + self
                .unsealed
                .values()
                .map(|npc| npc.name.heap_bytes() + npc.area.heap_bytes())
                .sum::<usize>();
        let hot = self.hot.lock().unwrap();
        let hot_bytes = hot.capacity()
            * (std::mem::size_of::<(u32, u32)>() + std::mem::size_of::<Npc>() + 16)
            + hot
                .values()
                .map(|npc| npc.name.heap_bytes() + npc.area.heap_bytes())
                .sum::<usize>();
        unsealed_bytes + self.archive.heap_bytes() + self.boss_bits.len() + hot_bytes
    }
}

fn encode_skill(skill: &Skill, out: &mut Vec<u8>) {
    use crate::archive::{write_str, write_u8};
    write_str(out, &skill.name);
    write_u8(out, u8::from(skill.chained));
    write_str(out, &skill.detail);
    write_str(out, &skill.icon);
}

fn decode_skill(id: u32, data: &[u8]) -> Option<Skill> {
    let mut r = crate::archive::Reader::new(data);
    let name = SharedStr::new(r.read_str()?);
    let chained = r.read_u8()? != 0;
    let detail = SharedStr::new(r.read_str()?);
    let icon = SharedStr::new(r.read_str()?);
    Some(Skill {
        id,
        name,
        chained,
        detail,
        icon,
    })
}

/// Packed archive key `(class, id, race, gender)` so every skill of one class sits in a
/// single contiguous range and no separate `skill_by_class` HashMap is needed.
type PackedSkillKey = (u16, u32, u16, u16);

#[derive(Default)]
pub struct SkillTable {
    unsealed: HashMap<SkillKey, Skill>,
    unsealed_by_class: HashMap<(u16, u32), SkillKey>,
    archive: crate::archive::BlockArchive<PackedSkillKey>,
    /// Marks the winning row for `(class, id)` fallback (first inserted per class+id).
    default_bits: Box<[u8]>,
    hot: Mutex<indexmap::IndexMap<PackedSkillKey, Skill>>,
}

impl SkillTable {
    fn pack(key: SkillKey) -> PackedSkillKey {
        (key.class, key.id, key.race, key.gender)
    }
    pub fn insert(&mut self, key: SkillKey, skill: Skill) {
        self.unsealed.entry(key).or_insert(skill);
        self.unsealed_by_class.entry((key.class, key.id)).or_insert(key);
    }
    pub fn reserve(&mut self, more: usize) {
        self.unsealed.reserve(more);
        self.unsealed_by_class.reserve(more);
    }
    pub fn shrink_to_fit(&mut self) {
        self.unsealed.shrink_to_fit();
        self.unsealed_by_class.shrink_to_fit();
    }
    pub fn len(&self) -> usize {
        if self.archive.is_empty() {
            self.unsealed.len()
        } else {
            self.archive.len() + self.unsealed.len()
        }
    }
    pub fn is_empty(&self) -> bool {
        self.unsealed.is_empty() && self.archive.is_empty()
    }
    pub fn get(&self, key: &SkillKey) -> Option<Cow<'_, Skill>> {
        if let Some(skill) = self.unsealed.get(key) {
            return Some(Cow::Borrowed(skill));
        }
        if !self.archive.is_empty() {
            let packed = Self::pack(*key);
            return self.get_archived(packed);
        }
        None
    }
    fn get_archived(&self, packed: PackedSkillKey) -> Option<Cow<'_, Skill>> {
        {
            let hot = self.hot.lock().unwrap();
            if let Some(skill) = hot.get(&packed) {
                return Some(Cow::Owned(skill.clone()));
            }
        }
        let skill = self
            .archive
            .get(&packed, |bytes| decode_skill(packed.1, bytes))?;
        let mut hot = self.hot.lock().unwrap();
        if hot.len() >= 128 {
            hot.shift_remove_index(0);
        }
        hot.insert(packed, skill.clone());
        Some(Cow::Owned(skill))
    }
    pub fn get_by_class(&self, class: u16, id: u32) -> Option<Cow<'_, Skill>> {
        if let Some(key) = self.unsealed_by_class.get(&(class, id)) {
            return self.unsealed.get(key).map(Cow::Borrowed);
        }
        if !self.archive.is_empty() {
            let keys = self.archive.keys();
            let start = self
                .archive
                .partition_point(|&(c, sid, _, _)| (c, sid) < (class, id));
            let mut first = None;
            let mut idx = start;
            while idx < keys.len() && keys[idx].0 == class && keys[idx].1 == id {
                if bit_get(&self.default_bits, idx) {
                    return self.get_archived(keys[idx]);
                }
                if first.is_none() {
                    first = Some(keys[idx]);
                }
                idx += 1;
            }
            if let Some(packed) = first {
                return self.get_archived(packed);
            }
        }
        None
    }
    pub fn class_skills(&self, class: u16) -> Vec<(u32, Skill)> {
        let mut out = Vec::new();
        if self.archive.is_empty() {
            for (&(of, id), key) in &self.unsealed_by_class {
                if of == class {
                    if let Some(skill) = self.unsealed.get(key) {
                        out.push((id, skill.clone()));
                    }
                }
            }
            return out;
        }
        let start = self.archive.partition_point(|&(c, _, _, _)| c < class);
        let end = self.archive.partition_point(|&(c, _, _, _)| c <= class);
        self.archive.for_range(
            start,
            end,
            |bytes| Some(bytes.to_vec()),
            |idx, &(_, id, _, _), raw| {
                if bit_get(&self.default_bits, idx) {
                    if let Some(skill) = decode_skill(id, &raw) {
                        out.push((id, skill));
                    }
                }
            },
        );
        out
    }
    pub fn seal(&mut self) {
        if self.unsealed.is_empty() {
            return;
        }
        let by_class = std::mem::take(&mut self.unsealed_by_class);
        let mut rows: Vec<(PackedSkillKey, Skill)> = std::mem::take(&mut self.unsealed)
            .into_iter()
            .map(|(k, v)| (Self::pack(k), v))
            .collect();
        rows.sort_unstable_by_key(|(k, _)| *k);
        let mut default_bits = vec![0u8; rows.len().div_ceil(8)].into_boxed_slice();
        for (idx, &(packed, _)) in rows.iter().enumerate() {
            if by_class.get(&(packed.0, packed.1)).map(|k| Self::pack(*k)) == Some(packed) {
                bit_set(&mut default_bits, idx);
            }
        }
        self.archive = crate::archive::BlockArchive::from_sorted(&rows, encode_skill);
        self.default_bits = default_bits;
        self.hot.lock().unwrap().clear();
    }
    pub fn heap_bytes(&self) -> usize {
        let unsealed_bytes = self.unsealed.capacity()
            * (std::mem::size_of::<(SkillKey, Skill)>() + 1)
            + self.unsealed_by_class.capacity()
                * (std::mem::size_of::<((u16, u32), SkillKey)>() + 1)
            + self
                .unsealed
                .values()
                .map(|s| s.name.heap_bytes() + s.detail.heap_bytes() + s.icon.heap_bytes())
                .sum::<usize>();
        let hot = self.hot.lock().unwrap();
        let hot_bytes = hot.capacity()
            * (std::mem::size_of::<PackedSkillKey>() + std::mem::size_of::<Skill>() + 16)
            + hot
                .values()
                .map(|s| s.name.heap_bytes() + s.detail.heap_bytes() + s.icon.heap_bytes())
                .sum::<usize>();
        unsealed_bytes + self.archive.heap_bytes() + self.default_bits.len() + hot_bytes
    }
}

#[derive(Default)]
pub struct Catalog {
    pub npcs: NpcTable,
    pub zones: HashMap<u32, String>,
    pub skills: SkillTable,
    skill_atoms: Vec<String>,
    skill_atom_ids: HashMap<String, u16>,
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
    pub fn npc_area(&self, zone: u32, template: u32) -> Cow<'_, str> {
        if let Some(npc) = self.npcs.get(&(zone, template)) {
            if !npc.area.is_empty() {
                return Cow::Owned(npc.area.to_string());
            }
        }
        Cow::Borrowed(self.zones.get(&zone).map(String::as_str).unwrap_or(""))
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
        self.skills.insert(key, skill);
    }
    pub fn skill_index_capacities(&self) -> (usize, usize, usize, usize) {
        (
            self.skill_atoms.capacity(),
            self.skill_atoms.iter().map(String::capacity).sum(),
            self.skill_atom_ids.capacity(),
            0,
        )
    }
    pub fn shrink_to_fit(&mut self) {
        self.npcs.shrink_to_fit();
        self.zones.shrink_to_fit();
        self.skills.shrink_to_fit();
        self.skill_atoms.shrink_to_fit();
        self.skill_atom_ids.shrink_to_fit();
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
    pub fn class_skills(&self, class: &str) -> Vec<(u32, Skill)> {
        let Some(class) = self.skill_atom_ids.get(class).copied() else {
            return Vec::new();
        };
        self.skills.class_skills(class)
    }
    pub fn skill_for_template(&self, template: u32, skill: u32) -> Option<Cow<'_, Skill>> {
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
                    let mut existing = self
                        .npcs
                        .get(&key)
                        .map(Cow::into_owned)
                        .unwrap_or_else(|| Npc {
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
        // Load and seal each large table one at a time so raw XML/TSV buffers and
        // temporary intern tables are never resident simultaneously.
        let mut value = Self::load_monsters(root, region)?;
        value.hotdots = Self::load_hotdots(root, region)?;
        let skills = Self::load_skills(root, region)?;
        value.skills = skills.skills;
        value.skill_atoms = skills.skill_atoms;
        value.skill_atom_ids = skills.skill_atom_ids;
        value.shrink_to_fit();
        Ok(value)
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
        value.npcs.seal();
        value.text_intern = HashSet::new();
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
        drop(intern);
        value.seal();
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
            if let Some(skill) = value
                .skill("Common", "Common", "Gunner", base)
                .map(Cow::into_owned)
            {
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
        value.text_intern = HashSet::new();
        value.skills.seal();
        Ok(value)
    }
    pub fn skill(&self, race: &str, gender: &str, class: &str, id: u32) -> Option<Cow<'_, Skill>> {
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
                self.skills.get_by_class(class, id)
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
        let name = |zone, id| catalog.npcs.get(&(zone, id)).unwrap().name.as_str().to_owned();
        assert_eq!(name(710, 1000), "Gorgoth");
        assert_eq!(name(710, 2000), "Molek");
        assert_eq!(name(710, 4000), "Veldeg");
        assert_eq!(name(3105, 1000), "Rogash");
        assert_eq!(catalog.npcs.get(&(710, 1000)).unwrap().max_hp, 5);
        assert_eq!(catalog.npcs.get(&(3105, 1000)).unwrap().max_hp, 6_573_500_000);
        assert!(catalog.npcs.get(&(3105, 1000)).unwrap().boss);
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
            assert_eq!(catalog.npcs.get(&(zone, id)).unwrap().name.as_str(), boss);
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
