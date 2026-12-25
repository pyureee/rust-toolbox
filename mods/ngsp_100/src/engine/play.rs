//! Plays a skill from the press to its end, and the next one out of it, without waiting for the
//! server. The server's own packets for a skill that is played here are kept from the game.
//! Skills with a movement or target that only the server knows are left to it (`Rules::played`).
use super::{timing::{matches_effect, Effects, Motion}, *};

/// The server didn't answer.
const NO_ANSWER: i32 = 99;
/// How often a press is sent again, as the server may not be done with the skill before, and after how long.
const RETRIES: (u32, u64) = (2, 25);
const DELAYED_RETRIES: (u32, u64) = (8, 45);
/// Ends that the server decides on, not just the time.
const SERVER_ENDS: [i64; 20] = [2, 9, 13, 16, 19, 23, 25, 26, 29, 30, 31, 32, 37, 43, 44, 52, 54, 55, 56, 57];
/// With it a Berserker's charge is let go at once.
const INSTANT_CHARGE: u32 = 401701;
const BERSERKER: u32 = 3;
const MYSTIC: u32 = 7;

/// Packets for the game, sent once nothing is locked anymore: other mods may answer them at once.
pub(super) type Out = Vec<(&'static str, u32, Value)>;

#[derive(Clone)]
struct Cast {
    skill: SkillId,
    rule: Arc<Value>,
    stage: usize,
    motion: Motion,
    moving: bool,
    distance: f64,
    slow: f64,
}

/// What the character does now, played here or by the server.
#[derive(Clone, Copy)]
struct Action {
    skill: SkillId,
    id: u32,
    stage: usize,
    local: bool,
    air: bool,
}

#[derive(Clone, Copy)]
struct Position {
    loc: Vec3,
    w: f64,
    /// It is from the middle of a skill, so the skill's own distance isn't added.
    exact: bool,
}

#[derive(Default)]
pub(super) struct Play {
    current: Option<Action>,
    confirmed: bool,
    /// The server's number for it.
    action: u32,
    sent: u32,
    max_sent: u32,
    rejected: u32,
    /// The part the server is at.
    server: Option<(u32, u64)>,
    /// A skill of the server that was ended here.
    ended: Option<u32>,
    /// Until when the server's answer to a skill played here is expected.
    casts: HashMap<u32, u64>,
    /// The skills played here that weren't answered yet, oldest first: the skill, its number here,
    /// and until when. With quick presses the answer to one comes after the next was played.
    open: Vec<(u32, u32, u64)>,
    /// The server's actions that are played here.
    hidden: HashSet<u32>,
    arrow: Option<(u32, u64)>,
    position: Option<Position>,
    /// Skills that can't be used again yet, and the timer that frees them.
    locks: HashMap<u32, Option<u64>>,
    stage_timer: Option<u64>,
    answer_timer: Option<u64>,
    retry_timer: Option<u64>,
    chained_active: bool,
    chained_pending: bool,
    pub(super) carried: bool,
    /// Buffs that a skill gave or took, until the server says so too: from, until and stacks.
    gained: HashMap<u32, (u64, u64, u64)>,
    lost: HashMap<u32, (u64, u64)>,
    /// Attack speed from a skill, and from when.
    speed: Option<(u64, f64)>,
    rules: HashMap<u32, Option<Arc<Value>>>,
}

impl Play {
    /// The server's word on a buff counts from here on.
    pub(super) fn buff(&mut self, id: u32, ended: bool) {
        if ended {
            self.lost.remove(&id);
        } else {
            self.gained.remove(&id);
        }
    }
    pub(super) fn attack_speed_known(&mut self) {
        self.speed = None;
    }
}

fn base(skill: u32) -> u32 {
    skill / 10000
}
fn sub(skill: u32) -> u32 {
    skill % 100
}
fn with_sub(mut skill: SkillId, sub: u32) -> SkillId {
    skill.id = skill.id - skill.id % 100 + sub;
    skill
}
fn plain(id: u32) -> SkillId {
    SkillId { npc: false, kind: 1, hunting_zone_id: 0, id, has_unk: false, reserved: 0 }
}
fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|value| value.is_finite())
}
/// The entries of a rule by buff id, in the original's order.
fn by_id(rule: &Value) -> Vec<(u32, &Value)> {
    let mut entries: Vec<_> = rule
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, value)| Some((id.trim().parse().ok()?, value)))
        .collect();
    entries.sort_unstable_by_key(|entry| entry.0);
    entries
}
/// Looks up the skill before: any, that very one, or that kind.
fn after<'a>(rule: &'a Value, before: Option<u32>) -> Option<&'a Value> {
    let before = before?;
    [
        "*".to_owned(),
        format!("{}-{}", base(before), sub(before)),
        base(before).to_string(),
    ]
    .iter()
    .find_map(|key| rule.get(key).filter(|value| truthy(value)))
}
/// How many timed parts a skill has.
fn parts(rule: &Value) -> usize {
    match &rule["length"] {
        Value::Array(parts) => parts.len().max(1),
        length => usize::from(truthy(length)),
    }
}
fn is_held(rule: &Value) -> bool {
    matches!(rule["type"].as_str(), Some("charging" | "holdInfinite"))
}
/// Whether the player can freely walk during this stage of the skill.
/// Falls back to the last entry when a held overcharge stage extends past `isStageMovable`.
fn stage_movable(rule: &Value, stage: usize) -> bool {
    rule["isStageMovable"]
        .as_array()
        .and_then(|stages| stages.get(stage).or_else(|| stages.last()))
        .and_then(Value::as_bool)
        == Some(true)
}

#[derive(Default)]
struct Chain {
    to: Option<u32>,
    arrow: bool,
    by_buff: bool,
}

impl Ngsp {
    /// Whether skills are played here at all.
    fn playing(&self, session: &Session) -> bool {
        self.active_in(session.zone_ok) && !self.model.me.in_battleground() && !self.model.me.in_civil_unrest()
    }

    /// Runs `work` and then sends what it wants to show.
    pub(super) fn show<T>(&self, dispatch: &mut Dispatch, work: impl FnOnce(&mut Session, &mut Out) -> T) -> Result<T> {
        let mut out = Out::new();
        let result = work(&mut self.session.lock().unwrap(), &mut out);
        for (name, version, fields) in out {
            toolbox_plugin::packet::send(dispatch, name, version, fields)?;
        }
        Ok(result)
    }

    fn later(self: &Arc<Self>, delay: f64, work: impl Fn(&Arc<Self>, &mut Session, &mut Out) + Send + Sync + 'static) -> Option<u64> {
        let actor = Arc::downgrade(self);
        let timer = self.runtime.clone().timer(&self.owner, delay.max(0.0).ceil() as u64, None, move |_, dispatch, _| {
            let Some(actor) = actor.upgrade() else { return Ok(()) };
            actor.show(dispatch, |session, out| work(&actor, session, out))
        });
        timer.map_err(|error| self.runtime.record_error(format!("NGSP timer: {error:#}"))).ok()
    }

    fn cancel(&self, timer: &mut Option<u64>) {
        if let Some(timer) = timer.take() {
            self.runtime.clone().cancel_timer(timer);
        }
    }

    fn rule(&self, session: &mut Session, skill: SkillId) -> Option<Arc<Value>> {
        if skill.npc || skill.kind != 1 {
            return None;
        }
        let template = self.library.template_id();
        if session.template != Some(template) {
            match self.rules.for_template(template) {
                Ok(book) => session.book = book,
                Err(error) => {
                    session.book = None;
                    self.runtime.record_error(format!("NGSP: {error:#}"));
                }
            }
            session.template = Some(template);
            session.play.rules.clear();
        }
        let book = session.book.as_ref()?;
        session.play.rules.entry(skill.id)
            .or_insert_with(|| self.rules.skill(book, skill.id).filter(data::played).map(Arc::new))
            .clone()
    }

    pub(super) fn has(&self, play: &Play, id: u32) -> bool {
        let now = (self.clock)();
        if play.gained.get(&id).is_some_and(|(from, until, _)| (*from..*until).contains(&now)) {
            return true;
        }
        if play.lost.get(&id).is_some_and(|(from, until)| (*from..*until).contains(&now)) {
            return false;
        }
        self.model.me.abnormality(id).is_some_and(|(_, left)| left > 0)
    }

    fn stacks(&self, play: &Play, id: u32) -> u64 {
        match play.gained.get(&id) {
            Some((_, _, stacks)) => *stacks,
            None => self.model.me.abnormality(id).map_or(0, |(buff, _)| u64::from(buff.stacks)),
        }
    }

    fn buffs(&self, play: &Play) -> Vec<u32> {
        let mut ids = self.model.me.abnormality_ids();
        ids.extend(play.gained.keys());
        ids.sort_unstable();
        ids.dedup();
        ids.retain(|id| self.has(play, *id));
        ids
    }

    pub(super) fn lose(&self, play: &mut Play, rule: &Value) {
        let one = rule.as_u64().map(|id| id as u32);
        for id in timing::ids(rule).chain(one) {
            self.lose_later(play, id, 0);
        }
    }

    fn lose_later(&self, play: &mut Play, id: u32, delay: u64) {
        let from = (self.clock)() + delay;
        play.gained.entry(id).and_modify(|gained| gained.1 = gained.1.min(from));
        // Should the server never take it, it is back after this.
        play.lost.insert(id, (from, from + self.timeout()));
    }

    pub(super) fn gain(&self, play: &mut Play, rule: &Value, speed: f64) {
        let now = (self.clock)();
        for (id, buff) in by_id(rule) {
            let known = self.has(play, id);
            if known && truthy(&buff["noOverwrite"]) {
                return;
            }
            let mut stacks = buff["stacks"].as_u64().unwrap_or(1);
            if known {
                let had = self.stacks(play, id);
                if buff["stacksCap"].as_u64().is_some_and(|most| had < most) {
                    stacks += had;
                }
                let other = &buff["variation"][stacks.to_string()];
                if let Some(id) = other["id"].as_u64() {
                    let from = now + ["processTime", "delayTime"].iter().filter_map(|key| number(&other[*key])).sum::<f64>() as u64;
                    let lasts = number(&other["duration"]).unwrap_or(0.0) as u64;
                    play.gained.insert(id as u32, (from, from + lasts, other["stacks"].as_u64().unwrap_or(1)));
                }
            }
            let wait = number(&buff["delayTime"]).unwrap_or(0.0) / if truthy(&buff["fixedSpeed"]) { 1.0 } else { speed };
            let from = now + (number(&buff["processTime"]).unwrap_or(0.0) + wait) as u64;
            let lasts = number(buff).or_else(|| number(&buff["duration"])).unwrap_or(0.0) as u64;
            play.lost.remove(&id);
            play.gained.insert(id, (from, from + lasts, stacks));
        }
    }

    fn attack_speed(&self, play: &Play, job: u32) -> f64 {
        let extra = play.speed.filter(|(from, _)| *from <= (self.clock)()).map_or(0.0, |speed| speed.1);
        let divider = CLASS_SPEED.get(job as usize).copied().unwrap_or(100.0);
        (self.library.player_number("attackSpeed") + self.library.player_number("attackSpeedBonus") + extra) / divider
    }

    fn gain_speed(&self, play: &mut Play, rule: &Value, job: u32) {
        let effects = &self.rules.effects;
        let mut from = rule;
        if let Some(id) = rule["fromAbnormal"].as_u64() {
            from = &effects["abnormals"]["customList"][id.to_string()];
        }
        if rule["fromPassive"].as_u64().is_some_and(|id| effects["passives"][id.to_string()].is_null()) {
            return;
        }
        let Some(value) = number(&from["value"]) else { return };
        let own = self.library.player_number("attackSpeed");
        let bonus = match from["method"].as_u64() {
            Some(2) => value,
            Some(3) => (own * value).round() - own,
            _ => return,
        };
        let mut wait = number(&rule["delay"]).unwrap_or(0.0);
        if truthy(&rule["aspdScaling"]) {
            wait = (wait / self.attack_speed(play, job) - wait.min(100.0)).max(28.0);
        }
        play.speed = Some(((self.clock)() + wait as u64, bonus));
    }

    /// How much slower the character moves, for the distance of a skill.
    fn slowed(&self, play: &Play, buffs: &[u32]) -> f64 {
        let slows = &self.rules.effects["abnormals"]["slows"];
        let mut rate = 1.0;
        let mut times = 1.0;
        for id in buffs {
            let rule = &slows[id.to_string()];
            let Some(value) = number(&rule["value"]) else { continue };
            let stacks = self.stacks(play, *id) as f64;
            match rule["method"].as_u64() {
                Some(1) => rate = value,
                Some(2) => rate += value * stacks,
                Some(3) => rate += (value - 1.0) * stacks,
                Some(4) => times *= value * stacks,
                _ => {}
            }
        }
        (rate * times).max(0.001)
    }

    fn cooling(&self, session: &Session, skill: u32) -> bool {
        session.cooldowns.get(&skill).is_some_and(|end| *end > (self.clock)())
    }

    /// What a press leads to: another part of a combo, or a different version of the skill.
    fn chain(&self, play: &Play, rule: &Value, before: Option<u32>) -> Chain {
        let id = |value: Option<&Value>| value.and_then(Value::as_u64).map(|id| id as u32);
        for (_, entry) in by_id(&rule["multiAbnormalChains"]) {
            let mut needed = timing::ids(&entry["intersect"]).peekable();
            if needed.peek().is_none() || !needed.all(|id| self.has(play, id)) {
                continue;
            }
            for (key, arrow) in [("redirectedSkillChains", false), ("redirectedSkillArrowChains", true)] {
                if truthy(&entry[key]) {
                    if let to @ Some(_) = id(after(&entry[key], before)) {
                        return Chain { to, arrow, by_buff: false };
                    }
                    break;
                }
            }
            if let to @ Some(_) = id(entry.get("redirect")) {
                return Chain { to, arrow: false, by_buff: true };
            }
            break;
        }
        if let Some((_, to)) = by_id(&rule["abnormalChains"]).into_iter().find(|(id, _)| self.has(play, *id)) {
            return Chain { to: id(Some(to)), arrow: false, by_buff: true };
        }
        let glyphs = &rule["glyphsChains"];
        if glyphs.is_object() {
            let known = self.model.glyphs.known();
            if let Some((_, glyph)) = by_id(glyphs).into_iter().rfind(|(id, _)| known.get(id) == Some(&true)) {
                return Chain { to: id(glyph.get("sub")), arrow: false, by_buff: false };
            }
        }
        if let to @ Some(_) = id(after(&rule["arrowChains"], before)) {
            return Chain { to, arrow: true, by_buff: false };
        }
        Chain { to: id(after(&rule["chains"], before)), arrow: false, by_buff: false }
    }

    /// Whether the skill can be used out of what the character does now. Nothing: the server knows.
    fn interrupts(self: &Arc<Self>, play: &mut Play, rule: &Value, skill: u32, job: u32) -> Option<bool> {
        let Some(now) = play.current else { return Some(true) };
        if now.skill.kind != 1 {
            let falls = truthy(&self.rules.base.knockdowns[job.to_string()][now.skill.id.to_string()]);
            let can = (now.air && truthy(&rule["useSkillWhileAirReaction"])) || (falls && rule["realType"] == "stand");
            return can.then_some(true);
        }
        let before = now.skill.id;
        if play.chained_active && (base(before), sub(before)) == (15, 14) {
            play.chained_active = false;
            self.later(self.slowest(), |_, session, _| session.play.chained_pending = false);
        }
        if self.rules.shared(before) {
            return Some(false);
        }
        let exact = format!("{}-{}", base(before), sub(before));
        let listed = |rule: &Value| {
            rule.as_array().is_some_and(|skills| {
                skills.iter().any(|skill| skill.as_u64() == Some(u64::from(base(before))) || skill == &json!(exact))
            })
        };
        if !listed(&rule["noInterrupt"]) {
            return Some(true);
        }
        Some(by_id(&rule["abnormalInterruption"]).into_iter().any(|(id, skills)| {
            self.has(play, id)
                && match skills {
                    Value::Array(skills) => skills.iter().any(|skill| skill.as_u64() == Some(u64::from(base(before)))),
                    skills => skills.as_u64() == Some(u64::from(base(before))) || skills == "all" || (skills == "others" && base(before) != base(skill)),
                }
        }))
    }

    fn refuse(&self, skill: SkillId, why: &str, out: &mut Out) -> P {
        self.note(|| format!("held back skill:{} ({why})", skill.id));
        out.push(("S_CANNOT_START_SKILL", 4, json!({"skill":{"id":skill.id}})));
        P::Silenced
    }

    fn leave(&self, skill: SkillId, why: &str) -> P {
        self.note(|| format!("not played skill:{} ({why})", skill.id));
        P::Pass
    }

    /// A press of the player. `Silenced`: the server doesn't get it.
    pub(super) fn press(self: &Arc<Self>, session: &mut Session, out: &mut Out, name: &'static str, version: u32, packet: &Packet) -> P {
        let Some(pressed) = skill(packet).filter(|skill| skill.kind == 1 && !skill.npc && skill.id != 0) else {
            return P::Pass;
        };
        if !self.playing(session) {
            return self.leave(pressed, "NGSP is off or it cannot be played now");
        }
        let Some(mut rule) = self.rule(session, pressed) else {
            return self.leave(pressed, "left to the server");
        };
        let (Some(F::Vec3(loc)), Some(F::Angle(w))) = (packet.get("loc"), packet.get("w")) else {
            return P::Pass;
        };
        if ![loc.x, loc.y, loc.z, *w].into_iter().all(f64::is_finite) || self.library.game_id() == 0 {
            return P::Pass;
        }
        let at = Position { loc: *loc, w: *w, exact: false };
        let job = session.book.as_ref().map_or(0, |book| book.job);
        let letting_go = name == "C_PRESS_SKILL" && packet.get("press") != Some(&F::Bool(true));
        let instant = job == BERSERKER && base(pressed.id) == 10 && self.has(&session.play, INSTANT_CHARGE);
        if letting_go && !(session.play.chained_active && job == BERSERKER && base(pressed.id) == 15) {
            if !session.play.confirmed
                && session
                    .play
                    .current
                    .is_some_and(|now| now.local && base(now.skill.id) == base(pressed.id))
            {
                let play = &mut session.play;
                self.cancel(&mut play.retry_timer);
                play.max_sent = play.sent.max(1);
                if play.rejected >= play.sent.max(1) {
                    self.note(|| format!("REJECTED skill:{}", pressed.id));
                    play.casts.remove(&base(pressed.id));
                    self.end(session, out, NO_ANSWER, 0.0, None);
                    return P::Pass;
                }
            }
            if !instant {
                self.let_go(session, out, pressed, &rule, at, job);
            }
            return P::Pass;
        }
        let me = &self.model.me;
        if !self.library.alive() || me.mounted() || me.on_pegasus()
            || (truthy(&rule["onlyOutOfCombat"]) && self.library.in_combat())
            || (truthy(&rule["needWeapon"]) && !self.library.has_weapon())
            || (session.play.carried && !truthy(&rule["useSkillWhileBulldozer"]))
            || timing::ids(&rule["category"]).any(|id| session.disabled_categories.contains(&id))
        {
            return self.leave(pressed, "the server decides if it can be used now");
        }
        if truthy(&rule["strictCooldown"]) && self.cooling(session, pressed.id) {
            return self.refuse(pressed, "cooldown", out);
        }
        if session.play.locks.contains_key(&base(pressed.id)) {
            return self.refuse(pressed, "just used", out);
        }
        if name == "C_PRESS_SKILL" && job == BERSERKER {
            if base(pressed.id) == 15 && session.play.chained_pending && !session.play.chained_active {
                return P::Silenced;
            }
            if instant {
                self.end(session, out, 6, 0.0, None);
                return P::Pass;
            }
        }
        match self.interrupts(&mut session.play, &rule, pressed.id, job) {
            Some(true) => {}
            Some(false) => return self.refuse(pressed, "the skill before can't be stopped", out),
            None => return self.leave(pressed, "the character is hit"),
        }
        let before = session.play.current.map(|action| action.skill.id);
        let chain = self.chain(&session.play, &rule, before);
        let mut target = pressed;
        if let Some(to) = chain.to {
            target = if to >= 100 { plain(to) } else { with_sub(pressed, to) };
            if chain.arrow {
                session.play.position = Some(at);
                self.end(session, out, 4, 0.0, None);
                session.play.arrow = Some((target.id, (self.clock)() + self.timeout()));
                self.note(|| format!("linked skill:{} to:{}", pressed.id, target.id));
                out.push(("S_CONNECT_SKILL_ARROW", 3, json!({"templateId":self.library.template_id(),"skill":target.id,"unk2":1})));
                return P::Pass;
            }
        }
        if target != pressed {
            match self.rule(session, target) {
                Some(next) => rule = next,
                None => return self.leave(target, "left to the server"),
            }
        }
        let buffs = self.buffs(&session.play);
        if (!rule["enableOnAbnormal"].is_null() && !matches_effect(&rule["enableOnAbnormal"], &buffs))
            || matches_effect(&rule["disableOnAbnormal"], &buffs)
        {
            return self.leave(target, "a buff is needed or in the way");
        }
        let linked = target;
        for (id, change) in by_id(&rule["abnormals"]) {
            if !buffs.contains(&id) {
                continue;
            }
            let to = |key: &str| change[key].as_u64().filter(|to| *to != 0).map(|to| to as u32);
            if let Some(to) = to("replaceChain").filter(|_| chain.to.is_some()) {
                target = with_sub(target, to);
            }
            if let Some(to) = to("chain") {
                target = with_sub(target, to);
            }
            if let Some(to) = to("skill") {
                target = plain(to);
            }
        }
        if target != linked {
            match self.rule(session, target) {
                Some(next) => rule = next,
                None => return self.leave(target, "left to the server"),
            }
        }
        if self.cooling(session, target.id) {
            return self.refuse(pressed, "cooldown", out);
        }
        let Some(motion) = self.motion(session, name, &rule, target.id, &buffs, job) else {
            return self.leave(target, "a crowd control, or its speed is unknown");
        };
        if motion.stamina > 0.0 && self.library.stamina() < motion.stamina {
            return self.leave(target, "not enough stamina");
        }

        // From here on it is played.
        session.play.position = Some(at);
        if packet.get("continue") == Some(&F::Bool(true)) {
            self.stop_timers(&mut session.play);
        } else {
            self.end(session, out, if chain.to.is_some() { 4 } else { 6 }, 0.0, None);
        }
        self.lock(&mut session.play, &rule, base(pressed.id), motion.real);
        let ready = rule["canInstantCharge"]["abnormal"].as_u64().is_some_and(|id| buffs.contains(&(id as u32)));
        let wait = self.timeout();
        self.note(|| {
            format!(
                "played skill:{} speed:{} attackSpeed:{} attackSpeedBonus:{} wait:{wait} pressed:{} before:{} buff:{}",
                target.id, motion.speed, self.library.player_number("attackSpeed"),
                self.library.player_number("attackSpeedBonus"), pressed.id, before.unwrap_or(0), chain.by_buff,
            )
        });
        let slow = self.slowed(&session.play, &buffs);
        let speed = motion.real;
        let cast = Cast {
            skill: target,
            stage: if ready { parts(&rule) } else { 0 },
            moving: name == "C_START_SKILL" && packet.get("moving") == Some(&F::Bool(true)),
            distance: 0.0,
            rule: rule.clone(),
            motion,
            slow,
        };
        let (retries, pause) = match () {
            () if truthy(&rule["noRetry"]) || matches_effect(&rule["noRetryWithAbnormal"], &buffs) || truthy(&rule["fastCastBlockCalibration"]) => (0, 0),
            () if truthy(&rule["delayedRetry"]) => DELAYED_RETRIES,
            () => (rule["maxRetryCount"].as_u64().map_or(RETRIES.0, |most| RETRIES.0.min(most as u32)), RETRIES.1),
        };
        self.asked(session, target.id, wait + u64::from(retries) * pause, retries);
        self.begin(session, out, cast, job);
        if matches!(name, "C_START_INSTANCE_SKILL" | "C_START_COMBO_INSTANT_SKILL") {
            let list = |key: &str| packet.get(key).map_or_else(|| json!([]), toolbox_plugin::game_model::value);
            out.push(("S_INSTANCE_ARROW", 4, json!({
                "gameId": self.library.game_id(), "templateId": self.library.template_id(), "skill": target.id,
                "actionId": session.next_id | FIRST_LOCAL_ID, "targets": list("targets"), "endpoints": list("endpoints")
            })));
        }
        self.gain(&mut session.play, &rule["addAbnormal"], speed);
        if retries > 0 {
            let fields = Value::Object(toolbox_plugin::game_model::packet(packet));
            self.again(session, session.next_id, (name, version, fields), retries, pause);
        }
        P::Pass
    }

    /// Sends the press again until the server answered it.
    fn again(self: &Arc<Self>, session: &mut Session, id: u32, press: (&'static str, u32, Value), left: u32, pause: u64) {
        self.cancel(&mut session.play.retry_timer);
        session.play.retry_timer = self.later(pause as f64, move |actor, session, out| {
            let play = &mut session.play;
            play.retry_timer = None;
            if play.confirmed || !play.current.is_some_and(|now| now.local && now.id == id | FIRST_LOCAL_ID) {
                return;
            }
            play.sent += 1;
            out.push(press.clone());
            if left > 1 {
                actor.again(session, id, press.clone(), left - 1, pause);
            }
        });
    }

    /// The next skill played here waits for the server's answer.
    fn asked(&self, session: &mut Session, skill: u32, wait: u64, retries: u32) {
        let now = (self.clock)();
        let play = &mut session.play;
        self.cancel(&mut play.retry_timer);
        play.casts.insert(base(skill), now + wait);
        play.open.retain(|(_, _, until)| now <= *until);
        play.open.push((skill, session.next_id | FIRST_LOCAL_ID, now + wait));
        (play.confirmed, play.sent, play.max_sent, play.rejected, play.server) =
            (false, 1, 1 + retries, 0, None);
    }

    fn begin(self: &Arc<Self>, session: &mut Session, out: &mut Out, cast: Cast, job: u32) {
        let rule = cast.rule.clone();
        self.lose(&mut session.play, &rule["removeAbnormal"]);
        self.play_part(session, out, cast);
        if truthy(&rule["addAttackSpeed"]) {
            self.gain_speed(&mut session.play, &rule["addAttackSpeed"], job);
        }
    }

    fn let_go(self: &Arc<Self>, session: &mut Session, out: &mut Out, skill: SkillId, rule: &Value, at: Position, job: u32) {
        if !session.play.current.is_some_and(|now| now.local && now.skill.id == skill.id)
            || !matches!(rule["type"].as_str(), Some("hold" | "holdInfinite"))
        {
            return;
        }
        session.play.position = Some(at);
        let Some(to) = rule["chainOnRelease"].as_u64() else {
            self.end(session, out, if truthy(&rule["endType51"]) { 51 } else { 10 }, 0.0, None);
            return;
        };
        self.end(session, out, 11, 0.0, None);
        let next = with_sub(skill, to as u32);
        let Some(rule) = self.rule(session, next) else { return };
        let speed = number(&rule["fixedSpeed"]).unwrap_or_else(|| self.attack_speed(&session.play, job));
        self.asked(session, next.id, self.timeout(), 0);
        let motion = Motion { real: speed, speed, animation_speed: speed, effect_scale: 1.0, stamina: 0.0, distance: 1.0, animation: Value::Null, scale_bonus: 1.0 };
        self.begin(session, out, Cast { skill: next, rule: rule.clone(), stage: 0, motion, moving: false, distance: 0.0, slow: 1.0 }, job);
        self.gain(&mut session.play, &rule["addAbnormal"], speed);
    }

    fn motion(&self, session: &Session, name: &str, rule: &Value, skill: u32, buffs: &[u32], job: u32) -> Option<Motion> {
        let mut passives = session.passives.clone();
        passives.extend(self.model.glyphs.known().into_iter().filter_map(|(id, on)| on.then_some(id)));
        passives.extend(self.model.inventory.equipment_passivities().iter().filter_map(|id| u32::try_from(id.as_u64()?).ok()));
        let effects = Effects {
            rules: &self.rules.effects,
            abnormalities: buffs,
            passives: &passives,
            talents: &self.model.talents.perks(),
            polishing: &session.polishing,
        };
        if effects.crowd_controlled(rule) {
            return None;
        }
        let mut motion = effects.motion(name, job, base(skill), self.attack_speed(&session.play, job), rule)?;
        // A Mystic's polished skill grows with an aura.
        if job == MYSTIC && matches!(base(skill), 25 | 27 | 33 | 34 | 37) && buffs.contains(&702000) {
            if let Some(id) = session.polishing_levels.get(&805) {
                motion.effect_scale += motion.effect_scale / motion.scale_bonus * f64::from(id % 100) / 100.0;
            }
        }
        Some(motion)
    }

    fn lock(self: &Arc<Self>, play: &mut Play, rule: &Value, skill: u32, speed: f64) {
        if play.locks.contains_key(&skill) {
            return;
        }
        if truthy(&rule["actionEndLock"]) || truthy(&rule["virtualActionEndLock"]) {
            play.locks.insert(skill, None);
        } else if truthy(&rule["actionStageLock"]) {
            let lock = &rule["actionStageLock"];
            let mut time = number(&lock["time"]).or_else(|| number(lock)).unwrap_or(0.0);
            if !truthy(&rule["fixedSpeed"]) && !truthy(&lock["fixedSpeed"]) {
                time /= speed;
            }
            play.locks.insert(skill, None);
            self.free(play, skill, time);
        } else {
            self.free_all(play);
        }
    }

    fn free(self: &Arc<Self>, play: &mut Play, skill: u32, delay: f64) {
        let Some(timer) = play.locks.get_mut(&skill) else { return };
        self.cancel(timer);
        if delay <= 0.0 {
            play.locks.remove(&skill);
        } else {
            *timer = self.later(delay, move |_, session, _| {
                session.play.locks.remove(&skill);
            });
        }
    }

    fn free_all(&self, play: &mut Play) {
        for (_, mut timer) in play.locks.drain() {
            self.cancel(&mut timer);
        }
    }

    /// The server made the skill usable again.
    pub(super) fn cooldown_reset(self: &Arc<Self>, session: &mut Session, skill: u32) {
        if self.rule(session, plain(skill)).is_some_and(|rule| truthy(&rule["actionEndLock"]) || truthy(&rule["virtualActionEndLock"])) {
            self.free(&mut session.play, base(skill), 0.0);
        }
        session.cooldowns.retain(|id, _| base(*id) != base(skill));
    }

    fn stop_timers(&self, play: &mut Play) {
        self.cancel(&mut play.stage_timer);
        self.cancel(&mut play.answer_timer);
        self.cancel(&mut play.retry_timer);
    }

    fn walk(play: &mut Play, distance: f64, facing: Option<f64>) {
        if let Some(at) = play.position.as_mut().filter(|at| !at.exact && distance != 0.0) {
            let w = facing.unwrap_or(at.w);
            at.loc.x += distance * w.cos();
            at.loc.y += distance * w.sin();
        }
    }

    /// Shows one part of a skill and plans what comes after it.
    fn play_part(self: &Arc<Self>, session: &mut Session, out: &mut Out, mut cast: Cast) {
        let rule = cast.rule.clone();
        let part = cast.stage;
        let many = rule["length"].is_array();
        let of_part = |value: &Value| if many { value[part].clone() } else { value.clone() };
        self.cancel(&mut session.play.answer_timer);
        Self::walk(&mut session.play, cast.distance * cast.motion.distance, None);
        let Some(at) = session.play.position.as_mut() else { return };
        at.exact = false;
        let at = *at;

        let mut animation = of_part(&cast.motion.animation);
        if !animation.is_array() && !cast.moving {
            animation = of_part(&rule["inPlace"]["animSeq"]);
        }
        let mut animation = animation.as_array().cloned().unwrap_or_default();
        cast.distance = number(&of_part(&rule["distance"])).unwrap_or(0.0);
        if cast.slow < 1.0 && cast.distance != 0.0 && animation.is_empty() && !truthy(&rule["ignoreSlows"]) {
            if let Some(steps) = session.book.as_ref().and_then(|book| book.movement(cast.skill.id, part)) {
                cast.distance *= cast.slow;
                animation = steps;
                let alone = animation.len() == 1;
                for step in &mut animation {
                    let distance = if alone { cast.distance.abs() } else { number(&step["distance"]).unwrap_or(0.0) * cast.slow };
                    step["distance"] = distance.into();
                }
            }
        }
        let id = session.next_id | FIRST_LOCAL_ID;
        session.play.current = Some(Action { skill: cast.skill, id, stage: part, local: true, air: false });
        out.push((STAGE.0, STAGE.1, json!({
            "gameId": self.library.game_id(), "templateId": self.library.template_id(), "skill": cast.skill.id, "id": id,
            "loc": at.loc, "w": at.w, "stage": part, "speed": cast.motion.speed, "projectileSpeed": cast.motion.animation_speed,
            "effectScale": cast.motion.effect_scale, "moving": false, "target": 0, "animSeq": animation
        })));

        let speed = cast.motion.real;
        if truthy(&rule["enableVB"]) {
            if let Some(time) = number(&rule["pendingStartTime"]) {
                session.play.chained_pending = true;
                self.later(time / speed, move |_, session, _| {
                    session.play.chained_active = session.play.current.is_some_and(|now| now.local && now.id == id);
                });
            }
        }
        let answered = session.play.confirmed
            && session.play.server.is_some_and(|(skill, stage)| skill / 100 == cast.skill.id / 100 && stage >= part as u64);
        let wait = self.timeout() as f64;
        if is_held(&rule) && part == parts(&rule) {
            if !answered {
                self.expect_answer(session, wait);
            }
            return;
        }
        let lasts = (number(&of_part(&rule["length"])).unwrap_or(0.0) / speed).ceil();
        if !answered && lasts > wait {
            self.expect_answer(session, wait);
        }
        if !cast.moving {
            if let Some(distance) = number(&of_part(&rule["inPlace"]["distance"])) {
                cast.distance = distance;
            }
        }
        let next = if (many && part + 1 < parts(&rule)) || is_held(&rule) {
            cast.stage += 1;
            self.later(lasts, move |actor, session, out| {
                session.play.stage_timer = None;
                actor.play_part(session, out, cast.clone());
            })
        } else {
            let distance = cast.distance * cast.motion.distance;
            let turn = number(&rule["customW"]);
            self.later(lasts, move |actor, session, out| {
                let facing = turn.zip(session.play.position).map(|(turn, at)| at.w + turn);
                session.play.stage_timer = None;
                actor.end(session, out, 0, distance, facing);
            })
        };
        session.play.stage_timer = next;
    }

    fn expect_answer(self: &Arc<Self>, session: &mut Session, wait: f64) {
        session.play.answer_timer = self.later(wait, |actor, session, out| {
            session.play.answer_timer = None;
            actor.unanswered(session, out);
        });
    }

    fn unanswered(self: &Arc<Self>, session: &mut Session, out: &mut Out) {
        if let Some(now) = session.play.current.filter(|now| now.local) {
            self.note(|| format!("NO ANSWER from the server in time skill:{}", now.skill.id));
            // Should it still come, the server's own animation is shown.
            session.play.casts.remove(&base(now.skill.id));
            self.end(session, out, NO_ANSWER, 0.0, None);
        }
    }

    /// Ends what the character does now, `distance` further.
    pub(super) fn end(self: &Arc<Self>, session: &mut Session, out: &mut Out, reason: i32, distance: f64, facing: Option<f64>) {
        self.stop_timers(&mut session.play);
        let Some(now) = session.play.current.take() else { return };
        Self::walk(&mut session.play, distance, facing);
        let play = &mut session.play;
        if play.chained_active {
            (play.chained_active, play.chained_pending) = (false, false);
        }
        if let Some(at) = play.position {
            out.push((END.0, END.1, json!({
                "gameId": self.library.game_id(), "templateId": self.library.template_id(), "skill": now.skill,
                "loc": at.loc, "w": at.w, "type": reason, "id": now.id
            })));
        }
        if !now.local {
            play.ended = Some(now.id);
            return;
        }
        session.next_id = session.next_id.wrapping_add(1) & !FIRST_LOCAL_ID;
        let Some(rule) = self.rule(session, now.skill) else { return };
        let play = &mut session.play;
        if let Some(time) = number(&rule["actionEndLock"]) {
            self.free(play, base(now.skill.id), self.latency() + time);
        } else if truthy(&rule["virtualActionEndLock"]) {
            self.free(play, base(now.skill.id), 0.0);
        }
        self.lose(play, &rule["removeAbnormalEnd"]);
        for (id, delay) in by_id(&rule["removeAbnormalEndPending"]) {
            self.lose_later(play, id, number(delay).unwrap_or(0.0) as u64);
        }
    }

    /// Ends a skill that is played here, and forgets the rest.
    pub(super) fn stop(self: &Arc<Self>, session: &mut Session, out: &mut Out, reason: i32) {
        if session.play.current.is_some_and(|now| now.local) {
            self.end(session, out, reason, 0.0, None);
        }
        self.stop_timers(&mut session.play);
        self.free_all(&mut session.play);
        session.play = Play { rules: std::mem::take(&mut session.play.rules), ..Play::default() };
    }

    pub(super) fn server_stage(self: &Arc<Self>, session: &mut Session, out: &mut Out, packet: &Packet) -> P {
        let (Some(skill), Some(id), Some(stage)) = (skill(packet), integer(packet, "id").map(|id| id as u32), integer(packet, "stage")) else {
            return P::Pass;
        };
        if session.play.ended == Some(id) {
            return P::Silenced;
        }
        let expected = session.play.casts.get(&base(skill.id)).is_some_and(|until| (self.clock)() <= *until);
        let played = self.playing(session) && self.rule(session, skill).is_some();
        let play = &mut session.play;
        if played && (play.hidden.contains(&id) || (stage == 0 && expected)) {
            play.hidden.insert(id);
            // Its own press, or the last one of the same skill when the server chose another version.
            if stage == 0 {
                let answered = play.open.iter().position(|open| open.0 == skill.id)
                    .or_else(|| play.open.iter().rposition(|open| open.0 / 100 == skill.id / 100));
                let answered = answered.map(|at| play.open.remove(at));
                let now = play.current.filter(|now| now.local && answered.is_some_and(|open| open.1 == now.id));
                if let Some(now) = now {
                    self.note(|| if now.skill.id == skill.id {
                        format!("matched skill:{}", skill.id)
                    } else {
                        format!("DIFFERENT skill:{} server:{}", now.skill.id, skill.id)
                    });
                    play.confirmed = true;
                    play.action = id;
                    self.cancel(&mut play.retry_timer);
                } else {
                    self.note(|| format!("late answer skill:{}", skill.id));
                }
            }
            if play.confirmed && play.action == id {
                play.server = Some((skill.id, stage));
                self.cancel(&mut play.answer_timer);
            }
            return P::Silenced;
        }
        if let Some(now) = play.current.filter(|now| now.local) {
            self.note(|| format!("SERVER played skill:{} stage:{stage}", skill.id));
            // The server may still get to the skill that this one replaces. It is shown then.
            if let Some(at) = play.open.iter().position(|open| open.1 == now.id) {
                play.open.remove(at);
                play.casts.remove(&base(now.skill.id));
            }
            self.end(session, out, 6, 0.0, None);
        }
        session.play.current = Some(Action { skill, id, stage: stage as usize, local: false, air: false });
        self.at(session, packet, false);
        P::Pass
    }

    pub(super) fn server_end(self: &Arc<Self>, session: &mut Session, out: &mut Out, packet: &Packet) -> P {
        let Some(id) = integer(packet, "id").map(|id| id as u32) else { return P::Pass };
        let play = &mut session.play;
        if play.ended == Some(id) {
            play.ended = None;
            return P::Silenced;
        }
        if play.hidden.remove(&id) {
            let reason = packet.get("type").map(toolbox_plugin::game_model::value).and_then(|reason| reason.as_i64()).unwrap_or(0);
            let same = play.confirmed && play.action == id && play.current.is_some_and(|now| now.local && Some(now.skill.id) == skill(packet).map(|skill| skill.id));
            if same && SERVER_ENDS.contains(&reason) {
                self.note(|| "the server ended it".into());
                self.at(session, packet, false);
                self.end(session, out, reason as i32, 0.0, None);
            }
            return P::Silenced;
        }
        if play.current.is_some_and(|now| !now.local) {
            play.current = None;
        }
        P::Pass
    }

    /// The server didn't take a press.
    pub(super) fn rejected(self: &Arc<Self>, session: &mut Session, out: &mut Out, packet: &Packet) -> P {
        let Some(skill) = skill(packet) else { return P::Pass };
        let play = &mut session.play;
        if play.casts.get(&base(skill.id)).is_none_or(|until| (self.clock)() > *until) {
            return P::Pass;
        }
        if !play.confirmed && play.current.is_some_and(|now| now.local && base(now.skill.id) == base(skill.id)) {
            play.rejected += 1;
            if play.rejected >= play.sent.max(1) && play.sent >= play.max_sent.max(1) {
                self.note(|| format!("REJECTED skill:{}", skill.id));
                play.casts.remove(&base(skill.id));
                self.end(session, out, NO_ANSWER, 0.0, None);
            }
        }
        P::Silenced
    }

    /// The character was hit: knocked down, pushed or stunned.
    pub(super) fn hit(self: &Arc<Self>, session: &mut Session, out: &mut Out, reaction: &Packet) {
        let Some(skill) = skill(reaction) else { return };
        if session.play.current.is_some_and(|now| now.local) {
            self.end(session, out, 9, 0.0, None);
        }
        session.play.current = Some(Action {
            skill,
            id: integer(reaction, "id").unwrap_or(0) as u32,
            stage: 0,
            local: false,
            air: reaction.get("air") == Some(&F::Bool(true)),
        });
        self.at(session, reaction, false);
        self.free_all(&mut session.play);
    }

    pub(super) fn at(&self, session: &mut Session, packet: &Packet, exact: bool) {
        if let (Some(F::Vec3(loc)), Some(F::Angle(w))) = (packet.get("loc"), packet.get("w")) {
            if [loc.x, loc.y, loc.z, *w].into_iter().all(f64::is_finite) {
                session.play.position = Some(Position { loc: *loc, w: *w, exact });
            }
        }
    }

    /// The link to the next skill that was already shown.
    pub(super) fn linked(&self, session: &mut Session, packet: &Packet) -> P {
        let shown = session.play.arrow.is_some_and(|(to, until)| (self.clock)() <= until && skill(packet).is_some_and(|skill| skill.id == to));
        if shown { P::Silenced } else { P::Pass }
    }

    pub(super) fn server_arrow(&self, session: &mut Session, packet: &Packet) -> P {
        match integer(packet, "actionId") {
            Some(id) if session.play.hidden.contains(&(id as u32)) => P::Silenced,
            _ => P::Pass,
        }
    }

    /// Where the player says to be. Tracks movement while the active local stage is movable,
    /// and silences updates during distance skills so the client does not fight predicted travel.
    pub(super) fn moved(self: &Arc<Self>, session: &mut Session, out: &mut Out, packet: &Packet) -> P {
        let kind = packet.get("type").map(toolbox_plugin::game_model::value).and_then(|kind| kind.as_i64());
        if let Some(now) = session.play.current.filter(|now| now.local) {
            let rule = self.rule(session, now.skill);
            if rule.as_deref().is_some_and(|rule| stage_movable(rule, now.stage)) {
                self.at(session, packet, true);
            }
            if kind == Some(2) {
                self.end(session, out, 33, 0.0, None);
            } else if rule.as_deref().is_some_and(|rule| truthy(&rule["distance"])) {
                return P::Silenced;
            }
        }
        P::Pass
    }

    /// Where the player is in a skill. One that isn't played anymore means nothing to the server.
    pub(super) fn moved_in_skill(&self, session: &mut Session, packet: &Packet) -> P {
        let Some(now) = session.play.current else { return P::Pass };
        if !now.local {
            return P::Pass;
        }
        if skill(packet).is_none_or(|skill| skill.id != now.skill.id) {
            return P::Silenced;
        }
        self.at(session, packet, true);
        P::Pass
    }

    pub(super) fn canceled(self: &Arc<Self>, session: &mut Session, out: &mut Out, packet: &Packet) -> P {
        if session.play.current.is_some_and(|now| now.local) {
            if let Some(reason @ (29 | 30)) = packet.get("type").map(toolbox_plugin::game_model::value).and_then(|reason| reason.as_i64()) {
                self.end(session, out, reason as i32, 0.0, None);
            }
        }
        P::Pass
    }
}
