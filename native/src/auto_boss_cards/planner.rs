use super::{
    catalog::{Catalog, Id, Limits, Npc},
    config::Mode,
    damage::{Model, Stat, Values, EPSILON, STATS},
};
use anyhow::{ensure, Result};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

const MAX_CHOICES: usize = 250_000;
const MAX_UB_CELLS: usize = 4_000_000;
const LOG_SLACK: f64 = 1e-4;
// Lie Like a Rug's target-specific crit bonuses are excluded from the optimizer.
const LIE_LIKE_A_RUG_CRIT_PASSIVES: [Id; 2] = [35003301, 35003302];

#[derive(Clone, Default)]
pub(super) struct Effects {
    pub additive: Values,
    replacement: [Option<(f64, f64)>; STATS.len()],
}
impl Effects {
    fn matches(npc: &Npc, species: bool, target: Id, size: &str) -> bool {
        (target == 0 || species && target == npc.species) && (size == "all" || size == npc.size)
    }
    pub fn from_passives(
        catalog: &Catalog,
        ids: &[Id],
        npc: &Npc,
        species: bool,
        support: bool,
    ) -> Self {
        let mut result = Self::default();
        for passive in ids
            .iter()
            .filter(|id| !LIE_LIKE_A_RUG_CRIT_PASSIVES.contains(id))
            .filter_map(|id| catalog.passives.get(id))
        {
            if passive.kind != 0
                || passive.probability != 1.
                || passive.condition_value != 0.
                || !passive.amount.is_finite()
            {
                continue;
            }
            if passive.stat == 152 && passive.method == 3 && matches!(passive.condition, 0 | 25) {
                if Self::matches(npc, species, passive.species, &passive.size) {
                    let slot = &mut result.additive[Stat::HitDamage as usize];
                    *slot = (*slot as f32 + (passive.amount as f32 - 1.)) as f64;
                }
                continue;
            }
            if passive.method != 2 || !matches!(passive.condition, 0 | 15 | 25) {
                continue;
            }
            let Some(stat) = STATS[..12]
                .iter()
                .find(|stat| stat.types().contains(&passive.stat))
                .copied()
            else {
                continue;
            };
            if matches!(passive.stat, 116 | 117 | 1101..=1104) {
                if !(support && stat == Stat::MagicalDefense)
                    && Self::matches(npc, species, passive.species, &passive.size)
                {
                    let amount = if matches!(passive.stat, 116 | 117 | 1101 | 1102) {
                        passive.amount.trunc()
                    } else {
                        passive.amount
                    };
                    let slot = &mut result.replacement[stat as usize];
                    *slot = Some(slot.map_or((amount, amount), |(lo, hi)| {
                        (lo.min(amount), hi.max(amount))
                    }));
                }
            } else {
                result.additive[stat as usize] += passive.amount;
            }
        }
        result
    }
    fn merged(&self, other: &Self) -> Self {
        let mut combined = Self::default();
        for (i, stat) in STATS.iter().enumerate() {
            let sum = self.additive[i] + other.additive[i];
            combined.additive[i] = if *stat == Stat::HitDamage {
                sum as f32 as f64
            } else {
                sum
            };
            combined.replacement[i] = match (self.replacement[i], other.replacement[i]) {
                (Some((lo, hi)), Some((a, b))) => Some((lo.min(a), hi.max(b))),
                (left, right) => left.or(right),
            };
        }
        combined
    }
    fn rep_lo(&self, stat: usize) -> f64 {
        self.replacement[stat].map_or(0., |pair| pair.0)
    }
    fn value(&self, stat: usize) -> f64 {
        self.additive[stat] + self.rep_lo(stat)
    }
    fn values(&self) -> Values {
        std::array::from_fn(|i| self.value(i))
    }
}

#[derive(Clone, Default)]
struct Choice {
    ids: Vec<Id>,
    cost: Id,
    retained: usize,
    effects: Effects,
}
impl Choice {
    fn merged(&self, other: &Self) -> Self {
        let mut ids = self.ids.clone();
        ids.extend(&other.ids);
        ids.sort_unstable();
        Self {
            ids,
            cost: self.cost + other.cost,
            retained: self.retained + other.retained,
            effects: self.effects.merged(&other.effects),
        }
    }
    fn tie(&self, other: &Self) -> Ordering {
        self.retained
            .cmp(&other.retained)
            .then_with(|| other.ids.len().cmp(&self.ids.len()))
            .then_with(|| other.cost.cmp(&self.cost))
            .then_with(|| other.ids.cmp(&self.ids))
    }
}

pub(super) type Owned = BTreeMap<Id, Id>;
pub(super) type Selected = BTreeSet<Id>;

pub(super) fn unlocked_collections(catalog: &Catalog, owned: &Owned) -> BTreeMap<Id, Vec<Id>> {
    let mut levels = BTreeMap::<Id, Id>::new();
    for (&id, &count) in owned {
        if let Some(card) = catalog.cards.get(&id).filter(|c| c.activation == count) {
            let level = levels.entry(card.category).or_default();
            *level = (*level).max(card.level);
        }
    }
    catalog
        .combinations
        .iter()
        .filter_map(|(&id, rule)| {
            let tier = rule
                .categories
                .iter()
                .try_fold(Id::MAX, |level, group| Some(level.min(*levels.get(group)?)))?;
            (tier != Id::MAX).then(|| {
                (
                    id,
                    rule.passives
                        .iter()
                        .filter(|&&(_, min)| min == 0 || min == tier)
                        .map(|&(passive, _)| passive)
                        .collect(),
                )
            })
        })
        .collect()
}

pub(super) struct Input<'a> {
    pub catalog: &'a Catalog,
    pub owned: &'a Owned,
    pub equipped: &'a Selected,
    pub active: &'a Selected,
    pub limits: Limits,
    pub mode: &'a Mode,
    pub npc: &'a Npc,
    pub species: bool,
    pub manage_cards: bool,
    pub manage: bool,
    pub model: Option<&'a Model>,
}

impl Input<'_> {
    fn match_boss_species(&self) -> bool {
        self.mode.fixed_collection_effect.is_some() && self.species && self.npc.species != 0
    }

    fn no_species_effect(&self) -> Option<Id> {
        self.mode
            .no_species_collection_effect
            .filter(|_| self.npc.species == 0)
    }

    fn collection_placement(&self, id: Id, passives: &[Id]) -> CollectionPlacement {
        if self.mode.fixed_collection_effect == Some(id) {
            CollectionPlacement::Primary
        } else if self.no_species_effect() == Some(id) {
            CollectionPlacement::Secondary
        } else if self.match_boss_species()
            && passives.iter().any(|id| {
                self.catalog.passives.get(id).is_some_and(|p| {
                    p.species == self.npc.species
                        && Effects::matches(self.npc, self.species, p.species, &p.size)
                })
            })
        {
            CollectionPlacement::SpeciesMatch
        } else {
            CollectionPlacement::Automatic
        }
    }
}
#[derive(Clone, Debug)]
pub(super) struct Plan {
    pub cards: Option<Vec<Id>>,
    pub collections: Option<Vec<Id>>,
    pub primary: Stat,
    pub primary_gain: f64,
    pub damage_gain: Option<f64>,
    pub overlaps: bool,
    pub healer: Option<super::damage::HealerShred>,
}

fn score_cmp(a: f64, b: f64) -> Ordering {
    if (a - b).abs() <= EPSILON {
        Ordering::Equal
    } else {
        a.total_cmp(&b)
    }
}
fn stat_cmp(a: &Effects, b: &Effects, metrics: &[Option<Stat>; 2]) -> Ordering {
    metrics
        .iter()
        .flatten()
        .map(|&s| score_cmp(a.value(s as usize), b.value(s as usize)))
        .find(|&cmp| cmp != Ordering::Equal)
        .unwrap_or(Ordering::Equal)
}

fn approx_ge(a: f64, b: f64, stat: usize) -> bool {
    if stat == Stat::HitDamage as usize {
        a >= b
    } else {
        let tol = (1e-14 * (1. + b.abs())).min(1e-11);
        a >= b - tol
    }
}

enum MetricWin {
    Strict,
    Tied,
    Worse,
}

fn check_metric(a: &Effects, b: &Effects, stat: usize) -> MetricWin {
    if !approx_ge(a.additive[stat], b.additive[stat], stat)
        || !approx_ge(a.rep_lo(stat), b.rep_lo(stat), stat)
    {
        return MetricWin::Worse;
    }
    if a.additive[stat] > b.additive[stat] + 1e-6 {
        MetricWin::Strict
    } else {
        MetricWin::Tied
    }
}

fn rep_mask(effects: &Effects, stats: &[usize]) -> u16 {
    stats.iter().fold(0, |mask, &i| {
        mask | (u16::from(effects.replacement[i].is_some()) << i)
    })
}

fn has_positive(effects: &Effects, stats: &[usize]) -> bool {
    stats
        .iter()
        .any(|&i| effects.additive[i] > 0. || effects.replacement[i].is_some_and(|p| p.0 > 0.))
}

fn proc_stat_sum(
    catalog: &Catalog,
    abn_id: Id,
    stat: Stat,
    support: bool,
) -> f64 {
    let types = if support && stat == Stat::MagicalDefense {
        &[1004][..]
    } else {
        stat.types()
    };
    catalog.abnormalities[&abn_id]
        .effects
        .iter()
        .filter(|(kind, _)| types.contains(kind))
        .map(|(_, amount)| amount)
        .sum()
}

fn proc_groups_from_passives(input: &Input, passives: &[Id]) -> BTreeMap<Id, BTreeSet<Id>> {
    let mut groups = BTreeMap::<Id, BTreeSet<Id>>::new();
    for id in passives.iter().copied().collect::<BTreeSet<_>>() {
        let Some(p) = input.catalog.passives.get(&id) else {
            continue;
        };
        if p.stat != 224
            || p.kind != 0
            || p.method != 4
            || p.probability <= 0.
            || p.condition_value != 0.
            || !matches!(p.condition, 0 | 25)
            || !Effects::matches(input.npc, input.species, p.species, &p.size)
        {
            continue;
        }
        let abn_id = p.amount as Id;
        if let Some(buff) = input
            .catalog
            .abnormalities
            .get(&abn_id)
            .filter(|b| b.duration > 0.)
        {
            groups
                .entry(if buff.kind == 0 { abn_id } else { buff.kind })
                .or_default()
                .insert(abn_id);
        }
    }
    groups
}

fn collection(input: &Input, selection: &[(Id, &[Id])]) -> Choice {
    let ids: Vec<_> = selection.iter().map(|(id, _)| *id).collect();
    let passives: Vec<_> = selection
        .iter()
        .flat_map(|(_, ps)| ps.iter().copied())
        .collect();
    let mut values = Effects::from_passives(
        input.catalog,
        &passives,
        input.npc,
        input.species,
        input.mode.healer_support,
    );
    let groups = proc_groups_from_passives(input, &passives);
    for group in groups.values() {
        for stat in STATS[..12].iter().copied() {
            let lower = group
                .iter()
                .map(|&id| proc_stat_sum(input.catalog, id, stat, input.mode.healer_support))
                .min_by(f64::total_cmp)
                .unwrap_or(0.);
            values.additive[stat as usize] += lower;
        }
    }
    let retained = ids.iter().filter(|id| input.active.contains(id)).count();
    Choice {
        ids,
        retained,
        cost: 0,
        effects: values,
    }
}

struct Context<'a> {
    input: &'a Input<'a>,
    relevant: Vec<usize>,
    col_relevant: Vec<usize>,
    primary: usize,
    weights: Option<Values>,
    thresholds: [Option<f64>; STATS.len()],
    safe: bool,
}

impl<'a> Context<'a> {
    fn dominates(&self, a: &Choice, b: &Choice, stats: &[usize], col_metrics_first: bool) -> bool {
        if self.input.mode.healer_support {
            let mdef = Stat::MagicalDefense as usize;
            if !approx_ge(a.effects.additive[mdef], b.effects.additive[mdef], mdef)
                || !approx_ge(a.effects.rep_lo(mdef), b.effects.rep_lo(mdef), mdef)
            {
                return false;
            }
            if a.effects.additive[mdef] > b.effects.additive[mdef] + 10. * EPSILON {
                return true;
            }
        }
        if self.input.model.is_some() {
            if !stats.iter().all(|&i| {
                approx_ge(a.effects.additive[i], b.effects.additive[i], i)
                    && approx_ge(a.effects.rep_lo(i), b.effects.rep_lo(i), i)
            }) {
                return false;
            }
            if self.safe
                && stats.iter().any(|&i| {
                    self.thresholds[i].is_some_and(|t| a.effects.additive[i] - b.effects.additive[i] >= t)
                })
            {
                return true;
            }
            return a.tie(b) != Ordering::Less;
        }
        if col_metrics_first {
            for stat in self.input.mode.collection_metrics.iter().flatten() {
                match check_metric(&a.effects, &b.effects, *stat as usize) {
                    MetricWin::Worse => return false,
                    MetricWin::Strict => return true,
                    MetricWin::Tied => {}
                }
            }
        }
        for stat in self.input.mode.metrics.iter().flatten() {
            match check_metric(&a.effects, &b.effects, *stat as usize) {
                MetricWin::Worse => return false,
                MetricWin::Strict => return true,
                MetricWin::Tied => {}
            }
        }
        a.tie(b) != Ordering::Less
    }

    fn card_add_ub(&self, effects: &Effects) -> f64 {
        if let Some(w) = &self.weights {
            self.relevant
                .iter()
                .map(|&i| w[i] * effects.additive[i])
                .sum()
        } else {
            effects.additive[self.primary].max(0.)
        }
    }

    fn card_rank(&self, effects: &Effects) -> (f64, f64) {
        let mdef = Stat::MagicalDefense as usize;
        let first = if self.input.mode.healer_support {
            effects.value(mdef)
        } else {
            0.
        };
        let second = if let Some(w) = &self.weights {
            self.relevant.iter().map(|&i| w[i] * effects.value(i)).sum()
        } else if self.input.model.is_some() {
            self.relevant.iter().map(|&i| effects.value(i)).sum()
        } else {
            effects.value(self.primary)
        };
        (first, second)
    }
}

#[derive(Clone, Copy, Default)]
struct Incumbent {
    healer_support: bool,
    has_model: bool,
    mdef: f64,
    score: f64,
    primary: f64,
}

impl Incumbent {
    fn from_pair(ctx: &Context, deck: &Choice, col: &Choice) -> Self {
        let mut inc = Self {
            healer_support: ctx.input.mode.healer_support,
            has_model: ctx.input.model.is_some(),
            mdef: f64::NEG_INFINITY,
            score: f64::NEG_INFINITY,
            primary: f64::NEG_INFINITY,
        };
        inc.update_effects(ctx, &deck.effects.merged(&col.effects));
        inc
    }
    fn update(&mut self, ctx: &Context, deck: &Choice, col: &Choice) {
        let combined = deck.effects.merged(&col.effects);
        self.update_effects(ctx, &combined);
    }
    fn update_effects(&mut self, ctx: &Context, combined: &Effects) {
        if let Some(model) = ctx.input.model {
            let score = model.score(&combined.values());
            if self.healer_support {
                let mdef = combined.value(Stat::MagicalDefense as usize);
                match score_cmp(mdef, self.mdef) {
                    Ordering::Greater => {
                        self.mdef = mdef;
                        self.score = score;
                    }
                    Ordering::Equal if score > self.score => {
                        self.mdef = mdef;
                        self.score = score;
                    }
                    _ => {}
                }
            } else if score > self.score {
                self.score = score;
            }
        } else {
            let val = combined.value(ctx.primary);
            if val > self.primary {
                self.primary = val;
            }
        }
    }
    fn prunes(&self, mdef_ub: Option<f64>, score_ub: Option<f64>, primary_ub: Option<f64>) -> bool {
        if self.has_model && self.healer_support {
            let Some(m_ub) = mdef_ub else {
                return false;
            };
            if m_ub < self.mdef - 10. * EPSILON {
                return true;
            }
            if m_ub <= self.mdef + EPSILON {
                return score_ub.is_some_and(|s_ub| s_ub < self.score - EPSILON);
            }
            return false;
        }
        if self.has_model {
            return score_ub.is_some_and(|s_ub| s_ub < self.score - EPSILON);
        }
        primary_ub.is_some_and(|p_ub| p_ub < self.primary - 10. * EPSILON)
    }
}

struct DeckStep {
    options: Vec<Choice>,
    is_last_in_prop: bool,
}

struct DeckKnapsack {
    slots: usize,
    prop_cap: usize,
    cost: usize,
    s_stride: usize,
    p_stride: usize,
    step_stride: usize,
    table: Vec<f64>,
}

impl DeckKnapsack {
    fn build(
        steps: &[DeckStep],
        slots: usize,
        prop_cap: usize,
        cost: usize,
        max_cells: usize,
        card_val: impl Fn(&Choice) -> f64,
    ) -> Option<Self> {
        let num_steps = steps.len();
        let p_stride = cost.checked_add(1)?;
        let s_stride = prop_cap.checked_add(1)?.checked_mul(p_stride)?;
        let step_stride = slots.checked_add(1)?.checked_mul(s_stride)?;
        let total = num_steps.checked_add(1)?.checked_mul(step_stride)?;
        if total > max_cells {
            return None;
        }
        let mut table = vec![0.; total];
        for step in (0..num_steps).rev() {
            let mut choices: Vec<(usize, f64)> = steps[step]
                .options
                .iter()
                .filter_map(|opt| {
                    let v = card_val(opt);
                    (v > 0.).then_some((opt.cost as usize, v))
                })
                .collect();
            choices.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.total_cmp(&a.1)));
            let mut pareto: Vec<(usize, f64)> = Vec::with_capacity(choices.len());
            let mut best_v = 0.;
            for (c, v) in choices {
                if v > best_v {
                    best_v = v;
                    if let Some(last) = pareto.last_mut().filter(|p| p.0 == c) {
                        last.1 = v;
                    } else {
                        pareto.push((c, v));
                    }
                }
            }
            let cur_base = step * step_stride;
            let next_base = (step + 1) * step_stride;
            let last_in_prop = steps[step].is_last_in_prop;
            for sl in 0..=slots {
                for pl in 0..=prop_cap {
                    let next_pl_skip = if last_in_prop { prop_cap } else { pl };
                    let skip_off = next_base + sl * s_stride + next_pl_skip * p_stride;
                    let cur_off = cur_base + sl * s_stride + pl * p_stride;
                    if sl == 0 || pl == 0 || pareto.is_empty() {
                        table.copy_within(skip_off..skip_off + p_stride, cur_off);
                        continue;
                    }
                    let next_pl_pick = if last_in_prop { prop_cap } else { pl - 1 };
                    let pick_off = next_base + (sl - 1) * s_stride + next_pl_pick * p_stride;
                    for cl in 0..=cost {
                        let mut best = table[skip_off + cl];
                        for &(oc, ov) in &pareto {
                            if oc > cl {
                                break;
                            }
                            let cand = ov + table[pick_off + cl - oc];
                            if cand > best {
                                best = cand;
                            }
                        }
                        table[cur_off + cl] = best;
                    }
                }
            }
        }
        Some(Self {
            slots,
            prop_cap,
            cost,
            s_stride,
            p_stride,
            step_stride,
            table,
        })
    }

    #[inline]
    fn get(&self, step: usize, sl: usize, pl: usize, cl: usize) -> f64 {
        self.table[step * self.step_stride + sl * self.s_stride + pl * self.p_stride + cl]
    }

    fn recover(&self, steps: &[DeckStep], card_val: impl Fn(&Choice) -> f64) -> Choice {
        let mut out = Choice::default();
        let (mut sl, mut pl, mut cl) = (self.slots, self.prop_cap, self.cost);
        for (step, info) in steps.iter().enumerate() {
            let target = self.get(step, sl, pl, cl);
            let next_pl_skip = if info.is_last_in_prop {
                self.prop_cap
            } else {
                pl
            };
            let skip_val = self.get(step + 1, sl, next_pl_skip, cl);
            if sl > 0 && pl > 0 && skip_val < target - 1e-12 {
                let next_pl_pick = if info.is_last_in_prop {
                    self.prop_cap
                } else {
                    pl - 1
                };
                let mut best_opt: Option<&Choice> = None;
                let mut best_val = f64::NEG_INFINITY;
                for opt in &info.options {
                    let oc = opt.cost as usize;
                    if oc <= cl {
                        let v = card_val(opt).max(0.);
                        let total = v + self.get(step + 1, sl - 1, next_pl_pick, cl - oc);
                        if total > best_val {
                            best_val = total;
                            best_opt = Some(opt);
                        }
                    }
                }
                if let Some(opt) = best_opt {
                    out = out.merged(opt);
                    sl -= 1;
                    cl -= opt.cost as usize;
                    pl = next_pl_pick;
                    continue;
                }
            }
            pl = next_pl_skip;
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum CollectionPlacement {
    Primary,
    Secondary,
    SpeciesMatch,
    Automatic,
}

struct ColOption {
    id: Id,
    placement: CollectionPlacement,
    retained: usize,
    base_effects: Effects,
    standalone: Effects,
    procs: Vec<(Id, Vec<f64>)>,
}

#[derive(Clone)]
struct ColState {
    choice: Choice,
    base_effects: Effects,
    proc_groups: Vec<(Id, Vec<f64>)>,
}

fn col_insert(
    ctx: &Context,
    table: &mut BTreeMap<(usize, u16, Vec<(Id, Vec<u64>)>), Vec<ColState>>,
    next: ColState,
) {
    let mask = rep_mask(&next.choice.effects, &ctx.col_relevant);
    let sig: Vec<(Id, Vec<u64>)> = next
        .proc_groups
        .iter()
        .map(|(g, vec)| {
            (
                *g,
                vec.iter()
                    .map(|&v| if v == 0. { 0.0_f64.to_bits() } else { v.to_bits() })
                    .collect(),
            )
        })
        .collect();
    let front = table
        .entry((next.choice.ids.len(), mask, sig))
        .or_default();
    let sep = ctx.input.mode.separate_collections;
    if front
        .iter()
        .any(|old| ctx.dominates(&old.choice, &next.choice, &ctx.col_relevant, sep))
    {
        return;
    }
    front.retain(|old| !ctx.dominates(&next.choice, &old.choice, &ctx.col_relevant, sep));
    front.push(next);
}

fn finalize_col_state(
    state: &mut ColState,
    step: usize,
    last_use: &BTreeMap<Id, usize>,
    proc_stats: &[usize],
) {
    let mut kept = Vec::with_capacity(state.proc_groups.len());
    for (g, vec) in state.proc_groups.drain(..) {
        if last_use[&g] <= step {
            for (k, &stat_idx) in proc_stats.iter().enumerate() {
                state.base_effects.additive[stat_idx] += vec[k];
            }
        } else {
            kept.push((g, vec));
        }
    }
    state.proc_groups = kept;
    state.choice.effects = state.base_effects.clone();
    for (_, vec) in &state.proc_groups {
        for (k, &stat_idx) in proc_stats.iter().enumerate() {
            state.choice.effects.additive[stat_idx] += vec[k];
        }
    }
}

fn merge_col_state(
    state: &ColState,
    opt: &ColOption,
    step: usize,
    last_use: &BTreeMap<Id, usize>,
    proc_stats: &[usize],
) -> ColState {
    let mut ids = state.choice.ids.clone();
    ids.push(opt.id);
    ids.sort_unstable();
    let mut base_effects = state.base_effects.merged(&opt.base_effects);
    let mut new_groups = Vec::new();
    let (mut i, mut j) = (0, 0);
    let a = &state.proc_groups;
    let b = &opt.procs;
    while i < a.len() || j < b.len() {
        let (g, vec) = match (a.get(i), b.get(j)) {
            (Some((ga, va)), Some((gb, vb))) if ga == gb => {
                i += 1;
                j += 1;
                let merged: Vec<f64> = va.iter().zip(vb).map(|(x, y)| x.min(*y)).collect();
                (*ga, merged)
            }
            (Some((ga, va)), Some((gb, _))) if ga < gb => {
                i += 1;
                (*ga, va.clone())
            }
            (Some((ga, va)), None) => {
                i += 1;
                (*ga, va.clone())
            }
            (_, Some((gb, vb))) => {
                j += 1;
                (*gb, vb.clone())
            }
            _ => unreachable!(),
        };
        if last_use[&g] <= step {
            for (k, &stat_idx) in proc_stats.iter().enumerate() {
                base_effects.additive[stat_idx] += vec[k];
            }
        } else {
            new_groups.push((g, vec));
        }
    }
    let mut effects = base_effects.clone();
    for (_, vec) in &new_groups {
        for (k, &stat_idx) in proc_stats.iter().enumerate() {
            effects.additive[stat_idx] += vec[k];
        }
    }
    ColState {
        choice: Choice {
            ids,
            cost: 0,
            retained: state.choice.retained + opt.retained,
            effects,
        },
        base_effects,
        proc_groups: new_groups,
    }
}

fn collapse_by_mask(ctx: &Context, choices: Vec<Choice>) -> Vec<Choice> {
    let mut collapsed: BTreeMap<u16, Vec<Choice>> = BTreeMap::new();
    for c in choices {
        let mask = rep_mask(&c.effects, &ctx.relevant);
        let front = collapsed.entry(mask).or_default();
        if front
            .iter()
            .any(|old| ctx.dominates(old, &c, &ctx.relevant, false))
        {
            continue;
        }
        front.retain(|old| !ctx.dominates(&c, old, &ctx.relevant, false));
        front.push(c);
    }
    collapsed.into_values().flatten().collect()
}

fn prepare_collections(
    input: &Input,
    col_relevant: &[usize],
    relevant: &[usize],
) -> (Vec<ColOption>, bool, Vec<usize>) {
    let unlocked = unlocked_collections(input.catalog, input.owned);
    if !input.manage {
        let fixed: Vec<_> = unlocked
            .iter()
            .filter(|(id, _)| input.active.contains(id))
            .map(|(&id, ps)| (id, ps.as_slice()))
            .collect();
        let choice = collection(input, &fixed);
        let passives: Vec<_> = fixed.iter().flat_map(|(_, ps)| ps.iter().copied()).collect();
        let mut neg = relevant.iter().any(|&i| {
            choice.effects.additive[i] < 0.
                || choice.effects.replacement[i].is_some_and(|(lo, hi)| lo < 0. || hi < 0.)
        });
        for abn_id in proc_groups_from_passives(input, &passives)
            .into_values()
            .flatten()
        {
            for &stat_idx in relevant.iter().filter(|&&s| s < 12) {
                if proc_stat_sum(input.catalog, abn_id, STATS[stat_idx], input.mode.healer_support)
                    < 0.
                {
                    neg = true;
                }
            }
        }
        return (
            vec![ColOption {
                id: 0,
                placement: CollectionPlacement::Automatic,
                retained: choice.retained,
                base_effects: choice.effects.clone(),
                standalone: choice.effects,
                procs: Vec::new(),
            }],
            neg,
            Vec::new(),
        );
    }

    let proc_stats: Vec<usize> = col_relevant.iter().copied().filter(|&s| s < 12).collect();
    struct RawCol {
        id: Id,
        placement: CollectionPlacement,
        retained: usize,
        base_effects: Effects,
        groups: BTreeMap<Id, Vec<f64>>,
        has_negative: bool,
    }
    let mut raws = Vec::with_capacity(unlocked.len());
    let mut group_touches_col_relevant = BTreeSet::<Id>::new();

    for (&id, passives) in &unlocked {
        let placement = input.collection_placement(id, passives);
        let base_effects = Effects::from_passives(
            input.catalog,
            passives,
            input.npc,
            input.species,
            input.mode.healer_support,
        );
        let mut neg = relevant.iter().any(|&i| {
            base_effects.additive[i] < 0.
                || base_effects.replacement[i].is_some_and(|(lo, hi)| lo < 0. || hi < 0.)
        });
        let group_abns = proc_groups_from_passives(input, passives);
        let mut groups = BTreeMap::<Id, Vec<f64>>::new();
        for (g, abn_ids) in group_abns {
            let mut mins = vec![f64::INFINITY; proc_stats.len()];
            for abn_id in abn_ids {
                for (k, &stat_idx) in proc_stats.iter().enumerate() {
                    let val = proc_stat_sum(
                        input.catalog,
                        abn_id,
                        STATS[stat_idx],
                        input.mode.healer_support,
                    );
                    if val != 0. {
                        group_touches_col_relevant.insert(g);
                    }
                    if val < 0. && relevant.contains(&stat_idx) {
                        neg = true;
                    }
                    if val < mins[k] {
                        mins[k] = val;
                    }
                }
            }
            groups.insert(g, mins);
        }

        let mut standalone = base_effects.clone();
        for vec in groups.values() {
            for (k, &stat_idx) in proc_stats.iter().enumerate() {
                standalone.additive[stat_idx] += vec[k];
            }
        }
        if placement == CollectionPlacement::Automatic
            && !input.active.contains(&id)
            && !has_positive(&standalone, col_relevant)
            && !has_positive(&base_effects, col_relevant)
        {
            continue;
        }
        raws.push(RawCol {
            id,
            placement,
            retained: usize::from(input.active.contains(&id)),
            base_effects,
            groups,
            has_negative: neg,
        });
    }

    let any_neg = raws.iter().any(|r| r.has_negative);
    let mut kept_options = Vec::with_capacity(raws.len());
    for raw in raws {
        let mut standalone = raw.base_effects.clone();
        let mut procs = Vec::new();
        for (g, vec) in raw.groups {
            if group_touches_col_relevant.contains(&g) {
                for (k, &stat_idx) in proc_stats.iter().enumerate() {
                    standalone.additive[stat_idx] += vec[k];
                }
                procs.push((g, vec));
            }
        }
        kept_options.push(ColOption {
            id: raw.id,
            placement: raw.placement,
            retained: raw.retained,
            base_effects: raw.base_effects,
            standalone,
            procs,
        });
    }
    (kept_options, any_neg, proc_stats)
}

fn col_top_k_suffix(
    options: &[ColOption],
    limit: usize,
    val_fn: impl Fn(&ColOption) -> f64,
) -> Vec<Vec<f64>> {
    let n = options.len();
    let mut suffix = vec![vec![0.; limit + 1]; n + 1];
    let mut top_vals = Vec::with_capacity(limit + 1);
    for idx in (0..n).rev() {
        let w = val_fn(&options[idx]).max(0.);
        if w > 0. {
            top_vals.push(w);
            top_vals.sort_by(|a, b| b.total_cmp(a));
            if top_vals.len() > limit {
                top_vals.truncate(limit);
            }
        }
        let mut acc = 0.;
        for k in 1..=limit {
            if let Some(&v) = top_vals.get(k - 1) {
                acc += v;
            }
            suffix[idx][k] = acc;
        }
    }
    suffix
}

fn run_collections(
    ctx: &Context,
    mut options: Vec<ColOption>,
    proc_stats: &[usize],
    deck_score_ub: Option<f64>,
    deck_mdef_ub: Option<f64>,
    max_deck_rep: &Values,
    seed_decks: &[Choice],
) -> Result<Vec<Choice>> {
    if !ctx.input.manage {
        return Ok(options
            .into_iter()
            .next()
            .map_or_else(|| vec![Choice::default()], |opt| {
                vec![Choice {
                    ids: Vec::new(),
                    cost: 0,
                    retained: opt.retained,
                    effects: opt.standalone,
                }]
            }));
    }
    let mut limit = ctx.input.limits.combinations;
    if limit == 0 || options.is_empty() {
        return Ok(vec![Choice::default()]);
    }

    let col_pos_stat = |opt: &ColOption, stat: usize| -> f64 {
        let base = opt.base_effects.additive[stat].max(0.);
        let proc_pos: f64 = proc_stats
            .iter()
            .position(|&s| s == stat)
            .map_or(0., |k| opt.procs.iter().map(|(_, v)| v[k].max(0.)).sum());
        base + proc_pos
    };

    let col_add_weight = |opt: &ColOption| -> f64 {
        if let Some(w) = &ctx.weights {
            ctx.relevant
                .iter()
                .map(|&i| w[i] * opt.standalone.additive[i])
                .sum()
        } else if ctx.input.mode.separate_collections {
            let cm0 = ctx.input.mode.collection_metrics[0]
                .expect("separate_collections requires collection_metrics[0]")
                as usize;
            col_pos_stat(opt, cm0)
        } else if ctx.input.model.is_none() {
            col_pos_stat(opt, ctx.primary)
        } else {
            0.
        }
    };
    let col_sort_rank = |opt: &ColOption| -> (f64, f64) {
        if ctx.input.mode.separate_collections {
            let cm0 = ctx.input.mode.collection_metrics[0].unwrap() as usize;
            let cm1 = ctx.input.mode.collection_metrics[1]
                .map_or(0., |s| opt.standalone.value(s as usize));
            (opt.standalone.value(cm0), cm1)
        } else {
            ctx.card_rank(&opt.standalone)
        }
    };
    options.sort_by(|a, b| {
        let ra = col_sort_rank(a);
        let rb = col_sort_rank(b);
        a.placement
            .cmp(&b.placement)
            .then_with(|| rb.0.total_cmp(&ra.0))
            .then_with(|| rb.1.total_cmp(&ra.1))
            .then_with(|| a.id.cmp(&b.id))
    });
    let pinned_count = options
        .iter()
        .take_while(|opt| opt.placement <= CollectionPlacement::Secondary)
        .count();
    let first_optional = pinned_count.min(limit);
    let match_end = pinned_count
        + options[pinned_count..]
            .iter()
            .take_while(|opt| opt.placement == CollectionPlacement::SpeciesMatch)
            .count();
    let require_match = match_end > pinned_count && limit > pinned_count;
    if (ctx.input.match_boss_species() && match_end == pinned_count)
        || (ctx.input.no_species_effect().is_some()
            && !options[..pinned_count]
                .iter()
                .any(|opt| opt.placement == CollectionPlacement::Secondary))
    {
        limit = first_optional;
    }

    let n = options.len();
    let mut last_use = BTreeMap::<Id, usize>::new();
    for (idx, opt) in options.iter().enumerate() {
        for &(g, _) in &opt.procs {
            last_use.insert(g, idx);
        }
    }

    // Precompute exact suffix upper bounds over remaining collections.
    let suffix_add_ub = col_top_k_suffix(&options, limit, col_add_weight);
    let suffix_mdef_ub = if ctx.input.mode.healer_support && ctx.input.model.is_some() {
        let mdef = Stat::MagicalDefense as usize;
        Some(col_top_k_suffix(&options, limit, |opt| col_pos_stat(opt, mdef)))
    } else {
        None
    };
    let mut suffix_max_rep = vec![[f64::NEG_INFINITY; STATS.len()]; n + 1];
    for idx in (0..n).rev() {
        suffix_max_rep[idx] = suffix_max_rep[idx + 1];
        for &i in &ctx.col_relevant {
            if let Some((lo, _)) = options[idx].standalone.replacement[i] {
                suffix_max_rep[idx][i] = suffix_max_rep[idx][i].max(lo);
            }
        }
    }

    let mut initial = ColState {
        choice: Choice::default(),
        base_effects: Effects::default(),
        proc_groups: Vec::new(),
    };
    for (idx, opt) in options[..first_optional].iter().enumerate() {
        initial = merge_col_state(&initial, opt, idx, &last_use, proc_stats);
    }
    let optional = || options.iter().enumerate().skip(first_optional);
    // Seed pruning with a legal selection when a species match is required.
    let seed = if require_match {
        merge_col_state(
            &initial,
            &options[first_optional],
            first_optional,
            &last_use,
            proc_stats,
        )
    } else {
        initial.clone()
    };
    let seed_options = || optional().skip(usize::from(require_match));
    let mut incumbent = Incumbent::from_pair(ctx, &seed_decks[0], &seed.choice);
    let mut best_cm0: f64 = 0.;
    if !ctx.input.mode.separate_collections {
        // Seed incumbent from top-ranked legal collections & active collections.
        let mut active_state = seed.clone();
        let mut greedy_state = seed.clone();
        for (idx, opt) in seed_options() {
            if opt.retained > 0 && active_state.choice.ids.len() < limit {
                active_state = merge_col_state(&active_state, opt, idx, &last_use, proc_stats);
            }
            let r = col_sort_rank(opt);
            if greedy_state.choice.ids.len() < limit && (r.0 > 0. || r.1 > 0.) {
                greedy_state = merge_col_state(&greedy_state, opt, idx, &last_use, proc_stats);
            }
        }
        for seed_col in [&seed.choice, &active_state.choice, &greedy_state.choice] {
            for deck in seed_decks {
                incumbent.update(ctx, deck, seed_col);
            }
        }
    } else {
        let cm0 = ctx.input.mode.collection_metrics[0].unwrap() as usize;
        let mut greedy = seed;
        best_cm0 = greedy.choice.effects.value(cm0);
        for (idx, opt) in seed_options() {
            if greedy.choice.ids.len() < limit && col_sort_rank(opt).0 > 0. {
                greedy = merge_col_state(&greedy, opt, idx, &last_use, proc_stats);
                best_cm0 = best_cm0.max(greedy.choice.effects.value(cm0));
            }
        }
    }

    let can_ub_prune = if ctx.input.mode.separate_collections {
        true
    } else if ctx.input.model.is_some() {
        (ctx.safe && deck_score_ub.is_some())
            || (ctx.input.mode.healer_support && deck_mdef_ub.is_some())
    } else if ctx.input.mode.healer_support {
        deck_mdef_ub.is_some()
    } else {
        deck_score_ub.is_some()
    };

    let col_state_pruned =
        |effects: &Effects, step: usize, k_left: usize, best_cm0: f64, inc: &Incumbent| -> bool {
            if !can_ub_prune {
                return false;
            }
            if ctx.input.mode.separate_collections {
                let cm0 = ctx.input.mode.collection_metrics[0].unwrap() as usize;
                let rep = if let Some((lo, _)) = effects.replacement[cm0] {
                    lo
                } else if k_left > 0 {
                    suffix_max_rep[step][cm0].max(0.)
                } else {
                    0.
                };
                let ub = effects.additive[cm0] + suffix_add_ub[step][k_left] + rep;
                return ub < best_cm0 - 10. * EPSILON;
            }
            let rep_cap_for = |stat: usize| -> f64 {
                if let Some((lo, _)) = effects.replacement[stat] {
                    lo
                } else {
                    let rem = if k_left > 0 {
                        suffix_max_rep[step][stat]
                    } else {
                        f64::NEG_INFINITY
                    };
                    rem.max(max_deck_rep[stat]).max(0.)
                }
            };
            if let Some(model) = ctx.input.model {
                let mdef_ub = if ctx.input.mode.healer_support {
                    deck_mdef_ub.and_then(|d_ub| {
                        let mdef = Stat::MagicalDefense as usize;
                        let col_ub = suffix_mdef_ub.as_ref()?[step][k_left];
                        Some(effects.additive[mdef] + col_ub + d_ub + rep_cap_for(mdef))
                    })
                } else {
                    None
                };
                let score_ub = if ctx.safe {
                    deck_score_ub.and_then(|d_ub| {
                        let mut b_cur = [0.; STATS.len()];
                        for &i in &ctx.relevant {
                            b_cur[i] = effects.additive[i] + rep_cap_for(i);
                        }
                        let base_score = model.score(&b_cur);
                        (base_score > 0. && base_score.is_finite()).then(|| {
                            let ln_ub = base_score.ln()
                                + suffix_add_ub[step][k_left]
                                + d_ub
                                + LOG_SLACK;
                            ln_ub.exp()
                        })
                    })
                } else {
                    None
                };
                inc.prunes(mdef_ub, score_ub, None)
            } else {
                let d_ub = if ctx.input.mode.healer_support {
                    deck_mdef_ub
                } else {
                    deck_score_ub
                };
                let Some(d_ub) = d_ub else {
                    return false;
                };
                let p = ctx.primary;
                let p_ub = effects.additive[p]
                    + suffix_add_ub[step][k_left]
                    + d_ub
                    + rep_cap_for(p);
                inc.prunes(None, None, Some(p_ub))
            }
        };

    let mut total = BTreeMap::new();
    col_insert(ctx, &mut total, initial);

    for (idx, opt) in optional() {
        let mut next = BTreeMap::new();
        for bucket in total.into_values() {
            for state in bucket {
                let k_left = limit - state.choice.ids.len();
                if col_state_pruned(&state.choice.effects, idx, k_left, best_cm0, &incumbent) {
                    continue;
                }
                if k_left > 0 {
                    let cand = merge_col_state(&state, opt, idx, &last_use, proc_stats);
                    let cand_left = limit - cand.choice.ids.len();
                    if !col_state_pruned(
                        &cand.choice.effects,
                        idx + 1,
                        cand_left,
                        best_cm0,
                        &incumbent,
                    ) {
                        if ctx.input.mode.separate_collections {
                            let cm0 = ctx.input.mode.collection_metrics[0].unwrap() as usize;
                            let v = cand.choice.effects.value(cm0);
                            if v > best_cm0 {
                                best_cm0 = v;
                            }
                        } else {
                            for deck in seed_decks {
                                incumbent.update(ctx, deck, &cand.choice);
                            }
                        }
                        col_insert(ctx, &mut next, cand);
                    }
                }
                // After processing the species matches, every surviving set must contain one.
                if !require_match || idx + 1 != match_end || state.choice.ids.len() > pinned_count {
                    let mut skipped = state;
                    finalize_col_state(&mut skipped, idx, &last_use, proc_stats);
                    col_insert(ctx, &mut next, skipped);
                }
            }
        }
        let count: usize = next.values().map(Vec::len).sum();
        ensure!(count < MAX_CHOICES, "Too many legal collection sets");
        total = next;
    }

    let mut all: Vec<Choice> = total.into_values().flatten().map(|s| s.choice).collect();
    if ctx.input.mode.separate_collections {
        let best = all
            .iter()
            .max_by(|a, b| stat_cmp(&a.effects, &b.effects, &ctx.input.mode.collection_metrics))
            .map(|c| c.effects.clone())
            .unwrap_or_default();
        all.retain(|c| {
            stat_cmp(&c.effects, &best, &ctx.input.mode.collection_metrics) == Ordering::Equal
        });
    }

    Ok(collapse_by_mask(ctx, all))
}

fn deck_insert(
    ctx: &Context,
    table: &mut BTreeMap<(usize, usize, Id, u16), Vec<Choice>>,
    prop_used: usize,
    next: Choice,
) {
    let mask = rep_mask(&next.effects, &ctx.relevant);
    let front = table
        .entry((next.ids.len(), prop_used, next.cost, mask))
        .or_default();
    if front
        .iter()
        .any(|old| ctx.dominates(old, &next, &ctx.relevant, false))
    {
        return;
    }
    front.retain(|old| !ctx.dominates(&next, old, &ctx.relevant, false));
    front.push(next);
}

fn build_seed_decks(
    ctx: &Context,
    steps: &[DeckStep],
    equipped_deck: &Choice,
    score_table: Option<&DeckKnapsack>,
    mdef_table: Option<&DeckKnapsack>,
    collections: &[Choice],
) -> Vec<Choice> {
    let mut seeds = vec![Choice::default()];
    if !equipped_deck.ids.is_empty() {
        seeds.push(equipped_deck.clone());
    }
    if let Some(t) = mdef_table {
        let mdef = Stat::MagicalDefense as usize;
        seeds.push(t.recover(steps, |c| c.effects.additive[mdef].max(0.)));
    }
    if let Some(t) = score_table {
        seeds.push(t.recover(steps, |c| ctx.card_add_ub(&c.effects)));
    }

    // Greedy legal seed ranked by card_rank (handles replacements too).
    let prop_cap = ctx.input.limits.slots.min(ctx.input.limits.duplicates);
    let mut ranked: Vec<(usize, &Choice)> = steps
        .iter()
        .enumerate()
        .filter_map(|(step_idx, step)| {
            let best = step.options.iter().max_by(|a, b| {
                let ra = ctx.card_rank(&a.effects);
                let rb = ctx.card_rank(&b.effects);
                ra.0.total_cmp(&rb.0)
                    .then_with(|| ra.1.total_cmp(&rb.1))
                    .then_with(|| b.cost.cmp(&a.cost))
                    .then_with(|| b.ids.cmp(&a.ids))
            })?;
            Some((step_idx, best))
        })
        .collect();
    ranked.sort_by(|&(ia, a), &(ib, b)| {
        let ra = ctx.card_rank(&a.effects);
        let rb = ctx.card_rank(&b.effects);
        rb.0.total_cmp(&ra.0)
            .then_with(|| rb.1.total_cmp(&ra.1))
            .then_with(|| a.cost.cmp(&b.cost))
            .then_with(|| ia.cmp(&ib))
    });
    let mut prop_of_step = Vec::with_capacity(steps.len());
    let mut cur_prop = 0usize;
    for step in steps {
        prop_of_step.push(cur_prop);
        if step.is_last_in_prop {
            cur_prop += 1;
        }
    }
    let mut used_prop = vec![0usize; cur_prop + 1];
    let mut greedy = Choice::default();
    for (step_idx, opt) in ranked {
        let p = prop_of_step[step_idx];
        if greedy.ids.len() < ctx.input.limits.slots
            && used_prop[p] < prop_cap
            && opt.cost <= ctx.input.limits.cost - greedy.cost
        {
            greedy = greedy.merged(opt);
            used_prop[p] += 1;
        }
    }
    if !greedy.ids.is_empty() {
        seeds.push(greedy);
    }

    // Optional local-weights polishing pass on the best legal seed found so far.
    if ctx.safe && !ctx.input.mode.healer_support {
        if let Some(model) = ctx.input.model {
            let mut best_seed_bonus = [0.; STATS.len()];
            let mut best_seed_score = f64::NEG_INFINITY;
            for d in &seeds {
                for c in collections {
                    let b = d.effects.merged(&c.effects).values();
                    let s = model.score(&b);
                    if s > best_seed_score {
                        best_seed_score = s;
                        best_seed_bonus = b;
                    }
                }
            }
            if let Some(lw) = model.local_weights(&best_seed_bonus) {
                let local_val = |e: &Effects| -> f64 {
                    ctx.relevant.iter().map(|&i| lw[i] * e.additive[i]).sum()
                };
                if let Some(local_t) = DeckKnapsack::build(
                    steps,
                    ctx.input.limits.slots,
                    prop_cap,
                    ctx.input.limits.cost as usize,
                    MAX_UB_CELLS,
                    |c| local_val(&c.effects),
                ) {
                    seeds.push(local_t.recover(steps, |c| local_val(&c.effects)));
                }
            }
        }
    }
    seeds
}

fn run_decks(
    ctx: &Context,
    steps: &[DeckStep],
    collections: &[Choice],
    score_table: Option<&DeckKnapsack>,
    mdef_table: Option<&DeckKnapsack>,
    mut incumbent: Incumbent,
) -> Result<Vec<Choice>> {
    let slots = ctx.input.limits.slots;
    let prop_cap = slots.min(ctx.input.limits.duplicates);
    if steps.is_empty() || slots == 0 || prop_cap == 0 {
        return Ok(vec![Choice::default()]);
    }
    let num_steps = steps.len();
    let mut suffix_max_rep = vec![[f64::NEG_INFINITY; STATS.len()]; num_steps + 1];
    let mut min_rep_cost = vec![[Id::MAX; STATS.len()]; num_steps + 1];
    for step in (0..num_steps).rev() {
        suffix_max_rep[step] = suffix_max_rep[step + 1];
        min_rep_cost[step] = min_rep_cost[step + 1];
        for opt in &steps[step].options {
            for &i in &ctx.relevant {
                if let Some((lo, _)) = opt.effects.replacement[i] {
                    suffix_max_rep[step][i] = suffix_max_rep[step][i].max(lo);
                    min_rep_cost[step][i] = min_rep_cost[step][i].min(opt.cost);
                }
            }
        }
    }

    let mut max_col_add = [f64::NEG_INFINITY; STATS.len()];
    let mut max_col_rep = [f64::NEG_INFINITY; STATS.len()];
    let mut any_col_no_rep = [false; STATS.len()];
    for col in collections {
        for &i in &ctx.relevant {
            max_col_add[i] = max_col_add[i].max(col.effects.additive[i]);
            if let Some((lo, _)) = col.effects.replacement[i] {
                max_col_rep[i] = max_col_rep[i].max(lo);
            } else {
                any_col_no_rep[i] = true;
            }
        }
    }
    let col_add_ub: f64 = if let Some(w) = &ctx.weights {
        collections
            .iter()
            .map(|c| ctx.relevant.iter().map(|&i| w[i] * c.effects.additive[i]).sum())
            .fold(f64::NEG_INFINITY, f64::max)
    } else {
        max_col_add[ctx.primary]
    };
    let col_mdef_ub = max_col_add[Stat::MagicalDefense as usize];

    let deck_state_pruned = |effects: &Effects,
                             step: usize,
                             sl: usize,
                             pl: usize,
                             cl: Id,
                             inc: &Incumbent|
     -> bool {
        let rep_cap_for = |i: usize| -> f64 {
            if let Some((lo, _)) = effects.replacement[i] {
                return lo;
            }
            let can_rem = sl > 0 && cl >= min_rep_cost[step][i];
            let rem = if can_rem {
                suffix_max_rep[step][i]
            } else {
                f64::NEG_INFINITY
            };
            let mut cap = rem.max(max_col_rep[i]);
            if any_col_no_rep[i] {
                cap = cap.max(0.);
            }
            if !cap.is_finite() {
                0.
            } else {
                cap
            }
        };
        if let Some(model) = ctx.input.model {
            let mdef_ub = if ctx.input.mode.healer_support {
                mdef_table.map(|t| {
                    let mdef = Stat::MagicalDefense as usize;
                    effects.additive[mdef]
                        + t.get(step, sl, pl, cl as usize)
                        + col_mdef_ub
                        + rep_cap_for(mdef)
                })
            } else {
                None
            };
            let score_ub = if ctx.safe {
                score_table.and_then(|t| {
                    let mut b_cur = [0.; STATS.len()];
                    for &i in &ctx.relevant {
                        b_cur[i] = effects.additive[i] + rep_cap_for(i);
                    }
                    let base_score = model.score(&b_cur);
                    (base_score > 0. && base_score.is_finite()).then(|| {
                        let ln_ub = base_score.ln()
                            + t.get(step, sl, pl, cl as usize)
                            + col_add_ub
                            + LOG_SLACK;
                        ln_ub.exp()
                    })
                })
            } else {
                None
            };
            inc.prunes(mdef_ub, score_ub, None)
        } else {
            let Some(t) = score_table.or(mdef_table) else {
                return false;
            };
            let p = ctx.primary;
            let p_ub = effects.additive[p]
                + t.get(step, sl, pl, cl as usize)
                + col_add_ub
                + rep_cap_for(p);
            inc.prunes(None, None, Some(p_ub))
        }
    };

    let empty_col = Choice::default();
    let best_col = collections
        .iter()
        .max_by(|a, b| {
            let ra = ctx.card_rank(&a.effects);
            let rb = ctx.card_rank(&b.effects);
            ra.0.total_cmp(&rb.0).then_with(|| ra.1.total_cmp(&rb.1))
        })
        .unwrap_or(&empty_col);

    let mut total: BTreeMap<(usize, usize, Id, u16), Vec<Choice>> =
        BTreeMap::from([((0, 0, 0, 0), vec![Choice::default()])]);

    for (step, info) in steps.iter().enumerate() {
        let mut next = BTreeMap::new();
        for ((slots_used, prop_used, cost_used, _), bucket) in total {
            let sl = slots - slots_used;
            let pl = prop_cap - prop_used;
            let cl = ctx.input.limits.cost - cost_used;
            let next_prop_skip = if info.is_last_in_prop { 0 } else { prop_used };
            for state in bucket {
                if deck_state_pruned(&state.effects, step, sl, pl, cl, &incumbent) {
                    continue;
                }
                if sl > 0 && pl > 0 {
                    let next_prop_pick = if info.is_last_in_prop {
                        0
                    } else {
                        prop_used + 1
                    };
                    let next_pl_pick = prop_cap - next_prop_pick;
                    for opt in &info.options {
                        if opt.cost <= cl {
                            let cand = state.merged(opt);
                            if deck_state_pruned(
                                &cand.effects,
                                step + 1,
                                sl - 1,
                                next_pl_pick,
                                cl - opt.cost,
                                &incumbent,
                            ) {
                                continue;
                            }
                            if step + 1 == num_steps || collections.len() <= 8 {
                                for col in collections {
                                    incumbent.update(ctx, &cand, col);
                                }
                            } else {
                                incumbent.update(ctx, &cand, best_col);
                            }
                            deck_insert(ctx, &mut next, next_prop_pick, cand);
                        }
                    }
                }
                deck_insert(ctx, &mut next, next_prop_skip, state);
            }
        }
        let count: usize = next.values().map(Vec::len).sum();
        ensure!(count < MAX_CHOICES, "Too many legal card sets");
        total = next;
    }

    Ok(collapse_by_mask(
        ctx,
        total.into_values().flatten().collect(),
    ))
}

pub(super) fn plan(input: Input) -> Result<Plan> {
    let (model, metrics) = (input.model, &input.mode.metrics);
    let mut relevant_set: BTreeSet<_> = metrics.iter().flatten().map(|&s| s as usize).collect();
    if input.mode.healer_support {
        relevant_set.insert(Stat::MagicalDefense as usize);
    }
    if let Some(model) = model {
        relevant_set.extend(model.relevant_stats().into_iter().map(|s| s as usize));
    }
    let relevant: Vec<_> = relevant_set.iter().copied().collect();
    let mut col_relevant_set = relevant_set;
    if input.mode.separate_collections {
        col_relevant_set.extend(
            input
                .mode
                .collection_metrics
                .iter()
                .flatten()
                .map(|&s| s as usize),
        );
    }
    let col_relevant: Vec<_> = col_relevant_set.into_iter().collect();
    let primary = metrics[0].expect("Class or configured priority");

    // 1. Collect candidate cards grouped by (property, category), plus check legal equipped deck.
    let mut groups = BTreeMap::<Id, BTreeMap<Id, Vec<Choice>>>::new();
    let mut card_has_negative = false;
    let equipped_deck = if input.manage_cards {
        let mut equipped_cards = Vec::new();
        let mut equipped_prop_counts = BTreeMap::<Id, usize>::new();
        let mut equipped_cats = BTreeSet::<(Id, Id)>::new();
        let mut equipped_cost: Option<Id> = Some(0);
        let mut equipped_legal = true;

        for (&id, &count) in input.owned {
            let Some(card) = input
                .catalog
                .cards
                .get(&id)
                .filter(|card| count == card.activation && card.cost <= input.limits.cost)
            else {
                if input.equipped.contains(&id) {
                    equipped_legal = false;
                }
                continue;
            };
            let effects = Effects::from_passives(
                input.catalog,
                &card.passives,
                input.npc,
                input.species,
                input.mode.healer_support,
            );
            if input.equipped.contains(&id) {
                equipped_cost = equipped_cost.and_then(|c| c.checked_add(card.cost));
                *equipped_prop_counts.entry(card.property).or_default() += 1;
                if !equipped_cats.insert((card.property, card.category)) {
                    equipped_legal = false;
                }
                equipped_cards.push((id, card.cost, effects.clone()));
            }
            if input.mode.healer_support
                && input.model.is_none()
                && effects.additive[Stat::MagicalDefense as usize] <= 0.
            {
                continue;
            }
            if !input.equipped.contains(&id)
                && !relevant.iter().any(|&i| {
                    effects.additive[i] > 0. || effects.replacement[i].is_some_and(|p| p.0 > 0.)
                })
            {
                continue;
            }
            if relevant.iter().any(|&i| {
                effects.additive[i] < 0.
                    || effects.replacement[i].is_some_and(|(lo, hi)| lo < 0. || hi < 0.)
            }) {
                card_has_negative = true;
            }
            groups
                .entry(card.property)
                .or_default()
                .entry(card.category)
                .or_default()
                .push(Choice {
                    ids: vec![id],
                    cost: card.cost,
                    retained: usize::from(input.equipped.contains(&id)),
                    effects,
                });
        }
        for &id in input.equipped {
            if !input.owned.contains_key(&id) {
                equipped_legal = false;
            }
        }
        if equipped_legal
            && equipped_cards.len() <= input.limits.slots
            && equipped_cost.is_some_and(|c| c <= input.limits.cost)
            && equipped_prop_counts
                .values()
                .all(|&n| n <= input.limits.duplicates)
            && (!input.mode.healer_support
                || input.model.is_some()
                || equipped_cards
                    .iter()
                    .all(|(_, _, e)| e.additive[Stat::MagicalDefense as usize] > 0.))
        {
            let mut d = Choice::default();
            for (id, cost, e) in equipped_cards {
                d = d.merged(&Choice {
                    ids: vec![id],
                    cost,
                    retained: 1,
                    effects: e,
                });
            }
            d
        } else {
            Choice::default()
        }
    } else {
        // Hold the player's currently equipped main deck fixed and evaluate its exact effects.
        let mut fixed = Choice::default();
        for &id in input.equipped {
            let Some(card) = input.catalog.cards.get(&id) else {
                continue;
            };
            let effects = Effects::from_passives(
                input.catalog,
                &card.passives,
                input.npc,
                input.species,
                input.mode.healer_support,
            );
            if relevant.iter().any(|&i| {
                effects.additive[i] < 0.
                    || effects.replacement[i].is_some_and(|(lo, hi)| lo < 0. || hi < 0.)
            }) {
                card_has_negative = true;
            }
            fixed = fixed.merged(&Choice {
                ids: vec![id],
                cost: card.cost,
                retained: 1,
                effects,
            });
        }
        fixed
    };

    // 2. Prepare collections & check negative stats across cards and collections.
    let (col_options, col_has_negative, proc_stats) =
        prepare_collections(&input, &col_relevant, &relevant);
    let collection_order: BTreeMap<_, _> = col_options
        .iter()
        .filter(|opt| opt.placement != CollectionPlacement::Automatic)
        .map(|opt| (opt.id, opt.placement))
        .collect();
    let any_negative = card_has_negative || col_has_negative;

    // 3. Compute safe upper-bound linear weights & strict thresholds if model.is_some() && !any_negative.
    let prop_cap = input.limits.slots.min(input.limits.duplicates);
    let mut weights = None;
    let mut thresholds = [None; STATS.len()];
    let mut safe = false;
    if let Some(model) = model {
        if !any_negative {
            let mut max_bonus = [0.; STATS.len()];
            for &i in &relevant {
                let (deck_add, deck_rep) = if input.manage_cards {
                    let mut per_prop = Vec::with_capacity(groups.len());
                    for categories in groups.values() {
                        let mut cat_maxes: Vec<f64> = categories
                            .values()
                            .map(|cards| {
                                cards
                                    .iter()
                                    .map(|c| c.effects.additive[i])
                                    .fold(0.0_f64, f64::max)
                            })
                            .filter(|&v| v > 0.)
                            .collect();
                        cat_maxes.sort_by(|a, b| b.total_cmp(a));
                        cat_maxes.truncate(prop_cap);
                        per_prop.extend(cat_maxes);
                    }
                    per_prop.sort_by(|a, b| b.total_cmp(a));
                    let add: f64 = per_prop.into_iter().take(input.limits.slots).sum();
                    let rep = groups
                        .values()
                        .flat_map(|cats| cats.values())
                        .flatten()
                        .filter_map(|c| c.effects.replacement[i].map(|p| p.0))
                        .fold(0.0_f64, f64::max);
                    (add, rep)
                } else {
                    (
                        equipped_deck.effects.additive[i].max(0.),
                        equipped_deck.effects.replacement[i]
                            .map_or(0., |p| p.0.max(0.)),
                    )
                };

                let col_add: f64 = if input.manage {
                    let mut cols: Vec<f64> = col_options
                        .iter()
                        .map(|c| c.standalone.additive[i].max(0.))
                        .filter(|&v| v > 0.)
                        .collect();
                    cols.sort_by(|a, b| b.total_cmp(a));
                    cols.into_iter().take(input.limits.combinations).sum()
                } else {
                    col_options
                        .first()
                        .map_or(0., |c| c.standalone.additive[i].max(0.))
                };

                let col_rep = col_options
                    .iter()
                    .filter_map(|c| c.standalone.replacement[i].map(|p| p.0))
                    .fold(0.0_f64, f64::max);
                let mut total = deck_add + col_add + deck_rep.max(col_rep);
                if i == Stat::HitDamage as usize {
                    total += 1e-4;
                }
                max_bonus[i] = total;
            }
            if let Some(w) = model.linear_upper_weights(&max_bonus) {
                weights = Some(w);
                thresholds = model.strict_thresholds(&max_bonus);
                safe = true;
            }
        }
    }

    let ctx = Context {
        input: &input,
        relevant,
        col_relevant,
        primary: primary as usize,
        weights,
        thresholds,
        safe,
    };

    let (decks, collections) = if !input.manage_cards {
        let deck_mdef_ub = input
            .mode
            .healer_support
            .then(|| equipped_deck.effects.additive[Stat::MagicalDefense as usize]);
        let deck_score_ub = if input.model.is_some() {
            ctx.safe.then(|| ctx.card_add_ub(&equipped_deck.effects))
        } else if !input.mode.healer_support {
            Some(equipped_deck.effects.additive[ctx.primary])
        } else {
            None
        };
        let mut max_deck_rep = [f64::NEG_INFINITY; STATS.len()];
        for &i in &ctx.relevant {
            if let Some((lo, _)) = equipped_deck.effects.replacement[i] {
                max_deck_rep[i] = lo;
            }
        }
        let initial_seeds = vec![equipped_deck.clone()];
        let collections = run_collections(
            &ctx,
            col_options,
            &proc_stats,
            deck_score_ub,
            deck_mdef_ub,
            &max_deck_rep,
            &initial_seeds,
        )?;
        (initial_seeds, collections)
    } else {
        // 4. Pre-prune cards within each (property, category) and order properties/categories.
        let mut prop_entries: Vec<(Id, (f64, f64), Vec<(Id, (f64, f64), Vec<Choice>)>)> =
            Vec::new();
        for (&prop_id, categories) in &groups {
            let mut cat_entries = Vec::new();
            for (&cat_id, raw_cards) in categories {
                let mut sorted = raw_cards.clone();
                sorted.sort_by(|a, b| a.cost.cmp(&b.cost).then_with(|| a.ids.cmp(&b.ids)));
                let mut kept: Vec<Choice> = Vec::new();
                for card in sorted {
                    let mask = rep_mask(&card.effects, &ctx.relevant);
                    if kept.iter().any(|old| {
                        old.cost <= card.cost
                            && rep_mask(&old.effects, &ctx.relevant) == mask
                            && ctx.dominates(old, &card, &ctx.relevant, false)
                    }) {
                        continue;
                    }
                    kept.retain(|old| {
                        !(card.cost <= old.cost
                            && rep_mask(&old.effects, &ctx.relevant) == mask
                            && ctx.dominates(&card, old, &ctx.relevant, false))
                    });
                    kept.push(card);
                }
                if !kept.is_empty() {
                    let cat_rank = kept
                        .iter()
                        .map(|c| ctx.card_rank(&c.effects))
                        .max_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)))
                        .unwrap_or((0., 0.));
                    cat_entries.push((cat_id, cat_rank, kept));
                }
            }
            if !cat_entries.is_empty() {
                cat_entries.sort_by(|a, b| {
                    b.1 .0
                        .total_cmp(&a.1 .0)
                        .then_with(|| b.1 .1.total_cmp(&a.1 .1))
                        .then_with(|| a.0.cmp(&b.0))
                });
                let prop_rank = cat_entries[0].1;
                prop_entries.push((prop_id, prop_rank, cat_entries));
            }
        }
        prop_entries.sort_by(|a, b| {
            b.1 .0
                .total_cmp(&a.1 .0)
                .then_with(|| b.1 .1.total_cmp(&a.1 .1))
                .then_with(|| a.0.cmp(&b.0))
        });

        let mut steps = Vec::new();
        for (_, _, cat_entries) in prop_entries {
            let len = cat_entries.len();
            for (i, (_, _, options)) in cat_entries.into_iter().enumerate() {
                steps.push(DeckStep {
                    options,
                    is_last_in_prop: i + 1 == len,
                });
            }
        }

        // 5. Build 1D suffix knapsack UB table(s) for decks.
        let cost_cap = input.limits.cost as usize;
        let mdef_table = if input.mode.healer_support {
            let mdef = Stat::MagicalDefense as usize;
            DeckKnapsack::build(
                &steps,
                input.limits.slots,
                prop_cap,
                cost_cap,
                MAX_UB_CELLS,
                |c| c.effects.additive[mdef].max(0.),
            )
        } else {
            None
        };
        let score_table = if input.model.is_some() {
            if ctx.safe {
                let remaining_cap = if mdef_table.is_some() {
                    MAX_UB_CELLS / 2
                } else {
                    MAX_UB_CELLS
                };
                DeckKnapsack::build(
                    &steps,
                    input.limits.slots,
                    prop_cap,
                    cost_cap,
                    remaining_cap,
                    |c| ctx.card_add_ub(&c.effects),
                )
            } else {
                None
            }
        } else if !input.mode.healer_support {
            DeckKnapsack::build(
                &steps,
                input.limits.slots,
                prop_cap,
                cost_cap,
                MAX_UB_CELLS,
                |c| ctx.card_add_ub(&c.effects),
            )
        } else {
            None
        };

        let deck_score_ub = score_table
            .as_ref()
            .map(|t| t.get(0, input.limits.slots, prop_cap, cost_cap));
        let deck_mdef_ub = mdef_table
            .as_ref()
            .map(|t| t.get(0, input.limits.slots, prop_cap, cost_cap));

        let mut max_deck_rep = [f64::NEG_INFINITY; STATS.len()];
        for step in &steps {
            for opt in &step.options {
                for &i in &ctx.relevant {
                    if let Some((lo, _)) = opt.effects.replacement[i] {
                        max_deck_rep[i] = max_deck_rep[i].max(lo);
                    }
                }
            }
        }

        // 6. Seed decks & run exact pruned collections DP.
        let initial_seeds = build_seed_decks(
            &ctx,
            &steps,
            &equipped_deck,
            score_table.as_ref(),
            mdef_table.as_ref(),
            &[Choice::default()],
        );
        let collections = run_collections(
            &ctx,
            col_options,
            &proc_stats,
            deck_score_ub,
            deck_mdef_ub,
            &max_deck_rep,
            &initial_seeds,
        )?;

        // 7. Polish seed decks against exact surviving collections & run exact pruned decks DP.
        let full_seeds = build_seed_decks(
            &ctx,
            &steps,
            &equipped_deck,
            score_table.as_ref(),
            mdef_table.as_ref(),
            &collections,
        );
        let mut incumbent = Incumbent::from_pair(
            &ctx,
            &Choice::default(),
            collections.first().unwrap_or(&Choice::default()),
        );
        for d in &full_seeds {
            for c in &collections {
                incumbent.update(&ctx, d, c);
            }
        }

        let decks = run_decks(
            &ctx,
            &steps,
            &collections,
            score_table.as_ref(),
            mdef_table.as_ref(),
            incumbent,
        )?;
        (decks, collections)
    };

    // 8. Exact final pairing over collapsed Pareto sets.
    let mut best: Option<(Choice, Choice, Effects, f64)> = None;
    for deck in &decks {
        for collection in &collections {
            let combined = deck.effects.merged(&collection.effects);
            let score = model.map_or(0., |model| model.score(&combined.values()));
            let better = best
                .as_ref()
                .is_none_or(|(old_deck, old_collection, old, old_score)| {
                    let support = Stat::MagicalDefense as usize;
                    (if input.mode.healer_support {
                        score_cmp(combined.value(support), old.value(support))
                    } else {
                        Ordering::Equal
                    })
                    .then_with(|| score_cmp(score, *old_score))
                    .then_with(|| stat_cmp(&combined, old, metrics))
                    .then_with(|| {
                        (deck.retained + collection.retained)
                            .cmp(&(old_deck.retained + old_collection.retained))
                    })
                    .then_with(|| {
                        (old_deck.ids.len() + old_collection.ids.len())
                            .cmp(&(deck.ids.len() + collection.ids.len()))
                    })
                    .then_with(|| old_deck.cost.cmp(&deck.cost))
                    .then_with(|| deck.tie(old_deck))
                    .then_with(|| collection.tie(old_collection))
                        == Ordering::Greater
                });
            if better {
                best = Some((deck.clone(), collection.clone(), combined, score));
            }
        }
    }
    let (deck, mut collection, combined, score) =
        best.expect("Empty card and collection sets are always valid");
    collection.ids.sort_by_key(|id| {
        collection_order
            .get(id)
            .copied()
            .unwrap_or(CollectionPlacement::Automatic)
    });
    Ok(Plan {
        cards: input.manage_cards.then_some(deck.ids),
        collections: input.manage.then_some(collection.ids),
        primary,
        primary_gain: combined.value(primary as usize),
        damage_gain: model.and_then(|model| {
            let base = model.score(&[0.; STATS.len()]);
            (base > 0. && score.is_finite()).then_some(score / base - 1.)
        }),
        overlaps: combined
            .replacement
            .iter()
            .flatten()
            .any(|&(lo, hi)| lo != hi),
        healer: model.and_then(|model| model.healer.clone()),
    })
}
