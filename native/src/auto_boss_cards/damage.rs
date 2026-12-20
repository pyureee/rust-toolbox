use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Stat {
    Power,
    PhysicalAttack,
    MagicalAttack,
    PhysicalCrit,
    MagicalCrit,
    PhysicalPiercing,
    MagicalPiercing,
    PhysicalReduction,
    MagicalReduction,
    PhysicalDefense,
    MagicalDefense,
    CritFactor,
    HitDamage,
}
use Stat::*;
pub(super) const STATS: [Stat; 13] = [
    Power,
    PhysicalAttack,
    MagicalAttack,
    PhysicalCrit,
    MagicalCrit,
    PhysicalPiercing,
    MagicalPiercing,
    PhysicalReduction,
    MagicalReduction,
    PhysicalDefense,
    MagicalDefense,
    CritFactor,
    HitDamage,
];
pub(super) const BASE_STATS: &[Stat] = &STATS.split_at(9).0;
const NAMES: [&str; 13] = [
    "power",
    "physicalAttack",
    "magicalAttack",
    "physicalCritPower",
    "magicalCritPower",
    "physicalPiercing",
    "magicalPiercing",
    "physicalDefenseReduction",
    "magicalDefenseReduction",
    "physicalDefense",
    "magicalDefense",
    "critFactor",
    "damageBonus",
];

impl Stat {
    pub fn parse(name: &str) -> Option<Self> {
        STATS[..12].iter().copied().find(|stat| stat.name() == name)
    }
    pub fn name(self) -> &'static str {
        NAMES[self as usize]
    }
    pub fn types(self) -> &'static [u32] {
        match self {
            Power => &[3],
            PhysicalAttack => &[1001, 1101],
            MagicalAttack => &[1002, 1102],
            PhysicalCrit => &[1005, 1103],
            MagicalCrit => &[1006, 1104],
            PhysicalPiercing => &[1007],
            MagicalPiercing => &[1008],
            PhysicalReduction => &[1009],
            MagicalReduction => &[1010],
            PhysicalDefense => &[1003, 116],
            MagicalDefense => &[1004, 117],
            CritFactor => &[6],
            HitDamage => &[152],
        }
    }
    pub fn offensive(self) -> bool {
        (self as usize) < BASE_STATS.len()
    }
    pub fn magical(self) -> bool {
        matches!(
            self,
            MagicalAttack | MagicalCrit | MagicalPiercing | MagicalReduction | MagicalDefense
        )
    }
}

pub(super) type Values = [f64; STATS.len()];

pub(super) fn number(value: &Value) -> f64 {
    if value.is_null() {
        f64::NAN
    } else {
        crate::js_number::number(value)
    }
}

#[derive(Clone)]
pub(super) struct Stats {
    pub values: Values,
    pub generic_crit: f64,
}
impl Stats {
    pub fn read(packet: &Value) -> Self {
        let sum = |name: &str| {
            number(&packet[name]) + packet.get(format!("{name}Bonus")).map_or(0., number)
        };
        let attack = |kind: &str| {
            let min = format!("attack{kind}Min");
            let max = sum(&format!("attack{kind}Max"));
            if number(&packet[&min]).is_finite() {
                (sum(&min) + max) / 2.
            } else {
                max
            }
        };
        Self {
            values: [
                sum("power"),
                attack("Physical"),
                attack("Magical"),
                sum("critPowerPhysical"),
                sum("critPowerMagical"),
                sum("piercingPhysical"),
                sum("piercingMagical"),
                sum("defenseReductionPhysical"),
                sum("defenseReductionMagical"),
                sum("defensePhysical"),
                sum("defenseMagical"),
                0.,
                0.,
            ],
            generic_crit: sum("critPower"),
        }
    }
}

pub(super) fn learn(ranks: &mut BTreeMap<u32, u32>, skills: &Value) {
    for skill in skills.as_array().into_iter().flatten() {
        let id = super::id(&skill["id"]);
        if skill["active"] == true && id > 0 {
            let rank = id / 100 % 100;
            let learned = ranks.entry(id / 10000).or_insert(rank);
            *learned = (*learned).max(rank);
        }
    }
}

pub(super) struct Skill {
    pub id: u32,
    pub magical: bool,
    pub physical_factor: f64,
    pub magical_factor: f64,
    pub weight: f64,
}

#[derive(Clone)]
pub(super) struct Model {
    pub stats: Stats,
    pub magical: bool,
    pub healer: Option<HealerShred>,
    physical_factor: f64,
    magical_factor: f64,
}
#[derive(Clone, Debug)]
pub(super) struct HealerShred {
    pub magical_defense: f64,
}
pub(super) const PARTY_DEBUFF_SHRED: f64 = 11_800.;
impl HealerShred {
    pub fn flat_for(magical_defense: f64) -> f64 {
        magical_defense.max(0.) * 0.30 + PARTY_DEBUFF_SHRED
    }
    pub fn flat(&self) -> f64 {
        Self::flat_for(self.magical_defense)
    }
}
pub(super) const BOSS_RESISTANCE: f64 = 80_000.;
pub(super) const EPSILON: f64 = 1e-9;

struct ModelCore {
    piercing: Stat,
    reduction: Stat,
    p: f64,
    r: f64,
    pa: f64,
    ma: f64,
    pc: f64,
    mc: f64,
    attack: f64,
    g: f64,
    d0: f64,
    baseline: f64,
}

fn core_resistance(pierce: f64, reduce: f64) -> f64 {
    let pierce = pierce.max(0.);
    let rate = (pierce / (pierce + 10000.)).min(0.8);
    BOSS_RESISTANCE * (1. - rate) - reduce
}

fn core_denom(pierce: f64, reduce: f64) -> f64 {
    100000. + core_resistance(pierce, reduce).max(-33333.)
}

fn denom_from_u(u: f64, reduce: f64) -> f64 {
    100000. + (8e8 / u - reduce).max(-33333.)
}

impl Model {
    pub fn profile(
        stats: Stats,
        skills: &[Skill],
        magical: bool,
        ranks: &BTreeMap<u32, u32>,
    ) -> Option<Self> {
        if !stats.generic_crit.is_finite()
            || !BASE_STATS
                .iter()
                .all(|s| stats.values[*s as usize].is_finite())
            || stats.values[PhysicalAttack as usize] < 0.
            || stats.values[MagicalAttack as usize] < 0.
        {
            return None;
        }
        let mut seen = std::collections::BTreeSet::new();
        let (mut physical, mut magic, mut weight) = (0., 0., 0.);
        for skill in skills {
            let group = skill.id / 10000;
            if skill.magical == magical
                && skill.physical_factor >= 0.
                && skill.magical_factor >= 0.
                && skill.physical_factor + skill.magical_factor > 0.
                && skill.weight.is_finite()
                && skill.weight > 0.
                && ranks.get(&group) == Some(&(skill.id / 100 % 100))
                && seen.insert(group)
            {
                physical += skill.physical_factor * skill.weight;
                magic += skill.magical_factor * skill.weight;
                weight += skill.weight;
            }
        }
        (weight > 0.).then(|| Self {
            stats,
            magical,
            healer: None,
            physical_factor: physical / weight,
            magical_factor: magic / weight,
        })
    }

    fn core_parts(&self) -> ModelCore {
        let s = |stat: Stat| self.stats.values[stat as usize];
        let (piercing, reduction) = if self.magical {
            (MagicalPiercing, MagicalReduction)
        } else {
            (PhysicalPiercing, PhysicalReduction)
        };
        let (p, r) = (
            s(piercing),
            s(reduction) + self.healer.as_ref().map_or(0., HealerShred::flat),
        );
        let (pa, ma) = (
            s(PhysicalAttack) * self.physical_factor,
            s(MagicalAttack) * self.magical_factor,
        );
        let (pc, mc) = (s(PhysicalCrit).max(0.), s(MagicalCrit).max(0.));
        let attack = pa * pc + ma * mc;
        let g = self.stats.generic_crit.max(0.);
        let d0 = core_denom(p, r);
        let baseline = g + attack / d0;
        ModelCore {
            piercing,
            reduction,
            p,
            r,
            pa,
            ma,
            pc,
            mc,
            attack,
            g,
            d0,
            baseline,
        }
    }

    fn safe_core(&self, max_bonus: &Values) -> Option<ModelCore> {
        if !self.stats.generic_crit.is_finite()
            || !BASE_STATS
                .iter()
                .all(|s| self.stats.values[*s as usize].is_finite())
            || !max_bonus.iter().all(|v| v.is_finite() && *v >= 0.)
            || !self.physical_factor.is_finite()
            || self.physical_factor < 0.
            || !self.magical_factor.is_finite()
            || self.magical_factor < 0.
            || self
                .healer
                .as_ref()
                .is_some_and(|h| !h.magical_defense.is_finite())
        {
            return None;
        }
        let s = |stat: Stat| self.stats.values[stat as usize];
        if 100. + s(Power) <= 0.
            || s(PhysicalAttack) < 0.
            || s(MagicalAttack) < 0.
            || s(PhysicalCrit) < 0.
            || s(MagicalCrit) < 0.
        {
            return None;
        }
        let core = self.core_parts();
        if core.p < 0. || !core.r.is_finite() || !core.baseline.is_finite() || core.baseline <= 0.
        {
            return None;
        }
        Some(core)
    }

    pub fn relevant_stats(&self) -> Vec<Stat> {
        let c = self.core_parts();
        let base_resistance = core_resistance(c.p, c.r);
        let mut stats = vec![Power];
        if self.physical_factor > 0. && c.pc > 0. {
            stats.push(PhysicalAttack);
        }
        if (self.magical_factor > 0. && c.mc > 0.) || c.p < 40000. {
            stats.push(MagicalAttack);
        }
        if c.pa > 0. {
            stats.push(PhysicalCrit);
        }
        if c.ma > 0. {
            stats.push(MagicalCrit);
        }
        if c.p < 40000. && c.attack > 0. {
            stats.push(c.piercing);
        }
        if c.attack > 0. && base_resistance > -33333. {
            stats.push(c.reduction);
        }
        stats.push(HitDamage);
        stats
    }

    /// Global upper-bound log-score weights `w >= 0` for non-negative bonuses `b in [0, max_bonus]`
    /// satisfying `ln(score(b_cur + delta)) <= ln(score(b_cur)) + sum_i w[i] * delta[i]`.
    pub fn linear_upper_weights(&self, max_bonus: &Values) -> Option<Values> {
        let c = self.safe_core(max_bonus)?;
        let s = |stat: Stat| self.stats.values[stat as usize];
        let mut w = [0.; STATS.len()];
        w[Power as usize] = 1. / (100. + s(Power));
        w[HitDamage as usize] = 1.;
        if c.pa > 0. {
            w[PhysicalCrit as usize] = c.pa / (c.baseline * c.d0);
        }
        if c.ma > 0. {
            w[MagicalCrit as usize] = c.ma / (c.baseline * c.d0);
        }

        let alpha = self.physical_factor * c.pc;
        let beta = self.magical_factor * c.mc;
        let max_x = max_bonus[PhysicalAttack as usize];
        let max_y = max_bonus[MagicalAttack as usize];
        let u_lo = c.p + 10000.;
        let pierce_active = c.p < 40000. && core_resistance(c.p, c.r) > -33333.;
        let u_hi = if pierce_active && max_y > 0. {
            let mut hi = (c.p + 0.01 * max_y + 10000.).min(50000.);
            if c.r > 33333. {
                hi = hi.min(8e8 / (c.r - 33333.));
            }
            hi.max(u_lo)
        } else {
            u_lo
        };
        let u_best = if u_hi <= u_lo {
            u_lo
        } else if beta <= 0. {
            u_hi
        } else if c.g <= 0. {
            u_lo
        } else {
            (c.g * 8e6 / beta).sqrt().clamp(u_lo, u_hi)
        };
        let y_best = (100. * (u_best - u_lo)).clamp(0., max_y);
        let d_ybest = core_denom(c.p + 0.01 * y_best, c.r);
        let h_min = c.g * d_ybest + c.attack + beta * y_best;
        if alpha > 0. {
            w[PhysicalAttack as usize] = alpha / h_min;
        }
        let term1 = if beta > 0. { beta / h_min } else { 0. };
        let term2 = if pierce_active {
            let y_hi = (100. * (u_hi - u_lo)).clamp(0., max_y);
            let a_max = c.attack + alpha * max_x + beta * y_hi;
            if a_max > 0. {
                let q = |u: f64| {
                    let a_u = denom_from_u(u, c.r) * u;
                    a_u * (c.g * a_u + a_max * u)
                };
                a_max * 8e6 / q(u_lo).min(q(u_hi))
            } else {
                0.
            }
        } else {
            0.
        };
        w[MagicalAttack as usize] = term1 + term2;

        let max_p = max_bonus[c.piercing as usize];
        if c.attack > 0. && c.p < 40000. && core_resistance(c.p, c.r) > -33333. {
            let u_p_hi = if max_p > 0. {
                let mut hi = (c.p + max_p + 10000.).min(50000.);
                if c.r > 33333. {
                    hi = hi.min(8e8 / (c.r - 33333.));
                }
                hi.max(u_lo)
            } else {
                u_lo
            };
            let q = |u: f64| {
                let a_u = denom_from_u(u, c.r) * u;
                a_u * (c.g * a_u + c.attack * u)
            };
            w[c.piercing as usize] = c.attack * 8e8 / q(u_lo).min(q(u_p_hi));
        }

        let max_r = max_bonus[c.reduction as usize];
        let r0 = BOSS_RESISTANCE * (1. - (c.p.max(0.) / (c.p.max(0.) + 10000.)).min(0.8));
        if c.attack > 0. && r0 - c.r > -33333. {
            let d_min = 100000. + (r0 - c.r - max_r).max(-33333.);
            w[c.reduction as usize] = c.attack / ((c.g * d_min + c.attack) * d_min);
        }

        w.iter().all(|v| v.is_finite() && *v >= 0.).then_some(w)
    }

    /// Minimum positive additive delta per strictly-increasing stat guaranteed to increase `score`
    /// by more than `10 * EPSILON` for all completions in `[0, max_bonus]`.
    pub fn strict_thresholds(&self, max_bonus: &Values) -> [Option<f64>; STATS.len()] {
        let mut out = [None; STATS.len()];
        let Some(c) = self.safe_core(max_bonus) else {
            return out;
        };
        let min_pow = (100. + self.stats.values[Power as usize]) / 100.;
        let min_gain = 10.01 * EPSILON;
        let thresh = |slope: f64| -> Option<f64> {
            let d = min_gain / slope;
            (slope > 0. && d.is_finite()).then_some(d)
        };
        out[Power as usize] = thresh(c.baseline / 100.);
        if let Some(d) = thresh(c.baseline * min_pow) {
            let adjusted = d + 2. * max_bonus[HitDamage as usize] * f32::EPSILON as f64;
            if adjusted.is_finite() {
                out[HitDamage as usize] = Some(adjusted);
            }
        }
        let alpha = self.physical_factor * c.pc;
        let beta = self.magical_factor * c.mc;
        if alpha > 0. {
            out[PhysicalAttack as usize] = thresh(min_pow * alpha / c.d0);
        }
        if beta > 0. {
            out[MagicalAttack as usize] = thresh(min_pow * beta / c.d0);
        }
        if c.pa > 0. {
            out[PhysicalCrit as usize] = thresh(min_pow * c.pa / c.d0);
        }
        if c.ma > 0. {
            out[MagicalCrit as usize] = thresh(min_pow * c.ma / c.d0);
        }
        out
    }

    /// Exact local log-score gradient at `bonus`, used only to polish the legal seed incumbent.
    pub fn local_weights(&self, bonus: &Values) -> Option<Values> {
        let c = self.safe_core(bonus)?;
        let b = |stat: Stat| bonus[stat as usize];
        let mut w = [0.; STATS.len()];
        w[Power as usize] = 1. / (100. + self.stats.values[Power as usize] + b(Power));
        w[HitDamage as usize] = 1. / (1. + b(HitDamage));

        let crit_b = c.pa * (c.pc + b(PhysicalCrit)) + c.ma * (c.mc + b(MagicalCrit));
        let crit_denom = c.g * c.d0 + crit_b;
        if c.pa > 0. {
            w[PhysicalCrit as usize] = c.pa / crit_denom;
        }
        if c.ma > 0. {
            w[MagicalCrit as usize] = c.ma / crit_denom;
        }

        let alpha = self.physical_factor * c.pc;
        let beta = self.magical_factor * c.mc;
        let amp_b = c.attack + alpha * b(PhysicalAttack) + beta * b(MagicalAttack);
        let p_amp = c.p + 0.01 * b(MagicalAttack);
        let d_amp = core_denom(p_amp, c.r);
        let h_amp = c.g * d_amp + amp_b;
        if alpha > 0. {
            w[PhysicalAttack as usize] = alpha / h_amp;
        }
        let ma_term1 = if beta > 0. { beta / h_amp } else { 0. };
        let ma_term2 = if amp_b > 0. && p_amp < 40000. && core_resistance(p_amp, c.r) > -33333. {
            let u = p_amp + 10000.;
            (amp_b / h_amp) * (8e6 / (d_amp * u * u))
        } else {
            0.
        };
        w[MagicalAttack as usize] = ma_term1 + ma_term2;

        let p_b = c.p + b(c.piercing);
        if c.attack > 0. && p_b < 40000. && core_resistance(p_b, c.r) > -33333. {
            let u = p_b + 10000.;
            let d_p = core_denom(p_b, c.r);
            w[c.piercing as usize] = c.attack * 8e8 / ((c.g * d_p + c.attack) * d_p * u * u);
        }

        let r_b = c.r + b(c.reduction);
        if c.attack > 0. && core_resistance(c.p, r_b) > -33333. {
            let d_r = core_denom(c.p, r_b);
            w[c.reduction as usize] = c.attack / ((c.g * d_r + c.attack) * d_r);
        }

        w.iter().all(|v| v.is_finite() && *v >= 0.).then_some(w)
    }

    pub fn score(&self, bonus: &Values) -> f64 {
        let s = |stat: Stat| self.stats.values[stat as usize];
        let b = |stat: Stat| bonus[stat as usize];
        let c = self.core_parts();
        let core = |damage: f64, pierce: f64, reduce: f64| {
            c.g + damage / core_denom(pierce, reduce)
        };
        if c.baseline <= 0. {
            return 0.;
        }
        let amp = (c.pa + b(PhysicalAttack) * self.physical_factor).max(0.) * c.pc
            + (c.ma + b(MagicalAttack) * self.magical_factor).max(0.) * c.mc;
        let crit = c.pa * (s(PhysicalCrit) + b(PhysicalCrit)).max(0.)
            + c.ma * (s(MagicalCrit) + b(MagicalCrit)).max(0.);
        ((100. + s(Power) + b(Power)) / 100.).max(0.)
            * c.baseline
            * (core(amp, c.p + b(MagicalAttack) * 0.01, c.r) / c.baseline)
            * (core(crit, c.p, c.r) / c.baseline)
            * (core(c.attack, c.p + b(c.piercing), c.r) / c.baseline).max(1.)
            * (core(c.attack, c.p, c.r + b(c.reduction)) / c.baseline).max(1.)
            * (1. + b(HitDamage)).max(0.)
    }
}
