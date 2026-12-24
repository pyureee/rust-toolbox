//! Never send while the state is locked: NGSP can answer a replayed skill with
//! its own stage before the send returns.
use super::Engine;
use toolbox_plugin::{
    game_model::{self, Packet},
    runtime::Runtime,
    Dispatch, EventMetadata, FieldValue as F, HookFilter, HookOptions, ParsedHookOutcome as P,
};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

const START: &str = "C_START_SKILL";
const PRESS: &str = "C_PRESS_SKILL";
const LOCK: &str = "C_CAN_LOCKON_TARGET";
const REJECT: &str = "S_CANNOT_START_SKILL";
const FOCUS_WINDOW: u64 = 150;
const HIT_DELAY: u64 = 400;
const TIMEOUT: u64 = 1500;
const BLAST: u32 = 111100;
const LOG_LIMIT: usize = 50 * 1024 * 1024;
const SOURCES: &[u32] = &[
    350410, 423120, 423130, 261000, 380100, 30700, 20900, 340200, 181200, 100100, 50300,
];

fn num(e: &Value, k: &str) -> u64 {
    e[k].as_u64().unwrap_or_default()
}
fn skill(e: &Value) -> u32 {
    num(&e["skill"], "id") as u32
}
fn group(id: u32) -> u32 {
    id / 10000
}
fn rank(id: u32) -> Option<u32> {
    match id {
        110100..=111100 if id % 100 == 0 => Some(id),
        111101 | 111102 => Some(111100),
        _ => None,
    }
}
fn predecessor(target: u32, previous: u32) -> bool {
    matches!((target, previous), (16, 11 | 27) | (27, 11 | 16 | 40))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Source,
    Blast,
    Recovery,
    Main,
    Final,
    Vortex,
    Charge,
    Energy,
}
#[derive(Clone, Copy, Debug, Default)]
struct Stage {
    skill: u32,
    id: u64,
    until: u64,
    server_ended: bool,
}
#[derive(Default, Debug)]
struct Guard {
    group: u32,
    deadline: u64,
    server: Option<u64>,
    local: Option<u64>,
    hit: bool,
    ended: bool,
}
#[derive(Debug)]
struct Pending {
    phase: Phase,
    request: Value,
    deadline: u64,
    edict: bool,
    source: u32,
    local: Option<u64>,
    server: Option<u64>,
    ended: bool,
    ready: u64,
    cd: bool,
    targeting: bool,
    confirmed: bool,
    release: Option<Value>,
    queries: BTreeMap<u64, Value>,
    waiting: HashSet<u64>,
    denied: HashSet<u64>,
}
impl Pending {
    fn new(phase: Phase, request: Value, c: &View) -> Self {
        Self {
            phase,
            request,
            deadline: c.now + TIMEOUT,
            edict: c.edict,
            source: 0,
            local: None,
            server: None,
            ended: false,
            ready: 0,
            cd: false,
            targeting: false,
            confirmed: false,
            release: None,
            queries: BTreeMap::new(),
            waiting: HashSet::new(),
            denied: HashSet::new(),
        }
    }
    fn target(&self) -> u32 {
        group(skill(&self.request))
    }
    fn adjust(&mut self, c: &View) {
        let id = skill(&self.request);
        if matches!(id % 100, 10 | 20)
            && (self.edict || c.edict)
            && matches!(self.target(), 16 | 27)
        {
            self.request["skill"]["id"] = json!(id - id % 100 + if c.edict { 20 } else { 10 });
        }
    }
}
#[derive(Default)]
pub(super) struct Priest {
    pending: Option<Pending>,
    local: Option<Stage>,
    server: Option<Stage>,
    guard: Option<Guard>,
    focus: Option<(u32, u64)>,
    failed_energy: bool,
    pub(super) learned: Option<u32>,
    cool: HashMap<u32, u64>,
    bypass: u64,
    blast_off: bool,
    timer: Option<u64>,
    /// Empty while the helper is off.
    hooks: Vec<u64>,

    log: Option<(File, usize)>,
    log_hooks: Vec<u64>,
    targets: HashMap<u64, u64>,
    focus_cd: HashMap<u32, (u64, Option<u64>)>,
    watch_until: u64,
}
#[derive(Clone, Copy)]
struct View {
    now: u64,
    aspd: f64,
    mana: f64,
    edict: bool,
    chain: bool,
    me: u64,
}
#[derive(Default)]
struct Output {
    stop: bool,
    replace: Option<u32>,
    send: Vec<(&'static str, Value)>,
}
impl Output {
    fn hold(&mut self) {
        self.stop = true
    }
    fn cast(&mut self, n: &'static str, e: Value) {
        self.send.push((n, e))
    }
}
impl Priest {
    fn clear(&mut self) {
        self.pending = None;
        self.guard = None;
        self.focus = None;
        self.local = None;
        self.server = None;
        self.failed_energy = false;
        self.bypass = 0;
    }
    fn reset(&mut self, full: bool) {
        self.clear();
        self.cool.clear();
        self.targets.clear();
        self.focus_cd.clear();
        self.watch_until = 0;
        if full {
            self.learned = None
        }
    }
    fn trace(&mut self, kind: &str, mut fields: Value) {
        let Some((file, size)) = self.log.as_mut() else {
            return;
        };
        fields["time"] =
            json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        fields["kind"] = json!(kind);
        let line = fields.to_string();
        *size += line.len() + 1;
        if *size > LOG_LIMIT || writeln!(file, "{line}").is_err() {
            self.log = None;
        }
    }
    fn cooling(&self, g: u32, now: u64) -> bool {
        self.cool.get(&g).is_some_and(|t| *t > now)
    }
    fn queue(&mut self, phase: Phase, event: Value, c: &View, source: Option<Stage>) {
        let mut q = Pending::new(phase, event, c);
        if let Some(s) = source {
            q.source = s.skill;
            q.ended = s.server_ended;
            q.local = self.local.filter(|a| a.skill == s.skill).map(|a| a.id);
            q.server = self.server.filter(|a| a.skill == s.skill).map(|a| a.id);
        }
        if self.log.is_some() {
            self.trace(
                "queue",
                json!({"phase":format!("{phase:?}"),"skill":skill(&q.request),"source":q.source}),
            )
        }
        self.pending = Some(q);
    }
    fn source(&self, ok: impl Fn(u32) -> bool) -> Option<Stage> {
        self.server
            .filter(|s| ok(s.skill))
            .or_else(|| self.local.filter(|s| ok(s.skill)))
    }
    fn request(&mut self, mut e: Value, c: &View, out: &mut Output) {
        let id = skill(&e);
        let g = group(id);
        let now = c.now;
        if e["skill"]["type"] != 1 || e["skill"]["npc"] == true {
            self.pending = None;
            self.guard = None;
            return;
        }
        if let Some((release, at)) = self.focus {
            let age = now.saturating_sub(at);
            if age >= FOCUS_WINDOW || (g == 19 && id % 100 == 0) {
                self.focus = None
            } else if release == id
                && self
                    .local
                    .or(self.server)
                    .is_some_and(|s| group(s.skill) != 19)
            {
                self.trace("focus-stale-release",json!({"skill":id,"elapsedMs":age,"replacement":self.local.or(self.server).map(|s|s.skill)}));
                return out.hold();
            }
        }
        if id != 350410 {
            self.failed_energy = false
        }
        if id == 350410 && self.failed_energy {
            out.cast(REJECT, json!({"skill":e["skill"]}));
            return out.hold();
        }
        let first = e["continue"] != true && e["w"].as_f64().is_some_and(f64::is_finite);
        if self.guard.as_ref().is_some_and(|a| {
            now >= a.deadline || !first || !(g == 40 || g == a.group || (g == 16 && a.group == 27))
        }) {
            self.guard = None
        }
        if let Some(q) = self.pending.as_mut() {
            if q.phase == Phase::Energy && g == 35 {
                if id == 350410 {
                    q.release = Some(e)
                } else if id == 350400 {
                    q.request = e
                } else {
                    return;
                }
                return out.hold();
            }
            if first && g == q.target() && q.phase != Phase::Charge {
                if q.phase == Phase::Final && matches!(id, 161111 | 161121) {
                    e["skill"]["id"] = json!(id - 1)
                }
                q.request = e;
                if q.phase != Phase::Main {
                    out.hold()
                }
                return;
            }
            self.pending = None;
        }
        if !first {
            return;
        }
        if matches!(id, 401010 | 401020) && self.guard.is_some() && !self.cooling(40, now) {
            self.queue(Phase::Vortex, e, c, None);
            return out.hold();
        }
        if id == 350400 && !self.cooling(35, now) {
            if let Some(src) = self.source(|s| group(s) == 40 || matches!(s, 423120 | 423130)) {
                self.queue(Phase::Energy, e, c, Some(src));
                return out.hold();
            }
        }
        if !matches!(g, 16 | 27) {
            return;
        }
        let delay = (HIT_DELAY as f64 / c.aspd.max(0.1)) as u64;
        if self.cooling(g, now + delay) {
            return;
        }
        if g == 16
            && self.guard.as_ref().is_some_and(|a| a.group == 27)
            && matches!(id % 100, 0 | 10 | 20 | 11 | 21)
        {
            if matches!(id, 161111 | 161121) {
                e["skill"]["id"] = json!(id - 1)
            }
            self.queue(Phase::Final, e, c, None);
            return out.hold();
        }
        if !matches!(id % 100, 0 | 10 | 20) || now < self.bypass || self.cooling(11, now) {
            return;
        }
        if self.local.or(self.server).is_some_and(|s| {
            s.until > now && (group(s.skill) == g || predecessor(g, group(s.skill)))
        }) {
            return;
        }
        if g == 27 && c.chain {
            if matches!(id, 271110 | 271120) {
                out.replace = Some(id + 1)
            }
            return;
        }
        let blast = self.learned.unwrap_or(BLAST);
        if self.blast_off
            || rank(blast) != Some(blast)
            || c.mana < (if g == 16 { 319. } else { 190. })
        {
            return;
        }
        if let Some(src) = self.source(|s| SOURCES.contains(&s)) {
            self.queue(Phase::Source, e, c, Some(src));
            return out.hold();
        }
        self.guard = None;
        self.queue(Phase::Blast, e, c, None);
        out.replace = Some(if blast == 111100 {
            if c.edict || id % 100 == 20 {
                111102
            } else {
                111101
            }
        } else {
            blast
        });
    }
    fn interrupt(&mut self, name: &str, e: Value, c: &View, out: &mut Output) {
        let id = skill(&e);
        if name == PRESS && id == 280200 {
            if let Some(q) = self.pending.as_mut().filter(|q| q.phase == Phase::Charge) {
                if e["press"] == false {
                    self.pending = None
                } else {
                    q.request = e
                }
                return out.hold();
            }
        }
        if name == "C_CANCEL_SKILL"
            && self.pending.as_ref().is_some_and(|q| {
                q.target() == group(id)
                    && (q.phase == Phase::Charge || q.phase == Phase::Energy && !q.targeting)
            })
        {
            out.hold()
        }
        self.pending = None;
        self.guard = None;
        self.failed_energy = false;
        if name == PRESS
            && id == 280200
            && e["press"] == true
            && e["skill"]["type"] == 1
            && e["w"].as_f64().is_some_and(f64::is_finite)
            && !self.cooling(28, c.now)
        {
            if let Some(s) = self.source(|s| matches!(s, 401010 | 401020 | 50300)) {
                self.queue(Phase::Charge, e, c, Some(s));
                out.hold()
            }
        }
    }
    fn stage(&mut self, e: &Value, local: bool, c: &View) {
        let id = num(e, "id");
        let sk = skill(e);
        let g = group(sk);
        let speed = e["speed"].as_f64().unwrap_or_default();
        let length = e["animSeq"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| num(x, "duration"))
            .sum::<u64>();
        let duration = if length == 0 {
            3000
        } else {
            (length as f64 / speed.max(0.1)).ceil() as u64
        };
        let st = Stage {
            skill: sk,
            id,
            until: c.now + duration,
            server_ended: false,
        };
        if g == 19 && sk % 100 == 0 {
            self.focus = None
        }
        if local {
            self.local = Some(st)
        } else {
            self.server = Some(st);
            // Native NGSP may match a server stage to its local animation, or
            // use the server stage alone for lock-on and movement skills.
            if self.local.is_some_and(|s| s.skill != sk) {
                self.local = None
            }
        }
        if let Some(a) = self.guard.as_mut() {
            if a.group == g {
                if local {
                    a.local = Some(id)
                } else {
                    a.server = Some(id)
                }
            } else if g != 11 {
                self.guard = None
            }
        }
        let Some(q) = self.pending.as_mut() else {
            return;
        };
        match q.phase {
            Phase::Source | Phase::Energy | Phase::Charge if !q.targeting && sk == q.source => {
                if local {
                    q.local = Some(id)
                } else {
                    q.server = Some(id)
                }
            }
            Phase::Energy if sk == 350400 && q.targeting => {
                if !local {
                    q.confirmed = true;
                    q.server = Some(id)
                } else {
                    q.local = Some(id)
                }
            }
            Phase::Final if g == 27 => {}
            Phase::Vortex if self.guard.as_ref().is_some_and(|a| g == a.group) => {}
            Phase::Recovery if g == 11 => {}
            Phase::Blast if g == 11 => {
                if local {
                    q.local = Some(id)
                } else if !q.confirmed {
                    if !speed.is_finite() || speed <= 0.0 {
                        q.phase = Phase::Recovery;
                        q.deadline = c.now + TIMEOUT;
                        return;
                    }
                    q.server = Some(id);
                    q.confirmed = true;
                    q.ready = c.now + (HIT_DELAY as f64 / speed).ceil() as u64;
                }
            }
            _ => self.pending = None,
        }
    }
    fn end(&mut self, e: &Value, local: bool, c: &View, out: &mut Output) {
        let id = num(e, "id");
        let reason = num(e, "type");
        let stage = if local { self.local } else { self.server }.filter(|s| s.id == id);
        if let Some(s) = stage {
            if reason == 6 && group(s.skill) == 19 && s.skill % 100 == 0 {
                self.focus = Some((s.skill + 10, c.now));
            }
            if local {
                self.local = None
            } else {
                self.server = None;
                // The native port rewrites a paired server END to the local action ID
                // downstream. There is no second local END for that pair.
                if self.local.is_some_and(|a| a.skill == s.skill) {
                    self.local = None
                } else if let Some(l) = self
                    .local
                    .as_mut()
                    .filter(|l| group(l.skill) == group(s.skill))
                {
                    l.server_ended = reason == 0;
                }
            }
        }
        // A divergent visual is ended by NGSP just AFTER the server
        // confirmed that same cast. That is not a rejected or cancelled cast.
        if local
            && reason == 6
            && stage.is_some_and(|s| {
                self.server
                    .is_some_and(|a| group(a.skill) == group(s.skill))
            })
        {
            return;
        }
        if let Some(g) = self.guard.as_mut() {
            if (if local { g.local } else { g.server }) == Some(id) {
                if reason != 0 {
                    self.guard = None;
                    if self
                        .pending
                        .as_ref()
                        .is_some_and(|p| matches!(p.phase, Phase::Final | Phase::Vortex))
                    {
                        self.pending = None
                    }
                } else if !local {
                    g.ended = true
                }
            }
        }
        let Some(q) = self.pending.as_mut() else {
            return;
        };
        if (if local { q.local } else { q.server }) != Some(id) {
            return;
        }
        if q.phase == Phase::Energy && (q.targeting || reason != 0) {
            self.fail_energy(out);
            return;
        }
        if reason != 0 {
            self.pending = None;
            return;
        }
        if !local {
            q.ended = true
        }
        if q.phase == Phase::Blast && !q.confirmed {
            q.phase = Phase::Recovery;
            q.deadline = c.now + TIMEOUT
        }
    }
    fn fail_energy(&mut self, out: &mut Output) {
        if let Some(q) = self.pending.take() {
            for (_, mut query) in q.queries {
                query["success"] = json!(false);
                out.cast("S_CAN_LOCKON_TARGET", query)
            }
            out.cast(REJECT, json!({"skill":q.request["skill"]}));
            self.failed_energy = true;
        }
    }
    fn main_cast(&mut self, mut q: Pending, c: &View, out: &mut Output) {
        q.adjust(c);
        let group = q.target();
        q.phase = Phase::Main;
        q.deadline = c.now + TIMEOUT;
        self.bypass = c.now + 300;
        self.guard = Some(Guard {
            group,
            deadline: q.deadline,
            ..Default::default()
        });
        out.cast(START, q.request.clone());
        self.pending = Some(q);
    }
    fn resume(&mut self, mut q: Pending, c: &View, out: &mut Output) {
        q.adjust(c);
        self.request(q.request.clone(), c, out);
        if !out.stop {
            if let Some(id) = out.replace.take() {
                q.request["skill"]["id"] = json!(id)
            }
            out.cast(START, q.request)
        }
    }
    fn tick(&mut self, c: &View, out: &mut Output) {
        let Some(mut q) = self.pending.take() else {
            return;
        };
        if c.now >= q.deadline {
            if q.phase == Phase::Blast {
                q.phase = Phase::Recovery;
                q.deadline = c.now + TIMEOUT
            } else {
                if q.phase == Phase::Energy {
                    self.pending = Some(q);
                    self.fail_energy(out)
                } else if q.phase != Phase::Main {
                    self.guard = None
                }
                return;
            }
        }
        let idle = self.local.is_none() && self.server.is_none();
        let finished = q.ended && !self.local.is_some_and(|l| l.skill == q.source);
        match q.phase {
            Phase::Blast
                if q.confirmed && q.cd && c.now >= q.ready && !self.cooling(q.target(), c.now) =>
            {
                return self.main_cast(q, c, out)
            }
            Phase::Recovery if idle && !c.chain && !self.cooling(q.target(), c.now) => {
                return self.main_cast(q, c, out)
            }
            Phase::Source if finished => return self.resume(q, c, out),
            Phase::Charge if finished => {
                if !self.cooling(28, c.now) {
                    out.cast(PRESS, q.request)
                }
                return;
            }
            Phase::Final | Phase::Vortex => {
                let Some(a) = self.guard.as_ref() else { return };
                if q.phase == Phase::Final
                    && a.hit
                    && a.server.is_some()
                    && self.server.map(|v| v.id) == a.server
                    && !self.cooling(16, c.now)
                {
                    return self.main_cast(q, c, out);
                }
                if a.ended
                    && a.server.is_some()
                    && !self.local.is_some_and(|s| Some(s.id) == a.local)
                {
                    self.guard = None;
                    if !self.cooling(q.target(), c.now) {
                        self.resume(q, c, out)
                    }
                    return;
                }
            }
            Phase::Energy => {
                if !q.targeting && finished {
                    if self.cooling(35, c.now) {
                        self.pending = Some(q);
                        return self.fail_energy(out);
                    }
                    q.targeting = true;
                    q.server = None;
                    q.local = None;
                    out.cast(START, q.request.clone());
                }
                if q.confirmed {
                    for (&target, query) in &q.queries {
                        if q.waiting.insert(target) {
                            out.cast(LOCK, query.clone())
                        }
                    }
                    if q.waiting.is_empty() {
                        if q.release
                            .as_ref()
                            .is_some_and(|release| q.denied.contains(&num(release, "target")))
                        {
                            self.pending = Some(q);
                            return self.fail_energy(out);
                        }
                        if let Some(release) = q.release {
                            out.cast(START, release)
                        }
                        return;
                    }
                }
            }
            _ => {}
        }
        self.pending = Some(q);
    }
    fn observe(&mut self, name: &str, e: Value, fake: bool, c: &View) -> Output {
        let id = skill(&e);
        let g = group(id);
        let mut out = Output::default();
        let target = num(&e, "target");
        // The other packets are logged by priest_trace.
        if self.log.is_some()
            && !matches!(
                name,
                "C_PLAYER_LOCATION" | "S_EACH_SKILL_RESULT" | LOCK | "S_CAN_LOCKON_TARGET"
            )
        {
            let kind = match name {
                "S_ACTION_STAGE" => "stage",
                "S_ACTION_END" => "end",
                REJECT => "cannot-start",
                "S_START_COOLTIME_SKILL" | "S_DECREASE_COOLTIME_SKILL" => "cooldown",
                _ => "input",
            };
            let mut entry = e.clone();
            entry["skill"] = json!(id);
            entry["fake"] = json!(fake);
            entry["packet"] = json!(name);
            entry["edict"] = json!(c.edict);
            entry["chainBuff"] = json!(c.chain);
            entry["mana"] = json!(c.mana);
            entry["aspd"] = json!(c.aspd);
            entry["localSkill"] = json!(self.local.map(|s| s.skill));
            entry["serverSkill"] = json!(self.server.map(|s| s.skill));
            entry["blastCooldown"] = json!(self.cool.get(&11).map(|d| d.saturating_sub(c.now)));
            entry["skillCooldown"] = json!(self.cool.get(&g).map(|d| d.saturating_sub(c.now)));
            entry["pending"] = json!(self.pending.as_ref().map(|q| format!("{:?}", q.phase)));
            self.trace(kind, entry)
        }
        match name {
            START => self.request(e, c, &mut out),
            "C_PLAYER_LOCATION" => {
                if let Some(q) = &mut self.pending {
                    q.request["loc"] = e["loc"].clone();
                    if let Some(r) = &mut q.release {
                        r["loc"] = e["loc"].clone()
                    }
                }
            }
            LOCK => {
                if g == 35 {
                    if self.failed_energy {
                        let mut answer = e;
                        answer["success"] = json!(false);
                        out.cast("S_CAN_LOCKON_TARGET", answer);
                        out.hold()
                    } else if let Some(q) =
                        self.pending.as_mut().filter(|p| p.phase == Phase::Energy)
                    {
                        if q.queries.len() >= 8 && !q.queries.contains_key(&target) {
                            let mut answer = e;
                            answer["success"] = json!(false);
                            out.cast("S_CAN_LOCKON_TARGET", answer)
                        } else {
                            q.queries.insert(target, e);
                        }
                        out.hold();
                    }
                }
            }
            "S_CAN_LOCKON_TARGET" if g == 35 && !fake => {
                if let Some(q) = self.pending.as_mut().filter(|p| p.phase == Phase::Energy) {
                    if q.waiting.remove(&target) {
                        q.queries.remove(&target);
                        if e["success"] == true {
                            q.denied.remove(&target);
                        } else {
                            q.denied.insert(target);
                        }
                        // The native NGSP lets this real answer through. Never send it twice.
                    }
                }
            }
            "S_ACTION_STAGE" if num(&e, "gameId") == c.me => self.stage(&e, fake, c),
            "S_ACTION_END" if num(&e, "gameId") == c.me => self.end(&e, fake, c, &mut out),
            "S_START_COOLTIME_SKILL" | "S_DECREASE_COOLTIME_SKILL" => {
                let ms = num(&e, "cooldown");
                self.cool.insert(g, c.now + ms);
                if name == "S_START_COOLTIME_SKILL" && !fake && ms > 0 {
                    if let Some(q) = self
                        .pending
                        .as_mut()
                        .filter(|q| q.phase == Phase::Blast && g == 11)
                    {
                        q.cd = true
                    }
                    if let Some(a) = self.guard.as_mut().filter(|a| {
                        a.group == 27
                            && g == 27
                            && a.server.is_some()
                            && a.server == self.server.map(|s| s.id)
                    }) {
                        a.hit = true
                    }
                }
            }
            "S_EACH_SKILL_RESULT"
                if !fake
                    && g == 27
                    && e["type"] == 1
                    && e["targeting"] == 0
                    && e["time"].is_number()
                    && e["value"].as_f64().unwrap_or_default() > 0.0
                    && (num(&e, "source") == c.me || num(&e, "owner") == c.me) =>
            {
                if let Some(a) = self.guard.as_mut().filter(|a| {
                    a.group == 27
                        && !a.ended
                        && a.server == Some(num(&e, "id"))
                        && a.server == self.server.map(|s| s.id)
                }) {
                    a.hit = true
                }
            }
            REJECT => {
                if !fake
                    && self
                        .guard
                        .as_ref()
                        .is_some_and(|a| g == a.group && a.server.is_none())
                {
                    self.guard = None;
                    if self
                        .pending
                        .as_ref()
                        .is_some_and(|q| matches!(q.phase, Phase::Final | Phase::Vortex))
                    {
                        self.pending = None
                    }
                }
                if let Some(q) = self.pending.as_mut() {
                    match q.phase {
                        Phase::Blast if g == 11 && !q.confirmed => {
                            q.phase = Phase::Recovery;
                            q.deadline = c.now + TIMEOUT
                        }
                        Phase::Energy if id == 350400 && q.targeting && !q.confirmed && !fake => {
                            self.fail_energy(&mut out)
                        }
                        Phase::Main if g == q.target() => self.pending = None,
                        Phase::Charge if !fake && q.source == id && q.server.is_none() => {
                            self.pending = None
                        }
                        _ => {}
                    }
                }
            }
            n if n.starts_with("C_") => self.interrupt(name, e, c, &mut out),
            _ => {}
        }
        out
    }
}

// The skill being replayed right now, so NGSP predicts it like a real key press.
// Skills sent by anything else stay untouched.
// They share a number for it, written the same way in NGSP.
fn replayed(name: &str, skill: u32) -> u64 {
    let kind = match name {
        START => 1,
        PRESS => 2,
        _ => 3,
    };
    kind << 32 | u64::from(skill)
}
struct ReplayGuard<'a>(&'a AtomicU64, u64);
impl Drop for ReplayGuard<'_> {
    fn drop(&mut self) {
        self.0.store(self.1, Ordering::Release);
    }
}
fn send(d: &mut Dispatch, replay: &AtomicU64, name: &'static str, event: &Value) -> Result<()> {
    let version = match name {
        START => 7,
        PRESS | REJECT => 4,
        LOCK | "S_CAN_LOCKON_TARGET" => 3,
        _ => anyhow::bail!("Unexpected priest event {name}"),
    };
    let _tag = ReplayGuard(replay, replay.swap(replayed(name, skill(event)), Ordering::AcqRel));
    toolbox_plugin::packet::send_ref(d, name, version, event)?;
    Ok(())
}

const PRIEST: u32 = 6;
const FILE: &str = "priest.json";
const HOOKS: &[(&str, u32)] = &[
    (START, 7),
    (PRESS, 4),
    (LOCK, 3),
    ("C_PLAYER_LOCATION", 5),
    ("C_CANCEL_SKILL", 3),
    ("C_START_TARGETED_SKILL", 7),
    ("C_START_COMBO_INSTANT_SKILL", 6),
    ("C_START_INSTANCE_SKILL", 7),
    ("C_START_INSTANCE_SKILL_EX", 5),
    ("C_NOTIMELINE_SKILL", 3),
    ("S_ACTION_STAGE", 9),
    ("S_ACTION_END", 5),
    ("S_START_COOLTIME_SKILL", 3),
    ("S_DECREASE_COOLTIME_SKILL", 3),
    (REJECT, 4),
    ("S_CAN_LOCKON_TARGET", 3),
    ("S_CREATURE_LIFE", 3),
];
const LOG_HOOKS: &[(&str, u32)] = &[
    (START, 7),
    ("C_CANCEL_SKILL", 3),
    (LOCK, 3),
    ("S_CAN_LOCKON_TARGET", 3),
    ("S_ABNORMALITY_BEGIN", 4),
    ("S_ABNORMALITY_REFRESH", 2),
    ("S_START_COOLTIME_SKILL", 3),
    ("S_DECREASE_COOLTIME_SKILL", 3),
    ("S_EACH_SKILL_RESULT", 14),
    (REJECT, 4),
];

fn options(name: &str, order: f64) -> HookOptions {
    let incoming = name.starts_with("S_");
    HookOptions {
        order,
        once: false,
        filter: HookFilter {
            incoming: Some(incoming),
            fake: if incoming { None } else { Some(false) },
            silenced: if incoming { None } else { Some(false) },
            modified: None,
        },
    }
}

impl Engine {
    /// Listens to nothing but the skill list until the command turns it on.
    pub(crate) fn install_priest(
        self: &Arc<Self>,
        runtime: &mut Runtime,
        d: &mut Dispatch,
    ) -> Result<()> {
        if d.major_patch_version() != 100 {
            return Ok(());
        }
        let weak = Arc::downgrade(self);
        runtime.hook_parsed_readonly(
            &self.owner,
            d,
            "S_SKILL_LIST",
            2,
            HookOptions::default(),
            move |_, fields, _, _| {
                let engine = weak.upgrade()?;
                let F::Array(skills) = fields.get("skills")? else {
                    return None;
                };
                let learned = skills
                    .iter()
                    .filter_map(F::as_object)
                    .filter(|skill| skill.get("active") == Some(&F::Bool(true)))
                    .filter_map(|skill| rank(u32::try_from(skill.get("id")?.as_u64()?).ok()?))
                    .max();
                engine.priest.lock().unwrap().learned = Some(learned.unwrap_or(0));
                None
            },
        )?;
        let engine = self.clone();
        runtime.register_command(&self.owner, &["mm"], move |_, d, args| {
            engine.priest_command(d, args)?;
            Ok(Value::Null)
        })?;
        let saved = std::fs::read(self.root.join(FILE)).unwrap_or_default();
        let saved: Value = serde_json::from_slice(&saved).unwrap_or_default();
        self.priest.lock().unwrap().blast_off = saved["blast"] == false;
        if saved["enabled"] == true {
            if let Err(e) = self.priest_on(d) {
                self.error(e);
            }
        }
        Ok(())
    }

    /// Not in config.json: the settings page shows everything that is in there.
    fn priest_save(&self, enabled: bool, blast: bool) -> Result<()> {
        let saved = json!({"enabled":enabled,"blast":blast});
        toolbox_plugin::desktop::write_json(&self.root.join(FILE), &saved)
    }

    fn priest_command(self: &Arc<Self>, d: &mut Dispatch, args: &[String]) -> Result<()> {
        let args: Vec<_> = args.iter().map(|arg| arg.to_ascii_lowercase()).collect();
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        let word = |on| if on { "on" } else { "off" };
        let (on, blast) = {
            let p = self.priest.lock().unwrap();
            (!p.hooks.is_empty(), !p.blast_off)
        };
        let message = match args[..] {
            ["priest"] => {
                self.priest_save(!on, blast)?;
                if on {
                    self.priest_off(d);
                } else {
                    self.priest_on(d)?;
                }
                format!("Priest helper is {}.{}", word(!on), self.priest_waits())
            }
            ["priest", "status"] => {
                format!("Priest helper is {}.{}", word(on), self.priest_waits())
            }
            ["priest", "blast"] | ["priest", "blast", "on" | "off"] => {
                let blast = args.get(2).map_or(!blast, |arg| *arg == "on");
                self.priest_save(on, blast)?;
                let mut p = self.priest.lock().unwrap();
                p.blast_off = !blast;
                if p.blast_off
                    && p.pending.as_ref().is_some_and(|q| {
                        matches!(q.phase, Phase::Blast | Phase::Source | Phase::Recovery)
                    })
                {
                    p.pending = None
                }
                format!("Priest auto Blast is {}.", word(blast))
            }
            ["priest", "debug"] if on => match self.priest_log(d)? {
                Some(path) => format!("Priest log is on: {}", path.display()),
                None => "Priest log is off.".into(),
            },
            _ => {
                let line = [&["mm"][..], &args[..]].concat().join(" ");
                return self
                    .chat
                    .message(d, None, &format!("Unknown command \"{line}\""));
            }
        };
        self.message(d, &message)
    }

    /// Why it does nothing yet although it is on.
    fn priest_waits(&self) -> &'static str {
        if self.priest.lock().unwrap().hooks.is_empty() {
            ""
        } else if self.library.job() != PRIEST {
            " It starts working when you play a Priest."
        } else if !self.state.lock().unwrap().enabled {
            " It starts working when macros are enabled."
        } else if !self.ngsp_on() {
            " It starts working when NGSP is on."
        } else {
            ""
        }
    }

    fn ngsp_on(&self) -> bool {
        self.runtime.command_owner("ngsp").as_deref() == Some("ngsp_100")
            && self
                .settings
                .get("ngsp_100")
                .is_ok_and(|ngsp| ngsp.data_shared()["enabled"] == true)
    }

    fn priest_view(&self) -> Option<View> {
        let me = &self.model.me;
        if self.library.job() != PRIEST
            || !self.library.alive()
            || me.mounted()
            || me.on_pegasus()
            || me.in_battleground()
            || me.in_civil_unrest()
        {
            return None;
        }
        {
            let state = self.state.lock().unwrap();
            if !state.enabled || state.reloading {
                return None;
            }
        }
        let game = self.game.snapshot();
        if game.loading
            || game.is_tba
            || game.state != toolbox_plugin::game::State::Ingame
            || !self.ngsp_on()
        {
            return None;
        }
        let buff = |id| me.abnormality(id).is_some_and(|(_, ms)| ms > 0);
        let speed = self.library.aspd();
        Some(View {
            now: (self.clock)(),
            me: self.library.game_id(),
            aspd: if speed.is_finite() && speed > 0. {
                speed
            } else {
                1.
            },
            edict: buff(805800),
            chain: buff(806104),
            mana: self.library.player_number("mana"),
        })
    }

    /// Forgets everything it was waiting for.
    pub(super) fn priest_stop(&self, reset: bool) {
        let mut p = self.priest.lock().unwrap();
        if let Some(timer) = p.timer.take() {
            self.runtime.clone().cancel_timer(timer);
        }
        p.clear();
        if reset {
            p.reset(true)
        }
    }

    fn priest_off(&self, d: &mut Dispatch) {
        self.priest_stop(false);
        let hooks = {
            let mut p = self.priest.lock().unwrap();
            p.reset(false);
            p.log = None;
            let mut hooks = std::mem::take(&mut p.hooks);
            hooks.append(&mut p.log_hooks);
            hooks
        };
        for hook in hooks {
            d.unhook(hook);
        }
    }

    fn priest_on(self: &Arc<Self>, d: &mut Dispatch) -> Result<()> {
        let mut hooks = vec![];
        let result = self.priest_hooks(d, &mut hooks);
        if result.is_err() {
            for hook in hooks {
                d.unhook(hook);
            }
        } else {
            self.priest.lock().unwrap().hooks = hooks;
        }
        result
    }

    fn priest_hooks(self: &Arc<Self>, d: &mut Dispatch, hooks: &mut Vec<u64>) -> Result<()> {
        let mut runtime = self.runtime.clone();
        for &(name, version) in HOOKS {
            let order = if name.starts_with("S_") { -100. } else { -20. };
            let weak = Arc::downgrade(self);
            hooks.push(runtime.hook_parsed(
                &self.owner,
                d,
                name,
                version,
                options(name, order),
                move |d, fields, fake, _| {
                    let Some(engine) = weak.upgrade() else {
                        return P::Pass;
                    };
                    engine
                        .priest_hook(d, name, fields, fake)
                        .unwrap_or_else(|e| {
                            engine.error(e);
                            P::Pass
                        })
                },
            )?);
        }
        // Everyone's hits arrive here, so look at them only while waiting for one.
        let weak = Arc::downgrade(self);
        let name = "S_EACH_SKILL_RESULT";
        hooks.push(runtime.hook_lazy_readonly(
            &self.owner,
            d,
            name,
            14,
            options(name, -100.),
            move |d, view, fake, _| {
                let engine = weak.upgrade()?;
                engine.priest.lock().unwrap().guard.as_ref()?;
                let result = view.parsed(d).and_then(|fields| {
                    let own = ["source", "owner"].iter().any(|key| {
                        let id = fields.get(*key).and_then(F::as_u64);
                        id.is_some_and(|id| engine.library.is_me(id))
                    });
                    if own {
                        engine.priest_observe(d, name, fields, fake)?;
                    }
                    Ok(())
                });
                if let Err(e) = result {
                    engine.error(e);
                }
                None
            },
        )?);
        for name in [
            "S_LOGIN",
            "S_LOAD_TOPO",
            "S_RETURN_TO_LOBBY",
            "TTB_S_CHANGE_HERO",
        ] {
            let weak = Arc::downgrade(self);
            let options = HookOptions {
                order: -100.,
                ..Default::default()
            };
            hooks.push(
                runtime.hook_event(&self.owner, d, name, options, move |_, _| {
                    let engine = weak.upgrade()?;
                    engine.priest.lock().unwrap().reset(name != "S_LOAD_TOPO");
                    None
                })?,
            );
        }
        Ok(())
    }

    fn priest_hook(
        self: &Arc<Self>,
        d: &mut Dispatch,
        name: &str,
        fields: &mut Packet,
        fake: bool,
    ) -> Result<P> {
        if self.library.job() != PRIEST
            || fields
                .get("gameId")
                .and_then(F::as_u64)
                .is_some_and(|id| !self.library.is_me(id))
        {
            return Ok(P::Pass);
        }
        if name == "S_CREATURE_LIFE" {
            if fields.get("alive") == Some(&F::Bool(false)) {
                self.priest_stop(false)
            }
            return Ok(P::Pass);
        }
        if name == "C_PLAYER_LOCATION" && self.priest.lock().unwrap().pending.is_none() {
            return Ok(P::Pass);
        }
        let (stop, replace) = self.priest_observe(d, name, fields, fake)?;
        if stop {
            return Ok(P::Silenced);
        }
        let Some(id) = replace else {
            return Ok(P::Pass);
        };
        let Some(F::SkillId(skill)) = fields.get_mut("skill") else {
            self.priest_stop(false);
            return Ok(P::Pass);
        };
        skill.id = id;
        Ok(P::Modified)
    }

    /// Returns whether to hold the packet back, or the skill to use instead.
    fn priest_observe(
        self: &Arc<Self>,
        d: &mut Dispatch,
        name: &str,
        fields: &Packet,
        fake: bool,
    ) -> Result<(bool, Option<u32>)> {
        let Some(view) = self.priest_view() else {
            self.priest_stop(false);
            return Ok((false, None));
        };
        let mut p = self.priest.lock().unwrap();
        let before = p.pending.as_ref().map(|q| q.phase);
        let out = p.observe(name, Value::Object(game_model::packet(fields)), fake, &view);
        if before != p.pending.as_ref().map(|q| q.phase) {
            if let Some(timer) = p.timer.take() {
                self.runtime.clone().cancel_timer(timer);
            }
        }
        if let Err(e) = self.priest_schedule(&mut p) {
            p.clear();
            return Err(e);
        }
        if let Some(id) = out.replace {
            p.trace("replace", json!({"skill":id}))
        }
        drop(p);
        self.priest_send(d, out.send)?;
        Ok((out.stop, out.replace))
    }

    fn priest_schedule(self: &Arc<Self>, p: &mut Priest) -> Result<()> {
        let Some(q) = p.pending.as_ref().filter(|_| p.timer.is_none()) else {
            return Ok(());
        };
        let now = (self.clock)();
        let delay = match q.phase {
            Phase::Main => q.deadline.saturating_sub(now).max(1),
            Phase::Blast if q.confirmed && q.cd => q.ready.saturating_sub(now).clamp(1, 10),
            _ => 5,
        };
        let weak = Arc::downgrade(self);
        let timer = self
            .runtime
            .clone()
            .timer(&self.owner, delay, None, move |_, d, _| {
                let Some(engine) = weak.upgrade() else {
                    return Ok(());
                };
                let view = engine.priest_view();
                let mut p = engine.priest.lock().unwrap();
                p.timer = None;
                let Some(view) = view else {
                    p.clear();
                    return Ok(());
                };
                let mut out = Output::default();
                p.tick(&view, &mut out);
                engine.priest_schedule(&mut p)?;
                drop(p);
                engine.priest_send(d, out.send)
            })?;
        p.timer = Some(timer);
        Ok(())
    }

    fn priest_send(&self, d: &mut Dispatch, events: Vec<(&'static str, Value)>) -> Result<()> {
        for (name, event) in events {
            self.priest.lock().unwrap().trace(
                "send",
                json!({"packet":name,"skill":skill(&event),"target":event["target"]}),
            );
            if let Err(e) = send(d, &self.replay, name, &event) {
                self.priest_stop(false);
                return Err(e);
            }
        }
        Ok(())
    }

    /// Turns the log on or off. Notes no chat, names or items.
    fn priest_log(self: &Arc<Self>, d: &mut Dispatch) -> Result<Option<PathBuf>> {
        let hooks = {
            let mut p = self.priest.lock().unwrap();
            p.targets.clear();
            p.watch_until = 0;
            p.focus_cd.clear();
            p.log = None;
            std::mem::take(&mut p.log_hooks)
        };
        if !hooks.is_empty() {
            for hook in hooks {
                d.unhook(hook);
            }
            return Ok(None);
        }
        let folder = self.root.join("logs");
        std::fs::create_dir_all(&folder)?;
        let path = folder.join(format!(
            "priest-{}.log",
            chrono::Utc::now().format("%Y-%m-%dT%H-%M-%S-%3fZ")
        ));
        let file = File::create_new(&path)?;
        let mut runtime = self.runtime.clone();
        let mut hooks = vec![];
        for &(name, version) in LOG_HOOKS {
            // Before and after NGSP.
            for (phase, order) in [("before", -110.), ("after", 1_000_100.)] {
                let mut options = options(name, order);
                options.filter.fake = None;
                options.filter.silenced = None;
                let weak = Arc::downgrade(self);
                let hook = runtime.hook_parsed_readonly(
                    &self.owner,
                    d,
                    name,
                    version,
                    options,
                    move |_, fields, fake, meta| {
                        weak.upgrade()?
                            .priest_trace(name, phase, fields, fake, meta);
                        None
                    },
                );
                match hook {
                    Ok(hook) => hooks.push(hook),
                    Err(e) => {
                        for hook in hooks {
                            d.unhook(hook);
                        }
                        return Err(e);
                    }
                }
            }
        }
        let active = self.priest_view().is_some();
        let mut p = self.priest.lock().unwrap();
        p.log = Some((file, 0));
        p.log_hooks = hooks;
        p.trace("start", json!({"active":active}));
        Ok(Some(path))
    }

    fn priest_trace(
        &self,
        name: &str,
        phase: &str,
        fields: &Packet,
        fake: bool,
        meta: &EventMetadata,
    ) {
        if self.library.job() != PRIEST {
            return;
        }
        let mut p = self.priest.lock().unwrap();
        let get = |key: &str| fields.get(key).and_then(F::as_u64).unwrap_or_default();
        let id = match fields.get("skill") {
            Some(F::SkillId(skill)) => skill.id,
            _ => 0,
        };
        let g = group(id);
        let me = self.library.game_id();
        let now = (self.clock)();
        let target = get("target");
        let own = get("source") == me || get("owner") == me;
        let kind = match name {
            "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" => {
                let watched =
                    own || target == me || p.targets.get(&target).is_some_and(|t| *t > now);
                if now >= p.watch_until || !watched {
                    return;
                }
                "support-effect"
            }
            "S_EACH_SKILL_RESULT" => {
                if !own || (!matches!(g, 27 | 35 | 37) && get("type") != 2) {
                    return;
                }
                "support-result"
            }
            _ if !matches!(g, 19 | 35 | 37) => return,
            "S_START_COOLTIME_SKILL" | "S_DECREASE_COOLTIME_SKILL" => {
                if !fake && g == 19 {
                    let until = now + get("cooldown");
                    let cooldown = p.focus_cd.entry(id).or_default();
                    if phase == "before" {
                        *cooldown = (until, None)
                    } else {
                        cooldown.1 = Some(until)
                    }
                }
                "support-cooldown"
            }
            REJECT => "support-refusal",
            _ => {
                if phase == "before" && !fake && name.starts_with("C_") {
                    p.targets.retain(|_, t| *t > now);
                    if target != 0 && p.targets.len() < 64 {
                        p.targets.insert(target, now + 8000);
                    }
                    if name == START && id % 100 == 10 {
                        p.watch_until = now + 3000;
                    }
                }
                match (g, name.contains("LOCKON")) {
                    (19, true) => "focus-lockon",
                    (19, false) => "focus-input",
                    (35, true) => "energy-lockon",
                    (35, false) => "energy-input",
                    (_, true) => "healing-lockon",
                    (_, false) => "healing-input",
                }
            }
        };
        let mut entry = json!({
            "packet": name, "phase": phase, "skill": id, "fake": fake, "target": target,
            "silenced": meta.silenced, "modified": meta.modified,
            "localSkill": p.local.map(|s| s.skill), "serverSkill": p.server.map(|s| s.skill),
            "pending": p.pending.as_ref().map(|q| format!("{:?}", q.phase)),
        });
        if let Some((server, after)) = p.focus_cd.get(&id) {
            entry["cooldown"] = json!({
                "serverRemainingMs": server.saturating_sub(now),
                "afterRemainingMs": after.map(|t| t.saturating_sub(now)),
            });
        }
        for key in [
            "id",
            "type",
            "success",
            "unk",
            "duration",
            "source",
            "owner",
            "value",
            "crit",
            "targeting",
            "stacks",
            "time",
            "area",
            "cooldown",
        ] {
            if let Some(field) = fields.get(key) {
                let name = match key {
                    "time" => "targetingTime",
                    "cooldown" => "cooldownMs",
                    key => key,
                };
                entry[name] = game_model::value(field);
            }
        }
        p.trace(kind, entry)
    }
}

#[cfg(test)]
#[path = "priest_tests.rs"]
mod tests;
