//! Protocol 376012 Trade Broker item-tooltip request builder, decoder, and rule matcher.

use toolbox_core::Name;
use crate::broker_watcher::{
    catalog::{
        is_random_roll, is_support_option, is_supported_mahtnan_item, support_roll_stat,
        ASURA_PROTOCOL_VERSION,
    },
    store::EquipmentRules,
};
use std::collections::BTreeMap;
use toolbox_core::FieldValue;

pub const BROKER_TOOLTIP_TYPE: i32 = 13;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListingRow {
    pub listing: u32,
    pub unk2: u32,
    pub unk3: i32,
    pub item: u32,
    pub quantity: i32,
    pub total: i64,
    pub page: u32,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TooltipRequest {
    pub dbid: u64,
    pub extra_value: i64,
    pub owner_name: String,
}

impl TooltipRequest {
    pub fn to_fields(&self) -> BTreeMap<Name, FieldValue> {
        BTreeMap::from([
            ("type".into(), FieldValue::Int32(BROKER_TOOLTIP_TYPE)),
            ("dbid".into(), FieldValue::UInt64(self.dbid)),
            ("extraValue".into(), FieldValue::Int64(self.extra_value)),
            ("compareWith".into(), FieldValue::UInt32(0)),
            (
                "owner".into(),
                FieldValue::Object(BTreeMap::from([
                    ("serverId".into(), FieldValue::UInt32(0)),
                    ("playerId".into(), FieldValue::UInt32(0xFFFF_FFFF)),
                    ("name".into(), FieldValue::String(self.owner_name.clone())),
                ])),
            ),
        ])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TooltipDetail {
    pub support_passivity: i32,
    pub support_rolls: [i32; 2],
}

/// Builds a protocol 376012 `C_SHOW_ITEM_TOOLTIP_EX` v4 request matching
/// verified native broker hovers. Refuses nonzero `unk3` or invalid IDs.
pub fn build_request(
    protocol_version: u32,
    listing: &ListingRow,
    self_name: Option<&str>,
) -> Option<TooltipRequest> {
    let owner_name = self_name.filter(|name| !name.is_empty())?;
    if protocol_version != ASURA_PROTOCOL_VERSION
        || listing.unk2 < 1
        || listing.unk3 != 0
        || listing.listing < 1
    {
        return None;
    }
    Some(TooltipRequest {
        dbid: u64::from(listing.unk2),
        extra_value: i64::from(listing.listing),
        owner_name: owner_name.to_owned(),
    })
}

pub fn tooltip_key_from_event(event: &BTreeMap<Name, FieldValue>) -> Option<u64> {
    let kind = as_i32(event.get("type"))?;
    let dbid = as_u64(event.get("dbid"))?;
    if kind == BROKER_TOOLTIP_TYPE && dbid > 0 {
        Some(dbid)
    } else {
        None
    }
}

pub fn decode_detail(
    item_id: u32,
    event: &BTreeMap<Name, FieldValue>,
) -> Option<TooltipDetail> {
    let event_item = as_u32(event.get("id"))?;
    let dbid = as_u64(event.get("dbid"))?;
    let dbid2 = as_u64(event.get("dbid2"))?;
    if event_item != item_id || dbid != dbid2 || !is_supported_mahtnan_item(item_id) {
        return None;
    }
    let active_set = as_i32(event.get("passivitySet"))?;
    if active_set < 0 {
        return None;
    }
    let active_idx = active_set as u32;
    let FieldValue::Array(sets) = event.get("passivitySets")? else {
        return None;
    };

    let mut matched: Option<&[FieldValue]> = None;
    for entry in sets {
        let FieldValue::Object(obj) = entry else {
            return None;
        };
        if as_u32(obj.get("index")) == Some(active_idx) {
            if matched.is_some() {
                // Ambiguous duplicate index in passivitySets.
                return None;
            }
            let FieldValue::Array(passivities) = obj.get("passivities")? else {
                return None;
            };
            matched = Some(passivities.as_slice());
        }
    }
    let rows_raw = matched?;
    let mut rows = Vec::with_capacity(rows_raw.len());
    for entry in rows_raw {
        let id = as_i32(Some(entry))?;
        if id < 0 {
            return None;
        }
        rows.push(id);
    }

    // Verified Mahtnan layout:
    // slots 0..3: purple random rolls (0 = empty or valid physical/magic random roll)
    // slot 3:     Support Option passivity
    // slots 4..6: two Support Rolls
    // slots 6..:  zero tail
    if rows.len() < 6 {
        return None;
    }
    if rows[0..3].iter().any(|&id| id != 0 && !is_random_roll(id)) {
        return None;
    }
    if !is_support_option(rows[3]) {
        return None;
    }
    if rows[4..6]
        .iter()
        .any(|&id| support_roll_stat(id).is_none())
    {
        return None;
    }
    if rows[6..].iter().any(|&id| id != 0) {
        return None;
    }
    Some(TooltipDetail {
        support_passivity: rows[3],
        support_rolls: [rows[4], rows[5]],
    })
}

pub fn matches_rules(rules: &EquipmentRules, detail: &TooltipDetail) -> bool {
    let accepted = rules.accepted_passivities();
    if !accepted
        .iter()
        .any(|&id| i64::from(id) == i64::from(detail.support_passivity))
    {
        return false;
    }
    if detail.support_rolls.len() != rules.roll_count {
        return false;
    }
    detail.support_rolls.iter().all(|&id| {
        support_roll_stat(id).is_some_and(|stat| rules.allowed_stats.iter().any(|a| a == stat))
    })
}

pub fn as_i32(field: Option<&FieldValue>) -> Option<i32> {
    match field {
        Some(FieldValue::Int32(v)) => Some(*v),
        Some(FieldValue::UInt32(v)) => i32::try_from(*v).ok(),
        Some(FieldValue::Int16(v)) => Some(i32::from(*v)),
        Some(FieldValue::UInt16(v)) => Some(i32::from(*v)),
        Some(FieldValue::Byte(v)) => Some(i32::from(*v)),
        _ => None,
    }
}

pub fn as_u32(field: Option<&FieldValue>) -> Option<u32> {
    match field {
        Some(FieldValue::UInt32(v)) => Some(*v),
        Some(FieldValue::Int32(v)) => u32::try_from(*v).ok(),
        Some(FieldValue::UInt16(v)) => Some(u32::from(*v)),
        Some(FieldValue::Byte(v)) => Some(u32::from(*v)),
        _ => None,
    }
}

pub fn as_i64(field: Option<&FieldValue>) -> Option<i64> {
    match field {
        Some(FieldValue::Int64(v)) => Some(*v),
        Some(FieldValue::UInt64(v)) => i64::try_from(*v).ok(),
        Some(FieldValue::Int32(v)) => Some(i64::from(*v)),
        Some(FieldValue::UInt32(v)) => Some(i64::from(*v)),
        _ => None,
    }
}

pub fn as_u64(field: Option<&FieldValue>) -> Option<u64> {
    match field {
        Some(FieldValue::UInt64(v)) => Some(*v),
        Some(FieldValue::Int64(v)) => u64::try_from(*v).ok(),
        Some(FieldValue::UInt32(v)) => Some(u64::from(*v)),
        Some(FieldValue::Int32(v)) => u64::try_from(*v).ok(),
        _ => None,
    }
}
