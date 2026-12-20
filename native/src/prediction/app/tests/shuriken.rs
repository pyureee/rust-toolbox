//! Regression traces for a server-accepted final cast missing local animation.
use super::*;
use serde_json::Value;

fn ninja(job: u32) -> Option<(Rig, Arc<Graph>)> {
    let policies = Arc::new(ClassPolicies::default());
    let mut rig = Rig::with_policies(job, Some(policies.contracts(false)))?;
    let reference = crate::test_env::docs_json("native-prediction-full-reference.json")?;
    *rig.records.lock().unwrap() = json!({"abnormality":reference["scenarios"][11]["records"]});
    let graph = graph(&mut rig, policies);
    let ninja_path = crate::test_env::reference_path("mods/ping-remover-legacy/skills/female/elin/Ninja.json")?;
    let table = crate::prediction::skills::table::parse(
        &std::fs::read(ninja_path).unwrap(),
    )
    .unwrap();
    rig.host.kernel.tables.replace(table, json!({})).unwrap();
    rig.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"attackSpeed":100,"attackSpeedBonus":0}),
        false,
    );
    rig.host.kernel.core.cache_packet(
        "C_START_SKILL",
        json!({"skill":210100,"w":0,"loc":{"x":1,"y":2,"z":3}}),
    );
    Some((rig, graph))
}

fn stage(skill: u32, action_id: u32) -> Value {
    json!({
        "gameId":111,"templateId":10112,"id":action_id,
        "skill":{"id":skill,"type":1},"stage":0,
        "speed":1.25,"projectileSpeed":1.5,"effectScale":1.1,
        "loc":{"x":1,"y":2,"z":3},"dest":{"x":4,"y":5,"z":6},"w":0.5,
        "animSeq":[{"duration":1700,"xyRate":1.55,"zRate":1,"distance":0}]
    })
}

fn end(skill: u32, action_id: u32, kind: u32) -> Value {
    json!({
        "gameId":111,"templateId":10112,"id":action_id,
        "skill":{"id":skill,"type":1},"type":kind,
        "loc":{"x":4,"y":5,"z":6},"w":0.5
    })
}

fn emitted(rig: &mut Rig) -> Vec<(String, Value)> {
    let packets = rig.dispatch.emitted_packets.drain(..).collect::<Vec<_>>();
    packets
        .into_iter()
        .map(|packet| {
            assert!(
                !packet.outgoing,
                "Reconciliation must not send a cast request"
            );
            let opcode = u16::from_le_bytes([packet.data[2], packet.data[3]]);
            let (name, version) = rig.dispatch.resolve_message(opcode).unwrap();
            let (_, definition) = rig
                .dispatch
                .get_compiled_definition(&name, Some(version))
                .unwrap();
            let fields = definition.parse(&packet.data).unwrap();
            (
                name,
                crate::game_model::value(&toolbox_core::FieldValue::Object(fields)),
            )
        })
        .collect()
}

#[test]
fn unpredicted_third_shuriken_preserves_server_stage_and_interrupts_previous_visual() {
    for (previous, final_skill) in [(210111, 210150), (210113, 210151), (30840, 210151)] {
        let Some((mut rig, graph)) = ninja(11) else { return; };
        graph
            .emulator
            .advance(&mut rig.dispatch, previous, false, Some(0))
            .unwrap();
        let old_id = rig.host.kernel.core.action_snap().last_stage_id;
        rig.packet("S_ACTION_STAGE", stage(previous, 41), false);
        rig.advance(50);
        // A real cooldown is already active: visual reconciliation must leave it intact.
        rig.packet(
            "S_START_COOLTIME_SKILL",
            json!({"skill":210100,"cooldown":18000}),
            false,
        );
        let cooldown = rig
            .host
            .kernel
            .core
            .cooldown_data(21, true)
            .unwrap()
            .lock()
            .unwrap()
            .clone();
        rig.dispatch.emitted_packets.clear();

        let packet = stage(final_skill, 42);
        let bytes = rig
            .packet("S_ACTION_STAGE", packet.clone(), false)
            .expect("Server accepted the third cast; its missing animation must reach the client");
        let version = rig
            .host
            .kernel
            .library
            .packet
            .get("S_ACTION_STAGE", None)
            .unwrap();
        let input =
            crate::packet::event(&mut rig.dispatch, "S_ACTION_STAGE", version, &packet).unwrap();
        let input_bytes = rig
            .dispatch
            .write_packet_bytes("S_ACTION_STAGE", Some(version), &input)
            .unwrap();
        assert_eq!(
            bytes, input_bytes,
            "The server's entire visual must pass unchanged"
        );
        let sent = emitted(&mut rig);
        assert_eq!(
            sent.len(),
            1,
            "Only the prior local animation should end: {sent:?}"
        );
        assert_eq!(sent[0].0, "S_ACTION_END");
        assert_eq!(sent[0].1["id"], old_id);
        assert_eq!(sent[0].1["type"], 6);
        let action = rig.host.kernel.core.action_snap();
        assert_eq!(action.last_stage_id, 42);
        assert_eq!(action.last_stage_skill, final_skill);
        assert!(action.in_action);
        assert_eq!(
            rig.host
                .kernel
                .core
                .cooldown_data(21, true)
                .unwrap()
                .lock()
                .unwrap()
                .clone(),
            cooldown
        );

        assert!(
            rig.packet("S_ACTION_STAGE", packet.clone(), false)
                .is_none(),
            "Duplicate confirmation must not restart animation"
        );
        assert!(emitted(&mut rig).is_empty());
        rig.advance(1200); // The prior animation's timer must no longer end this cast.
        assert!(rig.host.kernel.core.action_snap().in_action);
        let pending_visuals = emitted(&mut rig);
        assert!(
            !pending_visuals
                .iter()
                .any(|(name, _)| name == "S_ACTION_END"),
            "{pending_visuals:?}"
        );
        assert!(rig
            .packet("S_ACTION_END", end(final_skill, 42, 0), false)
            .is_some());
        assert!(!rig.host.kernel.core.action_snap().in_action);
        assert!(emitted(&mut rig).is_empty());
        assert!(
            rig.packet("S_ACTION_STAGE", packet, false).is_none(),
            "An ended cast must not be resurrected"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn already_predicted_third_shuriken_keeps_one_animation_and_its_timer() {
    for skill in [210150, 210151] {
        let Some((mut rig, graph)) = ninja(11) else { return; };
        graph
            .emulator
            .advance(&mut rig.dispatch, skill, false, Some(0))
            .unwrap();
        let local = rig.host.kernel.core.action_snap().last_stage_id;
        rig.dispatch.emitted_packets.clear();
        assert!(rig
            .packet("S_ACTION_STAGE", stage(skill, 42), false)
            .is_none());
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, local);
        assert!(emitted(&mut rig).is_empty());
        let Some((mut control, control_graph)) = ninja(11) else { return; };
        control_graph
            .emulator
            .advance(&mut control.dispatch, skill, false, Some(0))
            .unwrap();
        control.dispatch.emitted_packets.clear();
        for elapsed in [1600, 30000] {
            rig.advance(elapsed);
            control.advance(elapsed);
            assert_eq!(
                rig.host.kernel.core.action_snap().in_action,
                control.host.kernel.core.action_snap().in_action
            );
            let visual = |packets: Vec<(String, Value)>| {
                packets
                    .into_iter()
                    .filter(|(name, _)| name == "S_ACTION_STAGE" || name == "S_ACTION_END")
                    .collect::<Vec<_>>()
            };
            assert_eq!(visual(emitted(&mut rig)), visual(emitted(&mut control)));
        }
        control_graph.close(&mut control.dispatch).unwrap();
        assert!(rig
            .packet("S_ACTION_STAGE", stage(skill, 42), false)
            .is_none());
        assert!(rig
            .packet("S_ACTION_END", end(skill, 42, 0), false)
            .is_none());
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn late_third_shuriken_end_does_not_stop_a_newer_local_animation() {
    let Some((mut rig, graph)) = ninja(11) else { return; };
    graph
        .emulator
        .advance(&mut rig.dispatch, 210113, false, Some(0))
        .unwrap();
    assert!(rig
        .packet("S_ACTION_STAGE", stage(210151, 42), false)
        .is_some());
    graph
        .emulator
        .advance(&mut rig.dispatch, 30840, false, Some(0))
        .unwrap();
    let local = rig.host.kernel.core.action_snap().last_stage_id;
    rig.dispatch.emitted_packets.clear();
    assert!(rig
        .packet("S_ACTION_END", end(210151, 42, 9), false)
        .is_none());
    assert!(rig.host.kernel.core.action_snap().in_action);
    assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, local);
    assert!(emitted(&mut rig).is_empty());
    graph.close(&mut rig.dispatch).unwrap();
}

#[test]
fn third_shuriken_reconciliation_does_not_affect_other_skills_or_classes() {
    for (job, skill) in [(11, 210111), (11, 30840), (0, 210150)] {
        let Some((mut rig, graph)) = ninja(job) else { return; };
        graph
            .emulator
            .advance(&mut rig.dispatch, 210113, false, Some(0))
            .unwrap();
        let local = rig.host.kernel.core.action_snap().last_stage_id;
        rig.dispatch.emitted_packets.clear();
        assert!(rig
            .packet("S_ACTION_STAGE", stage(skill, 42), false)
            .is_none());
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, local);
        assert!(emitted(&mut rig).is_empty());
        graph.close(&mut rig.dispatch).unwrap();
    }
}
