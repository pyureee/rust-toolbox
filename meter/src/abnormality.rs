//! Source-compatible HotDot metadata; no runtime XML/CLR objects are retained.
use anyhow::{Context, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    borrow::Cow,
    collections::HashSet,
    fmt,
    ops::Deref,
    sync::{Arc, OnceLock},
};

fn empty_arc_str() -> Arc<str> {
    static EMPTY: OnceLock<Arc<str>> = OnceLock::new();
    EMPTY.get_or_init(|| Arc::from("")).clone()
}

/// 16-byte shared immutable string (`Arc<str>`) for heavily duplicated metadata
/// (skill names/details/icons, abnormality names/short_names/icons/methods).
#[derive(Clone, Eq, PartialOrd, Ord, Hash)]
pub struct SharedStr(Arc<str>);

impl Default for SharedStr {
    fn default() -> Self {
        Self(empty_arc_str())
    }
}

impl SharedStr {
    pub fn new(text: &str) -> Self {
        if text.is_empty() {
            Self::default()
        } else {
            Self(Arc::from(text))
        }
    }
    pub fn intern(text: &str, pool: &mut HashSet<Arc<str>>) -> Self {
        if text.is_empty() {
            return Self::default();
        }
        if let Some(existing) = pool.get(text) {
            return Self(existing.clone());
        }
        let value: Arc<str> = Arc::from(text);
        pool.insert(value.clone());
        Self(value)
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn ptr_id(&self) -> usize {
        Arc::as_ptr(&self.0) as *const () as usize
    }
    pub fn heap_bytes(&self) -> usize {
        if self.0.is_empty() {
            0
        } else {
            (16 + self.0.len() + 7) & !7
        }
    }
}

impl Deref for SharedStr {
    type Target = str;
    #[inline]
    fn deref(&self) -> &str {
        &self.0
    }
}
impl AsRef<str> for SharedStr {
    #[inline]
    fn as_ref(&self) -> &str {
        &self.0
    }
}
impl fmt::Debug for SharedStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}
impl fmt::Display for SharedStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&*self.0, f)
    }
}
impl PartialEq for SharedStr {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || *self.0 == *other.0
    }
}
impl PartialEq<str> for SharedStr {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        &*self.0 == other
    }
}
impl PartialEq<&str> for SharedStr {
    #[inline]
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}
impl PartialEq<String> for SharedStr {
    #[inline]
    fn eq(&self, other: &String) -> bool {
        &*self.0 == other.as_str()
    }
}
impl From<&str> for SharedStr {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}
impl From<String> for SharedStr {
    fn from(value: String) -> Self {
        if value.is_empty() {
            Self::default()
        } else {
            Self(Arc::from(value))
        }
    }
}
impl Serialize for SharedStr {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}
impl<'de> Deserialize<'de> for SharedStr {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(Self::from(s))
    }
}

/// 16-byte exact-capacity owned string (`Box<str>`) with zero refcount header
/// and zero heap allocation when empty.
#[derive(Clone, Eq, PartialOrd, Ord, Hash)]
pub struct CompactStr(Box<str>);

impl Default for CompactStr {
    fn default() -> Self {
        Self(Box::from(""))
    }
}
impl CompactStr {
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn heap_bytes(&self) -> usize {
        if self.0.is_empty() {
            0
        } else {
            (self.0.len() + 7) & !7
        }
    }
}
impl Deref for CompactStr {
    type Target = str;
    #[inline]
    fn deref(&self) -> &str {
        &self.0
    }
}
impl AsRef<str> for CompactStr {
    #[inline]
    fn as_ref(&self) -> &str {
        &self.0
    }
}
impl fmt::Debug for CompactStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}
impl fmt::Display for CompactStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&*self.0, f)
    }
}
impl PartialEq for CompactStr {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        *self.0 == *other.0
    }
}
impl PartialEq<str> for CompactStr {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        &*self.0 == other
    }
}
impl PartialEq<&str> for CompactStr {
    #[inline]
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}
impl PartialEq<String> for CompactStr {
    #[inline]
    fn eq(&self, other: &String) -> bool {
        &*self.0 == other.as_str()
    }
}
impl From<&str> for CompactStr {
    fn from(value: &str) -> Self {
        Self(value.into())
    }
}
impl From<String> for CompactStr {
    fn from(value: String) -> Self {
        Self(value.into_boxed_str())
    }
}
impl Serialize for CompactStr {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}
impl<'de> Deserialize<'de> for CompactStr {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(Self::from(s))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Effect {
    pub kind: i32,
    pub method: SharedStr,
    pub amount: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct HotDot {
    pub id: u32,
    pub name: SharedStr,
    pub short_name: SharedStr,
    pub item_name: SharedStr,
    pub tooltip: SharedStr,
    pub icon: SharedStr,
    pub effect_icon: SharedStr,
    pub time: u32,
    pub tick: i32,
    pub hp: f64,
    pub mp: f64,
    pub ab_type: u8,
    pub is_buff: bool,
    pub show: bool,
    pub buff: bool,
    pub debuff: bool,
    pub hpmp: bool,
    pub effects: Box<[Effect]>,
}
impl HotDot {
    fn synthetic(
        id: u32,
        kind: i32,
        name: &str,
        tooltip: &str,
        icon: &str,
        ab_type: u8,
        time: u32,
    ) -> Self {
        let shared_name = SharedStr::new(name);
        let shared_icon = SharedStr::new(icon);
        Self {
            id,
            name: shared_name.clone(),
            short_name: shared_name,
            item_name: SharedStr::default(),
            tooltip: SharedStr::new(tooltip),
            icon: shared_icon.clone(),
            effect_icon: shared_icon,
            time,
            tick: 0,
            hp: 0.,
            mp: 0.,
            ab_type,
            is_buff: true,
            show: true,
            buff: kind != 51,
            debuff: kind == 4,
            hpmp: matches!(kind, 51 | 52),
            effects: vec![Effect {
                kind,
                method: SharedStr::new("swch"),
                amount: 0.,
            }]
            .into_boxed_slice(),
        }
    }
    fn unknown(id: u32) -> Self {
        let mut value = Self::synthetic(id, 51, "Unknown DOT", "Unknown DOT", "", 2, 0);
        value.is_buff = false;
        value.hp = -1.;
        value.effects[0].method = SharedStr::new("abs");
        value
    }
}
pub struct HotDots {
    /// Unsealed rows or post-seal overrides (empty after `seal()`).
    pub entries: crate::table::Table<u32, HotDot>,
    archive: crate::archive::BlockArchive<u32>,
    /// 1 byte per archived ID: bit0=is_buff, bit1=show, bit2=buff, bit3=debuff, bit4=hpmp.
    flags: Box<[u8]>,
    hot: std::sync::Mutex<indexmap::IndexMap<u32, HotDot>>,
}
impl Default for HotDots {
    fn default() -> Self {
        let mut entries = crate::table::Table::default();
        entries.insert(
            8888888,
            HotDot::synthetic(8888888, 4, "Enrage", "", "enraged", 1, 36000),
        );
        entries.insert(
            8888889,
            HotDot::synthetic(
                8888889,
                19,
                "Slaying",
                "'Slaying' crystal is working (if equipped) when player in this state.",
                "slaying",
                4,
                0,
            ),
        );
        Self {
            entries,
            archive: crate::archive::BlockArchive::default(),
            flags: Box::new([]),
            hot: std::sync::Mutex::new(indexmap::IndexMap::new()),
        }
    }
}
const FLAG_IS_BUFF: u8 = 1 << 0;
const FLAG_SHOW: u8 = 1 << 1;
const FLAG_BUFF: u8 = 1 << 2;
const FLAG_DEBUFF: u8 = 1 << 3;
const FLAG_HPMP: u8 = 1 << 4;

fn hotdot_flags(dot: &HotDot) -> u8 {
    u8::from(dot.is_buff) * FLAG_IS_BUFF
        | u8::from(dot.show) * FLAG_SHOW
        | u8::from(dot.buff) * FLAG_BUFF
        | u8::from(dot.debuff) * FLAG_DEBUFF
        | u8::from(dot.hpmp) * FLAG_HPMP
}

fn encode_hotdot(dot: &HotDot, out: &mut Vec<u8>) {
    use crate::archive::{write_f64, write_i32, write_str, write_u32, write_u8};
    write_str(out, &dot.name);
    let same_short = dot.short_name == dot.name;
    let same_effect_icon = dot.effect_icon == dot.icon;
    write_u8(
        out,
        u8::from(same_short) | (u8::from(same_effect_icon) << 1),
    );
    if !same_short {
        write_str(out, &dot.short_name);
    }
    write_str(out, &dot.item_name);
    write_str(out, &dot.tooltip);
    write_str(out, &dot.icon);
    if !same_effect_icon {
        write_str(out, &dot.effect_icon);
    }
    write_u32(out, dot.time);
    write_i32(out, dot.tick);
    write_f64(out, dot.hp);
    write_f64(out, dot.mp);
    write_u8(out, dot.ab_type);
    write_u8(out, hotdot_flags(dot));
    write_u32(out, dot.effects.len() as u32);
    for effect in dot.effects.iter() {
        write_i32(out, effect.kind);
        write_str(out, &effect.method);
        write_f64(out, effect.amount);
    }
}

fn decode_hotdot(id: u32, data: &[u8]) -> Option<HotDot> {
    let mut r = crate::archive::Reader::new(data);
    let name = SharedStr::new(r.read_str()?);
    let dup = r.read_u8()?;
    let short_name = if (dup & 1) != 0 {
        name.clone()
    } else {
        SharedStr::new(r.read_str()?)
    };
    let item_name = SharedStr::new(r.read_str()?);
    let tooltip = SharedStr::new(r.read_str()?);
    let icon = SharedStr::new(r.read_str()?);
    let effect_icon = if (dup & 2) != 0 {
        icon.clone()
    } else {
        SharedStr::new(r.read_str()?)
    };
    let time = r.read_u32()?;
    let tick = r.read_i32()?;
    let hp = r.read_f64()?;
    let mp = r.read_f64()?;
    let ab_type = r.read_u8()?;
    let flags = r.read_u8()?;
    let effect_count = r.read_u32()? as usize;
    let mut effects = Vec::with_capacity(effect_count);
    for _ in 0..effect_count {
        let kind = r.read_i32()?;
        let method = SharedStr::new(r.read_str()?);
        let amount = r.read_f64()?;
        effects.push(Effect {
            kind,
            method,
            amount,
        });
    }
    Some(HotDot {
        id,
        name,
        short_name,
        item_name,
        tooltip,
        icon,
        effect_icon,
        time,
        tick,
        hp,
        mp,
        ab_type,
        is_buff: (flags & FLAG_IS_BUFF) != 0,
        show: (flags & FLAG_SHOW) != 0,
        buff: (flags & FLAG_BUFF) != 0,
        debuff: (flags & FLAG_DEBUFF) != 0,
        hpmp: (flags & FLAG_HPMP) != 0,
        effects: effects.into_boxed_slice(),
    })
}

impl HotDots {
    pub fn len(&self) -> usize {
        if self.archive.is_empty() {
            self.entries.len()
        } else if self.entries.is_empty() {
            self.archive.len()
        } else {
            let extra = self
                .entries
                .values()
                .filter(|dot| self.archive.find(&dot.id).is_none())
                .count();
            self.archive.len() + extra
        }
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.archive.is_empty()
    }
    /// Compresses all loaded rows into a deflate-blocked archive and releases the
    /// uncompressed table. Hot lookups still hit an in-memory bounded cache.
    pub fn seal(&mut self) {
        if self.entries.is_empty() {
            return;
        }
        let mut rows: Vec<(u32, HotDot)> = if self.archive.is_empty() {
            std::mem::take(&mut self.entries)
                .into_values()
                .map(|dot| (dot.id, dot))
                .collect()
        } else {
            let mut merged = Vec::with_capacity(self.len());
            self.for_each(|dot| merged.push((dot.id, dot)));
            self.entries = crate::table::Table::default();
            merged
        };
        rows.sort_unstable_by_key(|(id, _)| *id);
        let flags: Box<[u8]> = rows.iter().map(|(_, dot)| hotdot_flags(dot)).collect();
        self.archive = crate::archive::BlockArchive::from_sorted(&rows, encode_hotdot);
        self.flags = flags;
        self.hot.lock().unwrap().clear();
    }
    #[inline]
    pub fn is_show(&self, id: u32) -> bool {
        if let Some(dot) = self.entries.get(&id) {
            return dot.show;
        }
        match self.archive.find(&id) {
            Some(idx) => (self.flags[idx] & FLAG_SHOW) != 0,
            None => true, // HotDot::unknown().show == true
        }
    }
    #[inline]
    pub fn is_buff_flag(&self, id: u32) -> bool {
        if let Some(dot) = self.entries.get(&id) {
            return dot.buff;
        }
        match self.archive.find(&id) {
            Some(idx) => (self.flags[idx] & FLAG_BUFF) != 0,
            None => false, // HotDot::unknown().buff == false
        }
    }
    #[inline]
    pub fn is_debuff_flag(&self, id: u32) -> bool {
        if let Some(dot) = self.entries.get(&id) {
            return dot.debuff;
        }
        match self.archive.find(&id) {
            Some(idx) => (self.flags[idx] & FLAG_DEBUFF) != 0,
            None => false, // HotDot::unknown().debuff == false
        }
    }
    pub fn get(&self, id: u32) -> Cow<'_, HotDot> {
        if let Some(dot) = self.entries.get(&id) {
            return Cow::Borrowed(dot);
        }
        if !self.archive.is_empty() {
            {
                let hot = self.hot.lock().unwrap();
                if let Some(dot) = hot.get(&id) {
                    return Cow::Owned(dot.clone());
                }
            }
            if let Some(dot) = self.archive.get(&id, |bytes| decode_hotdot(id, bytes)) {
                let mut hot = self.hot.lock().unwrap();
                if hot.len() >= 128 {
                    hot.shift_remove_index(0);
                }
                hot.insert(id, dot.clone());
                return Cow::Owned(dot);
            }
        }
        Cow::Owned(HotDot::unknown(id))
    }
    /// Streams every known `HotDot` (for UI alert pickers and exports).
    pub fn for_each(&self, mut visit: impl FnMut(HotDot)) {
        if self.archive.is_empty() {
            for dot in self.entries.values() {
                visit(dot.clone());
            }
            return;
        }
        self.archive.for_range(
            0,
            self.archive.len(),
            |bytes| Some(bytes.to_vec()),
            |_, &id, raw| {
                if let Some(override_dot) = self.entries.get(&id) {
                    visit(override_dot.clone());
                } else if let Some(dot) = decode_hotdot(id, &raw) {
                    visit(dot);
                }
            },
        );
        for dot in self.entries.values() {
            if self.archive.find(&dot.id).is_none() {
                visit(dot.clone());
            }
        }
    }
    pub fn archive_heap_bytes(&self) -> usize {
        let hot = self.hot.lock().unwrap();
        let hot_bytes = hot.capacity() * (std::mem::size_of::<u32>() + std::mem::size_of::<HotDot>() + 16)
            + hot
                .values()
                .map(|dot| {
                    dot.name.heap_bytes()
                        + dot.short_name.heap_bytes()
                        + dot.item_name.heap_bytes()
                        + dot.tooltip.heap_bytes()
                        + dot.icon.heap_bytes()
                        + dot.effect_icon.heap_bytes()
                        + dot.effects.len() * std::mem::size_of::<Effect>()
                })
                .sum::<usize>();
        self.archive.heap_bytes() + self.flags.len() + hot_bytes
    }
    pub fn load_tsv(&mut self, text: &str) -> Result<()> {
        let mut intern: HashSet<Arc<str>> = HashSet::new();
        self.load_tsv_with_intern(text, &mut intern)
    }
    pub fn load_tsv_with_intern(
        &mut self,
        text: &str,
        intern: &mut HashSet<Arc<str>>,
    ) -> Result<()> {
        let est_lines = text.bytes().filter(|&b| b == b'\n').count();
        self.entries.reserve(est_lines);
        for (line, raw_row) in text.lines().enumerate().filter(|(_, row)| !row.is_empty()) {
            let mut cols = [""; 15];
            let mut count = 0usize;
            for part in raw_row.split('\t') {
                if count < 15 {
                    cols[count] = part;
                }
                count += 1;
                if count == 15 {
                    break;
                }
            }
            anyhow::ensure!(
                count >= 15,
                "Invalid abnormality metadata row {}",
                line + 1
            );
            let id: u32 = cols[0]
                .parse()
                .with_context(|| format!("Invalid abnormality ID at row {}", line + 1))?;
            let kind = crate::effect_types::effect_type(cols[1]);
            let amount: f64 = cols[7].parse()?;
            let effect = Effect {
                kind,
                method: SharedStr::intern(cols[4], intern),
                amount,
            };
            if let Some(value) = self.entries.get_mut(&id) {
                if value.effects.iter().any(|effect| effect.kind == kind) {
                    continue;
                }
                if kind == 51 {
                    value.hp = amount;
                }
                if kind == 52 {
                    value.mp = amount;
                }
                if matches!(kind, 51 | 52) {
                    value.tick = cols[6].parse()?;
                }
                value.debuff = value.debuff
                    || (matches!(kind, 4 | 7) && amount < 1.)
                    || kind == 231
                    || (kind == 104 && amount > 1.);
                value.hpmp |= matches!(kind, 51 | 52);
                value.buff |= kind != 51;
                let mut effects = std::mem::take(&mut value.effects).into_vec();
                effects.push(effect);
                value.effects = effects.into_boxed_slice();
            } else {
                let boolean = |text: &str| -> Result<bool> {
                    if text.eq_ignore_ascii_case("true") {
                        Ok(true)
                    } else if text.eq_ignore_ascii_case("false") {
                        Ok(false)
                    } else {
                        anyhow::bail!("Invalid abnormality boolean")
                    }
                };
                let ab_type = match cols[2] {
                    "Debuff" => 1,
                    "DOT" => 2,
                    "Stun" => 3,
                    "Buff" => 4,
                    other => other.parse()?,
                };
                let name = SharedStr::intern(cols[8], intern);
                let icon = SharedStr::intern(cols[12], intern);
                let effect_icon = if cols[13] == cols[12] {
                    icon.clone()
                } else {
                    SharedStr::intern(cols[13], intern)
                };
                let cleaned_tooltip = clean_tooltip(cols[11]);
                let tooltip = SharedStr::intern(cleaned_tooltip.as_ref(), intern);
                self.entries.insert(
                    id,
                    HotDot {
                        id,
                        short_name: name.clone(),
                        name,
                        item_name: SharedStr::intern(cols[10], intern),
                        tooltip,
                        icon,
                        effect_icon,
                        time: cols[5].parse()?,
                        tick: cols[6].parse()?,
                        hp: if kind == 51 { amount } else { 0. },
                        mp: if kind == 52 { amount } else { 0. },
                        ab_type,
                        is_buff: boolean(cols[3])?,
                        show: boolean(cols[14])? || id == 10152050,
                        buff: kind != 51,
                        debuff: kind == 4
                            || (kind == 7 && amount <= 1.)
                            || kind == 231
                            || (kind == 104 && amount > 1.),
                        hpmp: matches!(kind, 51 | 52),
                        effects: vec![effect].into_boxed_slice(),
                    },
                );
            }
        }
        // The installed constructor always replaces these two records after TSV loading.
        for value in Self::default().entries.into_values() {
            self.entries.insert(value.id, value);
        }
        Ok(())
    }
    pub fn shrink_to_fit(&mut self) {
        self.entries.shrink_to_fit();
    }
    pub fn short_names_with_intern(
        &mut self,
        text: &str,
        intern: &mut HashSet<Arc<str>>,
    ) -> Result<()> {
        for row in text.lines().filter(|row| !row.is_empty()) {
            let (id, name) = row
                .split_once('\t')
                .context("Invalid abnormality short-name row")?;
            if let Some(value) = self.entries.get_mut(&id.parse::<u32>()?) {
                let short = name.split('\t').next().unwrap_or("");
                if short == value.name.as_str() {
                    value.short_name = value.name.clone();
                } else {
                    value.short_name = SharedStr::intern(short, intern);
                }
            }
        }
        Ok(())
    }
}
fn clean_tooltip(text: &str) -> Cow<'_, str> {
    if !text.contains('$') && !text.contains('<') && !text.contains("H_W_") {
        return Cow::Borrowed(text);
    }
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let next_special = rest
            .find(['$', '<', 'H'])
            .unwrap_or(rest.len());
        if next_special > 0 {
            result.push_str(&rest[..next_special]);
            rest = &rest[next_special..];
            if rest.is_empty() {
                break;
            }
        }
        if rest.starts_with("$H_W_GOOD") {
            rest = &rest["$H_W_GOOD".len()..];
        } else if rest.starts_with("H_W_GOOD") {
            rest = &rest["H_W_GOOD".len()..];
        } else if rest.starts_with("$COLOR_END") {
            rest = &rest["$COLOR_END".len()..];
        } else if rest.starts_with("$H_W_BAD") {
            rest = &rest["$H_W_BAD".len()..];
        } else if rest.starts_with("$H_W_Bad") {
            rest = &rest["$H_W_Bad".len()..];
        } else if rest.starts_with("H_W_BAD") {
            rest = &rest["H_W_BAD".len()..];
        } else if rest.starts_with("$BR") {
            result.push(' ');
            rest = &rest["$BR".len()..];
        } else if rest.starts_with("<br>") {
            result.push(' ');
            rest = &rest["<br>".len()..];
        } else if rest.starts_with("<font") || rest.starts_with("</font") {
            if let Some(end) = rest.find('>') {
                rest = &rest[end + 1..];
            } else {
                result.push('<');
                rest = &rest[1..];
            }
        } else {
            let ch = rest.chars().next().unwrap();
            result.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    Cow::Owned(result)
}
