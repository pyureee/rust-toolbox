use serde_json::Value;
use std::sync::Arc;
use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog, SkillId};
#[test]
fn native_skill_layout_matches_installed_skillid_for_players_npcs_and_reserved_bits() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-skill-id-reference.json")
    else {
        return;
    };
    for vector in reference["fixtures"].as_array().unwrap() {
        let raw = vector
            .get("inputRaw64")
            .or_else(|| vector.get("raw64"))
            .unwrap()
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let skill = SkillId::from_u64(raw);
        let expected = &vector["decoded64"];
        assert_eq!(skill.id as u64, expected["id"].as_u64().unwrap());
        assert_eq!(skill.kind as u64, expected["type"].as_u64().unwrap());
        assert_eq!(skill.npc, expected["npc"].as_bool().unwrap());
        assert_eq!(
            skill.hunting_zone_id as u64,
            expected["huntingZoneId"].as_u64().unwrap()
        );
        assert_eq!(
            skill.reserved as u64,
            expected["reserved"].as_u64().unwrap()
        );
        assert_eq!(
            skill.to_u64().to_string(),
            vector
                .get("canonical64")
                .unwrap_or(&vector["raw64"])
                .as_str()
                .unwrap()
        );
        if let Some(raw) = vector["raw32"].as_u64() {
            let skill = SkillId::from_u32(raw as u32);
            let expected = &vector["decoded32"];
            assert_eq!(skill.id as u64, expected["id"].as_u64().unwrap());
            assert_eq!(
                skill.reserved as u64,
                expected["reserved"].as_u64().unwrap()
            );
            assert_eq!(u64::from(skill.to_u32()), raw);
        }
    }
}
#[test]
fn declarative_packet_writer_matches_js_conversions_and_double_precision_angles() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-packet-writer-reference.json")
    else {
        return;
    };
    let mut dispatch = Dispatch::new(
        Arc::new(ProtocolCatalog::default()),
        Arc::new(PaddingTable::default()),
        1,
        100,
        2,
        "pc",
        false,
    );
    dispatch.add_opcode("TEST_NATIVE_PACKET", 60000);
    dispatch
        .add_definition(
            "TEST_NATIVE_PACKET",
            1,
            reference["definition"].as_str().unwrap(),
            true,
        )
        .unwrap();
    for (index, vector) in reference["vectors"].as_array().unwrap().iter().enumerate() {
        let event =
            toolbox_native::packet::event(&mut dispatch, "TEST_NATIVE_PACKET", 1, &vector["data"])
                .unwrap();
        let bytes = dispatch
            .write_packet_bytes("TEST_NATIVE_PACKET", Some(1), &event)
            .unwrap();
        let hex = bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        assert_eq!(hex, vector["hex"], "packet vector {index}");
    }
}
