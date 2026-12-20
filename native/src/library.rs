//! Shared library primitives. Stateful entity/player/effect modules and data
//! query transport remain separate ports; this does not qualify the whole mod.
use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use toolbox_core::{Dispatch, FieldValue};

// Packet coordinates arrive as float32; JS performs subsequent geometry in
// float64. Keep that precision until explicitly encoding the next packet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}
impl From<toolbox_core::Vec3> for Position {
    fn from(value: toolbox_core::Vec3) -> Self {
        Self {
            x: value.x.into(),
            y: value.y.into(),
            z: value.z.into(),
        }
    }
}
impl From<Position> for toolbox_core::Vec3 {
    fn from(value: Position) -> Self {
        Self {
            x: value.x,
            y: value.y,
            z: value.z,
        }
    }
}

#[derive(Clone, Deserialize)]
struct Version {
    patch: u32,
    version: u32,
}
pub struct Packets {
    versions: HashMap<String, Vec<Version>>,
    default_versions: HashMap<String, u32>,
    patch: u32,
}
impl Packets {
    pub fn new(patch: u32) -> Result<Self> {
        let versions: HashMap<String, Vec<Version>> =
            serde_json::from_str(include_str!("../assets/library-packets.json"))?;
        let mut default_versions = HashMap::with_capacity(versions.len());
        for (name, list) in &versions {
            if let Some(entry) = list
                .iter()
                .filter(|version| patch >= version.patch)
                .next_back()
                .or_else(|| list.last())
            {
                default_versions.insert(name.clone(), entry.version);
            }
        }
        Ok(Self {
            versions,
            default_versions,
            patch,
        })
    }
    #[inline]
    pub fn get(&self, name: &str, patch_override: Option<u32>) -> Result<u32> {
        if patch_override.is_none_or(|p| p == 0 || p == self.patch) {
            if let Some(&version) = self.default_versions.get(name) {
                return Ok(version);
            }
        }
        let versions = self
            .versions
            .get(name)
            .with_context(|| format!("PacketHandler looking for invalid packet name {name}"))?;
        let patch = patch_override
            .filter(|patch| *patch != 0)
            .unwrap_or(self.patch);
        Ok(versions
            .iter()
            .filter(|version| patch >= version.patch)
            .next_back()
            .or_else(|| versions.last())
            .context("Empty packet-version data")?
            .version)
    }
    pub fn len(&self) -> usize {
        self.versions.len()
    }
    pub fn is_empty(&self) -> bool {
        self.versions.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillInfo {
    pub raw: u64,
    pub id: i64,
    pub skill: i64,
    pub sub: i64,
    pub level: i64,
}
impl SkillInfo {
    pub fn new(id: u32, using_mask: bool, boss_skill: bool) -> Self {
        let skill_id = if boss_skill {
            i64::from(id & 0xffff)
        } else {
            i64::from(id) - if using_mask { 0x4000000 } else { 0 }
        };
        Self {
            raw: u64::from(id)
                + if !using_mask && !boss_skill {
                    0x4000000
                } else {
                    0
                },
            id: skill_id,
            skill: skill_id.div_euclid(if boss_skill { 100 } else { 10000 }),
            sub: skill_id % 100,
            level: if boss_skill {
                1
            } else {
                skill_id.div_euclid(100) % 100
            },
        }
    }
    pub fn base_id(skill: u32, level: u32, sub: u32) -> u64 {
        u64::from(skill) * 10000 + u64::from(level) * 100 + u64::from(sub)
    }
    pub fn set_values_to(&mut self, skill: u32, level: u32, sub: u32) -> Result<&mut Self> {
        let id = u32::try_from(Self::base_id(skill, level, sub))?;
        *self = Self::new(id, false, false);
        Ok(self)
    }
}

pub fn dist_2d(a: Position, b: Position) -> f64 {
    ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt()
}
pub fn dist_3d(a: Position, b: Position) -> f64 {
    ((b.x - a.x).powi(2) + (b.y - a.y).powi(2) + (b.z - a.z).powi(2)).sqrt()
}
pub fn from_angle(radians: f64) -> f64 {
    radians / std::f64::consts::PI * 32768.0
}
pub fn to_angle(angle: f64) -> f64 {
    angle / 32768.0 * std::f64::consts::PI
}
pub fn direction_to(from: Position, to: Position) -> f64 {
    from_angle((to.y - from.y).atan2(to.x - from.x))
}
pub fn opposite_direction(angle: f64) -> f64 {
    (angle + 65536.0) % 65536.0 - 32768.0
}
pub fn apply_distance(mut location: Position, radians: f64, distance: f64) -> Position {
    location.x += radians.cos() * distance;
    location.y += radians.sin() * distance;
    location
}
pub fn positions_intersect(a: Position, b: Position, a_radius: f64, b_radius: f64) -> bool {
    let sum = (a.x - b.x).powi(2) + (a.y - b.y).powi(2);
    (a_radius - b_radius).powi(2) <= sum && sum <= (a_radius + b_radius).powi(2)
}
pub fn arrays_intersect<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    a.iter().any(|item| b.contains(item))
}
pub fn parse_event(
    dispatch: &mut Dispatch,
    name: &str,
    version: u32,
    payload: &[u8],
) -> Result<BTreeMap<String, FieldValue>> {
    dispatch.parse_packet(name, Some(version), payload)
}
pub fn packet_payload(
    dispatch: &mut Dispatch,
    name: &str,
    version: u32,
    event: &BTreeMap<String, FieldValue>,
) -> Result<Vec<u8>> {
    dispatch.write_packet_bytes(name, Some(version), event)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packet_versions_keep_original_ties_zero_override_and_old_patch_fallback() {
        let packets = Packets::new(100).unwrap();
        assert!(packets.len() > 40);
        assert_eq!(packets.get("S_ACTION_STAGE", None).unwrap(), 9);
        assert_eq!(packets.get("S_ACTION_STAGE", Some(74)).unwrap(), 7);
        assert_eq!(packets.get("S_ACTION_STAGE", Some(75)).unwrap(), 9);
        assert_eq!(packets.get("S_ACTION_STAGE", Some(1)).unwrap(), 9);
        assert_eq!(packets.get("S_ACTION_STAGE", Some(0)).unwrap(), 9);
        assert!(packets.get("UNKNOWN", None).is_err());
    }
    #[test]
    fn skill_masks_boss_ids_geometry_and_intersection_preserve_original_formulas() {
        let skill = SkillInfo::new(0x4000000 + 151023, true, false);
        assert_eq!(skill.raw, 0x4000000 + 151023);
        assert_eq!(
            (skill.id, skill.skill, skill.level, skill.sub),
            (151023, 15, 10, 23)
        );
        let mut plain = SkillInfo::new(151023, false, false);
        assert_eq!(plain, skill);
        plain.set_values_to(2, 3, 4).unwrap();
        assert_eq!(plain.id, 20304);
        let boss = SkillInfo::new(0x1234abcd, true, true);
        assert_eq!(
            (boss.id, boss.skill, boss.level, boss.sub),
            (43981, 439, 1, 81)
        );
        let a = Position {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        let b = Position {
            x: 3.0,
            y: 4.0,
            z: 12.0,
        };
        assert_eq!(dist_2d(a, b), 5.0);
        assert_eq!(dist_3d(a, b), 13.0);
        assert_eq!(opposite_direction(0.0), -32768.0);
        assert!((to_angle(from_angle(1.5)) - 1.5).abs() < 1e-12);
        assert!(!positions_intersect(a, a, 10.0, 2.0));
        assert!(positions_intersect(
            a,
            Position {
                x: 9.0,
                y: 0.0,
                z: 0.0
            },
            10.0,
            2.0
        ));
        assert_eq!(apply_distance(a, 0.0, 10.0).x, 10.0);
    }
}
