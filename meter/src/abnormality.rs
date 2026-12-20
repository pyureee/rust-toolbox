//! Source-compatible HotDot metadata; no runtime XML/CLR objects are retained.
use anyhow::{Context, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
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
    pub entries: HashMap<u32, HotDot>,
}
impl Default for HotDots {
    fn default() -> Self {
        let mut entries = HashMap::new();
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
        Self { entries }
    }
}
impl HotDots {
    pub fn get(&self, id: u32) -> Cow<'_, HotDot> {
        self.entries
            .get(&id)
            .map_or_else(|| Cow::Owned(HotDot::unknown(id)), Cow::Borrowed)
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
        for (id, value) in Self::default().entries {
            self.entries.insert(id, value);
        }
        Ok(())
    }
    pub fn shrink_to_fit(&mut self) {
        self.entries.shrink_to_fit();
    }
    pub fn short_names(&mut self, text: &str) -> Result<()> {
        let mut intern: HashSet<Arc<str>> = HashSet::new();
        self.short_names_with_intern(text, &mut intern)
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
