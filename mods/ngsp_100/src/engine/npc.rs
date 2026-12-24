use super::{integer, skill};
use toolbox_plugin::game_model::Packet;
use std::collections::{HashMap, VecDeque};
use toolbox_plugin::{FieldValue as F, ParsedHookOutcome as P};

const MAX_TRACKED: usize = 2048;
const MAX_SAMPLES: usize = 10;

type ActionKey = (u64, u64);
type SkillKey = (u16, u64, u32);

struct Action {
    began: u64,
    speed: f32,
    stage: u64,
}

#[derive(Default)]
pub(super) struct Timings {
    active: HashMap<ActionKey, Action>,
    samples: HashMap<SkillKey, VecDeque<f64>>,
}

impl Timings {
    pub fn leave_zone(&mut self) {
        self.active.clear();
    }

    pub fn stage(&mut self, packet: &mut Packet, now: u64, ping: Option<(f64, f64)>) -> P {
        let Some((action, skill)) = keys(packet) else {
            return P::Pass;
        };
        let (Some(stage), Some(F::Float(speed))) = (integer(packet, "stage"), packet.get("speed"))
        else {
            return P::Pass;
        };
        let speed = *speed;
        if !speed.is_finite() || speed <= 0.0 {
            return P::Pass;
        }
        if self.active.len() < MAX_TRACKED || self.active.contains_key(&action) {
            let began = self
                .active
                .get(&action)
                .filter(|previous| stage > previous.stage)
                .map_or(now, |previous| previous.began);
            self.active.insert(
                action,
                Action {
                    began,
                    speed,
                    stage,
                },
            );
        }
        let Some((min, average)) = ping else {
            return P::Pass;
        };
        let animation_duration: f64 = match packet.get("animSeq") {
            Some(F::Array(sequence)) => sequence
                .iter()
                .filter_map(F::as_object)
                .filter_map(|step| match step.get("duration") {
                    Some(F::Int32(value)) if *value > 0 => Some(f64::from(*value)),
                    _ => None,
                })
                .sum(),
            _ => 0.0,
        };
        let duration = if animation_duration > 0.0 {
            animation_duration
        } else {
            self.samples
                .get(&skill)
                .and_then(|samples| median(samples.iter().copied().collect()))
                .unwrap_or(0.0)
        };
        if duration <= average || min <= 0.0 {
            return P::Pass;
        }
        let factor = duration / (duration - (min + (average - min) / 3.0));
        let Some(F::Float(projectile)) = packet.get("projectileSpeed") else {
            return P::Pass;
        };
        let speed = (f64::from(speed) * factor) as f32;
        let projectile = (f64::from(*projectile) * factor) as f32;
        if !speed.is_finite() || !projectile.is_finite() {
            return P::Pass;
        }
        packet.insert("speed".into(), F::Float(speed));
        packet.insert("projectileSpeed".into(), F::Float(projectile));
        P::Modified
    }

    pub fn end(&mut self, packet: &Packet, now: u64) {
        let Some((action, skill)) = keys(packet) else {
            return;
        };
        let Some(action) = self.active.remove(&action) else {
            return;
        };
        if integer(packet, "type") != Some(0)
            || now <= action.began
            || (self.samples.len() >= MAX_TRACKED && !self.samples.contains_key(&skill))
        {
            return;
        }
        let samples = self.samples.entry(skill).or_default();
        if samples.len() == MAX_SAMPLES {
            samples.pop_front();
        }
        samples.push_back((now - action.began) as f64 / f64::from(action.speed));
    }
}

fn keys(packet: &Packet) -> Option<(ActionKey, SkillKey)> {
    let skill = skill(packet).filter(|skill| skill.npc)?;
    Some((
        (integer(packet, "gameId")?, integer(packet, "id")?),
        (
            skill.hunting_zone_id,
            integer(packet, "templateId")?,
            skill.id,
        ),
    ))
}

pub(super) fn median(mut samples: Vec<f64>) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    samples.sort_unstable_by(f64::total_cmp);
    let middle = samples.len() / 2;
    Some((samples[middle] + samples[(samples.len() - 1) / 2]) / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use toolbox_plugin::SkillId;

    #[test]
    fn completed_npc_actions_supply_later_visual_timings() {
        let mut packet = Packet::from([
            ("gameId".into(), F::UInt64(1)),
            ("id".into(), F::UInt32(2)),
            ("stage".into(), F::Int32(0)),
            ("templateId".into(), F::Int32(3)),
            ("type".into(), F::Int32(0)),
            ("speed".into(), F::Float(1.0)),
            ("projectileSpeed".into(), F::Float(1.0)),
            (
                "skill".into(),
                F::SkillId(SkillId {
                    npc: true,
                    kind: 1,
                    hunting_zone_id: 4,
                    id: 5,
                    has_unk: false,
                    reserved: 0,
                }),
            ),
        ]);
        let mut timings = Timings::default();
        assert_eq!(timings.stage(&mut packet, 100, Some((50.0, 80.0))), P::Pass);
        timings.end(&packet, 300);
        assert_eq!(
            timings.stage(&mut packet, 500, Some((50.0, 80.0))),
            P::Modified
        );
        assert_eq!(packet["speed"], F::Float(200.0 / 140.0));
        timings.leave_zone();
        assert!(timings.active.is_empty());
        assert_eq!(timings.samples.len(), 1);
    }
}
