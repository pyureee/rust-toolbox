use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Motion {
    pub speed: f64,
    pub animation_speed: f64,
    pub effect_scale: f64,
    pub stamina: f64,
    /// How fast its parts go by.
    pub real: f64,
    /// Times the skill's own distance.
    pub distance: f64,
    /// Another animation, from a passive.
    pub animation: Value,
    pub scale_bonus: f64,
}

fn number(value: &Value, fallback: f64) -> f64 {
    value
        .as_f64()
        .filter(|value| value.is_finite())
        .unwrap_or(fallback)
}

pub(super) fn ids(value: &Value) -> impl Iterator<Item = u32> + '_ {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| u32::try_from(id.as_u64()?).ok())
}

pub(super) fn intersects(left: &Value, right: &Value) -> bool {
    ids(left).any(|item| ids(right).any(|other| item == other))
}

pub(super) fn matches_effect(rule: &Value, active: &[u32]) -> bool {
    match rule.as_u64() {
        Some(id) => active.contains(&(id as u32)),
        None => ids(rule).any(|id| active.contains(&id)),
    }
}

pub(super) struct Effects<'a> {
    pub rules: &'a Value,
    pub abnormalities: &'a [u32],
    pub passives: &'a HashSet<u32>,
    pub talents: &'a std::collections::BTreeMap<u32, u32>,
    pub polishing: &'a HashSet<u32>,
}

impl Effects<'_> {
    pub fn crowd_controlled(&self, skill: &Value) -> bool {
        self.abnormalities.iter().any(|id| {
            let categories = &self.rules["abnormals"]["cc"][id.to_string()]["category"];
            ids(categories).next() == Some(0) || intersects(categories, &skill["category"])
        })
    }

    pub fn motion(
        &self,
        packet: &str,
        job: u32,
        base: u32,
        aspd: f64,
        skill: &Value,
    ) -> Option<Motion> {
        let categories = &skill["category"];
        let mut buff_speed: f64 = 1.0;
        let mut slow_rate: f64 = 1.0;
        let mut passive_speed: f64 = 1.0;
        let mut flat_speed: f64 = 0.0;
        let mut stamina: f64 = number(&skill["stamina"], 0.0);
        let mut effect_scale: f64 = 0.0;
        let mut movement_speed: f64 = 0.0;
        let mut movement_bonus: f64 = 0.0;
        let mut distance = 1.0;
        let mut animation = Value::Null;
        let charging = skill["type"] == "charging";

        for id in self.abnormalities {
            let rule = &self.rules["abnormals"]["buffs"][id.to_string()];
            let effect = &rule["category"];
            let kind = rule["type"].as_u64().unwrap_or(0);
            if !(kind == 203
                || intersects(effect, categories)
                || (matches!(kind, 29 | 236) && ids(effect).next() == Some(0)))
            {
                continue;
            }
            let value = number(&rule["value"], 0.0);
            match kind {
                235 => slow_rate = slow_rate.max(value),
                29 | 236 => flat_speed += value,
                239 if skill["stamina"].is_number() => stamina += value,
                203 if rule["value2"][job.to_string()][base.to_string()] == true => {
                    buff_speed += value;
                }
                _ => {}
            }
        }
        let mut passives = self.passives.iter().copied().collect::<Vec<_>>();
        passives.sort_unstable();
        for id in passives {
            let rule = &self.rules["passives"][id.to_string()];
            if !intersects(&rule["category"], categories) {
                continue;
            }
            let value = number(&rule["value"], 0.0);
            match rule["type"].as_u64() {
                Some(218) => passive_speed += value,
                Some(220) => flat_speed += value,
                Some(82) => stamina += value,
                Some(77) if rule["method"] == 3 => movement_bonus += (value - 1.0).max(0.0),
                Some(77) => effect_scale += value,
                Some(71) => {
                    distance *= value;
                    animation = rule["value2"].clone();
                }
                Some(217)
                    if matches!(
                        packet,
                        "C_START_INSTANCE_SKILL" | "C_START_COMBO_INSTANT_SKILL"
                    ) =>
                {
                    movement_speed += value;
                }
                _ => {}
            }
        }
        for id in ids(&skill["talents"]) {
            if let Some(level) = self.talents.get(&id) {
                let rule = &self.rules["talents"][id.to_string()][level.to_string()];
                self.apply_speed_rule(rule, &mut passive_speed, &mut flat_speed);
            }
        }
        if let Some(id) = skill["polishing"].as_u64() {
            if self.polishing.contains(&(id as u32)) {
                let rule = &self.rules["polishing"][id.to_string()];
                self.apply_speed_rule(rule, &mut passive_speed, &mut flat_speed);
            }
        }
        let movable = skill["movable"] == true;
        let fixed = skill["fixedSpeed"].as_f64().filter(|speed| *speed > 0.0);
        let base_speed = if movable { aspd } else { fixed.unwrap_or(aspd) };
        let server_speed = (base_speed * passive_speed * slow_rate * buff_speed
            + if charging { flat_speed } else { 0.0 })
            * number(&skill["chargeRate"], 1.0);
        let (speed, animation_speed) = if fixed.is_some() || movable {
            (1.0, 1.0)
        } else {
            (if charging { aspd } else { server_speed }, server_speed)
        };
        let effect_scale = (movement_speed.max(1.0) + effect_scale) * (1.0 + movement_bonus);
        (speed.is_finite()
            && speed > 0.0
            && animation_speed.is_finite()
            && animation_speed > 0.0
            && effect_scale.is_finite()
            && effect_scale > 0.0)
            .then_some(Motion {
                speed,
                animation_speed,
                effect_scale,
                stamina,
                real: server_speed,
                distance,
                animation,
                scale_bonus: 1.0 + movement_bonus,
            })
    }

    fn apply_speed_rule(&self, rule: &Value, passive: &mut f64, flat: &mut f64) {
        if rule["withAbnormal"].is_null()
            || matches_effect(&rule["withAbnormal"], self.abnormalities)
        {
            let value = number(&rule["value"], 0.0);
            match rule["type"].as_u64() {
                Some(218) => *passive += value,
                Some(220) => *flat += value,
                _ => {}
            }
        }
    }
}

pub(super) fn projectile_speed(distance: f32, speed: f32, latency: f64) -> Option<f32> {
    if !distance.is_finite()
        || distance <= 1.0
        || !speed.is_finite()
        || speed <= 0.0
        || !latency.is_finite()
        || latency <= 0.0
    {
        return None;
    }
    let duration = f64::from(distance) / f64::from(speed) - latency.min(220.0) / 1000.0;
    let adjusted = (f64::from(distance) / duration) as f32;
    (duration > 0.0 && adjusted.is_finite() && adjusted > speed).then_some(adjusted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn charging_preserves_player_stage_speed_with_buff_and_talent_animation_speed() {
        let effects = Effects {
            rules: &json!({
                "abnormals":{"buffs":{"12":{"type":235,"category":[7],"value":1.25}}},
                "passives":{"15":{"type":220,"category":[7],"value":0.25}},
                "talents":{"5":{"2":{"type":218,"withAbnormal":12,"value":0.2}}}
            }),
            abnormalities: &[12],
            passives: &HashSet::from([15]),
            talents: &std::collections::BTreeMap::from([(5, 2)]),
            polishing: &HashSet::new(),
        };
        let motion = effects
            .motion(
                "C_PRESS_SKILL",
                3,
                4,
                1.2,
                &json!({
                    "type":"charging", "category":[7], "talents":[5], "chargeRate":2
                }),
            )
            .unwrap();
        assert_eq!(motion.speed, 1.2);
        assert!((motion.animation_speed - 4.1).abs() < 1e-10);
    }

    #[test]
    fn projectile_compensation_is_capped_and_preserves_short_flights() {
        assert_eq!(projectile_speed(200.0, 400.0, 100.0), Some(500.0));
        assert_eq!(projectile_speed(25.0, 1000.0, 70.0), None);
        assert_eq!(
            projectile_speed(200.0, 400.0, 999.0),
            projectile_speed(200.0, 400.0, 220.0)
        );
        assert_eq!(projectile_speed(20.0, 0.0, 10.0), None);
    }
}
