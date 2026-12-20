//! Offline deterministic combat replay. It cannot open a game or a socket.
use crate::{
    combat::{DamageKind, Meter, SkillHit},
    entity::Entity,
};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Spawn {
        entity: Entity,
    },
    Me {
        id: u64,
    },
    Skill {
        hit: SkillHit,
    },
    Periodic {
        source: u64,
        target: u64,
        skill: u32,
        amount: i64,
        kind: DamageKind,
        critical: bool,
        time: i64,
    },
    Buff {
        target: u64,
        id: u32,
        source: u64,
        stack: i32,
        duration_ticks: Option<i64>,
        time: i64,
    },
    EndBuff {
        target: u64,
        id: u32,
        time: i64,
    },
    Life {
        id: u64,
        alive: bool,
        time: i64,
    },
    Occupier {
        boss: u64,
        actor: u64,
        reset: bool,
        time: i64,
    },
    Idle {
        time: i64,
    },
    Pause {
        paused: bool,
    },
    Reset,
}
pub fn apply(meter: &mut Meter, event: Event) -> Result<(), crate::combat::Rejected> {
    match event {
        Event::Spawn { entity } => meter.spawn(entity),
        Event::Me { id } => meter.me = Some(id),
        Event::Skill { hit } => return meter.skill_hit(hit),
        Event::Periodic {
            source,
            target,
            skill,
            amount,
            kind,
            critical,
            time,
        } => return meter.periodic(source, target, skill, amount, kind, critical, time),
        Event::Buff {
            target,
            id,
            source,
            stack,
            duration_ticks,
            time,
        } => meter.buff(target, id, source, stack, duration_ticks, time),
        Event::EndBuff { target, id, time } => meter.end_buff(target, id, time),
        Event::Life { id, alive, time } => meter.life(id, alive, time),
        Event::Occupier {
            boss,
            actor,
            reset,
            time,
        } => meter.occupier(boss, actor, reset, time),
        Event::Idle { time } => meter.idle(time),
        Event::Pause { paused } => meter.paused = paused,
        Event::Reset => meter.reset(),
    }
    Ok(())
}
