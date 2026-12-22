//! What the character's EP perks change (`EpDataProvider`).
use crate::{packet::Row, Read};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State { pub mana_barrier_level: u32, pub ragnarok_bonus: bool }

/// The only perk whose level TCC needs: a sorcerer's Mana Barrier.
const MANA_BARRIER: u32 = 851010;
impl State {
    /// The perks a packet lists; one that says nothing about Mana Barrier changes nothing.
    pub(super) fn learn(&mut self, perks: &[Row]) {
        if let Some(perk) = perks.iter().find(|perk| perk.u32("id") == MANA_BARRIER) { self.mana_barrier_level = perk.u32("level"); }
    }
}
