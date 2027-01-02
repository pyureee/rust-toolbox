use super::{
    catalog::{Catalog, Id, Limits, Npc},
    config::Mode,
    damage::{Model, Stat, Values, EPSILON, STATS},
};
use anyhow::{ensure, Result};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicBool, Ordering as Memory},
};

/// How many of the most promising sets are followed, in a first and a second pass.
const WIDTHS: [usize; 2] = [200, 4_000];
/// Lines tried to find a good set, and how many of them are kept to rule out other sets.
const ROUNDS: usize = 16;
const LINES: usize = 3;
/// A logarithm of the damage this close to a limit needs no better limit.
const CLOSE: f64 = 2e-5;
/// Largest size of a table.
const MAX_CELLS: usize = 600_000;
/// Length of the fight that temporary bonuses are averaged over.
const FIGHT_SECONDS: usize = 210;

/// Expected share of a fight that a temporary bonus is up, with one hit a second that can
/// start it and the bonus ready at the first hit. Times are in milliseconds. Without a known
/// cooldown it starts only once.
pub(super) fn proc_uptime(
    probability: f64,
    crit_rate: f64,
    duration: f64,
    cooldown: Option<f64>,
) -> f64 {
    let chance = (probability * crit_rate).clamp(0., 1.);
    let active = duration / 1000.;
    if !(chance > 0. && active > 0.) {
        return 0.;
    }
    let fight = FIGHT_SECONDS as f64;
    // Seconds from one start to the next hit that can start it again.
    let wait = cooldown.map_or(fight, |ms| ms / 1000.).max(active).ceil() as usize;
    let mut ready = [0.; FIGHT_SECONDS];
    ready[0] = 1.;
    let mut up = 0.;
    for second in 0..FIGHT_SECONDS {
        let chances = ready[second];
        let starts = chances * chance;
        up += starts * active.min(fight - second as f64);
        if let Some(next) = ready.get_mut(second + 1) {
            *next += chances - starts;
        }
        if let Some(next) = ready.get_mut(second.saturating_add(wait)) {
            *next += starts;
        }
    }
    up / fight
}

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
    fn collection_placement(&self, id: Id) -> CollectionPlacement {
        if self.mode.fixed_collection_effect == Some(id) {
            CollectionPlacement::Primary
        } else if self.mode.secondary_collection_effect == Some(id) {
            CollectionPlacement::Secondary
        } else {
            CollectionPlacement::Automatic
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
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

pub(super) fn tie_priority_order(magical: bool) -> [Stat; 9] {
    if magical {
        [
            Stat::Power,
            Stat::MagicalAttack,
            Stat::PhysicalAttack,
            Stat::MagicalCrit,
            Stat::PhysicalCrit,
            Stat::MagicalPiercing,
            Stat::PhysicalPiercing,
            Stat::MagicalReduction,
            Stat::PhysicalReduction,
        ]
    } else {
        [
            Stat::Power,
            Stat::PhysicalAttack,
            Stat::MagicalAttack,
            Stat::PhysicalCrit,
            Stat::MagicalCrit,
            Stat::PhysicalPiercing,
            Stat::MagicalPiercing,
            Stat::PhysicalReduction,
            Stat::MagicalReduction,
        ]
    }
}

/// Tie-break order when two loadouts yield the same final damage:
/// Power > Amp > Crit Power > Piercing > Ignore (class-matching variant first).
fn tie_priority_cmp(a: &Effects, b: &Effects, magical: bool) -> Ordering {
    for stat in tie_priority_order(magical) {
        let cmp = score_cmp(a.value(stat as usize), b.value(stat as usize));
        if cmp != Ordering::Equal {
            return cmp;
        }
    }
    Ordering::Equal
}

/// Safe dominance check over tie-break stats: `a` may only prune `b` when it is
/// at least as good on every additive tie-break stat and shares identical
/// replacement lower bounds (since merging replacements takes `min`).
fn tie_dominates(a: &Effects, b: &Effects, magical: bool) -> bool {
    tie_priority_order(magical).into_iter().all(|stat| {
        let i = stat as usize;
        approx_ge(a.additive[i], b.additive[i], i)
            && match (a.replacement[i], b.replacement[i]) {
                (None, None) => true,
                (Some((alo, _)), Some((blo, _))) => (alo - blo).abs() <= EPSILON,
                _ => false,
            }
    })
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

/// What a temporary bonus adds on average. Healers want its full magic defense.
fn proc_stat_sum(input: &Input, abn_id: Id, uptime: f64, stat: Stat) -> f64 {
    let (types, share) = if input.mode.healer_support && stat == Stat::MagicalDefense {
        (&[1004][..], 1.)
    } else {
        (stat.types(), uptime)
    };
    let sum: f64 = input.catalog.abnormalities[&abn_id]
        .effects
        .iter()
        .filter(|(kind, _)| types.contains(kind))
        .map(|(_, amount)| amount)
        .sum();
    sum * share
}

/// Temporary bonuses that share a slot, each with its uptime.
fn proc_groups_from_passives(input: &Input, passives: &[Id]) -> BTreeMap<Id, Vec<(Id, f64)>> {
    let mut groups = BTreeMap::<Id, Vec<(Id, f64)>>::new();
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
                .push((
                    abn_id,
                    proc_uptime(p.probability, input.mode.crit_rate, buff.duration, p.cooldown),
                ));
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
                .map(|&(id, uptime)| proc_stat_sum(input, id, uptime, stat))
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

/// What a set is worth: for healers the magic defence, then the logarithm of the damage, or the
/// main bonus without a damage model.
type Worth = (f64, f64);
/// Magic defence this close is the same.
const SAME: f64 = 1e-6;

fn plus(a: Worth, b: Worth) -> Worth {
    (a.0 + b.0, a.1 + b.1)
}
fn ahead(a: Worth, b: Worth) -> bool {
    a.0 > b.0 + SAME || a.0 >= b.0 - SAME && a.1 > b.1
}
/// Not below either of them.
fn most(a: Worth, b: Worth) -> Worth {
    if a.0 > b.0 + SAME {
        a
    } else if b.0 > a.0 + SAME {
        b
    } else {
        (a.0.max(b.0), a.1.max(b.1))
    }
}

struct Context<'a> {
    input: &'a Input<'a>,
    relevant: Vec<usize>,
    primary: usize,
    thresholds: [Option<f64>; STATS.len()],
    stop: &'a AtomicBool,
}

impl Context<'_> {
    fn check_stop(&self) -> Result<()> {
        ensure!(!self.stop.load(Memory::Relaxed), "Selection replaced by a newer one");
        Ok(())
    }

    fn dominates(&self, a: &Choice, b: &Choice) -> bool {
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
            if !self.relevant.iter().all(|&i| {
                approx_ge(a.effects.additive[i], b.effects.additive[i], i)
                    && approx_ge(a.effects.rep_lo(i), b.effects.rep_lo(i), i)
            }) {
                return false;
            }
            if self.relevant.iter().any(|&i| {
                self.thresholds[i].is_some_and(|t| a.effects.additive[i] - b.effects.additive[i] >= t)
            }) {
                return true;
            }
        } else {
            match check_metric(&a.effects, &b.effects, self.primary) {
                MetricWin::Worse => return false,
                MetricWin::Strict => return true,
                MetricWin::Tied => {}
            }
        }
        if !tie_dominates(&a.effects, &b.effects, self.input.mode.magical) {
            return false;
        }
        let prio = tie_priority_cmp(&a.effects, &b.effects, self.input.mode.magical);
        if prio != Ordering::Equal {
            return prio == Ordering::Greater;
        }
        a.tie(b) != Ordering::Less
    }

    /// Adds a set unless one of the others is at least as good with whatever comes later.
    fn insert(&self, front: &mut Vec<Choice>, next: Choice) {
        if !front.iter().any(|old| self.dominates(old, &next)) {
            front.retain(|old| !self.dominates(&next, old));
            front.push(next);
        }
    }

    /// The same for sets that replace different stats. Those can't be compared.
    fn fronts(&self, choices: Vec<Choice>) -> Vec<Choice> {
        let mut fronts = BTreeMap::<u16, Vec<Choice>>::new();
        for choice in choices {
            let mask = rep_mask(&choice.effects, &self.relevant);
            self.insert(fronts.entry(mask).or_default(), choice);
        }
        fronts.into_values().flatten().collect()
    }

    fn worth(&self, effects: &Effects) -> Worth {
        (
            if self.input.mode.healer_support {
                effects.value(Stat::MagicalDefense as usize)
            } else {
                0.
            },
            self.input.model.map_or_else(
                || effects.value(self.primary),
                |model| model.score(&effects.values()).ln(),
            ),
        )
    }

    /// Whether a set worth at most `limit` is certainly worse. Equally good sets are not: the
    /// tie rules decide between those.
    fn beaten(&self, limit: Worth, best: Worth) -> bool {
        let room = if self.input.model.is_some() {
            1e-9 + 2. * EPSILON * (-best.1).exp()
        } else {
            10. * EPSILON
        };
        limit.0 < best.0 - SAME / 10. || limit.0 <= best.0 + SAME / 10. && limit.1 < best.1 - room
    }

    fn along(&self, slopes: &Values, bonus: impl Fn(usize) -> f64) -> Worth {
        (
            if self.input.mode.healer_support {
                bonus(Stat::MagicalDefense as usize)
            } else {
                0.
            },
            self.relevant.iter().map(|&i| slopes[i] * bonus(i)).sum(),
        )
    }

    /// The most these effects add to other ones on a line. Of several replacing effects only the
    /// lowest counts, so this can be too much but never too little.
    fn share(&self, slopes: &Values, effects: &Effects) -> Worth {
        self.along(slopes, |i| effects.additive[i] + effects.rep_lo(i).max(0.))
    }
}

/// The best set found so far.
struct Best {
    worth: Worth,
    deck: Choice,
    collection: Choice,
}
impl Best {
    fn offer(&mut self, ctx: &Context, deck: &Choice, collection: &Choice) {
        let worth = ctx.worth(&deck.effects.merged(&collection.effects));
        if ahead(worth, self.worth) {
            *self = Self {
                worth,
                deck: deck.clone(),
                collection: collection.clone(),
            };
        }
    }
}

/// The cards of one category. At most one of them fits in a deck.
struct DeckStep {
    property: Id,
    options: Vec<Choice>,
    is_last_in_prop: bool,
}

fn mark_last(steps: &mut [DeckStep]) {
    for i in 0..steps.len() {
        steps[i].is_last_in_prop = steps
            .get(i + 1)
            .is_none_or(|next| next.property != steps[i].property);
    }
}

/// The most that cards from a step on can add on a line, for every number of free slots, free
/// places in the property and free cost.
struct Table {
    slots: usize,
    same: usize,
    cost: usize,
    /// Costs are counted in steps of this, rounded in favor of the cards, to keep it small.
    unit: Id,
    cells: Vec<Worth>,
}
impl Table {
    fn build(steps: &[DeckStep], limits: Limits, share: impl Fn(&Choice) -> Worth) -> Option<Self> {
        let slots = limits.slots.min(steps.len());
        let same = slots.min(limits.duplicates);
        let dear = steps.iter().flat_map(|s| &s.options).map(|o| o.cost).max().unwrap_or(0);
        let total = limits.cost.min(dear.saturating_mul(slots as Id));
        let rest = (steps.len() + 1)
            .checked_mul(slots + 1)?
            .checked_mul(same + 1)
            .filter(|&rest| rest <= MAX_CELLS)?;
        let most_costs = MAX_CELLS / rest;
        let unit = if (total as usize) < most_costs { 1 } else { total / most_costs as Id + 1 };
        let cost = (total / unit) as usize;
        let mut table = Self { slots, same, cost, unit, cells: vec![(0., 0.); (cost + 1) * rest] };
        for (step, info) in steps.iter().enumerate().rev() {
            let options: Vec<(usize, Worth)> = info
                .options
                .iter()
                .map(|o| ((o.cost / unit) as usize, share(o)))
                .filter(|&(_, worth)| ahead(worth, (0., 0.)))
                .collect();
            for sl in 0..=slots {
                for pl in 0..=same {
                    let here = table.index(step, sl, pl);
                    let skip = table.index(step + 1, sl, if info.is_last_in_prop { same } else { pl });
                    table.cells.copy_within(skip..=skip + cost, here);
                    if sl == 0 || pl == 0 {
                        continue;
                    }
                    let next = if info.is_last_in_prop { same } else { pl - 1 };
                    let pick = table.index(step + 1, sl - 1, next);
                    for &(price, worth) in &options {
                        for cl in price..=cost {
                            let with = plus(worth, table.cells[pick + cl - price]);
                            table.cells[here + cl] = most(table.cells[here + cl], with);
                        }
                    }
                }
            }
        }
        Some(table)
    }

    fn index(&self, step: usize, sl: usize, pl: usize) -> usize {
        ((step * (self.slots + 1) + sl) * (self.same + 1) + pl) * (self.cost + 1)
    }
    fn at(&self, step: usize, sl: usize, pl: usize, cl: Id) -> Worth {
        let cl = ((cl / self.unit) as usize).min(self.cost);
        self.cells[self.index(step, sl.min(self.slots), pl.min(self.same)) + cl]
    }

    /// The deck that adds the most on the line.
    fn pick(&self, steps: &[DeckStep], limits: Limits, share: impl Fn(&Choice) -> Worth) -> Choice {
        let mut deck = Choice::default();
        let mut pl = self.same;
        for (step, info) in steps.iter().enumerate() {
            let (sl, cl) = (limits.slots - deck.ids.len(), limits.cost - deck.cost);
            let after = |pl: usize| if info.is_last_in_prop { self.same } else { pl };
            let mut best = (self.at(step + 1, sl, after(pl), cl), None);
            if sl > 0 && pl > 0 {
                for option in info.options.iter().filter(|o| o.cost <= cl) {
                    let rest = self.at(step + 1, sl - 1, after(pl - 1), cl - option.cost);
                    let worth = plus(share(option), rest);
                    if ahead(worth, best.0) {
                        best = (worth, Some(option));
                    }
                }
            }
            if let Some(option) = best.1 {
                deck = deck.merged(option);
                pl -= 1;
            }
            pl = after(pl);
        }
        deck
    }
}

/// Not above either of two limits for the same sets.
fn lower(a: Worth, b: Worth) -> Worth {
    if a.0 < b.0 - SAME {
        a
    } else if b.0 < a.0 - SAME {
        b
    } else {
        (a.0.min(b.0), a.1.min(b.1))
    }
}
const NO_LIMIT: Worth = (f64::INFINITY, f64::INFINITY);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum CollectionPlacement {
    Primary,
    Secondary,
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

#[derive(Clone, Default)]
struct ColState {
    choice: Choice,
    base_effects: Effects,
    proc_groups: Vec<(Id, Vec<f64>)>,
}

/// The collection effects to choose from. Those the player picked come first and are always on.
struct Sets {
    options: Vec<ColOption>,
    proc_stats: Vec<usize>,
    last_use: BTreeMap<Id, usize>,
    pinned: ColState,
    /// The first option that is not pinned.
    from: usize,
    /// How many more fit besides the pinned ones.
    free: usize,
}
impl Sets {
    fn new(ctx: &Context, mut options: Vec<ColOption>, proc_stats: Vec<usize>) -> Self {
        let input = ctx.input;
        let mut pinned = ColState::default();
        let limit = if input.manage { input.limits.combinations } else { 0 };
        if !input.manage {
            // What is on stays on.
            if let Some(fixed) = options.pop() {
                pinned.choice.retained = fixed.retained;
                pinned.choice.effects = fixed.standalone;
            }
        }
        let rank = |opt: &ColOption| {
            let at = |stat: usize| opt.standalone.value(stat);
            (at(Stat::MagicalDefense as usize), at(ctx.primary))
        };
        options.sort_by(|a, b| {
            let (ra, rb) = (rank(a), rank(b));
            a.placement
                .cmp(&b.placement)
                .then_with(|| rb.0.total_cmp(&ra.0))
                .then_with(|| rb.1.total_cmp(&ra.1))
                .then_with(|| a.id.cmp(&b.id))
        });
        let from = options
            .iter()
            .take_while(|opt| opt.placement <= CollectionPlacement::Secondary)
            .count()
            .min(limit);
        let mut sets = Self {
            options,
            proc_stats,
            last_use: BTreeMap::new(),
            pinned,
            from,
            free: limit - from,
        };
        sets.number();
        for idx in 0..from {
            sets.pinned = sets.with(&sets.pinned, idx);
        }
        sets
    }

    /// After a change in the options.
    fn number(&mut self) {
        self.last_use.clear();
        for (idx, opt) in self.options.iter().enumerate() {
            for &(group, _) in &opt.procs {
                self.last_use.insert(group, idx);
            }
        }
    }

    /// The state with one more option.
    fn with(&self, state: &ColState, step: usize) -> ColState {
        let opt = &self.options[step];
        let mut ids = state.choice.ids.clone();
        ids.push(opt.id);
        ids.sort_unstable();
        // Of the temporary bonuses that share a place only the lowest counts.
        let mut groups: BTreeMap<Id, Vec<f64>> = state.proc_groups.iter().cloned().collect();
        for (group, stats) in &opt.procs {
            groups
                .entry(*group)
                .and_modify(|old| old.iter_mut().zip(stats).for_each(|(x, y)| *x = x.min(*y)))
                .or_insert_with(|| stats.clone());
        }
        let mut next = ColState {
            choice: Choice {
                ids,
                cost: 0,
                retained: state.choice.retained + opt.retained,
                effects: Effects::default(),
            },
            base_effects: state.base_effects.merged(&opt.base_effects),
            proc_groups: groups.into_iter().collect(),
        };
        self.settle(&mut next, step);
        next
    }

    /// Makes groups that no later option has a fixed part of the state.
    fn settle(&self, state: &mut ColState, step: usize) {
        let base = &mut state.base_effects;
        state.proc_groups.retain(|(group, stats)| {
            let open = self.last_use[group] > step;
            if !open {
                for (&stat, amount) in self.proc_stats.iter().zip(stats) {
                    base.additive[stat] += amount;
                }
            }
            open
        });
        state.choice.effects = state.base_effects.clone();
        for (_, stats) in &state.proc_groups {
            for (&stat, amount) in self.proc_stats.iter().zip(stats) {
                state.choice.effects.additive[stat] += amount;
            }
        }
    }

    /// The most an option adds on a line. Temporary bonuses can also turn out lower.
    fn share(&self, ctx: &Context, slopes: &Values, opt: &ColOption) -> Worth {
        ctx.along(slopes, |stat| {
            let procs: f64 = self
                .proc_stats
                .iter()
                .position(|&s| s == stat)
                .map_or(0., |k| opt.procs.iter().map(|(_, v)| v[k].max(0.)).sum());
            opt.base_effects.additive[stat] + opt.base_effects.rep_lo(stat).max(0.) + procs
        })
    }

    /// The same for the best `k` options from an index on: `[index][k]`.
    fn table(&self, ctx: &Context, slopes: &Values) -> Vec<Vec<Worth>> {
        let mut table = vec![vec![(0., 0.); self.free + 1]; self.options.len() + 1];
        for idx in (self.from..self.options.len()).rev() {
            let share = self.share(ctx, slopes, &self.options[idx]);
            for k in 0..=self.free {
                let skip = table[idx + 1][k];
                table[idx][k] = if k == 0 {
                    skip
                } else {
                    most(skip, plus(share, table[idx + 1][k - 1]))
                };
            }
        }
        table
    }

    /// The effects that add the most on a line.
    fn pick(&self, ctx: &Context, line: &Line) -> Choice {
        let mut state = self.pinned.clone();
        let mut left = self.free;
        for idx in self.from..self.options.len() {
            if left == 0 {
                break;
            }
            let share = self.share(ctx, &line.slopes, &self.options[idx]);
            if ahead(plus(share, line.sets[idx + 1][left - 1]), line.sets[idx + 1][left]) {
                state = self.with(&state, idx);
                left -= 1;
            }
        }
        state.choice
    }
}

/// Everything that can be in a set.
struct Parts {
    steps: Vec<DeckStep>,
    /// What is on in any case: the deck of a player who changes it alone.
    deck: Choice,
    sets: Sets,
}
impl Parts {
    /// The lowest and highest value of each bonus that any set can have.
    fn range(&self, ctx: &Context) -> (Values, Values) {
        let limits = ctx.input.limits;
        let fixed = self.deck.effects.merged(&self.sets.pinned.choice.effects);
        let (mut low, mut high) = ([0.; STATS.len()], [0.; STATS.len()]);
        for &i in &ctx.relevant {
            for (sign, out) in [(-1., &mut low), (1., &mut high)] {
                let top = |mut values: Vec<f64>, count: usize| -> Vec<f64> {
                    values.retain(|&v| v > 0.);
                    values.sort_by(|a, b| b.total_cmp(a));
                    values.truncate(count);
                    values
                };
                let mut cards = Vec::new();
                for property in self.steps.chunk_by(|a, b| a.property == b.property) {
                    let values = property
                        .iter()
                        .map(|step| {
                            step.options
                                .iter()
                                .map(|o| sign * o.effects.additive[i])
                                .fold(0., f64::max)
                        })
                        .collect();
                    cards.extend(top(values, limits.duplicates));
                }
                let options = &self.sets.options[self.sets.from..];
                let sets = options
                    .iter()
                    .map(|opt| {
                        let procs = self.sets.proc_stats.iter().position(|&s| s == i).map_or(0., |k| {
                            opt.procs.iter().map(|(_, v)| (sign * v[k]).max(0.)).sum()
                        });
                        sign * opt.base_effects.additive[i] + procs
                    })
                    .collect();
                let replaced = self
                    .steps
                    .iter()
                    .flat_map(|step| &step.options)
                    .map(|o| &o.effects)
                    .chain(options.iter().map(|opt| &opt.base_effects))
                    .chain([&fixed])
                    .map(|effects| sign * effects.rep_lo(i))
                    .fold(0., f64::max);
                let added = top(cards, limits.slots)
                    .into_iter()
                    .chain(top(sets, self.sets.free))
                    .sum::<f64>();
                let mut reach = sign * fixed.additive[i] + added + replaced;
                if i == Stat::HitDamage as usize {
                    reach += 1e-4;
                }
                out[i] = sign * reach;
            }
        }
        (low, high)
    }

    /// Takes out everything that can only be in sets that are worse than the best so far.
    fn trim(&mut self, ctx: &Context, lines: &[Line], best: Worth) {
        let limits = ctx.input.limits;
        let fits = |line: &Line, cards: Worth, sets: Worth| {
            let fixed = plus(line.fixed, (0., line.height));
            !ctx.beaten(plus(fixed, plus(cards, sets)), best)
        };
        for step in &mut self.steps {
            step.options.retain(|option| {
                lines.iter().all(|line| {
                    let Some(table) = &line.cards else {
                        return true;
                    };
                    let rest = table.at(0, limits.slots - 1, table.same, limits.cost - option.cost);
                    let cards = plus(ctx.share(&line.slopes, &option.effects), rest);
                    fits(line, cards, line.sets[self.sets.from][self.sets.free])
                })
            });
        }
        self.steps.retain(|step| !step.options.is_empty());
        mark_last(&mut self.steps);
        let keep: Vec<bool> = (0..self.sets.options.len())
            .map(|idx| {
                idx < self.sets.from
                    || self.sets.free > 0
                        && lines.iter().all(|line| {
                            let share = self.sets.share(ctx, &line.slopes, &self.sets.options[idx]);
                            let rest = line.sets[self.sets.from][self.sets.free - 1];
                            fits(line, line.most_cards(), plus(share, rest))
                        })
            })
            .collect();
        let mut keep = keep.into_iter();
        self.sets.options.retain(|_| keep.next().unwrap_or(true));
        self.sets.number();
    }
}

/// A straight line that the worth of no set is above, and the most that the open places can
/// still add on it. Touches the real worth at one set; the closer that is to the best one,
/// the more other sets it rules out.
struct Line {
    touch: Values,
    slopes: Values,
    height: f64,
    /// What is on in any case.
    fixed: Worth,
    cards: Option<Table>,
    sets: Vec<Vec<Worth>>,
}
impl Line {
    fn new(ctx: &Context, parts: &Parts, (low, high): &(Values, Values), touch: &Values) -> Self {
        let (slopes, height) = match ctx.input.model {
            Some(model) => {
                let slopes = model.slopes(touch, &ctx.relevant);
                let height = model.height(&slopes, low, high, touch);
                (slopes, height.unwrap_or(f64::INFINITY))
            }
            None => {
                let mut slopes = [0.; STATS.len()];
                slopes[ctx.primary] = 1.;
                (slopes, 0.)
            }
        };
        Self {
            touch: *touch,
            slopes,
            height,
            fixed: plus(
                ctx.share(&slopes, &parts.deck.effects),
                ctx.share(&slopes, &parts.sets.pinned.choice.effects),
            ),
            cards: Table::build(&parts.steps, ctx.input.limits, |card| {
                ctx.share(&slopes, &card.effects)
            }),
            sets: parts.sets.table(ctx, &slopes),
        }
    }

    fn most_cards(&self) -> Worth {
        self.cards.as_ref().map_or((f64::INFINITY, 0.), |table| {
            table.at(0, table.slots, table.same, Id::MAX)
        })
    }

    /// No set is worth more.
    fn limit(&self, parts: &Parts) -> Worth {
        let open = plus(self.most_cards(), self.sets[parts.sets.from][parts.sets.free]);
        plus(plus(self.fixed, (0., self.height)), open)
    }

    fn pick(&self, ctx: &Context, parts: &Parts) -> (Choice, Choice) {
        let deck = self.cards.as_ref().map_or_else(Choice::default, |table| {
            table.pick(&parts.steps, ctx.input.limits, |card| ctx.share(&self.slopes, &card.effects))
        });
        (parts.deck.merged(&deck), parts.sets.pick(ctx, self))
    }
}

/// Looks for good sets by following lines up, and returns the lowest of the lines. Each line
/// gives the best set for its slopes, and the next one touches between that and the last point.
fn climb(ctx: &Context, parts: &Parts, best: &mut Best) -> Result<Vec<Line>> {
    let range = parts.range(ctx);
    let fixed = parts.deck.effects.merged(&parts.sets.pinned.choice.effects);
    let mut touch = fixed.values();
    let mut lines: Vec<Line> = Vec::new();
    for round in 0..ROUNDS {
        ctx.check_stop()?;
        let line = Line::new(ctx, parts, &range, &touch);
        let (deck, collection) = line.pick(ctx, parts);
        best.offer(ctx, &deck, &collection);
        let found = deck.effects.merged(&collection.effects).values();
        lines.push(line);
        lines.sort_by(|a, b| {
            let (a, b) = (a.limit(parts), b.limit(parts));
            a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        lines.truncate(LINES);
        let Some(model) = ctx.input.model else {
            break;
        };
        if !ahead(lines[0].limit(parts), plus(best.worth, (0., CLOSE))) {
            break;
        }
        let between = |t: f64| -> Values { std::array::from_fn(|i| touch[i] + t * (found[i] - touch[i])) };
        let (mut low, mut high) = (0., 1.);
        for _ in 0..30 {
            let third = (high - low) / 3.;
            if model.score(&between(low + third)) < model.score(&between(high - third)) {
                low += third;
            } else {
                high -= third;
            }
        }
        // The first point is no set at all.
        let next = between(if round == 0 { 1. } else { (low + high) / 2. });
        if next == touch {
            break;
        }
        touch = next;
    }
    Ok(lines)
}

/// Takes out cards of a category that another one is always better than.
fn drop_useless(ctx: &Context, cards: &mut Vec<Choice>) {
    cards.sort_by(|a, b| a.cost.cmp(&b.cost).then_with(|| a.ids.cmp(&b.ids)));
    let beats = |a: &Choice, b: &Choice| {
        a.cost <= b.cost
            && rep_mask(&a.effects, &ctx.relevant) == rep_mask(&b.effects, &ctx.relevant)
            && ctx.dominates(a, b)
    };
    let mut kept: Vec<Choice> = Vec::new();
    for card in cards.drain(..) {
        if !kept.iter().any(|old| beats(old, &card)) {
            kept.retain(|old| !beats(&card, old));
            kept.push(card);
        }
    }
    *cards = kept;
}

fn prepare_collections(
    input: &Input,
    relevant: &[usize],
) -> (Vec<ColOption>, Vec<usize>) {
    let unlocked = unlocked_collections(input.catalog, input.owned);
    if !input.manage {
        let fixed: Vec<_> = unlocked
            .iter()
            .filter(|(id, _)| input.active.contains(id))
            .map(|(&id, ps)| (id, ps.as_slice()))
            .collect();
        let choice = collection(input, &fixed);
        return (
            vec![ColOption {
                id: 0,
                placement: CollectionPlacement::Automatic,
                retained: choice.retained,
                base_effects: choice.effects.clone(),
                standalone: choice.effects,
                procs: Vec::new(),
            }],
            Vec::new(),
        );
    }

    let tie_stats: Vec<usize> = tie_priority_order(input.mode.magical)
        .into_iter()
        .map(|s| s as usize)
        .collect();
    let proc_stats: Vec<usize> = relevant
        .iter()
        .chain(&tie_stats)
        .copied()
        .filter(|&s| s < 12)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    struct RawCol {
        id: Id,
        placement: CollectionPlacement,
        retained: usize,
        base_effects: Effects,
        groups: BTreeMap<Id, Vec<f64>>,
    }
    let mut raws = Vec::with_capacity(unlocked.len());
    let mut used_groups = BTreeSet::<Id>::new();

    for (&id, passives) in &unlocked {
        let placement = input.collection_placement(id);
        let base_effects = Effects::from_passives(
            input.catalog,
            passives,
            input.npc,
            input.species,
            input.mode.healer_support,
        );
        let group_abns = proc_groups_from_passives(input, passives);
        let mut groups = BTreeMap::<Id, Vec<f64>>::new();
        for (g, abn_ids) in group_abns {
            let mut mins = vec![f64::INFINITY; proc_stats.len()];
            for (abn_id, uptime) in abn_ids {
                for (k, &stat_idx) in proc_stats.iter().enumerate() {
                    let val = proc_stat_sum(input, abn_id, uptime, STATS[stat_idx]);
                    if val != 0. {
                        used_groups.insert(g);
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
        let tie_stats: Vec<usize> = tie_priority_order(input.mode.magical)
            .into_iter()
            .map(|s| s as usize)
            .collect();
        if placement == CollectionPlacement::Automatic
            && !input.active.contains(&id)
            && !has_positive(&standalone, relevant)
            && !has_positive(&base_effects, relevant)
            && !has_positive(&standalone, &tie_stats)
            && !has_positive(&base_effects, &tie_stats)
        {
            continue;
        }
        raws.push(RawCol {
            id,
            placement,
            retained: usize::from(input.active.contains(&id)),
            base_effects,
            groups,
        });
    }

    let mut kept_options = Vec::with_capacity(raws.len());
    for raw in raws {
        let mut standalone = raw.base_effects.clone();
        let mut procs = Vec::new();
        for (g, vec) in raw.groups {
            if used_groups.contains(&g) {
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
    (kept_options, proc_stats)
}

/// Keeps only the sets that can still become the best. Whether nothing was lost is the result.
fn narrow<T>(
    ctx: &Context,
    sets: &mut Vec<T>,
    width: usize,
    limit: impl Fn(&T) -> Worth,
    choice: impl Fn(&T) -> &Choice,
) -> bool {
    if sets.len() <= width {
        return true;
    }
    // Rounded, so that equally good sets are in the order of the tie rules.
    let round = |v: f64| (v * 1e7).round();
    let mut ranked: Vec<_> = sets
        .drain(..)
        .map(|set| {
            let worth = limit(&set);
            ((round(worth.0), round(worth.1)), set)
        })
        .collect();
    ranked.sort_by(|(a, x), (b, y)| {
        let (x, y) = (choice(x), choice(y));
        b.0.total_cmp(&a.0)
            .then_with(|| b.1.total_cmp(&a.1))
            .then_with(|| tie_priority_cmp(&y.effects, &x.effects, ctx.input.mode.magical))
            .then_with(|| y.tie(x))
    });
    ranked.truncate(width);
    sets.extend(ranked.into_iter().map(|(_, set)| set));
    false
}

/// The collection effects that are the best with some deck, and whether those are all.
fn run_collections(
    ctx: &Context,
    parts: &Parts,
    lines: &[Line],
    best: Worth,
    width: usize,
) -> Result<(Vec<Choice>, bool)> {
    type Groups = Vec<(Id, Vec<u64>)>;
    let sets = &parts.sets;
    // At most this good with the best deck and the options from an index on.
    let limit = |state: &ColState, idx: usize| {
        let left = sets.from + sets.free - state.choice.ids.len();
        lines
            .iter()
            .map(|line| {
                let deck = plus(ctx.share(&line.slopes, &parts.deck.effects), line.most_cards());
                let held = ctx.along(&line.slopes, |i| state.choice.effects.value(i));
                plus(plus(deck, held), plus((0., line.height), line.sets[idx][left]))
            })
            .reduce(lower)
            .unwrap_or(NO_LIMIT)
    };
    let mut exact = true;
    let mut states = vec![sets.pinned.clone()];
    for idx in sets.from..sets.options.len() {
        ctx.check_stop()?;
        let mut next = BTreeMap::<(usize, u16, Groups), Vec<ColState>>::new();
        for mut state in states {
            let with = (state.choice.ids.len() < sets.from + sets.free).then(|| sets.with(&state, idx));
            sets.settle(&mut state, idx);
            for state in with.into_iter().chain([state]) {
                if ctx.beaten(limit(&state, idx + 1), best) {
                    continue;
                }
                let groups = state
                    .proc_groups
                    .iter()
                    .map(|(group, v)| (*group, v.iter().map(|&v| (v + 0.).to_bits()).collect()))
                    .collect();
                let mask = rep_mask(&state.choice.effects, &ctx.relevant);
                let front = next.entry((state.choice.ids.len(), mask, groups)).or_default();
                if !front.iter().any(|old| ctx.dominates(&old.choice, &state.choice)) {
                    front.retain(|old| !ctx.dominates(&state.choice, &old.choice));
                    front.push(state);
                }
            }
        }
        states = next.into_values().flatten().collect();
        exact &= narrow(ctx, &mut states, width, |state| limit(state, idx + 1), |state| &state.choice);
    }
    Ok((ctx.fronts(states.into_iter().map(|state| state.choice).collect()), exact))
}

/// The decks that are the best with some of these collection effects, and whether those are all.
fn run_decks(
    ctx: &Context,
    parts: &Parts,
    lines: &[Line],
    collections: &[Choice],
    best: &mut Best,
    width: usize,
) -> Result<(Vec<Choice>, bool)> {
    type Lowest = [Option<f64>; STATS.len()];
    let limits = ctx.input.limits;
    let same = limits.slots.min(limits.duplicates);
    // What the collections add on each line. Only those that replace differently stay apart.
    let collected: Vec<Vec<(Lowest, Worth)>> = lines
        .iter()
        .map(|line| {
            let mut groups: Vec<(Lowest, Worth)> = Vec::new();
            for set in collections {
                let lowest: Lowest = std::array::from_fn(|i| set.effects.replacement[i].map(|p| p.0));
                let worth = ctx.along(&line.slopes, |i| set.effects.additive[i]);
                match groups.iter_mut().find(|(other, _)| *other == lowest) {
                    Some((_, old)) => *old = most(*old, worth),
                    None => groups.push((lowest, worth)),
                }
            }
            groups
        })
        .collect();
    // At most this good with the best collections and the cards from a step on.
    let limit = |effects: &Effects, step: usize, sl: usize, pl: usize, cl: Id| {
        lines
            .iter()
            .zip(&collected)
            .map(|(line, groups)| {
                let held = groups
                    .iter()
                    .map(|(lowest, worth)| {
                        let deck = ctx.along(&line.slopes, |i| {
                            let replaced = match (effects.replacement[i], lowest[i]) {
                                (Some((a, _)), Some(b)) => a.min(b),
                                (Some((a, _)), None) => a,
                                (None, b) => b.unwrap_or(0.),
                            };
                            effects.additive[i] + replaced
                        });
                        plus(deck, *worth)
                    })
                    .reduce(most)
                    .unwrap_or_default();
                let open = line.cards.as_ref().map_or(NO_LIMIT, |table| table.at(step, sl, pl, cl));
                plus(plus(held, open), (0., line.height))
            })
            .reduce(lower)
            .unwrap_or(NO_LIMIT)
    };

    let mut exact = true;
    // With the places used in the current property.
    let mut decks = vec![(0, parts.deck.clone())];
    for (step, info) in parts.steps.iter().enumerate() {
        let after = |used: usize| if info.is_last_in_prop { 0 } else { used };
        let room = |used: usize, deck: &Choice| {
            (limits.slots - deck.ids.len(), same - used, limits.cost - deck.cost)
        };
        let mut next = BTreeMap::<(usize, usize, Id, u16), Vec<Choice>>::new();
        let mut add = |used: usize, deck: Choice| {
            let mask = rep_mask(&deck.effects, &ctx.relevant);
            ctx.insert(next.entry((deck.ids.len(), used, deck.cost, mask)).or_default(), deck);
        };
        for (used, deck) in decks {
            ctx.check_stop()?;
            let (sl, pl, cl) = room(used, &deck);
            if sl > 0 && pl > 0 {
                let used = after(used + 1);
                for option in info.options.iter().filter(|option| option.cost <= cl) {
                    let effects = deck.effects.merged(&option.effects);
                    let most = limit(&effects, step + 1, sl - 1, same - used, cl - option.cost);
                    if !ctx.beaten(most, best.worth) {
                        add(used, deck.merged(option));
                    }
                }
            }
            let used = after(used);
            if !ctx.beaten(limit(&deck.effects, step + 1, sl, same - used, cl), best.worth) {
                add(used, deck);
            }
        }
        decks = next
            .into_iter()
            .flat_map(|((_, used, ..), decks)| decks.into_iter().map(move |deck| (used, deck)))
            .collect();
        exact &= narrow(
            ctx,
            &mut decks,
            width,
            |(used, deck)| {
                let (sl, pl, cl) = room(*used, deck);
                limit(&deck.effects, step + 1, sl, pl, cl)
            },
            |(_, deck)| deck,
        );
    }
    for (_, deck) in &decks {
        for set in collections {
            best.offer(ctx, deck, set);
        }
    }
    let end = parts.steps.len();
    decks.retain(|(_, deck)| !ctx.beaten(limit(&deck.effects, end, 0, 0, 0), best.worth));
    Ok((ctx.fronts(decks.into_iter().map(|(_, deck)| deck).collect()), exact))
}

#[cfg(test)]
pub(super) fn plan(input: Input) -> Result<Plan> {
    plan_until(input, &AtomicBool::new(false))
}

/// The best set, or an error as soon as `stop` is set.
pub(super) fn plan_until(input: Input, stop: &AtomicBool) -> Result<Plan> {
    search(input, WIDTHS, stop).map(|(plan, _)| plan)
}

/// A set, and whether it is certain that none is better. The work has an upper limit: with very
/// many equally promising sets only the most promising ones are followed to the end.
pub(super) fn search(
    input: Input,
    widths: [usize; 2],
    stop: &AtomicBool,
) -> Result<(Plan, bool)> {
    let model = input.model;
    let mut relevant_set = BTreeSet::new();
    let primary = input.mode.primary_fallback;
    relevant_set.insert(primary as usize);
    if input.mode.healer_support {
        relevant_set.insert(Stat::MagicalDefense as usize);
    }
    if let Some(model) = model {
        relevant_set.extend(model.relevant_stats().into_iter().map(|s| s as usize));
    }
    let relevant: Vec<_> = relevant_set.into_iter().collect();

    // 1. Collect candidate cards grouped by (property, category), plus check legal equipped deck.
    let mut groups = BTreeMap::<Id, BTreeMap<Id, Vec<Choice>>>::new();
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
            let tie_stats: Vec<usize> = tie_priority_order(input.mode.magical)
                .into_iter()
                .map(|s| s as usize)
                .collect();
            if !input.equipped.contains(&id)
                && !relevant.iter().chain(&tie_stats).any(|&i| {
                    effects.additive[i] > 0. || effects.replacement[i].is_some_and(|p| p.0 > 0.)
                })
            {
                continue;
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
            fixed = fixed.merged(&Choice {
                ids: vec![id],
                cost: card.cost,
                retained: 1,
                effects,
            });
        }
        fixed
    };

    let mut ctx = Context {
        input: &input,
        relevant,
        primary: primary as usize,
        thresholds: [None; STATS.len()],
        stop,
    };

    // 2. The cards by category and the collection effects, without those that never help.
    // Cards that replace a bonus come first: of several only one counts, which the tables can't
    // know, so from there on they are exact.
    let replaces = |cards: &[Choice]| cards.iter().any(|c| rep_mask(&c.effects, &ctx.relevant) != 0);
    let mut properties: Vec<(Id, Vec<Vec<Choice>>)> = groups
        .into_iter()
        .map(|(property, categories)| {
            let mut categories: Vec<_> = categories.into_values().collect();
            categories.sort_by_key(|cards| !replaces(cards));
            (property, categories)
        })
        .collect();
    properties.sort_by_key(|(_, categories)| !categories.iter().any(|cards| replaces(cards)));
    let mut steps: Vec<DeckStep> = properties
        .into_iter()
        .flat_map(|(property, categories)| {
            categories.into_iter().map(move |options| DeckStep {
                property,
                options,
                is_last_in_prop: false,
            })
        })
        .collect();
    if input.limits.slots == 0 || input.limits.duplicates == 0 {
        steps.clear();
    }
    mark_last(&mut steps);
    let (options, proc_stats) = prepare_collections(&input, &ctx.relevant);
    let collection_order: BTreeMap<_, _> = options
        .iter()
        .filter(|opt| opt.placement != CollectionPlacement::Automatic)
        .map(|opt| (opt.id, opt.placement))
        .collect();
    let mut parts = Parts {
        steps,
        deck: if input.manage_cards { Choice::default() } else { equipped_deck.clone() },
        sets: Sets::new(&ctx, options, proc_stats),
    };

    // 3. Good sets and lines above all sets. What can't be in a set as good as those goes.
    let mut best = Best {
        worth: (f64::NEG_INFINITY, f64::NEG_INFINITY),
        deck: parts.deck.clone(),
        collection: parts.sets.pinned.choice.clone(),
    };
    best.offer(&ctx, &parts.deck, &parts.sets.pinned.choice);
    best.offer(&ctx, &equipped_deck, &parts.sets.pinned.choice);
    let mut lines = climb(&ctx, &parts, &mut best)?;

    // 4. All sets that are left, first only the most promising ones: that finds a better set,
    // which rules out more.
    let mut found = None;
    for width in widths {
        parts.trim(&ctx, &lines, best.worth);
        let range = parts.range(&ctx);
        ctx.thresholds = input
            .model
            .map_or([None; STATS.len()], |model| model.strict_thresholds(&range.0, &range.1));
        for step in &mut parts.steps {
            drop_useless(&ctx, &mut step.options);
        }
        for line in &mut lines {
            *line = Line::new(&ctx, &parts, &range, &line.touch);
        }
        let (collections, all_collections) =
            run_collections(&ctx, &parts, &lines, best.worth, width)?;
        let (decks, all_decks) = run_decks(&ctx, &parts, &lines, &collections, &mut best, width)?;
        let exact = all_collections && all_decks;
        found = Some((decks, collections, exact));
        if exact {
            break;
        }
    }
    let (mut decks, mut collections, exact) = found.unwrap_or_default();
    if !exact {
        decks.push(best.deck);
        collections.push(best.collection);
    }

    // 5. The best of what is left, by the tie rules when several are equally good.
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
                    .then_with(|| {
                        if model.is_none() {
                            score_cmp(combined.value(primary as usize), old.value(primary as usize))
                        } else {
                            Ordering::Equal
                        }
                    })
                    .then_with(|| tie_priority_cmp(&combined, old, input.mode.magical))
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
    let plan = Plan {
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
    };
    Ok((plan, exact))
}
