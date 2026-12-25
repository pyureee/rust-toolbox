//! Observes authoritative packets through the existing Rust dispatcher.
//! Generated PR predictions are excluded; original bytes are never changed.
use crate::{
    catalog::Catalog,
    combat::{DamageKind, Meter, Options, Rejected, SkillHit},
    entity::{Entity, Kind, PlayerKey},
    geometry::{Angle, Position},
    presence,
    TICKS_PER_MILLISECOND,
};
use anyhow::{Context, Result};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Sender},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use toolbox_core::{
    codec::CompiledDefinition, Dispatch, FieldValue as F, HookFilter, HookOptions, Name, RawHookOutcome,
};
type Packet = BTreeMap<Name, F>;
trait PacketFields {
    fn field(&self,name:&str)->Option<std::borrow::Cow<'_,F>>;
}
impl PacketFields for Packet {
    fn field(&self,name:&str)->Option<std::borrow::Cow<'_,F>> {
        let value=if let Some((parent,child))=name.split_once('.') {
            self.get(parent)?.as_object()?.get(child)?
        } else {self.get(name)?};
        Some(std::borrow::Cow::Borrowed(value))
    }
}
impl PacketFields for toolbox_core::codec::FlatReader<'_> {
    fn field(&self,name:&str)->Option<std::borrow::Cow<'_,F>> {self.get(name).map(std::borrow::Cow::Owned)}
}
struct PacketDecoder {
    compiled: Arc<CompiledDefinition>,
    flat: Option<toolbox_core::codec::FlatLayout>,
}
pub type BossKilled = Arc<dyn Fn(&State, u64) -> Result<()> + Send + Sync>;
static NEXT: AtomicU64 = AtomicU64::new(1);
pub struct State {
    pub closed: bool,
    pub meter: Meter,
    pub packet_count: u64,
    pub errors: Vec<String>,
    pub missing: Vec<String>,
    pub rejected: HashMap<String, u64>,
    pub gauge_only: bool,
    pub user_paused: bool,
    pub overloaded: bool,
    pub ignore_packets_threshold: bool,
    pub auto_disable_chat_when_overloaded: bool,
    pub copy_inspect: bool,
    pub disable_chat: bool,
    pub pending_inspect: VecDeque<String>,
    pub ended_bosses: VecDeque<u64>,
    pub has_ended_bosses: Arc<AtomicBool>,
    reported_kills: HashSet<u64>,
    pub on_boss_killed: Option<BossKilled>,
    pub worker_handle: Option<usize>,
    pub server_name: String,
    pub signals: VecDeque<crate::events::Signal>,
    pub chats: VecDeque<crate::chat::Message>,
    pub runemarks: HashMap<u64, u8>,
    pub catalog: Arc<Catalog>,
    pub server: u32,
    last_hp: HashMap<(u64, u32), (u64, i64, i64)>,
    pub party: HashSet<PlayerKey>,
    detected_bosses: HashSet<u64>,
    detected_templates: HashSet<(u32, u32)>,
    pub current_zone: u32,
    pub location: Option<(u32, u32, u32)>,
    pub active_fight_bosses: HashSet<u64>,
    pub fight_started: Option<i64>,
    pub presence: presence::State,
    pub is_raid: bool,
    pub reset_seq: u64,
    pub paused_flag: Arc<AtomicBool>,
    pub presence_seq: Arc<AtomicU64>,
}
pub struct Session {
    pub state: Arc<Mutex<State>>,
    tag: String,
    observer: Observer,
}
const SMALL_PACKET_CAP: usize = 112;

enum SmallPacket {
    Inline {
        len: u8,
        buf: [u8; SMALL_PACKET_CAP],
    },
    Heap(Vec<u8>),
}

impl SmallPacket {
    #[inline]
    fn from_slice(data: &[u8]) -> Self {
        if data.len() <= SMALL_PACKET_CAP {
            let mut buf = [0u8; SMALL_PACKET_CAP];
            buf[..data.len()].copy_from_slice(data);
            Self::Inline {
                len: data.len() as u8,
                buf,
            }
        } else {
            Self::Heap(data.to_vec())
        }
    }
    #[inline]
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Inline { len, buf } => &buf[..usize::from(*len)],
            Self::Heap(vec) => vec.as_slice(),
        }
    }
    #[inline]
    #[allow(dead_code)]
    fn len(&self) -> usize {
        self.as_slice().len()
    }
    #[inline]
    #[allow(dead_code)]
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    #[allow(dead_code)]
    fn to_vec(&self) -> Vec<u8> {
        self.as_slice().to_vec()
    }
}

impl std::ops::Deref for SmallPacket {
    type Target = [u8];
    #[inline]
    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

#[cfg(test)]
mod small_packet_tests {
    use super::*;

    #[test]
    fn small_packet_round_trips_inline_and_heap() {
        for len in [0, 1, 44, SMALL_PACKET_CAP, SMALL_PACKET_CAP + 1, 512] {
            let data: Vec<u8> = (0..len).map(|i| (i.wrapping_mul(37)) as u8).collect();
            let pkt = SmallPacket::from_slice(&data);
            if len <= SMALL_PACKET_CAP {
                assert!(matches!(pkt, SmallPacket::Inline { .. }));
            } else {
                assert!(matches!(pkt, SmallPacket::Heap(_)));
            }
            assert_eq!(pkt.len(), len);
            assert_eq!(pkt.is_empty(), len == 0);
            assert_eq!(pkt.as_slice(), data.as_slice());
            assert_eq!(&*pkt, data.as_slice());
            assert_eq!(pkt.to_vec(), data);
        }
    }
}

enum Event {
    RawPacket(&'static str, Arc<PacketDecoder>, SmallPacket, i64),
    Tick(i64),
    Barrier(mpsc::Sender<()>),
}
#[derive(Clone)]
pub struct Observer(Arc<Worker>);
/// So many events may wait; more are dropped.
const QUEUE: usize = 8192;
struct Worker {
    sender: Option<Sender<Event>>,
    thread: Option<JoinHandle<()>>,
    state: Arc<Mutex<State>>,
    pending: Arc<AtomicUsize>,
    overloaded: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    last_tick: AtomicI64,
}
impl Observer {
    fn new(state: Arc<Mutex<State>>) -> Result<Self> {
        let (sender, receiver) = mpsc::channel();
        let pending = Arc::new(AtomicUsize::new(0));
        let overloaded = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        let (worker_pending, worker_overloaded, worker_cancel) =
            (pending.clone(), overloaded.clone(), cancel.clone());
        let worker_state = state.clone();
        let thread = thread::Builder::new()
            .name("shinra-meter".into())
            .spawn(move || {
                while let Ok(event) = receiver.recv() {
                    worker_pending.fetch_sub(1, Ordering::AcqRel);
                    if let Event::Barrier(done) = event {
                        let _ = done.send(());
                        continue;
                    }
                    if worker_cancel.load(Ordering::Acquire) {
                        continue;
                    }
                    let mut state = state.lock().unwrap_or_else(|error| error.into_inner());
                    if state.closed {
                        continue;
                    }
                    if worker_overloaded.swap(false, Ordering::AcqRel) {
                        if !state.ignore_packets_threshold {
                            state.overloaded = true;
                            state.meter.reset();
                            state.meter.discard_tracking();
                            state.set_paused(true);
                            state.last_hp.clear();
                        }
                        if state.auto_disable_chat_when_overloaded {
                            state.disable_chat = true;
                        }
                    }
                    match event {
                        Event::RawPacket(name, compiled, raw, time) => {
                            state.packet_count += 1;
                            let result=if let Some(reader)=compiled.flat.as_ref().and_then(|flat|flat.reader(&raw)) {
                                state.apply_fields(name,&reader,time)
                            } else {compiled.compiled.parse(&raw).and_then(|packet|state.apply(name,&packet,time))};
                            if let Err(error) = result {
                                let message = format!("{name}: {error:#}");
                                if !state.errors.contains(&message) {
                                    if state.errors.len() == 32 {
                                        state.errors.remove(0);
                                    }
                                    state.errors.push(message);
                                }
                            }
                        }
                        Event::Tick(time) => state.meter.expire_buffs(time),
                        Event::Barrier(_) => unreachable!(),
                    }
                }
            })?;
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            worker_state.lock().unwrap().worker_handle = Some(thread.as_raw_handle() as usize);
        }
        Ok(Self(Arc::new(Worker {
            sender: Some(sender),
            thread: Some(thread),
            state: worker_state,
            pending,
            overloaded,
            cancel,
            last_tick: AtomicI64::new(i64::MIN),
        })))
    }
    fn push(&self, event: Event) {
        if self.0.cancel.load(Ordering::Acquire) {
            return;
        }
        // The limit is counted here: a channel with a limit takes the memory for all of it at once.
        let waiting = self.0.pending.fetch_add(1, Ordering::AcqRel);
        if waiting >= 5000 {
            self.0.overloaded.store(true, Ordering::Release);
        }
        if waiting >= QUEUE || self.0.sender.as_ref().unwrap().send(event).is_err() {
            self.0.pending.fetch_sub(1, Ordering::AcqRel);
        }
    }
    pub fn tick(&self, time: i64) {
        let last = self.0.last_tick.load(Ordering::Relaxed);
        if time.saturating_sub(last) < 1_000_000 {
            return;
        }
        self.0.last_tick.store(time, Ordering::Relaxed);
        self.push(Event::Tick(time));
    }
    /// Explicit barrier for deterministic offline verification; never called by forwarding hooks.
    pub fn flush(&self) -> Result<()> {
        let (done, wait) = mpsc::channel();
        self.0.pending.fetch_add(1, Ordering::AcqRel);
        if self
            .0
            .sender
            .as_ref()
            .unwrap()
            .send(Event::Barrier(done))
            .is_err()
        {
            self.0.pending.fetch_sub(1, Ordering::AcqRel);
            anyhow::bail!("Meter worker is closed");
        }
        wait.recv_timeout(Duration::from_secs(5))
            .context("Waiting for meter processing")?;
        Ok(())
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.worker_handle = None;
        }
        self.cancel.store(true, Ordering::Release);
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
impl State {
    #[inline]
    pub fn set_paused(&mut self, paused: bool) {
        self.meter.paused = paused;
        self.paused_flag.store(paused, Ordering::Release);
    }
    #[inline]
    fn bump_presence(&self) {
        self.presence_seq.fetch_add(1, Ordering::Release);
    }
    pub fn has_live_hud_timers(&self) -> bool {
        self.meter.entities.all().any(|entity| {
            entity.is_boss()
                && entity.alive
                && entity.hp > 0
                && self.detected_bosses.contains(&entity.id)
                && self
                    .meter
                    .active_buffs(entity.id)
                    .any(|(_, buff)| buff.expires.is_some())
        })
    }
    pub fn hud(&self, now: i64) -> Vec<crate::hud::Boss> {
        let mut rows = Vec::new();
        for entity in self.meter.entities.all().filter(|entity| {
            entity.is_boss()
                && entity.alive
                && entity.hp > 0
                && self.detected_bosses.contains(&entity.id)
        }) {
            let enraged = self.meter.active_buff(entity.id, 8888888);
            let mut buffs = self
                .meter
                .active_buffs(entity.id)
                .filter(|(id, _)| *id != 8888888)
                .map(|(id, buff)| {
                    let info = self.catalog.hotdots.get(id);
                    crate::hud::Buff {
                        id,
                        name: info.name.to_string(),
                        icon: info.effect_icon.to_string(),
                        stacks: buff.stack,
                        remaining_ms: buff.expires.map(|expires| (expires - now) / 10000),
                    }
                })
                .collect::<Vec<_>>();
            buffs.sort_by_key(|buff| buff.id);
            rows.push(crate::hud::Boss {
                id: entity.id,
                name: entity.name.clone(),
                hp: entity.hp,
                max_hp: entity.max_hp,
                enraged: enraged.is_some(),
                remaining_enrage_ms: enraged
                    .and_then(|buff| buff.expires)
                    .map_or(0, |expires| (expires - now) / 10000),
                runemarks: self.runemarks.get(&entity.id).copied().unwrap_or(0),
                buffs,
            });
        }
        rows.sort_by_key(|boss| boss.id);
        rows
    }
    pub fn notifications(
        &mut self,
        evaluator: &mut crate::events::Evaluator,
        now: i64,
        focused: bool,
        enabled: bool,
        disable_party: bool,
        show_afk_events_ingame: bool,
    ) -> Vec<crate::events::Notify> {
        let signals = self.signals.drain(..).collect::<Vec<_>>();
        if !enabled {
            return Vec::new();
        }
        evaluator.evaluate_with_options(
            &self.meter,
            &self.catalog,
            &signals,
            now,
            focused,
            disable_party,
            show_afk_events_ingame,
        )
    }
    pub fn document(&self) -> Result<crate::document::Fight> {
        crate::document::snapshot(
            &self.meter,
            &self.catalog,
            self.meter
                .current_boss
                .context("Select a boss encounter first")?,
            &crate::document::ContextData {
                server_name: self.server_name.clone(),
                ..Default::default()
            },
        )
    }
    pub fn copy_text(
        &self,
        selection: crate::aggregate::Selection,
        preset: &crate::hotkeys::CopyPreset,
        aggro_timer: bool,
        align: bool,
        measure: impl Fn(&str) -> f64,
    ) -> crate::copy::Output {
        crate::copy::format(
            &self.meter,
            &self.catalog,
            selection,
            preset,
            &self.server_name,
            aggro_timer,
            align,
            measure,
        )
    }
    pub fn encounter_report(
        &self,
        selection: crate::aggregate::Selection,
    ) -> Option<crate::report::EncounterReport> {
        crate::report::encounter(&self.meter, &self.catalog, selection)
    }
    pub fn player_report(
        &self,
        key: PlayerKey,
        selection: crate::aggregate::Selection,
    ) -> Option<crate::report::PlayerReport> {
        crate::report::player(&self.meter, &self.catalog, key, selection)
    }
    pub fn player_logs(
        &self,
        key: PlayerKey,
        selection: crate::aggregate::Selection,
        received: bool,
        offset: usize,
        limit: usize,
        mask: u8,
    ) -> Vec<crate::report::LogRow> {
        crate::report::logs(
            &self.meter,
            &self.catalog,
            key,
            selection,
            received,
            offset,
            limit,
            mask,
        )
    }
    pub fn npc_area(&self, id: u64) -> String {
        self.meter
            .entities
            .get(id)
            .and_then(|entity| match entity.kind {
                Kind::Npc { zone, template, .. } => {
                    let area = self.catalog.npc_area(zone, template);
                    if !area.is_empty() {
                        Some(area.into_owned())
                    } else {
                        self.catalog
                            .location_for_continent(zone)
                            .and_then(|loc| self.catalog.section_name(loc))
                            .map(str::to_owned)
                    }
                }
                _ => None,
            })
            .unwrap_or_default()
    }
}
pub const PACKETS: &[&str] = &[
    "S_WEAK_POINT",
    "S_CHAT",
    "S_WHISPER",
    "S_PRIVATE_CHAT",
    "S_CHECK_TO_READY_PARTY",
    "S_OTHER_USER_APPLY_PARTY",
    "S_TRADE_BROKER_DEAL_SUGGESTED",
    "S_REQUEST_CONTRACT",
    "S_START_COOLTIME_SKILL",
    "S_DECREASE_COOLTIME_SKILL",
    "S_CREST_MESSAGE",
    "S_LOGIN",
    "S_SPAWN_ME",
    "S_LOAD_TOPO",
    "S_PLAYER_STAT_UPDATE",
    "S_PARTY_MEMBER_STAT_UPDATE",
    "S_SPAWN_USER",
    "S_SPAWN_NPC",
    "S_BOSS_GAGE_INFO",
    "S_SPAWN_PROJECTILE",
    "S_START_USER_PROJECTILE",
    "S_EACH_SKILL_RESULT",
    "S_CREATURE_CHANGE_HP",
    "S_PLAYER_CHANGE_MP",
    "S_ABNORMALITY_BEGIN",
    "S_ABNORMALITY_REFRESH",
    "S_ABNORMALITY_END",
    "S_CREATURE_LIFE",
    "S_USER_STATUS",
    "S_NPC_OCCUPIER_INFO",
    "S_NPC_STATUS",
    "S_PARTY_MEMBER_LIST",
    "S_LEAVE_PARTY",
    "S_LEAVE_PARTY_MEMBER",
    "S_BAN_PARTY_MEMBER",
    "S_USER_LOCATION",
    "S_NPC_LOCATION",
    "C_PLAYER_LOCATION",
    "S_INSTANT_MOVE",
    "S_INSTANT_DASH",
    "S_ACTION_STAGE",
    "S_ACTION_END",
    "S_CREATURE_ROTATE",
    "S_DESPAWN_NPC",
    "S_DESPAWN_USER",
    "S_VISIT_NEW_SECTION",
    "S_CHANGE_EVENT_MATCHING_STATE",
    "S_SHOW_PARTY_MATCH_INFO",
    "C_REGISTER_PARTY_INFO",
    "S_RETURN_TO_LOBBY",
];
fn integer(packet: &dyn PacketFields, names: &[&str]) -> Option<i128> {
    names.iter().find_map(|name| match packet.field(*name).as_deref()? {
        F::UInt64(x) => Some(i128::from(*x)),
        F::Int64(x) => Some(i128::from(*x)),
        F::UInt32(x) => Some(i128::from(*x)),
        F::Int32(x) => Some(i128::from(*x)),
        F::UInt16(x) => Some(i128::from(*x)),
        F::Int16(x) => Some(i128::from(*x)),
        F::Byte(x) => Some(i128::from(*x)),
        _ => None,
    })
}
fn uint(packet: &dyn PacketFields, names: &[&str]) -> Result<u64> {
    u64::try_from(integer(packet, names).with_context(|| format!("Missing {}", names.join("/")))?)
        .context("Unsigned packet value out of range")
}
fn optional(packet: &dyn PacketFields, names: &[&str]) -> u64 {
    integer(packet, names)
        .and_then(|x| u64::try_from(x).ok())
        .unwrap_or(0)
}
fn signed(packet: &dyn PacketFields, names: &[&str]) -> Result<i64> {
    names
        .iter()
        .find_map(|name| match packet.field(*name).as_deref()? {
            // TERA .def schemas type some 64-bit wire fields (e.g. S_CREATURE_CHANGE_HP
            // curHp/maxHp) as uint64 even when the server transmits signed int64 (such as
            // negative overkill HP). Preserve wire two's-complement bits like ReadInt64().
            F::UInt64(x) => Some(*x as i64),
            F::Int64(x) => Some(*x),
            F::UInt32(x) => Some(i64::from(*x)),
            F::Int32(x) => Some(i64::from(*x)),
            F::UInt16(x) => Some(i64::from(*x)),
            F::Int16(x) => Some(i64::from(*x)),
            F::Byte(x) => Some(i64::from(*x)),
            _ => None,
        })
        .with_context(|| format!("Missing {}", names.join("/")))
}
fn boolean(packet: &dyn PacketFields, name: &str, default: bool) -> bool {
    match packet.field(name).as_deref() {
        Some(F::Bool(value)) => *value,
        Some(F::Byte(value)) => *value != 0,
        _ => default,
    }
}
fn text(packet: &dyn PacketFields, name: &str) -> String {
    match packet.field(name).as_deref() {
        Some(F::String(value)) => value.clone(),
        _ => String::new(),
    }
}
fn format_gold(price: u64) -> String {
    let gold = price / 10_000;
    let silver = (price / 100) % 100;
    let copper = price % 100;
    let mut out = String::new();
    if gold > 0 {
        out.push_str(&format!("{gold}g"));
    }
    if gold > 0 || silver > 0 {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&format!("{silver}s"));
    }
    if !out.is_empty() {
        out.push(' ');
    }
    out.push_str(&format!("{copper}c"));
    out
}
fn is_known_contract_type(kind: i32) -> bool {
    matches!(
        kind,
        3 | 4
            | 8
            | 9
            | 11
            | 14..=18
            | 20
            | 25..=27
            | 31..=37
            | 39..=43
            | 48
            | 49
            | 51..=54
            | 56
            | 61
            | 62
            | 66
            | 69..=71
            | 74
            | 76
            | 77
            | 79
            | 80
            | 83..=92
    )
}
fn point(packet: &dyn PacketFields, names: &[&str]) -> Option<Position> {
    names.iter().find_map(|name| match packet.field(*name).as_deref() {
        Some(F::Vec3(value) | F::Vec3fa(value)) => Some(Position {
            x: value.x as f32,
            y: value.y as f32,
            z: value.z as f32,
        }),
        _ => None,
    })
}
fn heading(packet: &dyn PacketFields) -> Option<Angle> {
    angle_field(packet,"w")
}
fn angle_field(packet:&dyn PacketFields,name:&str)->Option<Angle> {
    match packet.field(name).as_deref() {
        Some(F::Angle(value) | F::Double(value)) => Some(Angle::from_radians(*value)),
        _ => None,
    }
}
impl Session {
    pub fn install(
        dispatch: &mut Dispatch,
        catalog: Arc<Catalog>,
        server: u32,
        options: Options,
        clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Result<Self> {
        let tag = format!("native-shinra-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        Self::install_with_tag(dispatch, catalog, server, options, clock, tag)
    }
    pub fn install_with_tag(
        dispatch: &mut Dispatch,
        catalog: Arc<Catalog>,
        server: u32,
        options: Options,
        clock: Arc<dyn Fn() -> i64 + Send + Sync>,
        tag: String,
    ) -> Result<Self> {
        let state = Arc::new(Mutex::new(State {
            closed: false,
            meter: Meter::new(options),
            packet_count: 0,
            errors: Vec::new(),
            missing: Vec::new(),
            rejected: HashMap::new(),
            gauge_only: false,
            user_paused: false,
            overloaded: false,
            ignore_packets_threshold: false,
            auto_disable_chat_when_overloaded: false,
            copy_inspect: false,
            disable_chat: false,
            pending_inspect: VecDeque::new(),
            ended_bosses: VecDeque::new(),
            has_ended_bosses: Arc::new(AtomicBool::new(false)),
            reported_kills: HashSet::new(),
            on_boss_killed: None,
            worker_handle: None,
            server_name: server.to_string(),
            signals: VecDeque::new(),
            chats: VecDeque::new(),
            runemarks: HashMap::new(),
            catalog,
            server,
            last_hp: HashMap::new(),
            party: HashSet::new(),
            detected_bosses: HashSet::new(),
            detected_templates: HashSet::new(),
            current_zone: 0,
            location: None,
            active_fight_bosses: HashSet::new(),
            fight_started: None,
            presence: presence::State::default(),
            is_raid: false,
            reset_seq: 0,
            paused_flag: Arc::new(AtomicBool::new(false)),
            presence_seq: Arc::new(AtomicU64::new(1)),
        }));
        let paused_flag = state.lock().unwrap().paused_flag.clone();
        let observer = Observer::new(state.clone())?;
        // Present in the installed opcode map but absent from Toolbox's schema.
        // Exact array/scalar layouts recovered from Asura's C# message readers.
        for (pkt_name, def_body) in [
            (
                "S_CHECK_TO_READY_PARTY",
                "array members\n- uint32 serverId\n- uint32 playerId\n- byte status\n",
            ),
            (
                "S_VISIT_NEW_SECTION",
                "bool isFirstVisit\nuint32 mapId\nuint32 guardId\nuint32 sectionId\n",
            ),
            (
                "S_CHANGE_EVENT_MATCHING_STATE",
                "bool searching\nbool dungeon\narray matchingEvents\n- int32 event\n",
            ),
            (
                "S_SHOW_PARTY_MATCH_INFO",
                "int16 pageCurrent\nint16 pageCount\narray listings\n- int32 leaderId\n- byte isRaid\n- int16 playerCount\n- string message\n- string leader\n",
            ),
            ("C_REGISTER_PARTY_INFO", "byte isRaid\nstring message\n"),
            ("S_RETURN_TO_LOBBY", ""),
        ] {
            if dispatch.opcode_for_name(pkt_name).is_some()
                && dispatch.get_compiled_definition(pkt_name, None).is_err()
            {
                dispatch.add_definition(pkt_name, 1, def_body, false)?;
            }
        }
        for name in PACKETS {
            if dispatch.opcode_for_name(name).is_none() {
                state.lock().unwrap().missing.push((*name).into());
                continue;
            }
            let Ok((_, compiled)) = dispatch.get_compiled_definition(name, None) else {
                state.lock().unwrap().missing.push((*name).into());
                continue;
            };
            let target = observer.clone();
            let time = clock.clone();
            let packet_name = *name;
            let always_when_paused = matches!(
                packet_name,
                "S_LOGIN"
                    | "S_USER_STATUS"
                    | "S_RETURN_TO_LOBBY"
                    | "S_LOAD_TOPO"
                    | "S_VISIT_NEW_SECTION"
                    | "S_CHANGE_EVENT_MATCHING_STATE"
                    | "S_SHOW_PARTY_MATCH_INFO"
                    | "C_REGISTER_PARTY_INFO"
                    | "S_PARTY_MEMBER_LIST"
                    | "S_LEAVE_PARTY"
                    | "S_BAN_PARTY"
                    | "S_LEAVE_PARTY_MEMBER"
                    | "S_BAN_PARTY_MEMBER"
            );
            let flat = match packet_name {
                "S_EACH_SKILL_RESULT"|"S_USER_LOCATION"|"S_NPC_LOCATION"|"C_PLAYER_LOCATION"|
                "S_ACTION_STAGE"|"S_ACTION_END"|"S_CREATURE_CHANGE_HP"|"S_PLAYER_CHANGE_MP"|
                "S_ABNORMALITY_BEGIN"|"S_ABNORMALITY_REFRESH"|"S_ABNORMALITY_END"|
                "S_ABNORMALITY_DAMAGE_ABSORB"|"S_BOSS_GAGE_INFO"|"S_NPC_STATUS"|
                "S_DESPAWN_NPC"|"S_DESPAWN_USER"|"S_INSTANT_MOVE"|"S_INSTANT_DASH"|
                "S_CREATURE_ROTATE"|"S_CREATURE_LIFE"=>toolbox_core::codec::FlatLayout::compile(&compiled),
                _=>None,
            };
            let compiled=Arc::new(PacketDecoder{compiled,flat});
            let paused_ref = paused_flag.clone();
            let result = dispatch.hook_raw(
                &tag,
                *name,
                HookOptions {
                    order: -1_000_000.0,
                    filter: HookFilter {
                        fake: Some(false),
                        incoming: None,
                        modified: None,
                        silenced: None,
                    },
                    once: false,
                },
                move |_, _, data, _, _, _| {
                    if !always_when_paused && paused_ref.load(Ordering::Relaxed) {
                        return RawHookOutcome::Pass;
                    }
                    target.push(Event::RawPacket(
                        packet_name,
                        compiled.clone(),
                        SmallPacket::from_slice(data),
                        time(),
                    ));
                    RawHookOutcome::Pass
                },
            );
            if let Err(error) = result {
                dispatch.unhook_module(&tag);
                return Err(error);
            }
        }
        Ok(Self {
            state,
            tag,
            observer,
        })
    }
    pub fn observer(&self) -> Observer {
        self.observer.clone()
    }
    pub fn flush(&self) -> Result<()> {
        self.observer.flush()
    }
    pub fn close(self, dispatch: &mut Dispatch) {
        let mut guard = self.state.lock().unwrap();
        guard.closed = true;
        guard.bump_presence();
        drop(guard);
        dispatch.unhook_module(&self.tag);
    }
}
impl State {
    pub fn discord_activity(&self, settings: &crate::preferences::Advanced, system_ui_locale: &str) -> Option<serde_json::Value> {
        if self.closed {
            return None;
        }
        self.presence.activity(presence::Context {
            settings,
            system_ui_locale,
            catalog: &self.catalog,
            session_server: self.server,
            server_name: &self.server_name,
            character: self.meter.me.and_then(|id| self.meter.entities.get(id)),
            party_size: self.party.len(),
            is_raid: self.is_raid,
        })
    }

    pub fn clear_zone_combat_state(&mut self, time: i64, clear_location: bool) {
        self.meter.end_all(time);
        self.clear_fights(clear_location);
    }
    /// Another area: players there get new ids, and nobody is taken away under the old ones.
    fn leave_everyone(&mut self) {
        for id in self.meter.entities.all_ids() {
            if let Some(entity) = self.meter.entities.get_mut(id).filter(|entity| entity.player().is_some()) {
                entity.alive = false;
            }
        }
    }
    fn clear_fights(&mut self, clear_location: bool) {
        self.meter.in_combat = None;
        if clear_location {
            self.meter.current_boss = None;
        } else if let Some(id) = self.meter.current_boss {
            self.meter.mark_reset(id);
        }
        for id in self.meter.entities.all_ids() {
            if let Some(entity) = self.meter.entities.get_mut(id) {
                if entity.player().is_none() {
                    entity.alive = false;
                    entity.hp = entity.max_hp;
                }
            }
        }
        self.active_fight_bosses.clear();
        self.fight_started = None;
        self.detected_bosses.clear();
        self.detected_templates.clear();
        self.last_hp.clear();
        self.runemarks.clear();
        self.ended_bosses.clear();
        self.has_ended_bosses.store(false, Ordering::Release);
        self.reported_kills.clear();
        self.signals.clear();
        self.reset_seq = self.reset_seq.wrapping_add(1);
        if clear_location {
            self.current_zone = 0;
            self.location = None;
        }
    }
    pub fn reset(&mut self) {
        self.meter.reset();
        self.meter.clear_ended();
        // Everyone still has their buffs, and the game won't tell about them again.
        self.clear_fights(false);
    }
    pub fn reset_current(&mut self) {
        if let Some(id) = self.meter.current_boss {
            self.meter.reset_target(id);
            self.active_fight_bosses.remove(&id);
            if let Some(entity) = self.meter.entities.get_mut(id) {
                entity.hp = entity.max_hp;
            }
            if self.active_fight_bosses.is_empty() {
                self.fight_started = None;
                self.signals.clear();
                self.reset_seq = self.reset_seq.wrapping_add(1);
            }
        }
    }
    fn disposition(&mut self, result: std::result::Result<(), Rejected>) {
        if let Err(reason) = result {
            *self.rejected.entry(format!("{reason:?}")).or_default() += 1;
        }
    }
    fn presence_player(&self) -> Option<PlayerKey> {
        self.meter.me.and_then(|id| self.meter.entities.get(id)?.player())
    }

    fn presence_skill(&mut self, hit: &SkillHit) {
        let Some(target) = self.meter.entities.get(hit.target) else { return };
        let Kind::Npc { zone, template, .. } = target.kind else { return };
        if !self.presence.is_boss((zone, template), &self.catalog, self.gauge_only) {
            return;
        }
        let source = if hit.owner == 0 { hit.source } else { hit.owner };
        let source_player = self.meter.entities.owner(source)
            .and_then(|(root, _)| self.meter.entities.get(root)?.player());
        if source_player.is_some_and(|key| Some(key) == self.presence_player() || self.party.contains(&key)) {
            self.presence.skill_target(hit.target, (zone, template), hit.time);
            self.bump_presence();
        }
    }

    pub fn apply(&mut self,name:&str,packet:&Packet,time:i64)->Result<()> {
        self.apply_fields(name,packet,time)
    }
    fn apply_fields(&mut self, name: &str, packet: &dyn PacketFields, time: i64) -> Result<()> {
        if self.meter.paused
            && !matches!(
                name,
                "S_LOGIN"
                    | "S_USER_STATUS"
                    | "S_RETURN_TO_LOBBY"
                    | "S_LOAD_TOPO"
                    | "S_VISIT_NEW_SECTION"
                    | "S_CHANGE_EVENT_MATCHING_STATE"
                    | "S_SHOW_PARTY_MATCH_INFO"
                    | "C_REGISTER_PARTY_INFO"
                    | "S_PARTY_MEMBER_LIST"
                    | "S_LEAVE_PARTY"
                    | "S_BAN_PARTY"
                    | "S_LEAVE_PARTY_MEMBER"
                    | "S_BAN_PARTY_MEMBER"
            )
        {
            return Ok(());
        }
        match name {
            "S_WEAK_POINT" => {
                let target = uint(packet, &["target"])?;
                self.runemarks
                    .insert(target, optional(packet, &["runemarksAdded"]).min(7) as u8);
            }
            "S_CHAT" | "S_WHISPER" | "S_PRIVATE_CHAT" => {
                if self.disable_chat {
                    return Ok(());
                }
                let speaker = if name == "S_PRIVATE_CHAT" {
                    let author = text(packet, "authorName");
                    if author.is_empty() {
                        text(packet, "name")
                    } else {
                        author
                    }
                } else {
                    text(packet, "name")
                };
                let cleaned = crate::chat::clean(&text(packet, "message"));
                if cleaned.trim().is_empty() {
                    return Ok(());
                }
                let channel = match name {
                    "S_WHISPER" => 7,
                    "S_PRIVATE_CHAT" => -1,
                    _ => optional(packet, &["channel"]) as i32,
                };
                if self.chats.len() >= 200 {
                    self.chats.pop_front();
                }
                let sequence = self.chats.back().map_or(0, |last| last.sequence.saturating_add(1));
                self.chats.push_back(crate::chat::Message {
                    sequence,
                    time,
                    channel,
                    sender: speaker.clone(),
                    text: cleaned.clone(),
                });
                let me_name = self
                    .meter
                    .me
                    .and_then(|id| self.meter.entities.get(id))
                    .map(|entity| entity.name.as_str())
                    .unwrap_or("");
                if !me_name.is_empty() {
                    if name == "S_WHISPER" && speaker != me_name {
                        crate::events::bounded_push(
                            &mut self.signals,
                            crate::events::Signal::Afk {
                                title: format!("{}{speaker}", crate::events::WHISPER),
                                body: cleaned.clone(),
                            },
                        );
                    }
                    if name != "S_WHISPER"
                        && speaker != me_name
                        && cleaned.contains(&format!("@{me_name}"))
                    {
                        crate::events::bounded_push(
                            &mut self.signals,
                            crate::events::Signal::Afk {
                                title: format!("Chat: {speaker}"),
                                body: cleaned.clone(),
                            },
                        );
                    }
                    if (name == "S_PRIVATE_CHAT" || matches!(channel, 1 | 2 | 32))
                        && cleaned.contains("@@")
                    {
                        let wake = format!("Wake up, {me_name}");
                        crate::events::bounded_push(
                            &mut self.signals,
                            crate::events::Signal::Afk {
                                title: wake.clone(),
                                body: wake,
                            },
                        );
                    }
                }
            }
            "S_CHECK_TO_READY_PARTY" => {
                let count = match packet.field("members").as_deref() {
                    Some(F::Array(items)) => items.len(),
                    _ => 0,
                };
                if count == 1 {
                    crate::events::bounded_push(
                        &mut self.signals,
                        crate::events::Signal::Afk {
                            title: "Combat ready check".into(),
                            body: "Combat ready check".into(),
                        },
                    );
                }
            }
            "S_OTHER_USER_APPLY_PARTY" => {
                let player_name = text(packet, "name");
                let class_id = integer(packet, &["class"])
                    .and_then(|value| u8::try_from(value + 1).ok())
                    .unwrap_or(0);
                let class_name = crate::presentation::class_name(class_id);
                let level = optional(packet, &["level", "lvl"]);
                crate::events::bounded_push(
                    &mut self.signals,
                    crate::events::Signal::Afk {
                        title: format!("{player_name} Apply to your party"),
                        body: format!("Class: {class_name}\nLvl: {level}\n"),
                    },
                );
                if self.copy_inspect && !player_name.is_empty() {
                    self.pending_inspect.push_back(player_name);
                }
            }
            "S_TRADE_BROKER_DEAL_SUGGESTED" => {
                let buyer = text(packet, "name");
                let seller = optional(packet, &["sellerPrice"]);
                let offered = optional(packet, &["offeredPrice"]);
                crate::events::bounded_push(
                    &mut self.signals,
                    crate::events::Signal::Afk {
                        title: format!("Trading: {buyer}"),
                        body: format!(
                            "Seller price: {}\nOffered price: {}",
                            format_gold(seller),
                            format_gold(offered)
                        ),
                    },
                );
            }
            "S_REQUEST_CONTRACT" => {
                let kind = integer(packet, &["type"]).unwrap_or(0) as i32;
                let mut sender = text(packet, "senderName");
                if sender.is_empty() {
                    sender = text(packet, "sender");
                }
                match kind {
                    4 => crate::events::bounded_push(
                        &mut self.signals,
                        crate::events::Signal::Afk {
                            title: format!("Party invite: {sender}"),
                            body: sender,
                        },
                    ),
                    3 => crate::events::bounded_push(
                        &mut self.signals,
                        crate::events::Signal::Afk {
                            title: format!("Trading: {sender}"),
                            body: sender,
                        },
                    ),
                    other if !is_known_contract_type(other) => crate::events::bounded_push(
                        &mut self.signals,
                        crate::events::Signal::Afk {
                            title: "Contact try".into(),
                            body: "Contact try".into(),
                        },
                    ),
                    _ => {}
                }
            }
            "S_START_COOLTIME_SKILL" | "S_DECREASE_COOLTIME_SKILL" | "S_CREST_MESSAGE" => {
                let skill = match packet.field("skill").as_deref() {
                    Some(F::SkillId(skill) | F::SkillId32(skill)) => skill.id,
                    _ => optional(packet, &["skillId", "skill"]) as u32,
                };
                let reset = if name == "S_CREST_MESSAGE" {
                    optional(packet, &["type"]) == 6
                } else {
                    optional(packet, &["cooldown"]) == 0
                };
                crate::events::bounded_push(
                    &mut self.signals,
                    crate::events::Signal::Cooldown { skill, reset },
                );
            }
            "S_RETURN_TO_LOBBY" => {
                self.clear_zone_combat_state(time, true);
                self.leave_everyone();
                self.presence.return_to_lobby();
                self.party.clear();
                self.is_raid = false;
                self.meter.me = None;
                self.bump_presence();
            }
            "S_LOAD_TOPO" => {
                self.clear_zone_combat_state(time, false);
                self.leave_everyone();
                self.presence.reset_zone();
                let zone = integer(packet, &["zone"])
                    .and_then(|z| u32::try_from(z).ok())
                    .unwrap_or(0);
                if zone != 0 {
                    if zone != self.current_zone || self.location.is_none() {
                        self.location = self.catalog.location_for_continent(zone);
                    }
                    self.current_zone = zone;
                }
                if !self.user_paused {
                    self.set_paused(false);
                    self.overloaded = false;
                    self.disable_chat = false;
                }
                self.bump_presence();
                crate::events::bounded_push(&mut self.signals, crate::events::Signal::ResetChecks);
            }
            "S_VISIT_NEW_SECTION" => {
                let world_id = optional(packet, &["mapId", "worldId"]) as u32;
                let guard_id = optional(packet, &["guardId"]) as u32;
                let section_id = optional(packet, &["sectionId"]) as u32;
                self.presence.visit((world_id, guard_id, section_id));
                if guard_id != 0 && section_id != 0 {
                    self.location = Some((world_id.max(1), guard_id, section_id));
                }
                self.bump_presence();
            }
            "S_CHANGE_EVENT_MATCHING_STATE" => {
                let queue = boolean(packet, "searching", false).then(|| {
                    if boolean(packet, "dungeon", boolean(packet, "type", false)) {
                        presence::Queue::Dungeon
                    } else {
                        presence::Queue::Battleground
                    }
                });
                self.presence.matching(queue, time);
                self.bump_presence();
            }
            "C_REGISTER_PARTY_INFO" => {
                self.presence.lfg(Some(text(packet, "message")), time);
                self.bump_presence();
            }
            "S_SHOW_PARTY_MATCH_INFO" => {
                if let (Some(me), Some(F::Array(listings))) = (self.presence_player(), packet.field("listings").as_deref()) {
                    let message = listings.iter().find_map(|listing| {
                        let F::Object(fields) = listing else { return None };
                        let key = PlayerKey { server: me.server, player: optional(fields, &["leaderId", "playerId"]) as u32 };
                        (key == me || self.party.contains(&key)).then(|| text(fields, "message"))
                    });
                    self.presence.lfg(message, time);
                    self.bump_presence();
                }
            }
            "S_SPAWN_ME" => {
                self.clear_zone_combat_state(time, false);
                crate::events::bounded_push(&mut self.signals, crate::events::Signal::ResetChecks);
                let id = uint(packet, &["gameId"])?;
                if let Some(entity) = self.meter.entities.get_mut(id) {
                    if let Some(loc) = point(packet, &["loc"]) {
                        entity.position = loc;
                        entity.destination = loc;
                        entity.speed = 0;
                    }
                    if let Some(w) = heading(packet) {
                        entity.heading = w;
                    }
                }
                self.meter.life(id, boolean(packet, "alive", true), time);
            }
            "S_PLAYER_STAT_UPDATE" | "S_PARTY_MEMBER_STAT_UPDATE" => {
                let actor = if name == "S_PLAYER_STAT_UPDATE" {
                    self.meter.me
                } else {
                    let key = PlayerKey {
                        server: optional(packet, &["serverId"]) as u32,
                        player: optional(packet, &["playerId"]) as u32,
                    };
                    self.meter
                        .entities
                        .all()
                        .filter(|entity| entity.player() == Some(key))
                        // Not an id from before.
                        .max_by_key(|entity| entity.alive)
                        .map(|entity| entity.id)
                };
                if let Some(actor) = actor {
                    self.meter.slaying(
                        actor,
                        signed(packet, &["hp", "curHp"])?,
                        signed(packet, &["maxHp"])?,
                        time,
                    );
                }
            }
            "S_LOGIN" | "S_SPAWN_USER" => {
                if name == "S_LOGIN" {
                    self.clear_zone_combat_state(time, true);
                    self.leave_everyone();
                    let paused = self.user_paused;
                    self.set_paused(paused);
                }
                let id = uint(packet, &["gameId", "id"])?;
                let template = optional(packet, &["templateId"]) as u32;
                let key = PlayerKey {
                    server: integer(packet, &["serverId"])
                        .map(|id| id as u32)
                        .unwrap_or(self.server),
                    player: optional(packet, &["playerId", "dbid"]) as u32,
                };
                if name == "S_LOGIN" && key.server != 0 {
                    self.server = key.server;
                    if let Some(srv_name) = self.catalog.servers.get(&key.server) {
                        self.server_name = srv_name.clone();
                    }
                }
                let mut entity = Entity::new(
                    id,
                    text(packet, "name"),
                    Kind::Player {
                        key,
                        class: (template % 100) as u8,
                        party: name == "S_LOGIN" || self.party.contains(&key),
                    },
                );
                entity.template = template;
                entity.level = optional(packet, &["level"]) as u16;
                entity.guild = text(packet, "guildName");
                if let Some(loc) = point(packet, &["loc"]) {
                    entity.position = loc;
                    entity.destination = loc;
                }
                if let Some(w) = heading(packet) {
                    entity.heading = w;
                }
                entity.alive = boolean(packet, "alive", true);
                let before: Vec<_> = self
                    .meter
                    .entities
                    .all()
                    .filter(|other| key.player != 0 && other.id != id && other.alive && other.player() == Some(key))
                    .map(|other| other.id)
                    .collect();
                for other in before {
                    self.meter.despawn(other, time);
                }
                self.meter.spawn(entity);
                self.meter.life(id, boolean(packet, "alive", true), time);
                if name == "S_LOGIN" {
                    self.meter.me = Some(id);
                    self.party.clear();
                    self.is_raid = false;
                    self.presence.enter_game();
                    self.bump_presence();
                } else {
                    crate::events::bounded_push(
                        &mut self.signals,
                        crate::events::Signal::SpawnUser { id },
                    );
                }
            }
            "S_SPAWN_NPC" => {
                let id = uint(packet, &["gameId", "id"])?;
                self.reported_kills.remove(&id);
                let zone = uint(packet, &["huntingZoneId"])? as u32;
                let template = uint(packet, &["templateId"])? as u32;
                let info = self.catalog.npcs.get(&(zone, template));
                let mut entity = Entity::new(
                    id,
                    info.as_ref().map_or_else(
                        || format!("Npc {zone} {template}"),
                        |info| info.name.to_string(),
                    ),
                    Kind::Npc {
                        zone,
                        template,
                        boss: self.detected_bosses.contains(&id)
                            || self.detected_templates.contains(&(zone, template))
                            || (!self.gauge_only && info.as_ref().is_some_and(|info| info.boss)),
                    },
                );
                entity.owner = integer(packet, &["owner", "ownerId", "ownerGameId"])
                    .and_then(|id| u64::try_from(id).ok())
                    .filter(|id| *id != 0);
                entity.hp = info.as_ref().map_or(0, |info| info.max_hp);
                entity.max_hp = entity.hp;
                if let Some(loc) = point(packet, &["loc"]) {
                    entity.position = loc;
                    entity.destination = loc;
                }
                if let Some(w) = heading(packet) {
                    entity.heading = w;
                }
                self.meter.spawn(entity);
            }
            "S_SPAWN_PROJECTILE" | "S_START_USER_PROJECTILE" => {
                let id = uint(packet, &["id", "gameId"])?;
                let mut entity = Entity::new(id, "Projectile", Kind::Projectile { boom: true });
                entity.owner = Some(uint(packet, &["gameId", "source", "owner"])?);
                if let Some(loc) = point(packet, &["loc"]) {
                    entity.position = loc;
                    entity.destination = loc;
                }
                if let Some(dest) = point(packet, &["dest"]) {
                    entity.destination = dest;
                }
                entity.heading = entity.position.heading(entity.destination);
                entity.end_heading = entity.heading;
                entity.speed = match packet.field("speed").as_deref() {
                    Some(F::Float(value)) => *value as i32,
                    _ => 0,
                };
                entity.movement_start = time;
                self.meter.spawn(entity);
            }
            "S_BOSS_GAGE_INFO" => {
                let id = uint(packet, &["id", "gameId"])?;
                self.detected_bosses.insert(id);
                if self.meter.entities.get(id).is_none() {
                    let zone = uint(packet, &["huntingZoneId"])? as u32;
                    let template = uint(packet, &["templateId"])? as u32;
                    let info = self.catalog.npcs.get(&(zone, template));
                    self.meter.spawn(Entity::new(
                        id,
                        info.map_or_else(
                            || format!("Npc {zone} {template}"),
                            |info| info.name.to_string(),
                        ),
                        Kind::Npc {
                            zone,
                            template,
                            boss: true,
                        },
                    ));
                }
                if let Some(entity) = self.meter.entities.get_mut(id) {
                    if let Kind::Npc {
                        boss,
                        zone,
                        template,
                    } = &mut entity.kind
                    {
                        *boss = true;
                        self.detected_templates.insert((*zone, *template));
                        if let (Ok(hp), Ok(max)) = (signed(packet, &["curHp", "hp"]), signed(packet, &["maxHp"])) {
                            self.presence.gauge(id, (*zone, *template), hp, max);
                            self.presence_seq.fetch_add(1, Ordering::Release);
                        }
                    }
                    if let Some(hp) = integer(packet, &["curHp", "hp"]) {
                        entity.hp = hp as i64;
                    }
                    if let Some(hp) = integer(packet, &["maxHp"]) {
                        entity.max_hp = hp as i64;
                    }
                    entity.alive = entity.hp > 0;
                    if entity.hp <= 0 {
                        self.active_fight_bosses.remove(&id);
                        if self.active_fight_bosses.is_empty() && self.fight_started.take().is_some()
                        {
                            self.signals.clear();
                            self.reset_seq = self.reset_seq.wrapping_add(1);
                        }
                    }
                }
            }
            "S_EACH_SKILL_RESULT" => {
                if let Some(loc) = point(packet, &["loc","reaction.loc"])
                    .filter(|loc| loc.x != 0. || loc.y != 0. || loc.z != 0.)
                {
                    if let Some(entity) = self.meter.entities.get_mut(uint(packet, &["target"])?) {
                        entity.position = loc;
                        entity.destination = loc;
                        entity.speed = 0;
                        entity.movement_start = 0;
                        if let Some(w) = heading(packet).or_else(|| angle_field(packet,"reaction.w")) {
                            entity.heading = w;
                            entity.end_heading = w;
                        }
                        entity.rotation_end = 0;
                    }
                }
                let skill = match packet.field("skill").as_deref() {
                    Some(F::SkillId(id) | F::SkillId32(id)) => id.id,
                    _ => uint(packet, &["skillId"])? as u32,
                };
                let input = SkillHit {
                    time,
                    source: uint(packet, &["source"])?,
                    owner: optional(packet, &["owner"]),
                    target: uint(packet, &["target"])?,
                    amount: signed(packet, &["value", "amount"])?,
                    skill,
                    flags: signed(packet, &["type", "flags"])? as u32,
                    critical: boolean(packet, "crit", false),
                };
                self.presence_skill(&input);
                let pkt_template = optional(packet, &["templateId"]) as u32;
                if pkt_template / 10000 == 1 {
                    let actor_id = if input.owner != 0 {
                        input.owner
                    } else {
                        input.source
                    };
                    if let Some(entity) = self.meter.entities.get_mut(actor_id) {
                        if entity.template == 0 {
                            entity.template = pkt_template;
                        }
                        if let Kind::Player { class, .. } = &mut entity.kind {
                            if *class == 0 {
                                *class = (pkt_template % 100) as u8;
                            }
                        }
                    }
                }
                if input.owner == 0
                    && self
                        .meter
                        .entities
                        .get(input.source)
                        .is_some_and(|entity| matches!(entity.kind, Kind::Projectile { .. }))
                {
                    let boom = self
                        .meter
                        .entities
                        .owner(input.source)
                        .and_then(|(root, _)| self.meter.entities.get(root))
                        .and_then(|entity| self.catalog.skill_for_template(entity.template, skill))
                        .is_none_or(|skill| skill.detail.contains("Boom"));
                    if let Some(entity) = self.meter.entities.get_mut(input.source) {
                        entity.kind = Kind::Projectile { boom };
                    }
                }
                let result = self.meter.skill_hit(input);
                let hit_ok = result.is_ok();
                self.disposition(result);
                if hit_ok {
                    let attacker = if input.owner != 0 {
                        input.owner
                    } else {
                        input.source
                    };
                    let source_root = self
                        .meter
                        .entities
                        .owner(attacker)
                        .map(|(root, _)| root)
                        .unwrap_or(attacker);
                    for boss_id in [input.target, source_root] {
                        if self
                            .meter
                            .entities
                            .get(boss_id)
                            .is_some_and(|e| e.is_boss() && e.alive && e.hp > 0)
                        {
                            self.active_fight_bosses.insert(boss_id);
                            self.fight_started
                                .get_or_insert(time);
                        }
                    }
                }
            }
            "S_CREATURE_CHANGE_HP" | "S_PLAYER_CHANGE_MP" => {
                let target = uint(packet, &["target", "gameId"])?;
                let source = optional(packet, &["source"]);
                let amount = signed(packet, &["diff", "change", "value"])?;
                let abnormal = optional(packet, &["abnormId", "id", "abnormalityId"]) as u32;
                if name == "S_CREATURE_CHANGE_HP" {
                    let remaining = signed(packet, &["curHp", "hp", "currentHp"])?;
                    let maximum = signed(packet, &["maxHp"])?;
                    if let Some(entity) = self.meter.entities.get_mut(target) {
                        if let Kind::Npc { zone, template, .. } = entity.kind {
                            if self.presence.is_boss((zone, template), &self.catalog, self.gauge_only) {
                                self.presence.hp(target, remaining, maximum);
                                self.presence_seq.fetch_add(1, Ordering::Release);
                            }
                        }
                        entity.hp = remaining;
                        entity.max_hp = maximum;
                        if remaining <= 0 {
                            entity.alive = false;
                        }
                    }
                    if remaining <= 0 {
                        self.active_fight_bosses.remove(&target);
                        if self.active_fight_bosses.is_empty() && self.fight_started.take().is_some()
                        {
                            self.signals.clear();
                            self.reset_seq = self.reset_seq.wrapping_add(1);
                        }
                    }
                    let row = (source, amount, remaining);
                    if self.last_hp.get(&(target, abnormal)) == Some(&row) {
                        return Ok(());
                    }
                    if abnormal != 0 {
                        self.last_hp.insert((target, abnormal), row);
                    }
                    self.meter.slaying(target, remaining, maximum, time);
                }
                if optional(packet, &["type"]) == 1 && abnormal != 0 {
                    let kind = if name == "S_PLAYER_CHANGE_MP" {
                        DamageKind::Mana
                    } else if amount > 0 {
                        DamageKind::Heal
                    } else {
                        DamageKind::Damage
                    };
                    let result = self.meter.periodic(
                        source,
                        target,
                        abnormal,
                        amount,
                        kind,
                        matches!(packet.field("crit").as_deref(), Some(F::Byte(1) | F::Bool(true))),
                        time,
                    );
                    let hit_ok = result.is_ok();
                    self.disposition(result);
                    if hit_ok && kind == DamageKind::Damage {
                        if self
                            .meter
                            .entities
                            .get(target)
                            .is_some_and(|e| e.is_boss() && e.alive && e.hp > 0)
                        {
                            self.active_fight_bosses.insert(target);
                            self.fight_started
                                .get_or_insert(time);
                        }
                    }
                }
            }
            "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" => {
                let target = uint(packet, &["target"])?;
                let id = uint(packet, &["id"])? as u32;
                if !self.catalog.hotdots.is_show(id) {
                    return Ok(());
                }
                let source = if name == "S_ABNORMALITY_REFRESH" {
                    let Some(source) = self.meter.active_buff_source(target, id) else {
                        return Ok(());
                    };
                    source
                } else {
                    if self.meter.active_buff_source(target, id).is_some() {
                        return Ok(());
                    }
                    uint(packet, &["source"])?
                };
                let duration = signed(packet, &["duration"])?;
                let ticks = if duration == 0 {
                    None
                } else {
                    Some(duration.wrapping_mul(TICKS_PER_MILLISECOND))
                };
                let mut stacks = signed(packet, &["stacks"])? as i32;
                if name == "S_ABNORMALITY_BEGIN" && stacks == 0 {
                    stacks = 1;
                }
                let previous = self.meter.active_buff(target, id).map(|buff| buff.stack);
                self.meter.buff(target, id, source, stacks, ticks, time);
                if previous.is_none_or(|previous| previous < stacks) {
                    crate::events::bounded_push(
                        &mut self.signals,
                        crate::events::Signal::Abnormal {
                            target,
                            id,
                            stack: stacks,
                            added: true,
                        },
                    );
                }
            }
            "S_ABNORMALITY_END" => {
                let target = uint(packet, &["target"])?;
                let id = uint(packet, &["id"])? as u32;
                self.meter.end_buff(target, id, time);
                crate::events::bounded_push(
                    &mut self.signals,
                    crate::events::Signal::Abnormal {
                        target,
                        id,
                        stack: 0,
                        added: false,
                    },
                );
            }
            "S_USER_STATUS" => {
                // 0 is normal, 1 is combat, 2 is resting at a campfire.
                if self.meter.me == Some(uint(packet, &["gameId"])?) {
                    self.meter.in_combat = Some(integer(packet, &["status"]) == Some(1));
                }
            }
            "S_CREATURE_LIFE" => {
                let id = uint(packet, &["gameId"])?;
                if let Some(entity) = self.meter.entities.get_mut(id) {
                    if let Some(loc) = point(packet, &["loc"]) {
                        entity.position = loc;
                        entity.destination = loc;
                    }
                    entity.speed = 0;
                    entity.movement_start = 0;
                    entity.end_heading = entity.heading;
                    entity.rotation_end = 0;
                }
                let alive = boolean(packet, "alive", true);
                self.meter.life(id, alive, time);
                if !alive && self.active_fight_bosses.remove(&id) && self.active_fight_bosses.is_empty() {
                    self.fight_started = None;
                    self.signals.clear();
                    self.reset_seq = self.reset_seq.wrapping_add(1);
                }
            }
            "S_NPC_OCCUPIER_INFO" => {
                let boss = uint(packet, &["gameId", "npc"])?;
                let actor = uint(packet, &["cid", "target"])?;
                self.meter.occupier(boss, actor, actor == 0, time);
                if actor == 0 {
                    self.presence.remove_boss(boss);
                    self.bump_presence();
                    if let Some(entity) = self.meter.entities.get_mut(boss) {
                        entity.hp = entity.max_hp;
                    }
                    self.active_fight_bosses.remove(&boss);
                    if self.active_fight_bosses.is_empty() {
                        self.fight_started = None;
                        self.signals.clear();
                        self.reset_seq = self.reset_seq.wrapping_add(1);
                    }
                }
            }
            "S_NPC_STATUS" => {
                let id = uint(packet, &["gameId"])?;
                self.meter.npc_status(id, uint(packet, &["target"])?, time);
                if boolean(packet, "enraged", false) {
                    let source = self
                        .meter
                        .active_buff_source(id, 8888888)
                        .unwrap_or(uint(packet, &["target"])?);
                    let duration = signed(packet, &["remainingEnrageTime"])?;
                    self.meter.buff(
                        id,
                        8888888,
                        source,
                        0,
                        (duration != 0).then(|| duration.wrapping_mul(TICKS_PER_MILLISECOND)),
                        time,
                    );
                } else {
                    self.meter.end_buff(id, 8888888, time);
                }
            }
            "S_PARTY_MEMBER_LIST" => {
                self.party.clear();
                self.is_raid = boolean(packet, "raid", boolean(packet, "isRaid", false));
                for entity in self.meter.entities.all_ids() {
                    if let Some(entity) = self.meter.entities.get_mut(entity) {
                        if let Kind::Player { party, .. } = &mut entity.kind {
                            *party = false;
                        }
                    }
                }
                if let Some(F::Array(members)) = packet.field("members").as_deref() {
                    for member in members {
                        if let F::Object(fields) = member {
                            let key = PlayerKey {
                                server: optional(fields, &["serverId"]) as u32,
                                player: optional(fields, &["playerId"]) as u32,
                            };
                            self.party.insert(key);
                            for id in self.meter.entities.all_ids() {
                                if let Some(entity) = self.meter.entities.get_mut(id) {
                                    if let Kind::Player {
                                        key: other, party, ..
                                    } = &mut entity.kind
                                    {
                                        if *other == key {
                                            *party = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                self.presence.party_changed(self.party.len(), self.is_raid);
                self.bump_presence();
            }
            "S_LEAVE_PARTY" | "S_BAN_PARTY" => {
                self.party.clear();
                self.is_raid = false;
                self.presence.party_changed(0, false);
                self.bump_presence();
                for id in self.meter.entities.all_ids() {
                    if let Some(entity) = self.meter.entities.get_mut(id) {
                        if let Kind::Player { party, .. } = &mut entity.kind {
                            *party = false;
                        }
                    }
                }
            }
            "S_LEAVE_PARTY_MEMBER" | "S_BAN_PARTY_MEMBER" => {
                let key = PlayerKey {
                    server: optional(packet, &["serverId"]) as u32,
                    player: optional(packet, &["playerId"]) as u32,
                };
                self.party.remove(&key);
                self.presence.party_changed(self.party.len(), self.is_raid);
                self.bump_presence();
                for id in self.meter.entities.all_ids() {
                    if let Some(entity) = self.meter.entities.get_mut(id) {
                        if let Kind::Player {
                            key: other, party, ..
                        } = &mut entity.kind
                        {
                            if *other == key {
                                *party = false;
                            }
                        }
                    }
                }
            }
            "S_DESPAWN_NPC" | "S_DESPAWN_USER" => {
                let id = uint(packet, &["gameId"])?;
                let dead = name == "S_DESPAWN_NPC" && optional(packet, &["type"]) == 5;
                let boss_killed = dead
                    && self.meter.entities.get(id).is_some_and(Entity::is_boss)
                    && self.reported_kills.insert(id);
                if boss_killed {
                    self.ended_bosses.push_back(id);
                    self.has_ended_bosses.store(true, Ordering::Release);
                }
                self.meter.despawn(id, time);
                if name == "S_DESPAWN_NPC" {
                    self.presence.remove_boss(id);
                    self.bump_presence();
                    self.detected_bosses.remove(&id);
                    self.active_fight_bosses.remove(&id);
                    if self.active_fight_bosses.is_empty() && self.fight_started.take().is_some() {
                        self.signals.clear();
                        self.reset_seq = self.reset_seq.wrapping_add(1);
                    }
                }
                self.last_hp.retain(|(target, _), _| *target != id);
                if boss_killed {
                    if let Some(handler) = &self.on_boss_killed {
                        handler(self, id)?;
                    }
                }
            }
            "S_USER_LOCATION" | "S_NPC_LOCATION" | "C_PLAYER_LOCATION" | "S_INSTANT_MOVE"
            | "S_INSTANT_DASH" | "S_ACTION_STAGE" | "S_ACTION_END" | "S_CREATURE_ROTATE" => {
                let id = if name == "C_PLAYER_LOCATION" {
                    self.meter.me.context("Location arrived before login")?
                } else {
                    uint(packet, &["gameId"])?
                };
                if name == "S_ACTION_STAGE" && optional(packet, &["stage"]) == 0 {
                    if let Some(F::SkillId(skill) | F::SkillId32(skill)) = packet.field("skill").as_deref() {
                        self.meter
                            .cast(id, optional(packet, &["target"]), skill.id, time);
                    }
                }
                if let Some(entity) = self.meter.entities.get_mut(id) {
                    if name == "S_CREATURE_ROTATE" {
                        entity.interpolate(time);
                        entity.destination = entity.position;
                        entity.speed = 0;
                        entity.movement_start = time;
                        if entity.rotation_end > 0 && entity.rotation_end <= time {
                            entity.heading = entity.end_heading;
                        }
                        entity.end_heading = heading(packet).unwrap_or(entity.heading);
                        // The recovered reader consumes the low signed 16 bits.
                        let duration = optional(packet, &["time"]) as u16 as i16;
                        entity.rotation_end =
                            time.wrapping_add(i64::from(duration) * TICKS_PER_MILLISECOND);
                        return Ok(());
                    }
                    if let Some(loc) = point(packet, &["loc"]) {
                        entity.position = loc;
                        entity.destination = loc;
                    }
                    if let Some(w) = heading(packet) {
                        entity.heading = w;
                    }
                    if let Some(dest) = point(packet, &["dest"])
                        .filter(|_| matches!(name, "S_USER_LOCATION" | "S_NPC_LOCATION"))
                    {
                        entity.destination = dest;
                    }
                    entity.speed = if matches!(name, "S_USER_LOCATION" | "S_NPC_LOCATION") {
                        integer(packet, &["speed"]).unwrap_or(0) as i32
                    } else {
                        0
                    };
                    entity.movement_start = if matches!(
                        name,
                        "S_ACTION_STAGE" | "S_ACTION_END" | "S_INSTANT_MOVE" | "S_INSTANT_DASH"
                    ) {
                        0
                    } else {
                        time
                    };
                    entity.end_heading = entity.heading;
                    entity.rotation_end = 0;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn signed_reinterprets_uint64_twos_complement_negative_hp() {
        let mut packet: Packet = BTreeMap::new();
        packet.insert("curHp".into(), F::UInt64((-5000i64) as u64));
        packet.insert("maxHp".into(), F::UInt64(10_000_000));
        packet.insert("diff".into(), F::Int64(-15_000));
        assert_eq!(signed(&packet, &["curHp"]).unwrap(), -5000);
        assert_eq!(signed(&packet, &["maxHp"]).unwrap(), 10_000_000);
        assert_eq!(signed(&packet, &["diff"]).unwrap(), -15_000);

        let mut state = State {
            closed: false,
            meter: Meter::default(),
            packet_count: 0,
            errors: Vec::new(),
            missing: Vec::new(),
            rejected: HashMap::new(),
            gauge_only: false,
            user_paused: false,
            overloaded: false,
            ignore_packets_threshold: false,
            auto_disable_chat_when_overloaded: false,
            copy_inspect: false,
            disable_chat: false,
            pending_inspect: VecDeque::new(),
            ended_bosses: VecDeque::new(),
            has_ended_bosses: Arc::new(AtomicBool::new(false)),
            reported_kills: HashSet::new(),
            on_boss_killed: None,
            worker_handle: None,
            server_name: String::new(),
            signals: VecDeque::new(),
            chats: VecDeque::new(),
            runemarks: HashMap::new(),
            catalog: Arc::new(Catalog::default()),
            server: 0,
            last_hp: HashMap::new(),
            party: HashSet::new(),
            detected_bosses: HashSet::new(),
            detected_templates: HashSet::new(),
            current_zone: 0,
            location: None,
            active_fight_bosses: HashSet::new(),
            fight_started: None,
            presence: presence::State::default(),
            is_raid: false,
            reset_seq: 0,
            paused_flag: Arc::new(AtomicBool::new(false)),
            presence_seq: Arc::new(AtomicU64::new(1)),
        };
        state.meter.spawn(Entity::new(
            10,
            "Boss",
            Kind::Npc {
                zone: 100,
                template: 1,
                boss: true,
            },
        ));
        packet.insert("target".into(), F::UInt64(10));
        packet.insert("source".into(), F::UInt64(1));
        packet.insert("type".into(), F::UInt32(0));
        packet.insert("crit".into(), F::Byte(0));
        packet.insert("abnormId".into(), F::UInt32(0));
        state
            .apply("S_CREATURE_CHANGE_HP", &packet, 100_000_000)
            .unwrap();
        let boss = state.meter.entities.get(10).unwrap();
        assert_eq!(boss.hp, -5000);
        assert_eq!(boss.max_hp, 10_000_000);
        assert!(!boss.alive);
    }
}
