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
        toolbox_plugin::js_number::number(value)
    }
}

#[derive(Clone, PartialEq)]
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

#[derive(Clone, PartialEq)]
pub(super) struct Model {
    pub stats: Stats,
    pub magical: bool,
    pub healer: Option<HealerShred>,
    /// Share of hits that are critical.
    pub crit_rate: f64,
    physical_factor: f64,
    magical_factor: f64,
}
#[derive(Clone, Debug, PartialEq)]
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

/// A slope and the lowest and highest bonus.
type Range = (f64, f64, f64);

/// The highest point of `ln(value(b)) - slope * b`, for a value that is a straight line which is
/// zero at `zero`, or is cut off at a lower limit there.
fn peak((slope, low, high): Range, zero: f64, value: impl Fn(f64) -> f64) -> f64 {
    let at = |b: f64| value(b).ln() - slope * b;
    let turn = zero + 1. / slope;
    let turn = if turn.is_nan() { high } else { turn.clamp(low, high) };
    at(low).max(at(high)).max(at(turn))
}

/// At least the highest point of `rise(b) - slope * b`, for a `rise` that never falls. Cuts the
/// range in halves where the highest point may still be.
fn highest((slope, low, high): Range, touch: f64, rise: impl Fn(f64) -> f64) -> f64 {
    const CLOSE: f64 = 1e-5;
    let at = |b: f64| rise(b) - slope * b;
    let mut best = at(low).max(at(high)).max(at(touch.clamp(low, high)));
    let mut over = best;
    let mut open = vec![(low, high)];
    let mut cuts = 20_000;
    while let Some((from, to)) = open.pop() {
        let limit = rise(to) - slope * from;
        if limit <= best + CLOSE || cuts == 0 {
            over = over.max(limit);
            continue;
        }
        cuts -= 1;
        let middle = (from + to) / 2.;
        best = best.max(at(middle));
        open.extend([(from, middle), (middle, to)]);
    }
    over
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
            crit_rate: 1.,
            physical_factor: physical / weight,
            magical_factor: magic / weight,
        })
    }

    /// Average of normal hits, which count as 1, and critical hits.
    fn average(&self, crit: f64) -> f64 {
        1. - self.crit_rate + self.crit_rate * crit.max(0.)
    }

    /// `g`, `pc` and `mc` are averages over normal and critical hits, so a crit power bonus
    /// counts `crit_rate` times.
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
        let (pc, mc) = (self.average(s(PhysicalCrit)), self.average(s(MagicalCrit)));
        let attack = pa * pc + ma * mc;
        let g = self.average(self.stats.generic_crit);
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

    fn safe_core(&self, low: &Values, high: &Values) -> Option<ModelCore> {
        if !self.stats.generic_crit.is_finite()
            || !BASE_STATS
                .iter()
                .all(|s| self.stats.values[*s as usize].is_finite())
            || !low.iter().chain(high).all(|v| v.is_finite())
            || !self.physical_factor.is_finite()
            || self.physical_factor < 0.
            || !(0. ..=1.).contains(&self.crit_rate)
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
        if c.pa > 0. && self.crit_rate > 0. {
            stats.push(PhysicalCrit);
        }
        if c.ma > 0. && self.crit_rate > 0. {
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

    /// How fast the logarithm of the score rises with each of `stats`, at these bonuses.
    pub fn slopes(&self, at: &Values, stats: &[usize]) -> Values {
        let here = self.score(at).ln();
        let mut slopes = [0.; STATS.len()];
        for &i in stats {
            let step = match STATS[i] {
                Power => 0.01,
                PhysicalCrit | MagicalCrit | CritFactor | HitDamage => 1e-5,
                _ => 1.,
            };
            let mut next = *at;
            next[i] += step;
            let slope = (self.score(&next).ln() - here) / step;
            slopes[i] = if slope.is_finite() { slope.max(0.) } else { 0. };
        }
        slopes
    }

    /// The height at which a straight line with these slopes is nowhere below the logarithm of
    /// the score, for bonuses in `low..=high`: `ln(score(b)) <= height + slopes · b`.
    /// It touches the score near `touch`. Only uses that no bonus lowers the score.
    pub fn height(&self, slopes: &Values, low: &Values, high: &Values, touch: &Values) -> Option<f64> {
        let c = self.core_parts();
        if !(0. ..=1.).contains(&self.crit_rate)
            || c.baseline <= 0.
            || c.pa < 0.
            || c.ma < 0.
            || !low.iter().zip(high).all(|(l, h)| l.is_finite() && h.is_finite() && l <= h)
        {
            return None;
        }
        let s = |stat: Stat| self.stats.values[stat as usize];
        let range = |stat: Stat| {
            let i = stat as usize;
            (slopes[i], low[i], high[i])
        };
        // The factors of the score one by one; each depends on its own bonuses.
        let power = peak(range(Power), -100. - s(Power), |b| ((100. + s(Power) + b) / 100.).max(0.));
        let hit = peak(range(HitDamage), -1., |b| (1. + b).max(0.));
        let amp = highest(range(MagicalAttack), touch[MagicalAttack as usize], |magical| {
            let denom = core_denom(c.p + magical * 0.01, c.r);
            let rest = (c.ma + magical * self.magical_factor).max(0.) * c.mc;
            let zero = -(c.g * denom + rest + c.pa * c.pc) / (self.physical_factor * c.pc);
            peak(range(PhysicalAttack), zero, |physical| {
                c.g + ((c.pa + physical * self.physical_factor).max(0.) * c.pc + rest) / denom
            })
        });
        let crit = highest(range(MagicalCrit), touch[MagicalCrit as usize], |magical| {
            let rest = c.ma * self.average(s(MagicalCrit) + magical);
            let share = c.pa * self.crit_rate;
            let zero = -s(PhysicalCrit)
                - (c.g * c.d0 + rest + c.pa * (1. - self.crit_rate)) / share;
            peak(range(PhysicalCrit), zero, |physical| {
                c.g + (c.pa * self.average(s(PhysicalCrit) + physical) + rest) / c.d0
            })
        });
        let core = |pierce: f64, reduce: f64| {
            ((c.g + c.attack / core_denom(pierce, reduce)) / c.baseline).max(1.).ln()
        };
        let pierce = highest(range(c.piercing), touch[c.piercing as usize], |b| core(c.p + b, c.r));
        let reduce = highest(range(c.reduction), touch[c.reduction as usize], |b| core(c.p, c.r + b));
        let height = power + hit + amp + crit - c.baseline.ln() + pierce + reduce;
        // For rounding, also of the damage bonus, which the game keeps in less detail.
        (!height.is_nan() && height < f64::INFINITY).then_some(height + 1e-6)
    }

    /// For each bonus the difference that certainly raises the score by more than
    /// `10 * EPSILON`, whatever else a set in `low..=high` has.
    pub fn strict_thresholds(&self, low: &Values, high: &Values) -> [Option<f64>; STATS.len()] {
        let mut out = [None; STATS.len()];
        let Some(c) = self.safe_core(low, high) else {
            return out;
        };
        let s = |stat: Stat| self.stats.values[stat as usize];
        let least = |stat: Stat| low[stat as usize];
        // The smallest value of each factor of the score.
        let power = (100. + s(Power) + least(Power)) / 100.;
        let hit = 1. + least(HitDamage);
        let denom = core_denom(c.p + least(MagicalAttack) * 0.01, c.r);
        let amp = (c.g
            + ((c.pa + least(PhysicalAttack) * self.physical_factor).max(0.) * c.pc
                + (c.ma + least(MagicalAttack) * self.magical_factor).max(0.) * c.mc)
                / denom)
            / c.baseline;
        let crit = (c.g
            + (c.pa * self.average(s(PhysicalCrit) + least(PhysicalCrit))
                + c.ma * self.average(s(MagicalCrit) + least(MagicalCrit)))
                / c.d0)
            / c.baseline;
        if !(power > 0. && hit > 0. && amp > 0. && crit > 0.) {
            return out;
        }
        let min_gain = 10.01 * EPSILON;
        let thresh = |slope: f64| -> Option<f64> {
            let d = min_gain / slope;
            (slope > 0. && d.is_finite()).then_some(d)
        };
        out[Power as usize] = thresh(c.baseline * amp * crit * hit / 100.);
        if let Some(d) = thresh(c.baseline * amp * crit * power) {
            let largest = least(HitDamage).abs().max(high[HitDamage as usize]);
            let adjusted = d + 2. * largest * f32::EPSILON as f64;
            if adjusted.is_finite() {
                out[HitDamage as usize] = Some(adjusted);
            }
        }
        // Below zero the game cuts a value off, so there a bonus may do nothing.
        let counts = |stat: Stat| s(stat) + least(stat) >= 0.;
        let others = power * hit * crit;
        if counts(PhysicalAttack) {
            out[PhysicalAttack as usize] = thresh(others * self.physical_factor * c.pc / denom);
        }
        if counts(MagicalAttack) {
            out[MagicalAttack as usize] = thresh(others * self.magical_factor * c.mc / denom);
        }
        let others = power * hit * amp * self.crit_rate / c.d0;
        if counts(PhysicalCrit) {
            out[PhysicalCrit as usize] = thresh(others * c.pa);
        }
        if counts(MagicalCrit) {
            out[MagicalCrit as usize] = thresh(others * c.ma);
        }
        out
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
        let crit = c.pa * self.average(s(PhysicalCrit) + b(PhysicalCrit))
            + c.ma * self.average(s(MagicalCrit) + b(MagicalCrit));
        ((100. + s(Power) + b(Power)) / 100.).max(0.)
            * c.baseline
            * (core(amp, c.p + b(MagicalAttack) * 0.01, c.r) / c.baseline)
            * (core(crit, c.p, c.r) / c.baseline)
            * (core(c.attack, c.p + b(c.piercing), c.r) / c.baseline).max(1.)
            * (core(c.attack, c.p, c.r + b(c.reduction)) / c.baseline).max(1.)
            * (1. + b(HitDamage)).max(0.)
    }
}
