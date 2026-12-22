//! What the performance window shows: how much memory and processor time the app uses (`PerfMonitorViewModel`).
use crate::{Module, Tcc, WindowId};
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct State {
    pub memory_mb: f64,
    pub cpu_percent: f64,
    /// The mouse is on the window: the button for the details shows.
    pub hovered: bool,
}
pub const MODULE: Module = Module::new("perf");

/// How worried to be about the memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Memory { Fine, Warning, Critical, Extreme }
impl State {
    pub fn memory(&self) -> Memory {
        match self.memory_mb { mb if mb > 3000. => Memory::Extreme, mb if mb > 1000. => Memory::Critical, mb if mb > 500. => Memory::Warning, _ => Memory::Fine }
    }
    pub fn dump_button(&self) -> bool { self.hovered || self.memory() > Memory::Fine }
}
/// New numbers, measured by the window about once a second while it is shown.
pub fn measured(t: &mut Tcc, cpu_percent: f64, memory_mb: f64) { (t.perf.cpu_percent, t.perf.memory_mb) = (cpu_percent, memory_mb); }
pub fn hover(t: &mut Tcc, inside: bool) { if std::mem::replace(&mut t.perf.hovered, inside) != inside { t.touch(WindowId::PerfMonitor); } }
/// "Dump details": the original listed the memory of its threads and how many objects of each kind live. Here the state is one
/// piece shared by all threads, so the list is what it holds.
pub fn dump(t: &mut Tcc) {
    let me = &t.game.me;
    let held = [
        ("Effects on the player", me.buffs.len() + me.debuffs.len() + me.inf_buffs.len()), ("Group members", t.game.group.members.len()),
        ("Nearby players", t.game.nearby_players.len()), ("Nearby NPCs", t.game.nearby_npcs.len()), ("Characters", t.game.account.characters.len()),
        ("Chat messages", t.chat.messages.len()), ("Waiting chat messages", t.chat.queue.len()),
        ("Notifications", t.notifications.shown.len() + t.notifications.queue.len()), ("Known effects", t.db.abnormalities.len()),
        ("Known items", t.db.items.len()), ("Known monsters", t.db.monsters.len()), ("Known skills", t.db.skills.values().map(|skills| skills.len()).sum()),
        ("System messages", t.db.messages.len()),
    ];
    let mut text = format!("Memory details\nTotal: {:.0} MB, CPU: {:.2}%", t.perf.memory_mb, t.perf.cpu_percent);
    for (name, count) in held { text += &format!("\n- {name:<24} {count}"); }
    t.log(text);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn much_memory_brings_the_button() {
        let state = |memory_mb, hovered| State { memory_mb, cpu_percent: 0., hovered };
        assert_eq!([100., 501., 1001., 3001.].map(|mb| state(mb, false).memory()), [Memory::Fine, Memory::Warning, Memory::Critical, Memory::Extreme]);
        assert!(!state(100., false).dump_button() && state(100., true).dump_button() && state(600., false).dump_button());
    }
}
