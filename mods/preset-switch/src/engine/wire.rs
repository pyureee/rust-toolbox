//! The packets the mod builds and reads by hand, because no definition describes them.
use serde_json::{json, Value};
use std::collections::HashMap;
use toolbox_plugin::Dispatch;

pub(super) const EQUIP: &str = "C_CHANGE_EQUIP_PRESET";
pub(super) const SERVANT: &str = "C_REQUEST_SPAWN_SERVANT";
pub(super) const CARDS: &str = "C_CHANGE_CARD_PRESET";
pub(super) const TALENTS: &str = "C_LOAD_EP_PAGE";
pub(super) const POLISH: &str = "C_RQ_SKILL_POLISHING_CHANGE_OPTION";
pub(super) const POLISH_LIST: &str = "C_RQ_SKILL_POLISHING_LIST";

#[derive(Clone, Copy)]
struct Kind {
    code: u16,
    /// Where the contents start: 8 bytes later if the packet has a checksum.
    start: usize,
}
/// Every packet this game version knows by one of the names above.
pub(super) struct Wire(HashMap<&'static str, Kind>);
impl Wire {
    pub(super) fn new(dispatch: &Dispatch) -> Self {
        let kinds = [EQUIP, SERVANT, CARDS, TALENTS, POLISH, POLISH_LIST].into_iter().filter_map(|name| {
            let code = dispatch.opcode_for_name(name)?;
            Some((name, Kind { code, start: start(dispatch, name) }))
        });
        Self(kinds.collect())
    }
    pub(super) fn build(&self, name: &str, body: &[u8]) -> Option<Vec<u8>> {
        let kind = self.0.get(name)?;
        let length = kind.start + body.len();
        let mut packet = vec![0; length];
        packet[..2].copy_from_slice(&u16::try_from(length).ok()?.to_le_bytes());
        packet[2..4].copy_from_slice(&kind.code.to_le_bytes());
        packet[kind.start..].copy_from_slice(body);
        Some(packet)
    }
    /// Sends again what the game sent before, saved by `learn`.
    pub(super) fn learned(&self, name: &str, saved: &Value) -> Option<Vec<u8>> {
        let kind = self.0.get(name)?;
        (saved["off"] == kind.start).then(|| self.build(name, &unhex(saved)?)).flatten()
    }
    /// The gear and its crystals in one packet. The places in it count from the start of the packet.
    pub(super) fn equip(&self, me: u64, items: &[Item]) -> Option<Vec<u8>> {
        let start = self.0.get(EQUIP)?.start;
        let crystals: usize = items.iter().map(|item| item.crystals.len()).sum();
        let mut body = vec![0; 16];
        put(&mut body, 0, (items.len() as u16).to_le_bytes());
        put(&mut body, 4, (crystals as u16).to_le_bytes());
        put(&mut body, 8, me.to_le_bytes());
        // Each entry says where it is and where the next one is.
        let (mut last_item, mut last_crystal) = (2, 6);
        let entry = |body: &mut Vec<u8>, last: &mut usize| {
            let here = ((start + body.len()) as u16).to_le_bytes();
            put(body, *last, here);
            *last = body.len() + 2;
            body.extend(here);
            body.extend([0; 2]);
        };
        for item in items {
            entry(&mut body, &mut last_item);
            body.extend(item.slot.to_le_bytes());
            body.extend(item.dbid.to_le_bytes());
            body.extend(item.set.to_le_bytes());
            for crystal in &item.crystals {
                entry(&mut body, &mut last_crystal);
                body.extend(item.slot.to_le_bytes());
                body.extend(crystal.to_le_bytes());
            }
        }
        self.build(EQUIP, &body)
    }
    /// `counter` goes on from the game's own. The game's second number changes, but isn't checked.
    pub(super) fn servant(&self, counter: i32, id: u32, dbid: u64) -> Option<Vec<u8>> {
        let mut body = vec![0; 20];
        put(&mut body, 0, counter.to_le_bytes());
        put(&mut body, 8, id.to_le_bytes());
        put(&mut body, 12, (dbid as u32).to_le_bytes());
        self.build(SERVANT, &body)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Item {
    pub slot: u32,
    pub dbid: u64,
    pub set: u32,
    pub crystals: Vec<u32>,
}
fn put<const N: usize>(body: &mut [u8], at: usize, bytes: [u8; N]) {
    body[at..at + N].copy_from_slice(&bytes);
}
pub(super) fn start(dispatch: &Dispatch, name: &str) -> usize {
    if dispatch.has_packet_padding(name) { 12 } else { 4 }
}
fn u16_at(data: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?).into())
}
pub(super) fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}
pub(super) fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?))
}
/// The gear in the game's own packet.
pub(super) fn read_equip(start: usize, data: &[u8]) -> Option<(u64, Vec<Item>)> {
    let list = |count: usize, first: usize, size: usize| {
        let mut places = Vec::new();
        let mut at = u16_at(data, first)?;
        for _ in 0..u16_at(data, count)? {
            if at == 0 || at + size > data.len() {
                break;
            }
            places.push(at);
            at = u16_at(data, at + 2)?;
        }
        Some(places)
    };
    let mut items = Vec::new();
    for at in list(start, start + 2, 20)? {
        items.push(Item {
            slot: u32_at(data, at + 4)?,
            dbid: u64_at(data, at + 8)?,
            set: u32_at(data, at + 16)?,
            crystals: Vec::new(),
        });
    }
    for at in list(start + 4, start + 6, 12)? {
        let slot = u32_at(data, at + 4)?;
        let item = items.iter_mut().find(|item| item.slot == slot)?;
        item.crystals.push(u32_at(data, at + 8)?);
    }
    Some((u64_at(data, start + 8)?, items))
}
pub(super) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}
pub(super) fn unhex(saved: &Value) -> Option<Vec<u8>> {
    let text = saved["hex"].as_str().filter(|text| text.is_ascii() && text.len() % 2 == 0)?;
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok()).collect()
}
/// The contents of a packet from the game, to send again later.
pub(super) fn learn(start: usize, data: &[u8]) -> Value {
    json!({"off":start,"hex":hex(data.get(start..).unwrap_or(&[]))})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(start: usize) -> Wire {
        Wire([EQUIP, SERVANT, TALENTS].map(|name| (name, Kind { code: 7, start })).into())
    }
    #[test]
    fn gear_is_written_the_way_it_is_read() {
        let items = [
            Item { slot: 1, dbid: 0x1_0000_0002, set: 1, crystals: vec![5, 6] },
            Item { slot: 3, dbid: 9, set: 0, crystals: vec![] },
            Item { slot: 6, dbid: 10, set: 0, crystals: vec![7] },
        ];
        for start in [4, 12] {
            let packet = wire(start).equip(77, &items).unwrap();
            assert_eq!(packet.len(), start + 16 + 3 * 20 + 3 * 12);
            assert_eq!(u16_at(&packet, 0), Some(packet.len()));
            // The first item, its two crystals, then the next item.
            assert_eq!(u16_at(&packet, start + 2), Some(start + 16));
            assert_eq!(u16_at(&packet, start + 6), Some(start + 36));
            assert_eq!(u16_at(&packet, start + 18), Some(start + 60));
            assert_eq!(read_equip(start, &packet).unwrap(), (77, items.to_vec()));
        }
        assert!(read_equip(4, &[0; 9]).is_none());
    }
    #[test]
    fn a_learned_packet_is_sent_again_unless_its_form_changed() {
        let saved = learn(4, &[6, 0, 7, 0, 1, 255]);
        assert_eq!(saved, json!({"off":4,"hex":"01ff"}));
        assert_eq!(wire(4).learned(TALENTS, &saved).unwrap(), [6, 0, 7, 0, 1, 255]);
        assert!(wire(12).learned(TALENTS, &saved).is_none() && wire(4).learned(CARDS, &saved).is_none());
        assert!(wire(4).learned(TALENTS, &Value::Null).is_none());
    }
    #[test]
    fn a_servant_is_called_with_the_low_half_of_its_number() {
        let packet = wire(4).servant(3, 20, 0x9_0000_0008).unwrap();
        assert_eq!(packet[4..], [3, 0, 0, 0, 0, 0, 0, 0, 20, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0]);
    }
}
