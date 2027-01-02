use super::{
    evaluate::{truth, Evaluate, Request},
    metadata::{TypedCancels, TypedChainEntry},
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use toolbox_core::FastHashSet as HashSet;
#[derive(Clone, Debug, Default)]
pub struct PlanFlags {
    entries: [(&'static str, bool); 6],
    len: u8,
}
impl PlanFlags {
    pub fn insert(&mut self, key: &'static str, value: bool) {
        let len = self.len as usize;
        for entry in &mut self.entries[..len] {
            if entry.0 == key {
                entry.1 = value;
                return;
            }
        }
        debug_assert!(len < self.entries.len());
        if len < self.entries.len() {
            self.entries[len] = (key, value);
            self.len += 1;
        }
    }
    pub fn get(&self, key: &str) -> Option<&bool> {
        let len = self.len as usize;
        self.entries[..len]
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v)
    }
    pub fn shift_remove(&mut self, key: &str) -> Option<bool> {
        let len = self.len as usize;
        let pos = self.entries[..len].iter().position(|(k, _)| *k == key)?;
        let old = self.entries[pos].1;
        for i in pos..len - 1 {
            self.entries[i] = self.entries[i + 1];
        }
        self.len -= 1;
        Some(old)
    }
    pub fn iter(&self) -> std::slice::Iter<'_, (&'static str, bool)> {
        self.entries[..self.len as usize].iter()
    }
}
#[derive(Clone, Debug)]
pub struct Plan {
    pub skill: Option<u32>,
    pub time: Option<f64>,
    pub kind: Option<i32>,
    pub code: Option<i32>,
    pub flags: PlanFlags,
}
impl Plan {
    pub fn new(skill: u32) -> Self {
        Self {
            skill: Some(skill),
            time: None,
            kind: None,
            code: None,
            flags: PlanFlags::default(),
        }
    }
    pub fn flag(mut self, key: &'static str, value: bool) -> Self {
        self.flags.insert(key, value);
        self
    }
    pub fn time(mut self, time: f64) -> Self {
        self.time = Some(time);
        self
    }
    pub fn kind(mut self, kind: i32) -> Self {
        self.kind = Some(kind);
        self
    }
    pub fn code(mut self, code: i32) -> Self {
        self.code = Some(code);
        self
    }
    pub fn has(&self, key: &str) -> bool {
        self.flags.get(key).copied().unwrap_or(false)
    }
    pub fn value(&self) -> Value {
        let mut value = serde_json::Map::new();
        if let Some(skill) = self.skill {
            value.insert("skillId".into(), json!(skill));
        }
        for (key, flag) in self.flags.iter() {
            value.insert((*key).into(), json!(flag));
        }
        if let Some(time) = self.time {
            value.insert("time".into(), json!(time));
        }
        if let Some(kind) = self.kind {
            value.insert("type".into(), json!(kind));
        }
        if let Some(code) = self.code {
            value.insert("code".into(), json!(code));
        }
        Value::Object(value)
    }
}
#[derive(Default)]
struct Visited {
    inline: [u32; 8],
    len: usize,
    overflow: Option<HashSet<u32>>,
}
impl Visited {
    fn contains(&self, value: &u32) -> bool {
        if self.inline[..self.len].contains(value) {
            return true;
        }
        self.overflow.as_ref().is_some_and(|set| set.contains(value))
    }
    fn insert(&mut self, value: u32) {
        if self.contains(&value) {
            return;
        }
        if self.len < self.inline.len() {
            self.inline[self.len] = value;
            self.len += 1;
        } else {
            self.overflow.get_or_insert_with(HashSet::default).insert(value);
        }
    }
}
fn shifted(skill: u32, sub: u32, level: u32) -> u32 {
    (skill / 10000) * 10000 + level * 100 + sub
}
fn minimum(left: f64, right: f64) -> f64 {
    if left.is_nan() || right.is_nan() {
        f64::NAN
    } else {
        left.min(right)
    }
}
impl Evaluate<'_> {
    pub fn new_skill(&self, skill: u32, request: Request) -> Result<Plan> {
        self.resolve_inner(skill, request, &mut Visited::default(), 0)
    }
    fn resolve_inner(
        &self,
        mut skill: u32,
        request: Request,
        visited: &mut Visited,
        depth: usize,
    ) -> Result<Plan> {
        ensure!(
            depth < 128,
            "Prediction abnormality redirect nesting limit exceeded"
        );
        let original = skill;
        let job = self.job();
        if !request.by_grant
            && job == 11
            && [90100, 90130].contains(&skill)
            && self.effects.passivity("32065").as_ref().is_some_and(truth)
        {
            skill = 90131;
        }
        let applied = self.effects.applied_typed(skill)?;
        if applied.transform != 0 {
            skill = applied.transform;
        }
        let Some(mut typed) = self.tables.typed(skill) else {
            return Ok(Plan::new(skill).flag("failed", true).flag("notFound", true));
        };
        let mut redirect: Option<(u32, f64)> = None;
        let mut redirect_accepted = false;
        let derived = if self.effects.has_active_abnormalities() {
            Some(self.effects.derived())
        } else {
            None
        };
        if let Some(derived) = derived.as_deref() {
            if !derived.active_redirects.is_empty() {
                let mut redirect_history: Vec<(u32, std::sync::Arc<super::metadata::TypedSkill>, (u32, f64))> =
                    Vec::new();
                loop {
                    let mut complete = true;
                    for &(abnorm_id, target) in typed.abnormality_redirect.iter() {
                        let Some(&abnormality) = derived.active_redirects.get(&abnorm_id) else {
                            continue;
                        };
                        // The client can return 30830 as an arrow continuation. It
                        // must obey the same marker requirement as a natural chain.
                        if job == 11
                            && skill == 30830
                            && target == 30840
                            && !derived.active_redirects.contains_key(&10154352)
                        {
                            continue;
                        }
                        let Some(target_typed) = self.tables.typed(target) else {
                            continue;
                        };
                        redirect = Some(abnormality);
                        if target == skill || visited.contains(&target) {
                            break;
                        }
                        visited.insert(skill);
                        visited.insert(target);
                        complete = false;
                        if skill.abs_diff(target) > 10000 {
                            return self.resolve_inner(target, request, visited, depth + 1);
                        }
                        if job == 9 {
                            redirect_history.push((target, target_typed.clone(), abnormality));
                        }
                        skill = target;
                        typed = target_typed;
                        break;
                    }
                    if complete {
                        break;
                    }
                }
                if job == 9 && !redirect_history.is_empty() {
                    let current_stage_skill = self.current();
                    let since_action_start = self.now as f64 - self.frame.action.stage_time();
                    for (hist_skill, hist_typed, hist_abnorm) in redirect_history.into_iter().rev()
                    {
                        skill = hist_skill;
                        typed = hist_typed;
                        redirect = Some(hist_abnorm);
                        if since_action_start <= 500. && skill == current_stage_skill {
                            continue;
                        }
                        redirect_accepted = true;
                        break;
                    }
                    if !redirect_accepted {
                        skill = original;
                        if let Some(orig_typed) = self.tables.typed(skill) {
                            typed = orig_typed;
                        }
                    }
                }
            }
        }
        let had_abnorm_redirect = redirect.is_some();
        if [11, 3].contains(&job) && redirect.is_some() && typed.type_id_num == 28. {
            redirect = None;
        }
        // Inner Harmony (10154480) on 30830 -> 30840 selects the Harmony variant
        // without granting a self-cancel bypass on an already-running 30840.
        if job == 11
            && skill == 30840
            && redirect.is_some_and(|(abnorm_id, _)| abnorm_id == 10154480)
        {
            redirect = None;
        }
        // Brawler Rhythmic Blows buffs (10153190..=10153195) select the fast
        // Flying Kick (220130) / One-Inch Punch (240130) variant without
        // granting a code-666 self-cancel bypass while it is already running.
        if job == 10
            && [220130, 240130].contains(&skill)
            && redirect.is_some_and(|(abnorm_id, _)| (10153190..=10153195).contains(&abnorm_id))
        {
            redirect = None;
        }
        if let Some(derived) = derived.as_deref() {
            if let Some(next) = typed.connect_next_skill.filter(|id| *id != 0) {
                if !derived.type_334_values.is_empty()
                    && !typed.base_id_num.is_nan()
                    && derived
                        .type_334_values
                        .iter()
                        .any(|&v| v == typed.base_id_num)
                {
                    if let Some(next_typed) = self.tables.typed(next) {
                        skill = next;
                        typed = next_typed;
                    }
                }
            }
            if !derived.cat_239_method_3.is_empty()
                && typed
                    .categories
                    .iter()
                    .any(|c| derived.cat_239_method_3.contains(c))
            {
                let target = shifted(skill, 30, skill / 100 % 100);
                if let Some(target_typed) = self.tables.typed(target) {
                    skill = target;
                    typed = target_typed;
                }
            }
        }
        if request.by_grant {
            if let Some(arrow) = self.tables.arrow(original) {
                let active = self.in_action() && self.current() == arrow.skill;
                if arrow.until > self.now && !active {
                    return Ok(Plan::new(arrow.skill)
                        .flag("byGrant", true)
                        .time(self.frame.jitter - 1.)
                        .flag("noAction", true));
                }
            }
        }
        if !self.in_action() {
            let kept = if typed.kept_moving_charge && typed.is_moving_charge {
                self.frame
                    .action
                    .kept_moving_charge()
                    .and_then(|stage| typed.charge_stages.get(stage as usize))
                    .and_then(|stage| stage.skill_num_id)
            } else {
                None
            };
            return Ok(Plan::new(kept.unwrap_or(skill))
                .flag("charge", kept.is_some())
                .flag("noAction", true));
        }
        if typed.is_notimeline {
            return Ok(Plan::new(skill).time(self.frame.jitter).kind(9));
        }
        let current_id = self.current();
        let current = self.tables.typed(current_id);
        let current_ref = current.as_deref();
        let current_type = current_ref.map_or(f64::NAN, |c| c.type_id_num);
        let requested_type = typed.type_id_num;
        let current_pending = current_ref.map_or(f64::NAN, |c| c.pending_type_num);
        let requested_pending = typed.pending_type_num;
        let current_base = current_id / 10000;
        let current_is_moving_charge = current_ref.is_some_and(|c| c.is_moving_charge);
        if typed.keep_moving_charge && current_is_moving_charge {
            return Ok(Plan::new(skill)
                .flag("keepCharge", true)
                .time(self.frame.jitter - 1.)
                .kind(0));
        }
        if (request.by_grant || current_id == skill)
            && current_is_moving_charge
            && request.press == Some(false)
        {
            let mut delay = self.frame.jitter;
            let elapsed = self.now as f64 - self.frame.action.stage_stage_time() - delay;
            let stage = self
                .frame
                .action
                .stage_num()
                .context("Moving charge has no stage")?;
            let length = current_ref
                .and_then(|c| c.charge_stages.get(stage as usize))
                .context("Moving charge stage is out of range")?;
            let remaining = (length.duration
                - (elapsed + delay) * self.frame.action.speed_real())
            .abs();
            // The server is up to 25 ms ahead of the charge shown here. Letting go of Radiant Arrow or
            // the like just before the next stage gave that stage there and was refused, so wait for it.
            let next_soon = job == 5
                && current_ref.is_some_and(|c| (stage as usize) + 1 < c.charge_stages.len())
                && remaining / self.frame.action.speed_real() <= 30.;
            if elapsed <= 30. {
                delay = -minimum(elapsed, 15.).abs();
            } else if next_soon {
                delay = -remaining / self.frame.action.speed_real() - 5.;
            } else if remaining <= 30. {
                delay = -remaining.abs() - 25.;
            }
            let mut plan = Plan::new(0).time(delay).flag("charge", true);
            plan.skill = length.skill_num_id;
            return Ok(plan);
        }
        let stage_time = self.frame.action.stage_time();
        let block_time = self.block_time();
        if typed.only_after_defence_success && block_time > stage_time {
            if self.frame.action.server_stage_time() >= block_time {
                return Ok(Plan::new(skill).flag("failed", true).kind(-999));
            }
            return Ok(Plan::new(skill)
                .flag("chain", true)
                .time(block_time - stage_time - 1.)
                .kind(if current_type == 46. { 6 } else { 3 }));
        }
        let cancels = current_ref.map_or(TypedCancels::EMPTY, |c| c.cancels);
        let rear = cancels.rear_start;
        let pending = cancels.pending_start;
        let front = cancels.front;
        let raw_speed = self.frame.action.speed_real();
        let speed = if raw_speed == 0. || raw_speed.is_nan() {
            1.
        } else {
            raw_speed
        };
        let elapsed = (self.now as f64 - stage_time) * speed + self.wiggle();
        let window = cancels.pending(elapsed);
        let calculate = |cancel| self.calculate_time(cancel, elapsed, speed, None, None, true);
        if job != 9 && current_type == 25. && cancels.front_ready(elapsed) {
            return Ok(Plan::new(skill)
                .flag("front", true)
                .time(calculate(front)?)
                .kind(2));
        }
        if current_id == skill && request.press == Some(false) && requested_type == 41. {
            return Ok(Plan::new(skill)
                .flag("cancel", true)
                .time(self.frame.jitter - 1.)
                .kind(51));
        }
        if [6., 9., 22., 24., 29., 38., 41., 42.].contains(&requested_type)
            && requested_pending == 1.
            && window
            && redirect.is_none()
        {
            return Ok(Plan::new(skill)
                .flag("immediate", true)
                .time(calculate(pending)?)
                .kind(6)
                .code(1));
        }
        if current_type == 31. && requested_pending == 1. {
            return Ok(Plan::new(skill)
                .flag("immediate", true)
                .time(calculate(pending)?)
                .kind(6)
                .code(3));
        }
        let mut requested = skill;
        let base = requested / 10000;
        if job == 9 {
            let current_categories: &[u32] = current_ref
                .map(|c| c.categories.as_ref())
                .unwrap_or(&[]);
            let chained_skill_id = typed.asura_chain(current_categories);
            let can_chain = window && chained_skill_id.is_some();
            let same_base = base == current_base
                && requested_pending == 3.
                && current_pending == 3.
                && chained_skill_id.is_some();
            if can_chain || redirect.is_some() || same_base {
                let mut plan = Plan::new(skill)
                    .flag("chain", can_chain)
                    .flag("abn", had_abnorm_redirect)
                    .time(calculate(pending)?)
                    .kind(4);
                let mut force = false;
                if typed.is_moving_charge {
                    plan.flags.insert("charge", true);
                    if let Some(target) = typed.over_charge_connect_skill.filter(|id| *id != 0) {
                        requested = target;
                    }
                } else if can_chain || same_base {
                    if typed.is_connect {
                        if let Some(chained) = chained_skill_id {
                            requested = chained;
                        } else {
                            force = true;
                        }
                    }
                }
                if redirect.is_some() && (!can_chain || force) {
                    force = false;
                    let (_, abnorm_time) = redirect.unwrap();
                    plan.time = Some((self.now as f64 - abnorm_time).floor());
                    if redirect_accepted && requested == current_id {
                        plan.time = Some(minimum(
                            plan.time.unwrap(),
                            self.now as f64 - stage_time - 501.,
                        ));
                    }
                    if !redirect_accepted {
                        plan.kind = Some(6);
                        plan.code = Some(666);
                        plan.flags.shift_remove("chain");
                    }
                }
                plan.skill = Some(requested);
                if !force {
                    return Ok(plan);
                }
            }
        } else {
            let chain = current_ref.and_then(|c| c.chain(base));
            let can_chain = window && chain.is_some();
            let same_base = base == current_base
                && requested_pending == 3.
                && current_pending == 3.
                && chain.is_some();
            // Berserker Unleash alternating buffs (401716/401717/401718 -> 340131/350131/360131)
            // only select the alternating swing variant; they never allow cancelling skills
            // (such as Beast Fury 370130) that do not chain into that base skill.
            let zerk_unleash_redirect =
                job == 3 && [340131, 350131, 360131].contains(&skill) && redirect.is_some();
            if can_chain || (redirect.is_some() && !zerk_unleash_redirect) || same_base {
                let mut plan = Plan::new(skill)
                    .flag("chain", can_chain)
                    .time(calculate(pending)?)
                    .kind(4);
                let mut force = false;
                if typed.is_moving_charge {
                    plan.flags.insert("charge", true);
                    if let Some(target) = typed.over_charge_connect_skill.filter(|id| *id != 0) {
                        requested = target;
                    }
                } else if can_chain || same_base {
                    force = true;
                    let list = match chain.context("Missing natural chain")? {
                        TypedChainEntry::List(list) => list,
                        TypedChainEntry::NotArray => anyhow::bail!("Natural chain must be a list"),
                    };
                    for &sub in list.iter() {
                        let sub = sub.context("Natural chain variant must be numeric")?;
                        if !typed.is_connect && sub == requested % 100 {
                            force = false;
                            break;
                        }
                        if let Some(level) = typed.connect_skill(base, sub) {
                            requested = shifted(requested, sub, level);
                            force = false;
                            break;
                        }
                    }
                    // Harmonious Burning Heart (150731/150732) lists only subskill 13
                    // for family 21, so first-tier Harmony Shuriken (210112) is not a
                    // chain from it. The live server agrees: bs, bs2 and bs22 each
                    // drop a 210100 that arrives while its Heart runs, without any
                    // S_CANNOT_START_SKILL, and then end Heart with type 0. Predicting
                    // that press as a type 4 chain cut Heart locally and threw a
                    // Shuriken the server never started. ninja_transitions holds the
                    // press until Heart's own end instead.
                    // Harmonious Leaves (30840) requires Boomerang Shuriken's 10154352
                    // marker on the live server (not Inner Harmony 10154480 alone).
                    // Only redirect chained 30830 -> 30840 when 10154352 is active so
                    // Burning Heart -> Leaves does not falsely predict 30840.
                    if !force && job == 11 && requested == 30830 {
                        if let Some(derived) = derived.as_deref() {
                            if derived.active_redirects.contains_key(&10154352)
                                && self.tables.typed(30840).is_some()
                            {
                                requested = 30840;
                            }
                        }
                    }
                }
                if redirect.is_some() && (!can_chain || force) {
                    force = false;
                    let (abnorm_id_val, abnorm_time) = redirect.unwrap();
                    plan.time = Some((self.now as f64 - abnorm_time).floor());
                    if requested == current_id {
                        let to_me = current_ref
                            .is_some_and(|c| c.abnormality_redirect_to_me_ids.contains(&abnorm_id_val));
                        if to_me {
                            let age = self.now as f64 - stage_time;
                            if job == 2 && base == 8 && abnorm_id_val == 301604 {
                                let hit_floor = current_ref
                                    .and_then(|c| c.targeting.first().copied())
                                    .map_or(606., |t| t.max(606.));
                                let effective_cancel = if pending >= 0. {
                                    pending.max(hit_floor)
                                } else {
                                    hit_floor
                                };
                                let can_ohs_cancel =
                                    cancels.pending(elapsed) && elapsed >= effective_cancel;
                                if self.frame.easy_ohs {
                                    if can_ohs_cancel {
                                        let cancel_time =
                                            ((elapsed - effective_cancel - self.wiggle()) / speed)
                                                .floor()
                                                - 1.;
                                        plan.time = Some(minimum(plan.time.unwrap(), cancel_time));
                                        plan.kind = Some(4);
                                        plan.flags.insert("chain", true);
                                        // Use the 1ms conversion pair whenever the server could
                                        // still be inside its 500ms self-redirect lock on arrival.
                                        let lock_margin = 500.
                                            + self.frame.ping_avg.max(0.)
                                            + self.frame.jitter.max(0.)
                                            + 60.;
                                        if age < lock_margin {
                                            plan.flags.insert("easyOhs", true);
                                        }
                                    } else {
                                        force = true;
                                    }
                                } else if age >= 500. && can_ohs_cancel {
                                    let cancel_time =
                                        ((elapsed - effective_cancel - self.wiggle()) / speed)
                                            .floor()
                                            - 1.;
                                    plan.time = Some(minimum(
                                        plan.time.unwrap(),
                                        minimum(age - 501., cancel_time),
                                    ));
                                } else if age < 500. && window {
                                    requested = original;
                                    plan.time = Some(calculate(pending)?);
                                    plan.kind = Some(6);
                                    plan.code = Some(666);
                                    plan.flags.shift_remove("chain");
                                } else {
                                    force = true;
                                }
                            } else if age >= 500. {
                                plan.time = Some(minimum(plan.time.unwrap(), age - 501.));
                            } else if window {
                                requested = original;
                                plan.time = Some(calculate(pending)?);
                                plan.kind = Some(6);
                                plan.code = Some(666);
                                plan.flags.shift_remove("chain");
                            } else {
                                force = true;
                            }
                        }
                    }
                }
                plan.skill = Some(requested);
                if !force {
                    return Ok(plan);
                }
            }
        }
        if current_id == skill && [3., 46.].contains(&current_type) && request.press != Some(true) {
            return Ok(Plan::new(skill)
                .flag("cancel", true)
                .time(self.frame.jitter - 1.)
                .kind(if current_type == 46. { 51 } else { 10 }));
        }
        if current_id == skill && typed.is_drain {
            let mut plan = Plan::new(0)
                .flag("chain", true)
                .time(self.frame.jitter - 1.)
                .kind(11);
            plan.skill = typed.next_skill;
            return Ok(plan);
        }
        let current_lockon = current_ref.is_some_and(|c| c.lockon);
        if current_base == skill / 10000 && current_lockon {
            return Ok(Plan::new(skill)
                .flag("chain", true)
                .time(self.frame.jitter - 1.)
                .kind(36));
        }
        if requested_pending == 3.
            && !(current_type == 9. && current_pending == 0.)
            && current_base != base
        {
            return Ok(Plan::new(skill)
                .flag("super", true)
                .time(self.frame.jitter - 1.)
                .kind(6));
        }
        if requested_type == 25. && request.press == Some(true) && requested_pending == 1. && window
        {
            return Ok(Plan::new(skill)
                .flag("immediate", true)
                .time(calculate(pending)?)
                .kind(6)
                .code(2));
        }
        if requested_type == 31. && requested_pending == 1. && window {
            return Ok(Plan::new(skill)
                .flag("immediate", true)
                .time(calculate(pending)?)
                .kind(6)
                .code(4));
        }
        let can_rear = cancels.rear(elapsed);
        if current_type == 30. && current_pending == 0. && can_rear {
            return Ok(Plan::new(skill)
                .flag("immediate", true)
                .time(calculate(rear)?)
                .kind(6)
                .code(5));
        }
        if current_type == 30. && requested_pending == 1. && window {
            return Ok(Plan::new(skill)
                .flag("immediate", true)
                .time(calculate(pending)?)
                .kind(6)
                .code(6));
        }
        let redirect_match = current_type == 29.
            && requested_type != 29.
            && current_ref.is_some_and(|c| {
                c.dash_redirect == Some(skill) || c.dash_redirect_fail == Some(skill)
            });
        let boomerang =
            job == 11 && [80251, 80252].contains(&current_id) && [210111, 210113].contains(&skill);
        let zerk_unleash_redirect =
            job == 3 && [340131, 350131, 360131].contains(&skill) && redirect.is_some();
        if (requested_pending == 2.
            && ![9., 28.].contains(&requested_type)
            && !zerk_unleash_redirect
            || boomerang)
            && (current_ref.map_or(f64::NAN, |c| c.type_id_raw) > 36.
                || ![3., 9., 21., 35., 41., 53.].contains(&current_type)
                || current_type == 9. && requested_type != 3.)
            && (can_rear || redirect_match)
            && !(current_pending == 0. && requested_type == 1.)
        {
            return Ok(Plan::new(skill)
                .flag("rear", true)
                .code(1)
                .time(if redirect_match {
                    -1.
                } else {
                    calculate(rear)?
                })
                .kind(6));
        }
        if requested_pending == 2.
            && [3., 9.].contains(&requested_type)
            && can_rear
            && current_type != requested_type
            && !(job == 1 && current_base == 26 && base == 2)
        {
            return Ok(Plan::new(skill)
                .flag("rear", true)
                .code(2)
                .time(calculate(rear)?)
                .kind(6));
        }
        if typed.can_cast_during_block
            && [3., 41., 46.].contains(&current_type)
            && can_rear
            && [0, 1, 10].contains(&job)
        {
            return Ok(Plan::new(skill)
                .flag("block", true)
                .time(calculate(rear)?)
                .kind(6));
        }
        if redirect_match {
            return Ok(Plan::new(skill).flag("dash", true).time(-1.).kind(6));
        }
        if current_lockon && current_type == 30. && base != current_base {
            return Ok(Plan::new(skill)
                .flag("lockon", true)
                .time(self.frame.jitter - 1.)
                .kind(6));
        }
        if requested_type == 27.
            && ((self.frame.knockdown)(current_id)
                || truth(&self.stage()["air"])
                || truth(&self.stage()["airChain"]))
        {
            return Ok(Plan::new(skill)
                .flag("kd", true)
                .time(self.frame.jitter - 1.)
                .kind(5));
        }
        let animation = self.animation_all(current_id, 1., None)?;
        if !current_ref.is_some_and(|c| c.should_not_use_length)
            && current_type != 29.
            && elapsed >= animation
            && self.supported(current_id)
        {
            let time = calculate(animation)?;
            if !(time >= 0.) {
                return Ok(Plan::new(skill)
                    .flag("noAction", true)
                    .flag("future", true)
                    .time(time - 5.));
            }
        }
        Ok(Plan::new(skill).flag("failed", true))
    }
}
