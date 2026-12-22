//! Flight energy and the flying guardian missions (`FlightGaugeViewModel`, `FlyingGuardianDataProvider`).
use crate::{enums::FlightStackType, packet::Read, Event, Module, Packet, Tcc, WindowId};

#[derive(Clone, Debug, Default)]
pub struct State {
    /// Essences picked up in a mission, up to ten.
    pub stacks: i32, pub kind: Option<FlightStackType>, pub ignore_next_end: bool,
    /// Flight energy, 0 to 1.
    pub energy: f32,
    /// The gauge is there while energy is used or comes back.
    pub shown: bool,
    hide_at: Option<i64>,
    mission: bool,
}
pub const MODULE: Module = Module {
    packets: &["S_PLAYER_CHANGE_FLIGHT_ENERGY", "S_ABNORMALITY_BEGIN", "S_ABNORMALITY_REFRESH", "S_ABNORMALITY_END", "S_SPAWN_NPC", "S_DESPAWN_NPC", "S_SPAWN_ME"],
    on_packet, on_event, on_tick, ..Module::new("flight")
};
/// How long the gauge moves to a new value.
pub const MOVE_MS: u64 = 250;
/// From here on the gauge counts as full (87 of its 90 degrees).
const FULL: f32 = 87. / 89.975;

/// A flying mission is going on: its monsters are around.
pub fn mission_in_progress(t: &Tcc) -> bool { t.flight.mission }
/// `IsInProgress`: known by the names of the monsters nearby, as the original does.
fn look_around(t: &mut Tcc) {
    const MONSTERS: [(u32, u32); 10] = [(630, 9998), (630, 2100), (630, 2101), (630, 2102), (630, 2103), (630, 2104), (631, 1001), (631, 1002), (631, 3001), (631, 9998)];
    let near = |(zone, template)| t.db.monster(template, zone).is_some_and(|monster| t.game.nearby_npcs.values().any(|name| *name == monster.name));
    let mission = MONSTERS.into_iter().any(near);
    // Every window may dim during a mission.
    if std::mem::replace(&mut t.flight.mission, mission) != mission { t.touch_all(); }
}
fn essence(id: u32) -> Option<FlightStackType> {
    match id { 630400 => Some(FlightStackType::Air), 630500 => Some(FlightStackType::Fire), 631001 => Some(FlightStackType::Spark), _ => None }
}
fn on_packet(t: &mut Tcc, p: &Packet) {
    match p.name {
        "S_PLAYER_CHANGE_FLIGHT_ENERGY" => set_energy(t, p.f32("energy") / 1000.),
        "S_SPAWN_NPC" | "S_DESPAWN_NPC" => look_around(t),
        "S_SPAWN_ME" => {
            (t.flight.stacks, t.flight.kind) = (0, None);
            t.touch(WindowId::Flight);
            look_around(t);
        }
        _ => {
            let Some(kind) = essence(p.u32("id")).filter(|_| t.game.is_me(p.u64("target"))) else { return };
            let state = &mut t.flight;
            match p.name {
                "S_ABNORMALITY_END" => if !std::mem::take(&mut state.ignore_next_end) { state.stacks = 0; },
                name => {
                    // A new kind of essence replaces the old one, whose end comes after.
                    if name == "S_ABNORMALITY_BEGIN" && state.kind != Some(kind) { state.ignore_next_end = true; }
                    (state.stacks, state.kind) = (p.i32("stacks"), Some(kind));
                }
            }
            t.touch(WindowId::Flight);
        }
    }
}
/// The gauge appears when the energy changes and goes when it is full again (`FlightDurationWindow.SetEnergy`).
fn set_energy(t: &mut Tcc, energy: f32) {
    t.game.me.flight_energy = energy * 1000.;
    let filled = energy >= FULL && energy >= t.flight.energy && !t.flight.mission;
    t.flight.energy = energy.clamp(0., 1.);
    t.flight.shown = true;
    t.flight.hide_at = filled.then_some(t.now + MOVE_MS as i64);
    t.touch(WindowId::Flight);
}
fn on_tick(t: &mut Tcc) { if t.flight.hide_at.is_some_and(|at| t.now >= at) { hide(t); } }
fn hide(t: &mut Tcc) {
    t.flight.hide_at = None;
    if std::mem::take(&mut t.flight.shown) { t.touch(WindowId::Flight); }
}
fn on_event(t: &mut Tcc, event: &Event) { if matches!(event, Event::Combat(true) | Event::LoggedOut) { hide(t); } }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::{Db, Monster}, testing::{self, packet}, Species};
    use std::sync::Arc;
    use toolbox_core::codec::FieldValue::*;
    fn energy(t: &mut Tcc, value: f32) { t.packet(&packet("S_PLAYER_CHANGE_FLIGHT_ENERGY", t.now, [("energy", Float(value))])); }
    #[test]
    fn the_gauge_shows_while_energy_changes() {
        let mut t = testing::tcc();
        energy(&mut t, 600.);
        t.tick(t.now + 5000);
        assert_eq!((t.flight.shown, t.flight.energy), (true, 0.6));
        energy(&mut t, 1000.);
        assert!(t.flight.shown);
        t.tick(t.now + 300);
        assert!(!t.flight.shown, "gone once it is full");
        energy(&mut t, 990.);
        t.tick(t.now + 300);
        assert!(t.flight.shown, "just taking off");
        t.event(Event::Combat(true));
        assert!(!t.flight.shown);
    }
    #[test]
    fn a_mission_is_known_by_its_monsters_and_keeps_the_gauge() {
        let mut t = testing::tcc();
        let mut db = Db::default();
        db.monsters.insert((631, 1001), Monster { zone: 631, template: 1001, name: "Skywhale".into(), max_hp: 1, is_boss: false, is_hidden: false, species: Species::Unknown });
        t.set_db(Arc::new(db));
        t.packet(&packet("S_SPAWN_NPC", t.now, [("gameId", UInt64(9)), ("templateId", UInt32(1001)), ("huntingZoneId", UInt16(631))]));
        assert!(mission_in_progress(&t));
        energy(&mut t, 1000.);
        t.tick(t.now + 300);
        assert!(t.flight.shown);
        t.packet(&packet("S_DESPAWN_NPC", t.now, [("gameId", UInt64(9))]));
        assert!(!mission_in_progress(&t));
    }
    #[test]
    fn a_new_essence_outlives_the_end_of_the_old_one() {
        let mut t = testing::tcc();
        let mut essence = |name, id: u32, stacks| {
            t.packet(&packet(name, t.now, [("target", UInt64(0)), ("id", UInt32(id)), ("stacks", Int32(stacks))]));
            (t.flight.kind, t.flight.stacks)
        };
        essence("S_ABNORMALITY_BEGIN", 630400, 1);
        essence("S_ABNORMALITY_END", 630400, 0);
        assert_eq!(essence("S_ABNORMALITY_REFRESH", 630400, 6), (Some(FlightStackType::Air), 6));
        essence("S_ABNORMALITY_BEGIN", 630500, 7);
        assert_eq!(essence("S_ABNORMALITY_END", 630400, 0), (Some(FlightStackType::Fire), 7));
        assert_eq!(essence("S_ABNORMALITY_END", 630500, 0), (Some(FlightStackType::Fire), 0));
    }
}
