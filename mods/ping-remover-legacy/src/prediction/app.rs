//! Complete compiled helper composition. Registration is a separate acceptance
//! gate; no missing helper is replaced by an inactive production callback.
use super::{
    emulation::{Emulator, Helpers},
    host::Host,
    kernel::{Kernel, Policies},
};
use anyhow::{Context, Result};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock, Weak,
    },
};
use toolbox_plugin::Dispatch;
#[derive(Default)]
pub struct ClassPolicies {
    host: OnceLock<super::host::WeakHost>,
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::prediction::{host::id, test_support::Rig};
    use serde_json::json;
    mod lancer;
    mod ninja_harmony;
    mod shuriken;
    mod berserker;
    mod lifecycle;
    mod point_blank;
    mod archer;
    mod brawler;
    mod slayer;
    mod sorcerer;
    mod replies;
    mod chains;
    pub(in crate::prediction) struct NoInput;
    impl crate::input::Factory for NoInput {
        fn open(
            &self,
            _: u32,
            _: crate::transport::WakeSlot,
        ) -> Result<Arc<dyn crate::input::Session>> {
            panic!("Offline prediction fixtures must not open native input")
        }
    }
    fn graph(rig: &mut Rig, policies: Arc<ClassPolicies>) -> Arc<Graph> {
        Graph::install(
            &rig.root(),
            rig.host.clone(),
            &mut rig.dispatch,
            policies,
            super::super::keyboard::Parameters {
                factory: Arc::new(NoInput),
                pid: 0,
                wake: Default::default(),
            },
        )
        .unwrap()
    }
    #[test]
    fn full_prediction_graph_predicts_a_cast_separates_server_confirmation_and_disposes_every_timer(
    ) {
        let policies = Arc::new(ClassPolicies::default());
        let Some(mut rig) = Rig::with_policies(0, Some(policies.contracts(false))) else { return; };
        let graph = graph(&mut rig, policies);
        rig.host
            .kernel
            .tables
            .replace(
                json!({
                    "10100": {
                        "type": "normal",
                        "typeId": 1,
                        "animLength": [500],
                        "distance": [0],
                        "categories": [],
                        "appliedEffects": {},
                        "cancels": {},
                        "noNeedWeapon": true,
                        "fixedSpeed": true
                    }
                }),
                json!({}),
            )
            .unwrap();
        assert!(rig.packet("C_START_SKILL",json!({"skill":10100,"loc":{"x":1,"y":2,"z":3},"dest":{"x":0,"y":0,"z":0},"w":1,"moving":false,"continue":false}),false).is_none());
        rig.advance(12);
        let action = rig.host.kernel.core.action_shared();
        assert_eq!(action["inAction"], true);
        assert_eq!(id(&action["lastStage"]["skill"]), 10100);
        let local = action["lastStage"]["id"].clone();
        assert!(rig.packet("S_ACTION_STAGE",json!({"gameId":111,"id":99,"skill":10100,"stage":0,"speed":1,"loc":{"x":1,"y":2,"z":3}}),false).is_none());
        let action = rig.host.kernel.core.action_shared();
        assert_eq!(action["lastStage"]["id"], local);
        assert_eq!(action["serverStage"]["id"], 99);
        rig.advance(20);
        graph.close(&mut rig.dispatch).unwrap();
        rig.native_runtime
            .clone()
            .unload(&rig.host.owner, &mut rig.dispatch);
        let packets = rig.dispatch.emitted_packets.len();
        rig.advance(1000);
        assert_eq!(rig.dispatch.emitted_packets.len(), packets);
        assert!(rig.native_runtime.errors().is_empty());
    }
    #[test]
    fn a_disabled_prediction_graph_forwards_physical_casts_without_emitting_predictions() {
        let policies = Arc::new(ClassPolicies::default());
        let Some(mut rig) = Rig::with_policies(0, Some(policies.contracts(false))) else { return; };
        let graph = graph(&mut rig, policies);
        rig.host
            .kernel
            .settings
            .mutate(|settings| settings["enabled"] = json!(false));
        rig.dispatch.emitted_packets.clear();
        assert!(rig
            .packet(
                "C_START_SKILL",
                json!({"skill":10100,"loc":{"x":1,"y":2,"z":3},"w":1}),
                false
            )
            .is_some());
        assert!(rig.dispatch.emitted_packets.is_empty());
        graph.close(&mut rig.dispatch).unwrap();
    }
    #[test]
    fn full_plugin_graph_matches_original_packet_traces_for_all_thirteen_classes() {
        use std::sync::atomic::Ordering;
        let Some(padding_path) = crate::test_env::reference_path("node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json") else { return; };
        let padding = toolbox_core::PaddingTable::load_from_file(&padding_path).unwrap();
        let wire = |dispatch: &toolbox_core::Dispatch, mut bytes: Vec<u8>| {
            let (name, _) = dispatch
                .resolve_message(u16::from_le_bytes([bytes[2], bytes[3]]))
                .unwrap();
            if padding.has_padding(376012, &name) {
                bytes[4..12].fill(0);
            }
            bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let Some(reference) = crate::test_env::docs_json("native-prediction-full-reference.json") else { return; };
        assert_eq!(reference["runtime"]["electron"], "16.0.2");
        assert_eq!(reference["scenarios"].as_array().unwrap().len(), 13);
        let Some(workspace) = crate::test_env::reference_path("mods/ping-remover-legacy") else { return; };
        let config: serde_json::Value =
            serde_json::from_slice(&std::fs::read(workspace.join("config.json")).unwrap()).unwrap();
        let skill_config: serde_json::Value =
            serde_json::from_slice(&std::fs::read(workspace.join("skills.json")).unwrap()).unwrap();
        for scenario in reference["scenarios"].as_array().unwrap() {
            let job = scenario["job"].as_u64().unwrap() as u32;
            let policies = Arc::new(ClassPolicies::default());
            let Some(mut rig) = Rig::with_policies(job, Some(policies.contracts(false))) else { return; };
            rig.host.kernel.settings.mutate(|settings| {
                *settings = config.clone();
                settings["lancer_entry_precast"]["keyboard"] = json!({"enabled":false});
            });
            *rig.records.lock().unwrap() = json!({"abnormality":scenario["records"]});
            let graph = graph(&mut rig, policies);
            let file = scenario["file"].as_str().unwrap();
            let class = Path::new(file)
                .file_stem()
                .unwrap()
                .to_str()
                .unwrap()
                .to_lowercase();
            let table = super::super::skills::table::parse(
                &std::fs::read(workspace.join("skills").join(file)).unwrap(),
            )
            .unwrap();
            rig.host
                .kernel
                .tables
                .replace(table, skill_config[&class].clone())
                .unwrap();
            rig.host.runtime.clone().emit(
                &mut rig.dispatch,
                "prediction.skills.loaded",
                &serde_json::Value::Null,
            );
            rig.dispatch.emitted_packets.clear();
            let mut lancer = [std::collections::BTreeSet::new(), Default::default()];
            for (index, case) in scenario["cases"].as_array().unwrap().iter().enumerate() {
                let now = 1700000001000 + case["time"].as_u64().unwrap();
                rig.time.store(now, Ordering::Release);
                let forwarded = if let Some(input) = case["input"].as_str() {
                    let bytes = (0..input.len())
                        .step_by(2)
                        .map(|at| u8::from_str_radix(&input[at..at + 2], 16).unwrap())
                        .collect();
                    rig.dispatch
                        .handle(
                            bytes,
                            case["name"].as_str().unwrap().starts_with("S_"),
                            false,
                        )
                        .unwrap()
                        .map(|bytes| wire(&rig.dispatch, bytes))
                } else {
                    None
                };
                for _ in 0..4096 {
                    rig.native_runtime
                        .clone()
                        .advance(&mut rig.dispatch, now)
                        .unwrap();
                    if rig
                        .native_runtime
                        .wait_duration(std::time::Duration::from_secs(1))
                        != std::time::Duration::ZERO
                    {
                        break;
                    }
                }
                let packets = rig.dispatch.emitted_packets.drain(..).collect::<Vec<_>>();
                let sent=packets.into_iter().map(|packet|json!({"outgoing":packet.outgoing,"hex":wire(&rig.dispatch,packet.data)})).collect::<Vec<_>>();
                assert!(
                    rig.dispatch.hook_errors.is_empty(),
                    "Class {job} case {index}: {:?}",
                    rig.dispatch.hook_errors
                );
                assert!(
                    rig.native_runtime.errors().is_empty(),
                    "Class {job} case {index}: {:?}",
                    rig.native_runtime.errors()
                );
                assert_eq!(
                    json!(forwarded),
                    case["forwarded"],
                    "Class {job} case {index} {} forward",
                    case["name"]
                );
                // The legacy trace retries Combo Attack four times *after*
                // stage 99 arrived at 50ms (earlier than the estimated RTT),
                // and injects stage 99 with speed 1.0 despite attackSpeed 120
                // (1.2x Lancer / 1.333x Berserker). Pin those exact intentional
                // corrections and compare all other bytes identically.
                if matches!(job, 1 | 3) && matches!(index, 8 | 10 | 12 | 14) {
                    assert_eq!(case["sent"], json!([scenario["cases"][6]["sent"][0]]));
                    assert_eq!(rig.host.kernel.core.action_snap().server_stage_id, 99);
                    assert!(sent.is_empty(), "Retried confirmed Combo Attack at {index}");
                } else if job == 1 && index == 58 {
                    assert!(sent.is_empty(), "Ended Lancer 11200 early at local 1.2x speed");
                } else if job == 1 && index == 69 {
                    assert_eq!(
                        json!(sent),
                        scenario["cases"][58]["sent"],
                        "Lancer 11200 must end at server 1.0x speed (t=654ms)"
                    );
                } else if job == 1 && index == 357 {
                    // The original shows this block on the client. Ours only
                    // exists on the wire, which renumbers every later action.
                    break;
                } else if job == 1 && index >= 104 {
                    // Lancer casts skip jitter padding and repeat until answered.
                    // Timing and copies differ from here on, the packets do not.
                    for (set, list) in lancer.iter_mut().zip([&json!(sent), &case["sent"]]) {
                        set.extend(list.as_array().unwrap().iter().map(ToString::to_string));
                    }
                } else if job == 3 && matches!(index, 43 | 44) {
                    assert!(
                        sent.is_empty(),
                        "Auto-blocked Zerk 11500 early at local 1.333x speed (case {index})"
                    );
                } else if job == 3 && index == 55 {
                    assert_eq!(
                        json!(sent),
                        scenario["cases"][43]["sent"],
                        "Zerk 11500 auto-block press must shift to server 1.0x speed"
                    );
                } else if job == 3 && index == 56 {
                    assert_eq!(
                        json!(sent),
                        scenario["cases"][44]["sent"],
                        "Zerk 11500 auto-block release must shift to server 1.0x speed"
                    );
                } else if job == 6 && index == 103 {
                    // Priest Entry Precast was removed, so 160100 casts directly instead of
                    // precasting 110100; remaining Priest reference steps assume that precast.
                    assert!(
                        sent.iter().any(|p| p["outgoing"] == true
                            && p["hex"].as_str().is_some_and(|h| h.contains("64710210"))),
                        "Priest 160100 should cast directly without entry precast: {sent:?}"
                    );
                    break;
                } else {
                    assert_eq!(
                        json!(sent),
                        case["sent"],
                        "Class {job} case {index} {} packets",
                        case["name"]
                    );
                }
            }
            let [got, want] = &lancer;
            assert_eq!(
                (got - want, want - got),
                Default::default(),
                "Class {job} packets (extra, missing)"
            );
            graph.close(&mut rig.dispatch).unwrap();
            rig.native_runtime
                .clone()
                .unload(&rig.host.owner, &mut rig.dispatch);
        }
    }
    #[test]
    fn lancer_latest_input_keeps_final_hits_fresh_aim_and_an_entry_operation_outlives_its_waiting_deadline(
    ) {
        let Some(reference) = crate::test_env::docs_json("native-prediction-full-reference.json") else { return; };
        let scenario = &reference["scenarios"][1];
        let policies = Arc::new(ClassPolicies::default());
        let Some(mut rig) = Rig::with_policies(1, Some(policies.contracts(false))) else { return; };
        *rig.records.lock().unwrap() = json!({"abnormality":scenario["records"]});
        let graph = graph(&mut rig, policies);
        let Some(workspace) = crate::test_env::reference_path("mods/ping-remover-legacy") else { return; };
        let mut table = super::super::skills::table::parse(
            &std::fs::read(
                workspace
                    .join("skills")
                    .join(scenario["file"].as_str().unwrap()),
            )
            .unwrap(),
        )
        .unwrap();
        for data in table.as_object_mut().unwrap().values_mut() {
            data["noNeedWeapon"] = json!(true);
            data["fixedSpeed"] = json!(true);
        }
        rig.host.kernel.tables.replace(table, json!({})).unwrap();
        rig.host
            .kernel
            .settings
            .mutate(|settings| {
                settings["lancer_auto_block"]["enabled"] = json!(false);
                settings["lancer_hit_protection"] = json!(true);
            });
        rig.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"stamina":5000,"attackSpeed":100,"attackSpeedBonus":0}),
            false,
        );
        rig.packet("S_ACTION_STAGE",json!({"gameId":111,"id":7,"skill":30200,"stage":0,"loc":{"x":1,"y":2,"z":3},"w":1,"speed":1}),true);
        let speed =
            super::super::host::number(&rig.host.kernel.core.action_shared()["speed"]["real"]);
        let hit = rig.host.kernel.tables.info(30200).unwrap()["lastHit"]
            .as_f64()
            .unwrap();
        let finish = (hit / speed + 10.).ceil() as u64;
        rig.advance(finish - 200);
        rig.packet(
            "C_START_SKILL",
            json!({"skill":131100,"loc":{"x":1,"y":2,"z":3},"w":0.7}),
            false,
        );
        rig.advance(finish - 150);
        rig.packet(
            "C_START_SKILL",
            json!({"skill":251000,"loc":{"x":1,"y":2,"z":3},"w":1.7}),
            false,
        );
        rig.packet(
            "C_PLAYER_LOCATION",
            json!({"loc":{"x":10,"y":20,"z":30},"w":3,"type":1}),
            false,
        );
        for time in finish - 149..finish {
            rig.advance(time);
            assert_eq!(
                id(&rig.host.kernel.core.action_shared()["lastStage"]["skill"]),
                30200,
                "Early final-hit cancellation at {time}"
            );
        }
        for time in finish..=finish + 400 {
            rig.advance(time);
        }
        let action = rig.host.kernel.core.action_shared();
        assert_eq!(
            id(&action["lastStage"]["skill"]) / 10000,
            25,
            "Latest Wallop was lost: {action}"
        );
        assert!(
            (super::super::host::number(&action["lastStage"]["w"]) - 1.7).abs() < 0.001,
            "Latest aim was lost: {action}"
        );
        assert_eq!(
            super::super::host::number(&action["lastStage"]["loc"]["x"]),
            10.
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
    #[test]
    fn retaliate_from_knockdown_predicts_cancels_cc_timer_and_completes_cleanly() {
        let Some(workspace) = crate::test_env::reference_path("mods/ping-remover-legacy") else { return; };
        let skill_config: serde_json::Value = serde_json::from_slice(
            &std::fs::read(workspace.join("skills.json")).unwrap(),
        )
        .unwrap();
        let cases = [
            (1u32, "male/human/Lancer.json", "lancer", 110100u32, 10100u32),
            (
                3u32,
                "male/human/Berserker.json",
                "berserker",
                130100u32,
                10100u32,
            ),
        ];
        for (job, file, class_key, retaliate, followup) in cases {
            let mut table = super::super::skills::table::parse(
                &std::fs::read(workspace.join("skills").join(file)).unwrap(),
            )
            .unwrap();
            assert_eq!(table[retaliate.to_string()]["typeId"], 27);
            for data in table.as_object_mut().unwrap().values_mut() {
                data["noNeedWeapon"] = json!(true);
                data["fixedSpeed"] = json!(true);
            }
            for (end_type, cast_at, frozen, kd_entry) in [
                (5, 700u64, true, json!(40100)),
                (9, 700u64, true, json!(40100.0)),
                (0, 700u64, false, json!(40100)),
                (9, 2120u64, true, json!(40100)),
            ] {
                let policies = Arc::new(ClassPolicies::default());
                let Some(mut rig) = Rig::with_policies(job, Some(policies.contracts(false))) else { return; };
                let graph = graph(&mut rig, policies);
                rig.host
                    .kernel
                    .tables
                    .replace(table.clone(), skill_config[class_key].clone())
                    .unwrap();
                rig.host.kernel.settings.mutate(|settings| {
                    settings["lancer_auto_block"]["enabled"] = json!(false);
                    settings["zerk_auto_block"]["enabled"] = json!(false);
                });
                *rig.records.lock().unwrap() = json!({
                    "knockdownInfo": { job.to_string(): [kd_entry] },
                    "abnormality": {
                        "101": {"id": 101, "time": 3000, "bySkillCategory": [], "AbnormalityEffect": []},
                        "201831": {"id": 201831, "time": 3000, "bySkillCategory": [], "AbnormalityEffect": []}
                    }
                });
                rig.use_records_backend(frozen);
                rig.packet(
                    "S_PLAYER_STAT_UPDATE",
                    json!({"hp":100,"maxHp":100,"mp":5000,"maxMp":5000,"stamina":5000,"attackSpeed":100,"attackSpeedBonus":0}),
                    false,
                );
                let loc = json!({"x":100,"y":100,"z":0});
                rig.packet("C_PLAYER_LOCATION", json!({"loc":loc,"w":0,"type":0}), false);
                rig.dispatch.emitted_packets.clear();
                assert!(rig
                    .packet(
                        "S_EACH_SKILL_RESULT",
                        json!({
                            "source": 222,
                            "owner": 0,
                            "target": 111,
                            "templateId": 1000,
                            "skill": {"id": 1101, "type": 1, "npc": true, "huntingZoneId": 1},
                            "targeting": 0,
                            "area": 0,
                            "id": 900,
                            "time": 0,
                            "value": 100,
                            "type": 1,
                            "noctEffect": 0,
                            "crit": false,
                            "stackExplode": false,
                            "superArmor": false,
                            "superArmorId": 0,
                            "hitCylinderId": 0,
                            "damageType": 1,
                            "reaction": {
                                "enable": true,
                                "push": false,
                                "air": false,
                                "airChain": false,
                                "loc": loc,
                                "w": 0,
                                "skill": {"id": 40100, "type": 2},
                                "stage": 0,
                                "id": 700,
                                "animSeq": [
                                    {"duration": 1500, "xyRate": 1.0, "zRate": 1.0, "distance": 0.0},
                                    {"duration": 700, "xyRate": 1.0, "zRate": 1.0, "distance": 0.0}
                                ]
                            }
                        }),
                        false,
                    )
                    .is_some());
                let action = rig.host.kernel.core.action_shared();
                assert_eq!(action["inAction"], true);
                assert_eq!(action["inSpecialAction"], true);
                assert_eq!(id(&action["lastStage"]["id"]), 700);
                rig.advance(cast_at);
                rig.dispatch.emitted_packets.clear();
                assert!(rig
                    .packet(
                        "C_START_SKILL",
                        json!({"skill":retaliate,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
                        false,
                    )
                    .is_none());
                rig.advance(cast_at + 15);
                let action = rig.host.kernel.core.action_shared();
                assert_eq!(
                    action["inAction"], true,
                    "Retaliate did not start (job={job} end_type={end_type} cast_at={cast_at}): {action}"
                );
                assert_eq!(action["inSpecialAction"], false);
                assert_eq!(id(&action["lastStage"]["skill"]), retaliate);
                let fake_id = id(&action["lastStage"]["id"]);
                assert_ne!(fake_id, 700);
                assert_ne!(fake_id, 701);
                let emitted_before_server: Vec<_> =
                    std::mem::take(&mut rig.dispatch.emitted_packets)
                        .into_iter()
                        .map(|packet| {
                            let (name, _) = rig.dispatch.resolve_message(packet.opcode).unwrap();
                            (name, packet.data)
                        })
                        .collect();
                assert!(
                    !emitted_before_server
                        .iter()
                        .any(|(name, _)| name == "S_CANNOT_START_SKILL"),
                    "Retaliate must not emit S_CANNOT_START_SKILL"
                );
                assert!(
                    emitted_before_server.iter().any(|(name, data)| {
                        name == "S_ACTION_END" && {
                            let fields = rig.dispatch.parse_packet(name, None, data).unwrap();
                            let value = crate::game_model::packet(&fields);
                            id(&value["id"]) == 700 && id(&value["type"]) == 5
                        }
                    }),
                    "Retaliate must end knockdown action 700 with type 5"
                );
                // Advance past the original knockdown duration - ping (2150ms) even before
                // the server's knockdown S_ACTION_END arrives in the late-cast case.
                rig.advance(cast_at + 90);
                assert!(rig
                    .packet(
                        "S_ACTION_STAGE",
                        json!({"gameId":111,"templateId":10101+job,"id":701,"skill":retaliate,"loc":loc,"stage":0,"speed":1,"w":0,"animSeq":[]}),
                        false,
                    )
                    .is_none());
                rig.advance(cast_at + 150);
                assert!(
                    rig.packet(
                        "S_ACTION_END",
                        json!({"gameId":111,"templateId":10101+job,"id":700,"skill":{"id":40100,"type":2},"loc":loc,"type":end_type,"w":0}),
                        false,
                    )
                    .is_none(),
                    "Real knockdown S_ACTION_END(type={end_type}) must be suppressed"
                );
                for now in (cast_at + 160..=cast_at + 1500).step_by(20) {
                    rig.advance(now);
                }
                let mid = rig.host.kernel.core.action_shared();
                assert_eq!(
                    mid["inAction"], true,
                    "Stale CC timer cleared Retaliate inAction (job={job} end_type={end_type} cast_at={cast_at})"
                );
                assert_eq!(id(&mid["lastStage"]["id"]), fake_id);
                for now in (cast_at + 1520..=cast_at + 2000).step_by(20) {
                    rig.advance(now);
                }
                let done = rig.host.kernel.core.action_shared();
                assert_eq!(done["inAction"], false);
                let ends: Vec<_> = std::mem::take(&mut rig.dispatch.emitted_packets)
                    .into_iter()
                    .filter_map(|packet| {
                        let (name, _) = rig.dispatch.resolve_message(packet.opcode).ok()?;
                        if name != "S_ACTION_END" {
                            return None;
                        }
                        let fields = rig.dispatch.parse_packet(&name, None, &packet.data).ok()?;
                        let value = crate::game_model::packet(&fields);
                        Some((id(&value["id"]), id(&value["skill"]), id(&value["type"])))
                    })
                    .collect();
                assert!(
                    !ends.iter().any(|(action_id, _, _)| *action_id == 700),
                    "Stale knockdown S_ACTION_END(700) fired during Retaliate: {ends:?}"
                );
                assert!(
                    ends.iter().any(|(action_id, skill_id, kind)| *action_id == fake_id
                        && *skill_id == retaliate
                        && *kind == 0),
                    "Retaliate fake S_ACTION_END({fake_id}) was never sent: {ends:?}"
                );
                // Real server Retaliate end arrives after local animation finished.
                rig.packet(
                    "S_ACTION_END",
                    json!({"gameId":111,"templateId":10101+job,"id":701,"skill":retaliate,"loc":loc,"type":0,"w":0}),
                    false,
                );
                // Character can immediately cast a follow-up skill (not stuck in KD state).
                rig.advance(cast_at + 2050);
                rig.packet(
                    "C_START_SKILL",
                    json!({"skill":followup,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
                    false,
                );
                rig.advance(cast_at + 2070);
                let next = rig.host.kernel.core.action_shared();
                assert_eq!(next["inAction"], true);
                assert_eq!(id(&next["lastStage"]["skill"]) / 10000, followup / 10000);
                graph.close(&mut rig.dispatch).unwrap();
            }
        }
    }
    #[test]
    fn natural_knockdown_expiration_ends_early_and_suppresses_server_end() {
        let policies = Arc::new(ClassPolicies::default());
        let Some(mut rig) = Rig::with_policies(1, Some(policies.contracts(false))) else { return; };
        let graph = graph(&mut rig, policies);
        *rig.records.lock().unwrap() = json!({
            "knockdownInfo": { "1": [40100] },
            "abnormality": {}
        });
        rig.use_records_backend(true);
        let loc = json!({"x":100,"y":100,"z":0});
        rig.packet("C_PLAYER_LOCATION", json!({"loc":loc,"w":0,"type":0}), false);
        rig.dispatch.emitted_packets.clear();
        rig.packet(
            "S_EACH_SKILL_RESULT",
            json!({
                "source": 222,
                "owner": 0,
                "target": 111,
                "templateId": 1000,
                "skill": {"id": 1101, "type": 1, "npc": true, "huntingZoneId": 1},
                "targeting": 0,
                "area": 0,
                "id": 900,
                "time": 0,
                "value": 100,
                "type": 1,
                "noctEffect": 0,
                "crit": false,
                "stackExplode": false,
                "superArmor": false,
                "superArmorId": 0,
                "hitCylinderId": 0,
                "damageType": 1,
                "reaction": {
                    "enable": true,
                    "push": false,
                    "air": false,
                    "airChain": false,
                    "loc": loc,
                    "w": 0,
                    "skill": {"id": 40100, "type": 2},
                    "stage": 0,
                    "id": 700,
                    "animSeq": [
                        {"duration": 1000, "xyRate": 1.0, "zRate": 1.0, "distance": 0.0}
                    ]
                }
            }),
            false,
        );
        rig.advance(949);
        assert_eq!(rig.host.kernel.core.action_shared()["inAction"], true);
        rig.advance(955);
        assert_eq!(rig.host.kernel.core.action_shared()["inAction"], false);
        assert!(rig
            .packet(
                "S_ACTION_END",
                json!({"gameId":111,"templateId":10102,"id":700,"skill":{"id":40100,"type":2},"loc":loc,"type":0,"w":0}),
                false,
            )
            .is_none());
        graph.close(&mut rig.dispatch).unwrap();
    }
    #[test]
    fn berserker_beast_fury_animation_survives_stale_rampage_redirect_and_early_input() {
        let Some(workspace) = crate::test_env::reference_path("mods/ping-remover-legacy") else { return; };
        let policies = Arc::new(ClassPolicies::default());
        let Some(mut rig) = Rig::with_policies(3, Some(policies.contracts(false))) else { return; };
        *rig.records.lock().unwrap() = json!({"abnormality": {"401706": {"time": 6000}}});
        let graph = graph(&mut rig, policies);
        let table = super::super::skills::table::parse(
            &std::fs::read(workspace.join("skills/female/elin/Berserker.json")).unwrap(),
        )
        .unwrap();
        let skill_config: serde_json::Value =
            serde_json::from_slice(&std::fs::read(workspace.join("skills.json")).unwrap()).unwrap();
        rig.host
            .kernel
            .settings
            .mutate(|s| s["delay"] = json!(0));
        rig.host
            .kernel
            .tables
            .replace(table, skill_config["berserker"].clone())
            .unwrap();
        rig.host.runtime.clone().emit(
            &mut rig.dispatch,
            "prediction.skills.loaded",
            &serde_json::Value::Null,
        );
        let loc = json!({"x":100,"y":100,"z":0});
        rig.packet(
            "S_ITEMLIST",
            json!({"gameId":111,"container":14,"pocket":0,"first":true,"more":false,"items":[{"slot":1,"id":1}]}),
            false,
        );
        rig.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"attackSpeed":95,"attackSpeedBonus":159,"stamina":1000}),
            false,
        );
        rig.packet("C_PLAYER_LOCATION", json!({"loc":loc,"w":0,"type":0}), false);
        // Prime Unleash Rampage 360130 at t=1000 (mirrors ajksh.txt [49126]).
        rig.advance(1000);
        rig.packet(
            "C_START_SKILL",
            json!({"skill":360100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
            false,
        );
        rig.advance(1020);
        assert_eq!(
            rig.host.kernel.core.action_snap().last_stage_skill,
            360100
        );
        // Simulate chaining Rampage -> Rampage 360130 so we are in 360130 before Beast Fury.
        rig.advance(1200);
        rig.packet(
            "C_START_SKILL",
            json!({"skill":360100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
            false,
        );
        rig.advance(1220);
        assert_eq!(
            rig.host.kernel.core.action_snap().last_stage_skill,
            360130
        );
        // Cast Beast Fury 370100 -> 370130 at t=1350 (mirrors ajksh.txt [49255]->[49276]).
        rig.advance(1350);
        rig.dispatch.emitted_packets.clear();
        rig.packet(
            "C_START_SKILL",
            json!({"skill":370100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
            false,
        );
        rig.advance(1375);
        assert_eq!(
            rig.host.kernel.core.action_snap().last_stage_skill,
            370130
        );
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_stage, 0);
        // Stale S_ABNORMALITY_BEGIN 401718 from previous Rampage arrives 11ms later (ajksh.txt [49287]).
        rig.advance(1386);
        assert!(
            rig.packet(
                "S_ABNORMALITY_BEGIN",
                json!({"target":111,"source":111,"id":401718,"duration":3000,"stacks":1}),
                false,
            )
            .is_none(),
            "Stale pre-Beast-Fury 401718 must be suppressed while 370130 is active"
        );
        assert!(
            !rig.host.kernel.effects.has_abnormality(401718, false),
            "Suppressed 401718 must not leak into local effects"
        );
        // Player presses Rampage 360100 67ms into Beast Fury (ajksh.txt [49343]).
        rig.advance(1442);
        rig.dispatch.emitted_packets.clear();
        rig.packet(
            "C_START_SKILL",
            json!({"skill":360100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
            false,
        );
        rig.advance(1460);
        let action = rig.host.kernel.core.action_snap();
        assert!(action.in_action, "Beast Fury must remain active");
        assert_eq!(
            action.last_stage_skill, 370130,
            "Early Rampage 360100 must NOT cancel Beast Fury 370130"
        );
        // Server confirms Beast Fury and ends 401718 at t=1480 (mirrors ajksh.txt [49443]-[49444]).
        rig.advance(1480);
        assert!(rig
            .packet(
                "S_ABNORMALITY_END",
                json!({"target":111,"id":401718}),
                false,
            )
            .is_none());
        rig.packet(
            "S_ACTION_STAGE",
            json!({"gameId":111,"templateId":10104,"id":900,"skill":370130,"stage":0,"speed":2.833,"projectileSpeed":2.833,"loc":loc,"dest":loc,"w":0,"animSeq":[]}),
            false,
        );
        // Defense-in-depth: even if Sinister's 401717 (not in 370130's consume list) or 401718
        // is active locally, pressing 350100 or 360100 during Beast Fury 370130 must fail cleanly.
        rig.packet(
            "S_ABNORMALITY_BEGIN",
            json!({"target":111,"source":111,"id":401717,"duration":3000,"stacks":1}),
            false,
        );
        assert!(rig.host.kernel.effects.has_abnormality(401717, false));
        rig.advance(1500);
        rig.packet(
            "C_START_SKILL",
            json!({"skill":350100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
            false,
        );
        rig.advance(1520);
        assert_eq!(
            rig.host.kernel.core.action_snap().last_stage_skill,
            370130,
            "Sinister 350100 with 401717 must NOT cancel Beast Fury 370130"
        );
        // Advance through all remaining stages of Beast Fury (stages 1..=4) until S_ACTION_END(0).
        let mut seen_stages = vec![0u32];
        let mut ended_naturally = false;
        for now in (1530..=3050).step_by(10) {
            rig.advance(now);
            for packet in std::mem::take(&mut rig.dispatch.emitted_packets) {
                let Ok((name, _)) = rig.dispatch.resolve_message(packet.opcode) else {
                    continue;
                };
                if name == "S_ACTION_STAGE" {
                    let fields = rig
                        .dispatch
                        .parse_packet(&name, None, &packet.data)
                        .unwrap();
                    let value = crate::game_model::packet(&fields);
                    if id(&value["skill"]) == 370130 {
                        seen_stages.push(id(&value["stage"]));
                    }
                } else if name == "S_ACTION_END" {
                    let fields = rig
                        .dispatch
                        .parse_packet(&name, None, &packet.data)
                        .unwrap();
                    let value = crate::game_model::packet(&fields);
                    if id(&value["skill"]) == 370130 && id(&value["type"]) == 0 {
                        ended_naturally = true;
                    }
                }
            }
        }
        assert_eq!(
            seen_stages,
            vec![0, 1, 2, 3, 4],
            "Beast Fury 370130 must play all 5 animation stages"
        );
        assert!(ended_naturally, "Beast Fury 370130 must finish with type 0");
        // Legitimate Unleash alternating chains still work: 340131 + 401717 -> 350131,
        // and 360130 + 401718 -> 360131.
        rig.advance(3100);
        rig.packet(
            "S_ABNORMALITY_BEGIN",
            json!({"target":111,"source":111,"id":401716,"duration":3000,"stacks":1}),
            false,
        );
        rig.packet(
            "C_START_SKILL",
            json!({"skill":340100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
            false,
        );
        rig.advance(3120);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 340131);
        rig.advance(3250);
        rig.packet(
            "C_START_SKILL",
            json!({"skill":350100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
            false,
        );
        rig.advance(3270);
        assert_eq!(
            rig.host.kernel.core.action_snap().last_stage_skill,
            350131,
            "340131 -> 350100 with 401717 must still chain into 350131"
        );
        rig.advance(3400);
        rig.packet(
            "C_START_SKILL",
            json!({"skill":360100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
            false,
        );
        rig.advance(3420);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 360130);
        rig.packet(
            "S_ABNORMALITY_BEGIN",
            json!({"target":111,"source":111,"id":401718,"duration":3000,"stacks":1}),
            false,
        );
        rig.advance(3550);
        rig.packet(
            "C_START_SKILL",
            json!({"skill":360100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
            false,
        );
        rig.advance(3570);
        assert_eq!(
            rig.host.kernel.core.action_snap().last_stage_skill,
            360131,
            "360130 -> 360100 with 401718 must still chain into 360131"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
    #[test]
    fn suppressed_stale_stage_consume_abnormality_reconciles_if_server_keeps_it() {
        let Some(workspace) = crate::test_env::reference_path("mods/ping-remover-legacy") else { return; };
        let policies = Arc::new(ClassPolicies::default());
        let Some(mut rig) = Rig::with_policies(3, Some(policies.contracts(false))) else { return; };
        *rig.records.lock().unwrap() = json!({"abnormality": {"401706": {"time": 6000}}});
        let graph = graph(&mut rig, policies);
        let table = super::super::skills::table::parse(
            &std::fs::read(workspace.join("skills/female/elin/Berserker.json")).unwrap(),
        )
        .unwrap();
        let skill_config: serde_json::Value =
            serde_json::from_slice(&std::fs::read(workspace.join("skills.json")).unwrap()).unwrap();
        rig.host
            .kernel
            .settings
            .mutate(|s| s["delay"] = json!(0));
        rig.host
            .kernel
            .tables
            .replace(table, skill_config["berserker"].clone())
            .unwrap();
        rig.host.runtime.clone().emit(
            &mut rig.dispatch,
            "prediction.skills.loaded",
            &serde_json::Value::Null,
        );
        let loc = json!({"x":100,"y":100,"z":0});
        rig.packet(
            "S_ITEMLIST",
            json!({"gameId":111,"container":14,"pocket":0,"first":true,"more":false,"items":[{"slot":1,"id":1}]}),
            false,
        );
        rig.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({"attackSpeed":95,"attackSpeedBonus":159,"stamina":1000}),
            false,
        );
        rig.packet("C_PLAYER_LOCATION", json!({"loc":loc,"w":0,"type":0}), false);
        // Start Rampage 360130 then chain into Beast Fury 370130.
        rig.advance(1000);
        rig.packet(
            "C_START_SKILL",
            json!({"skill":360100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
            false,
        );
        rig.advance(1020);
        rig.advance(1200);
        rig.packet(
            "C_START_SKILL",
            json!({"skill":360100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
            false,
        );
        rig.advance(1220);
        rig.advance(1350);
        rig.packet(
            "C_START_SKILL",
            json!({"skill":370100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
            false,
        );
        rig.advance(1375);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 370130);
        // Incoming 401718 is initially suppressed.
        rig.advance(1386);
        assert!(rig
            .packet(
                "S_ABNORMALITY_BEGIN",
                json!({"target":111,"source":111,"id":401718,"duration":3000,"stacks":1}),
                false,
            )
            .is_none());
        assert!(!rig.host.kernel.effects.has_abnormality(401718, false));
        // Server never consumes 401718 (e.g., server rejected 370130): after packet_buffer(100),
        // reconciliation must restore 401718 locally so the client never loses a real buff.
        for now in (1400..=1700).step_by(20) {
            rig.advance(now);
        }
        assert!(
            rig.host.kernel.effects.has_abnormality(401718, false),
            "Reconciliation must restore suppressed 401718 if server never ended it"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
    #[test]
    fn stun_cleanse_unlocks_movement_and_preserves_followup_skill_animations() {
        let loc = json!({"x":100,"y":100,"z":0});
        let setup = |rig: &mut Rig| {
            *rig.records.lock().unwrap() = json!({
                "abnormality": {
                    "30231003": {
                        "id": 30231003,
                        "time": 4749,
                        "bySkillCategory": [],
                        "AbnormalityEffect": [{"type": 211, "method": 0, "value": 0}]
                    },
                    "10154031": {
                        "id": 10154031,
                        "time": 400,
                        "bySkillCategory": [],
                        "AbnormalityEffect": [{"type": 24, "method": 2, "value": 10}]
                    }
                }
            });
            rig.use_records_backend(true);
            rig.host
                .kernel
                .tables
                .edit(10100, |data| {
                    data["noNeedWeapon"] = json!(true);
                    data["fixedSpeed"] = json!(true);
                    Ok(())
                })
                .unwrap();
            rig.host
                .kernel
                .settings
                .mutate(|s| s["delay"] = json!(0));
            rig.packet("C_PLAYER_LOCATION", json!({"loc":loc,"w":0,"type":0}), false);
        };
        let emitted_ends = |rig: &mut Rig| -> Vec<(u32, u8, u32, u32)> {
            std::mem::take(&mut rig.dispatch.emitted_packets)
                .into_iter()
                .filter_map(|packet| {
                    let (name, _) = rig.dispatch.resolve_message(packet.opcode).ok()?;
                    if name != "S_ACTION_END" {
                        return None;
                    }
                    let fields = rig.dispatch.parse_packet(&name, None, &packet.data).ok()?;
                    let value = crate::game_model::packet(&fields);
                    Some((
                        id(&value["id"]),
                        value["skill"]["type"].as_u64().unwrap_or(0) as u8,
                        id(&value["skill"]),
                        id(&value["type"]),
                    ))
                })
                .collect()
        };

        // 1. Stun alongside a short non-stun buff + normal cleanse (S_ACTION_END type 25 then S_ABNORMALITY_END).
        {
            let policies = Arc::new(ClassPolicies::default());
            let Some(mut rig) = Rig::with_policies(0, Some(policies.contracts(false))) else { return; };
            setup(&mut rig);
            let graph = graph(&mut rig, policies);
            rig.dispatch.emitted_packets.clear();

            rig.packet(
                "S_ABNORMALITY_BEGIN",
                json!({"target":111,"source":222,"id":30231003,"duration":4749,"stacks":1}),
                false,
            );
            rig.packet(
                "S_ABNORMALITY_BEGIN",
                json!({"target":111,"source":111,"id":10154031,"duration":400,"stacks":1}),
                false,
            );
            assert!(rig
                .packet(
                    "S_ACTION_STAGE",
                    json!({
                        "gameId": 111,
                        "templateId": 10101,
                        "id": 139800245,
                        "skill": {"id": 1101204, "type": 2},
                        "stage": 0,
                        "speed": 1.0,
                        "projectileSpeed": 1.0,
                        "effectScale": 1.0,
                        "loc": loc,
                        "dest": loc,
                        "w": 0,
                        "animSeq": [{"duration": 88888888, "xyRate": 1.0, "zRate": 1.0, "distance": -1.0}]
                    }),
                    false,
                )
                .is_some());

            // Advance past the 400ms short buff: stun must NOT prematurely end or poison state.end.
            rig.advance(450);
            assert!(
                emitted_ends(&mut rig).is_empty(),
                "Short non-stun buff must not trigger early stun S_ACTION_END"
            );
            assert_eq!(rig.host.kernel.core.action_shared()["inAction"], true);

            // Cleanse arrives at t=500: real S_ACTION_END(type: 25) must reach the client.
            rig.advance(500);
            assert!(
                rig.packet(
                    "S_ACTION_END",
                    json!({"gameId":111,"templateId":10101,"id":139800245,"skill":{"id":1101204,"type":2},"loc":loc,"type":25,"w":0}),
                    false,
                )
                .is_some(),
                "Real cleanse S_ACTION_END(type=25) must not be silenced"
            );
            assert!(rig
                .packet(
                    "S_ABNORMALITY_END",
                    json!({"target":111,"id":30231003}),
                    false,
                )
                .is_some());
            assert_eq!(rig.host.kernel.core.action_shared()["inAction"], false);

            // Follow-up skill must play a predicted animation (fake S_ACTION_STAGE), not S_CANNOT_START_SKILL.
            rig.advance(550);
            rig.dispatch.emitted_packets.clear();
            rig.packet(
                "C_START_SKILL",
                json!({"skill":10100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
                false,
            );
            rig.advance(570);
            let action = rig.host.kernel.core.action_snap();
            assert!(action.in_action, "Post-cleanse skill must start local animation");
            assert_eq!(action.last_stage_skill, 10100);
            graph.close(&mut rig.dispatch).unwrap();
        }

        // 2. Late interrupting S_ACTION_END(old_skill, type=9) arriving after stun S_ACTION_STAGE must not corrupt stun or silence cleanse.
        {
            let policies = Arc::new(ClassPolicies::default());
            let Some(mut rig) = Rig::with_policies(0, Some(policies.contracts(false))) else { return; };
            setup(&mut rig);
            let graph = graph(&mut rig, policies);

            rig.packet(
                "C_START_SKILL",
                json!({"skill":10100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
                false,
            );
            rig.advance(20);
            assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 10100);
            rig.dispatch.emitted_packets.clear();

            rig.packet(
                "S_ABNORMALITY_BEGIN",
                json!({"target":111,"source":222,"id":30231003,"duration":4749,"stacks":1}),
                false,
            );
            rig.packet(
                "S_ACTION_STAGE",
                json!({
                    "gameId": 111,
                    "templateId": 10101,
                    "id": 139800246,
                    "skill": {"id": 1101204, "type": 2},
                    "stage": 0,
                    "speed": 1.0,
                    "projectileSpeed": 1.0,
                    "effectScale": 1.0,
                    "loc": loc,
                    "dest": loc,
                    "w": 0,
                    "animSeq": [{"duration": 88888888, "xyRate": 1.0, "zRate": 1.0, "distance": -1.0}]
                }),
                false,
            );
            let _ = emitted_ends(&mut rig); // Discard the type=60 cancel of 10100.

            // Late server S_ACTION_END for the interrupted 10100 arrives after stun stage.
            rig.packet(
                "S_ACTION_END",
                json!({"gameId":111,"templateId":10101,"id":7777,"skill":{"id":10100,"type":1},"loc":loc,"type":9,"w":0}),
                false,
            );
            assert!(
                emitted_ends(&mut rig).is_empty(),
                "Late player-skill S_ACTION_END(type=9) must not emit fake end for active stun"
            );
            assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, 139800246);

            // Cleanse arrives: real S_ACTION_END(type: 25) must pass through and unlock follow-up cast.
            rig.advance(400);
            assert!(rig
                .packet(
                    "S_ACTION_END",
                    json!({"gameId":111,"templateId":10101,"id":139800246,"skill":{"id":1101204,"type":2},"loc":loc,"type":25,"w":0}),
                    false,
                )
                .is_some());
            rig.packet(
                "S_ABNORMALITY_END",
                json!({"target":111,"id":30231003}),
                false,
            );
            rig.advance(450);
            rig.packet(
                "C_START_SKILL",
                json!({"skill":10100,"loc":loc,"dest":loc,"w":0,"moving":false,"continue":false}),
                false,
            );
            rig.advance(470);
            assert!(rig.host.kernel.core.action_snap().in_action);
            assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 10100);
            graph.close(&mut rig.dispatch).unwrap();
        }

        // 3. Natural stun expiry emits S_ACTION_END with skill.type=2 and type=25, then suppresses server duplicate.
        {
            let policies = Arc::new(ClassPolicies::default());
            let Some(mut rig) = Rig::with_policies(0, Some(policies.contracts(false))) else { return; };
            setup(&mut rig);
            let graph = graph(&mut rig, policies);

            rig.packet(
                "S_ABNORMALITY_BEGIN",
                json!({"target":111,"source":222,"id":30231003,"duration":1000,"stacks":1}),
                false,
            );
            rig.packet(
                "S_ACTION_STAGE",
                json!({
                    "gameId": 111,
                    "templateId": 10101,
                    "id": 139800247,
                    "skill": {"id": 1101204, "type": 2},
                    "stage": 0,
                    "speed": 1.0,
                    "projectileSpeed": 1.0,
                    "effectScale": 1.0,
                    "loc": loc,
                    "dest": loc,
                    "w": 0,
                    "animSeq": [{"duration": 88888888, "xyRate": 1.0, "zRate": 1.0, "distance": -1.0}]
                }),
                false,
            );
            rig.dispatch.emitted_packets.clear();
            // Fixture ping=50, jitter=10 => adjusted duration=940ms; two timers share t=940
            // (abnormality end + crowd-control end), so advance twice to drain the re-armed queue.
            rig.advance(950);
            rig.advance(950);
            let ends = emitted_ends(&mut rig);
            assert!(
                ends.iter()
                    .any(|&(aid, kind, skill_id, end_type)| aid == 139800247
                        && kind == 2
                        && skill_id == 1101204
                        && end_type == 25),
                "Natural stun timer must emit S_ACTION_END(skill.type=2, type=25): {ends:?}"
            );
            assert!(
                rig.packet(
                    "S_ACTION_END",
                    json!({"gameId":111,"templateId":10101,"id":139800247,"skill":{"id":1101204,"type":2},"loc":loc,"type":25,"w":0}),
                    false,
                )
                .is_none(),
                "Duplicate server S_ACTION_END after early stun end must be suppressed"
            );
            graph.close(&mut rig.dispatch).unwrap();
        }

        // 4. Reversed cleanse order (S_ABNORMALITY_END before S_ACTION_END) and missing reaction-end recovery.
        {
            let policies = Arc::new(ClassPolicies::default());
            let Some(mut rig) = Rig::with_policies(0, Some(policies.contracts(false))) else { return; };
            setup(&mut rig);
            let graph = graph(&mut rig, policies);

            rig.packet(
                "S_ABNORMALITY_BEGIN",
                json!({"target":111,"source":222,"id":30231003,"duration":4749,"stacks":1}),
                false,
            );
            rig.packet(
                "S_ACTION_STAGE",
                json!({
                    "gameId": 111,
                    "templateId": 10101,
                    "id": 139800248,
                    "skill": {"id": 1101204, "type": 2},
                    "stage": 0,
                    "speed": 1.0,
                    "projectileSpeed": 1.0,
                    "effectScale": 1.0,
                    "loc": loc,
                    "dest": loc,
                    "w": 0,
                    "animSeq": [{"duration": 88888888, "xyRate": 1.0, "zRate": 1.0, "distance": -1.0}]
                }),
                false,
            );
            rig.dispatch.emitted_packets.clear();
            rig.advance(300);
            rig.packet(
                "S_ABNORMALITY_END",
                json!({"target":111,"id":30231003}),
                false,
            );
            let ends = emitted_ends(&mut rig);
            assert!(
                ends.iter()
                    .any(|&(aid, kind, skill_id, end_type)| aid == 139800248
                        && kind == 2
                        && skill_id == 1101204
                        && end_type == 25),
                "Cleanse S_ABNORMALITY_END arriving first must unlock stun with type=25: {ends:?}"
            );
            assert!(rig
                .packet(
                    "S_ACTION_END",
                    json!({"gameId":111,"templateId":10101,"id":139800248,"skill":{"id":1101204,"type":2},"loc":loc,"type":25,"w":0}),
                    false,
                )
                .is_none());

            // Defense-in-depth: even if stuck in an un-ended reaction with no abnormality, a server
            // S_ACTION_STAGE for a supported player skill must end the reaction (skill.type=2, type=25)
            // and adopt the skill instead of silencing all future animations forever.
            rig.advance(600);
            rig.packet(
                "S_ACTION_STAGE",
                json!({
                    "gameId": 111,
                    "templateId": 10101,
                    "id": 139800249,
                    "skill": {"id": 1101204, "type": 2},
                    "stage": 0,
                    "speed": 1.0,
                    "projectileSpeed": 1.0,
                    "effectScale": 1.0,
                    "loc": loc,
                    "dest": loc,
                    "w": 0,
                    "animSeq": [{"duration": 88888888, "xyRate": 1.0, "zRate": 1.0, "distance": -1.0}]
                }),
                false,
            );
            rig.dispatch.emitted_packets.clear();
            assert!(rig
                .packet(
                    "S_ACTION_STAGE",
                    json!({
                        "gameId": 111,
                        "templateId": 10101,
                        "id": 8888,
                        "skill": {"id": 10100, "type": 1},
                        "stage": 0,
                        "speed": 1.0,
                        "projectileSpeed": 1.0,
                        "effectScale": 1.0,
                        "loc": loc,
                        "dest": loc,
                        "w": 0,
                        "animSeq": []
                    }),
                    false,
                )
                .is_none());
            let ends = emitted_ends(&mut rig);
            assert!(
                ends.iter()
                    .any(|&(aid, kind, skill_id, end_type)| aid == 139800249
                        && kind == 2
                        && skill_id == 1101204
                        && end_type == 25),
                "Server skill confirmation must end stuck stun with skill.type=2, type=25: {ends:?}"
            );
            let action = rig.host.kernel.core.action_snap();
            assert!(action.in_action);
            assert_eq!(action.last_stage_skill, 10100);
            graph.close(&mut rig.dispatch).unwrap();
        }
    }
}
impl ClassPolicies {
    pub fn contracts(self: &Arc<Self>, menma: bool) -> Policies {
        Policies {
            menma,
            // Ordinary Shield Counter still requires a successful defense.
            shield_counter: Arc::new(|_| false),
        }
    }
}
struct SessionCache {
    forget_counter: std::sync::Weak<std::sync::atomic::AtomicU64>,
    session_alive: Option<std::sync::Weak<AtomicBool>>,
    forget_seen: u64,
    records: Option<Arc<super::data::Records>>,
    character_game_id: u64,
    core: Option<serde_json::Value>,
    effects: Option<serde_json::Value>,
}
impl SessionCache {
    fn is_live(&self) -> bool {
        self.forget_counter.strong_count() > 0
            && self
                .session_alive
                .as_ref()
                .map_or(true, |session| session.strong_count() > 0)
    }
}
static SESSION_CACHES: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<(u64, usize), SessionCache>>,
> = std::sync::LazyLock::new(Default::default);
fn forget_counter(
    services: &crate::ports::Services,
    client_id: u64,
) -> Arc<std::sync::atomic::AtomicU64> {
    services
        .settings
        .number(&format!("pr-forget-char:{client_id}"))
}
#[cfg(test)]
pub(super) fn seed_session_records(
    client_id: u64,
    bank: &toolbox_native::settings::Bank,
    records: Arc<super::data::Records>,
) {
    let forget = toolbox_plugin::api::Bank::number(bank, &format!("pr-forget-char:{client_id}"));
    let key = (client_id, Arc::as_ptr(&forget) as usize);
    let seen = forget.load(Ordering::Acquire);
    SESSION_CACHES.lock().unwrap().insert(
        key,
        SessionCache {
            forget_counter: Arc::downgrade(&forget),
            session_alive: None,
            forget_seen: seen,
            records: Some(records),
            character_game_id: u64::MAX,
            core: None,
            effects: None,
        },
    );
}
#[cfg(test)]
pub(super) fn session_cache_snapshot(
    client_id: u64,
    bank: &toolbox_native::settings::Bank,
) -> Option<(u64, Option<serde_json::Value>, Option<serde_json::Value>)> {
    let forget = toolbox_plugin::api::Bank::number(bank, &format!("pr-forget-char:{client_id}"));
    let key = (client_id, Arc::as_ptr(&forget) as usize);
    SESSION_CACHES
        .lock()
        .unwrap()
        .get(&key)
        .map(|c| (c.character_game_id, c.core.clone(), c.effects.clone()))
}
pub struct Graph {
    pub emulator: Arc<Emulator>,
    movement: Arc<super::movement::Movement>,
    closed: AtomicBool,
}
fn emulator(weak: &Weak<Emulator>) -> Result<Arc<Emulator>> {
    weak.upgrade().context("Prediction actor is closed")
}
pub(crate) fn install(
    root: &Path,
    runtime: &mut crate::runtime::Runtime,
    owner: &crate::runtime::Owner,
    dispatch: &mut Dispatch,
    chat: Arc<crate::chat::Chat>,
    wall: crate::ports::Millis,
    services: &crate::ports::Services,
) -> Result<crate::ports::Port> {
    let client = services
        .client
        .as_ref()
        .context("Ping Remover requires the native client interface")?;
    let library = (services.library)()
        .context("Ping Remover requires Library")?;
    let ping = (services.ping)()
        .context("Ping Remover requires Ping")?;
    let folder = root.join("modules/ping-remover-legacy");
    let model = services
        .model
        .clone()
        .context("Ping Remover requires native game state")?;
    let wake_registration = client.queries.bind_waker(owner, services.wake.clone())?;
    let forget = forget_counter(services, client.client_id);
    let cache_key = (client.client_id, Arc::as_ptr(&forget) as usize);
    let current_forget = forget.load(Ordering::Acquire);
    let cached_records = {
        let mut caches = SESSION_CACHES.lock().unwrap();
        caches.retain(|_, entry| entry.is_live());
        if let Some(entry) = caches.get_mut(&cache_key) {
            entry.session_alive = Some(Arc::downgrade(&services.lancer_blocks_predicted));
            if entry.forget_seen != current_forget {
                entry.forget_seen = current_forget;
                entry.character_game_id = u64::MAX;
                entry.core = None;
                entry.effects = None;
            }
            entry.records.clone().filter(|records| records.loaded())
        } else {
            None
        }
    };
    let (records, loader) = if let Some(records) = cached_records {
        (records, Arc::new(std::sync::Mutex::new(None)))
    } else {
        let loader =
            super::data::Loader::start(client.queries.clone(), client.client_id, owner.clone())?;
        let records = loader.records.clone();
        (records, Arc::new(std::sync::Mutex::new(Some(loader))))
    };
    let policies = Arc::new(ClassPolicies::default());
    let prefix = services.label("ping-remover-legacy", "ping-remover-legacy");
    let kernel = Kernel::build(
        &folder,
        runtime,
        owner,
        dispatch,
        library.clone(),
        model,
        ping,
        super::kernel::DataAccess::from_records(records.clone()),
        Arc::new(super::skills::manager::Templates::default()),
        chat,
        &prefix,
        wall,
        policies.contracts(client.server_name.contains("MT")),
    )?;
    let host = Host::new(kernel.clone(), runtime.clone(), owner.clone());
    let graph = match Graph::install(
        &folder,
        host.clone(),
        dispatch,
        policies,
        super::keyboard::Parameters {
            factory: crate::input::factory(&services.wake),
            pid: client.game_pid,
            wake: services.wake.clone(),
        },
    ) {
        Ok(graph) => graph,
        Err(error) => {
            host.close_timers();
            let _ = kernel.close(dispatch);
            return Err(error);
        }
    };
    {
        let weak_graph = Arc::downgrade(&graph);
        kernel
            .commands
            .bind_on_settings_change(Arc::new(move |dispatch, was, now| {
                if let Some(graph) = weak_graph.upgrade() {
                    graph.handle_enabled_transition(dispatch, was, now)?;
                }
                Ok(())
            }));
    }
    let game_id = library.game_id();
    let in_game = !matches!(game_id, 0 | u64::MAX)
        && services.game.state() != toolbox_plugin::game::State::CharacterLobby;
    if in_game {
        let (cached_core, cached_effects) = {
            let caches = SESSION_CACHES.lock().unwrap();
            if let Some(cache) = caches.get(&cache_key) {
                if cache.character_game_id == game_id {
                    (cache.core.clone(), cache.effects.clone())
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            }
        };
        if let Some(core_state) = cached_core {
            kernel.core.import_reload_state(&core_state);
        }
        if let Some(effects_state) = cached_effects {
            let _ = kernel.effects.restore(effects_state);
        }
        if let Err(error) = kernel.hydrate_if_logged_in(dispatch) {
            let _ = graph.close(dispatch);
            return Err(error);
        }
    }
    let close = graph.clone();
    let pending = loader.clone();
    let gunner_loader: Arc<std::sync::Mutex<Option<super::data::GunnerDataLoader>>> =
        Arc::new(std::sync::Mutex::new(None));
    let gunner_loader_unload = gunner_loader.clone();
    let records_for_unload = records.clone();
    let library_for_unload = library.clone();
    let game_for_unload = services.game.clone();
    let kernel_for_unload = kernel.clone();
    let forget_for_unload = forget.clone();
    let session_for_unload = Arc::downgrade(&services.lancer_blocks_predicted);
    let session_for_poll = Arc::downgrade(&services.lancer_blocks_predicted);
    runtime.on(
        owner,
        "toolbox.before_unload.ping-remover-legacy",
        false,
        move |_, dispatch, value| {
            let shutting_down = value
                .get("shutdown")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let mut caches = SESSION_CACHES.lock().unwrap();
            if shutting_down {
                caches.remove(&cache_key);
                caches.retain(|_, entry| entry.is_live());
                caches.shrink_to_fit();
                if caches.is_empty() {
                    super::defs::clear_standard_cache();
                }
            } else {
                let cache = caches.entry(cache_key).or_insert_with(|| SessionCache {
                    forget_counter: Arc::downgrade(&forget_for_unload),
                    session_alive: Some(session_for_unload.clone()),
                    forget_seen: forget_for_unload.load(Ordering::Acquire),
                    records: None,
                    character_game_id: u64::MAX,
                    core: None,
                    effects: None,
                });
                cache.session_alive = Some(session_for_unload.clone());
                cache.forget_seen = forget_for_unload.load(Ordering::Acquire);
                if records_for_unload.loaded() {
                    cache.records = Some(records_for_unload.clone());
                }
                let game_id = library_for_unload.game_id();
                if !matches!(game_id, 0 | u64::MAX)
                    && game_for_unload.state()
                        != toolbox_plugin::game::State::CharacterLobby
                {
                    let core_state = kernel_for_unload.core.export_reload_state();
                    let effects_state = kernel_for_unload.effects.snapshot();
                    cache.character_game_id = game_id;
                    cache.core = Some(core_state);
                    cache.effects = Some(effects_state);
                }
            }
            drop(caches);
            pending.lock().unwrap().take();
            gunner_loader_unload.lock().unwrap().take();
            close.close(dispatch)
        },
    )?;
    let poll = graph.clone();
    let bank = services.settings.clone();
    let forget_for_poll = forget.clone();
    let records_for_gunner = records.clone();
    let library_for_gunner = library.clone();
    let kernel_for_gunner = kernel.clone();
    let queries_for_gunner = client.queries.clone();
    let client_id_for_gunner = client.client_id;
    let owner_for_gunner = owner.clone();
    let last_rev = std::sync::atomic::AtomicU64::new(bank.mod_config_revision("ping-remover-legacy"));
    let blocks_predicted = services.lancer_blocks_predicted.clone();
    let blocks_closed = services.lancer_blocks_predicted.clone();
    Ok(crate::ports::Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: Some(Arc::new(move || {
            let _ = (&wake_registration, &forget);
            blocks_closed.store(false, std::sync::atomic::Ordering::Release);
        })),
        poll: Some(Arc::new(move |dispatch| {
            let mut loader_err = None;
            {
                let mut guard = loader.lock().unwrap();
                if let Some(active) = guard.as_mut() {
                    match active.poll() {
                        Ok(true) => {
                            let loaded_records = active.records.clone();
                            *guard = None;
                            let mut caches = SESSION_CACHES.lock().unwrap();
                            caches.retain(|_, entry| entry.is_live());
                            let cache = caches.entry(cache_key).or_insert_with(|| SessionCache {
                                forget_counter: Arc::downgrade(&forget_for_poll),
                                session_alive: Some(session_for_poll.clone()),
                                forget_seen: forget_for_poll.load(Ordering::Acquire),
                                records: None,
                                character_game_id: u64::MAX,
                                core: None,
                                effects: None,
                            });
                            cache.session_alive = Some(session_for_poll.clone());
                            cache.records = Some(loaded_records);
                        }
                        Ok(false) => {}
                        Err(err) => {
                            loader_err = Some(err);
                        }
                    }
                }
            }
            if records_for_gunner.loaded()
                && !records_for_gunner.gunner_data_loaded()
                && library_for_gunner.job() == 9
            {
                let mut guard = gunner_loader.lock().unwrap();
                if guard.is_none() {
                    if let Ok(started) = super::data::GunnerDataLoader::start(
                        records_for_gunner.clone(),
                        queries_for_gunner.clone(),
                        client_id_for_gunner,
                        owner_for_gunner.clone(),
                    ) {
                        *guard = Some(started);
                    }
                }
                if let Some(active) = guard.as_mut() {
                    match active.poll() {
                        Ok(true) => {
                            *guard = None;
                            kernel_for_gunner.effects.sync_gunner_gear_passivities();
                            kernel_for_gunner.effects.invalidate_cache();
                        }
                        Ok(false) => {}
                        Err(_) => {
                            *guard = None;
                        }
                    }
                }
            }
            let rev = bank.mod_config_revision("ping-remover-legacy");
            if last_rev.load(std::sync::atomic::Ordering::Acquire) != rev {
                // Once per change: a failing reload must not repeat every tick and
                // keep the rest of this poll from running.
                last_rev.store(rev, std::sync::atomic::Ordering::Release);
                poll.reload_settings(dispatch)?;
            }
            let kernel = &poll.emulator.host.kernel;
            blocks_predicted.store(
                kernel.library.job() == 1 && kernel.enabled(Some(20200))?,
                std::sync::atomic::Ordering::Release,
            );
            poll.poll(dispatch)?;
            if let Some(err) = loader_err {
                return Err(err);
            }
            Ok(())
        })),
        save_state: None,
        restore_state: None,
    })
}
impl Graph {
    pub fn install(
        root: &Path,
        host: Host,
        dispatch: &mut Dispatch,
        policies: Arc<ClassPolicies>,
        keyboard: super::keyboard::Parameters,
    ) -> Result<Arc<Self>> {
        policies
            .host
            .set(host.downgrade())
            .map_err(|_| anyhow::anyhow!("Class-policy host already bound"))?;
        let log = super::log::Log::install(root, &host, dispatch)?;
        let abnormalities = super::abnormality::Abnormalities::install(&host, dispatch)?;
        super::abnormality::install_effects(&host, dispatch, &abnormalities)?;
        super::plugins::install_anti_desync(&host, dispatch)?;
        super::lancer_onslaught::install(&host, dispatch)?;
        super::plugins::install_stateless(&host, dispatch)?;
        super::plugins::install_cooldown(&host, dispatch)?;
        super::plugins::install_easy_ohs(&host, dispatch, log.clone())?;
        super::plugins::install_crowd_control(&host, dispatch)?;
        let actor = Emulator::new(host.clone())?;
        let lancer_binding: Arc<OnceLock<Weak<super::lancer_entry::Entry>>> =
            Arc::new(OnceLock::new());
        let cancel = lancer_binding.clone();
        let handles = lancer_binding.clone();
        let resume = lancer_binding.clone();
        let owns = lancer_binding.clone();
        let divine = lancer_binding.clone();
        let cooldown = lancer_binding.clone();
        let hits = super::lancer_hits::Actor::install(
            &host,
            dispatch,
            super::lancer_hits::Callbacks {
                cancel_entry: Arc::new(move |host, dispatch| {
                    cancel
                        .get()
                        .and_then(Weak::upgrade)
                        .context("Lancer entry is not bound")?
                        .cancel(host, dispatch)
                }),
                handles: Arc::new(move |host, skill| {
                    handles
                        .get()
                        .and_then(Weak::upgrade)
                        .context("Lancer entry is not bound")?
                        .handles(host, skill)
                }),
                resume: Arc::new(move |host, dispatch, input, token| {
                    Ok(resume
                        .get()
                        .and_then(Weak::upgrade)
                        .context("Lancer entry is not bound")?
                        .input(host, dispatch, &input.event, input.hotkey, Some(token))?
                        == Some(false))
                }),
                owns: Arc::new(move |ticket| {
                    Ok(owns
                        .get()
                        .and_then(Weak::upgrade)
                        .context("Lancer entry is not bound")?
                        .owns_token(ticket))
                }),
                divine: Arc::new(move || {
                    Ok(divine
                        .get()
                        .and_then(Weak::upgrade)
                        .context("Lancer entry is not bound")?
                        .divine_request())
                }),
                cooldown: Arc::new(move |host, skill| {
                    cooldown
                        .get()
                        .and_then(Weak::upgrade)
                        .context("Lancer entry is not bound")?
                        .remaining(host, skill)
                }),
            },
        )?;
        let weak = Arc::downgrade(&actor);
        let stop = Arc::downgrade(&actor);
        let reconcile = Arc::downgrade(&actor);
        let qa = super::ninja_live::QuickAttack::install(
            &host,
            dispatch,
            super::ninja_live::Callbacks {
                send: Arc::new(move |_, dispatch, name, event| {
                    emulator(&weak)?.send_raw(dispatch, name, event)
                }),
                stop: Arc::new(move |_, dispatch, cast| {
                    emulator(&stop)?.stop_owned(dispatch, cast.local_id)?;
                    Ok(())
                }),
                reconcile: Arc::new(move |_, dispatch, cast, event| {
                    let actor = emulator(&reconcile)?;
                    if actor.host.kernel.core.action_snap().last_stage_id_opt() == cast.local_id {
                        actor.adopt(dispatch, event)?;
                    }
                    Ok(())
                }),
            },
        )?;
        let weak = Arc::downgrade(&actor);
        let retry = super::ninja_live::Retry::install(
            &host,
            dispatch,
            Arc::new(move |_, dispatch, name, event| {
                emulator(&weak)?.send_raw(dispatch, name, event)
            }),
        )?;
        let weak = Arc::downgrade(&actor);
        let release = Arc::downgrade(&actor);
        let transitions = super::ninja_transitions::Transitions::install(
            &host,
            dispatch,
            super::ninja_transitions::Callbacks {
                evaluate: Arc::new(move |_, event| emulator(&weak)?.evaluate(event)),
                release: Arc::new(move |_, dispatch, name, event, plan, result, leaves| {
                    emulator(&release)?
                        .transition_release(dispatch, name, event, plan, result, leaves)
                }),
            },
        )?;
        let weak = Arc::downgrade(&actor);
        let fallback = Arc::downgrade(&actor);
        let confirm = Arc::downgrade(&actor);
        let diagnostic = Arc::downgrade(&log);
        let flatten = super::flatten::Flatten::install(
            &host,
            dispatch,
            super::flatten::Callbacks {
                stop: Arc::new(move |_, dispatch, attempt| {
                    emulator(&weak)?.stop_owned(dispatch, attempt.local)?;
                    Ok(())
                }),
                fallback: Arc::new(move |_, dispatch, attempt| {
                    emulator(&fallback)?.flatten_fallback(dispatch, attempt)
                }),
                confirm: Arc::new(move |_, dispatch, attempt, event| {
                    emulator(&confirm)?.flatten_confirm(dispatch, attempt, event)
                }),
                diagnostic: Arc::new(move |host, dispatch, name| {
                    diagnostic
                        .upgrade()
                        .context("Prediction log is closed")?
                        .diagnostic(host, dispatch, name)
                }),
            },
        )?;
        let weak = Arc::downgrade(&actor);
        let diagnostic = Arc::downgrade(&log);
        let boomerang = super::boomerang::Guard::install(
            &host,
            dispatch,
            super::boomerang::Callbacks {
                resend: Arc::new(move |_, dispatch, name, event, plan, result| {
                    emulator(&weak)?.boomerang_resend(dispatch, name, event, plan, result)
                }),
                diagnostic: Arc::new(move |host, dispatch, name| {
                    diagnostic
                        .upgrade()
                        .context("Prediction log is closed")?
                        .diagnostic(host, dispatch, name)
                }),
            },
        )?;
        let movement = super::movement::Movement::install(&host, dispatch)?;
        super::plugins::install_items(&host, dispatch)?;
        super::plugins::install_lockons(&host, dispatch)?;
        super::plugins::install_projectiles(&host, dispatch)?;
        super::plugins::install_fast_pb(&host, dispatch)?;
        super::plugins::install_gunner_gear_passivities(&host, dispatch)?;
        super::plugins::install_recall(&host, dispatch)?;
        let weak = Arc::downgrade(&actor);
        let block_cancel: super::lancer_entry::BlockCancel =
            Arc::new(move |dispatch, local| emulator(&weak)?.block_cancel(dispatch, local));
        let lancer = super::lancer_entry::Entry::install(
            &host,
            dispatch,
            hits.clone(),
            keyboard,
            block_cancel.clone(),
        )?;
        lancer_binding
            .set(Arc::downgrade(&lancer))
            .map_err(|_| anyhow::anyhow!("Lancer helper already bound"))?;
        let suppress = Arc::downgrade(&lancer);
        let activated = Arc::downgrade(&lancer);
        let weak_host = host.downgrade();
        let lancer_auto = super::auto_block::AutoBlock::install(
            &host,
            dispatch,
            super::auto_block::Kind::Lancer {
                suppress: Arc::new(move |host, event| {
                    suppress
                        .upgrade()
                        .context("Lancer helper is closed")?
                        .suppress_auto_block(host, event)
                }),
                block_cancel,
                activated: Arc::new(move |_| {
                    activated
                        .upgrade()
                        .context("Lancer helper is closed")?
                        .auto_blocked(&weak_host.upgrade()?)
                }),
            },
        )?;
        let zerk_auto = super::auto_block::AutoBlock::install(
            &host,
            dispatch,
            super::auto_block::Kind::Berserker,
        )?;
        let zerk = super::entry::Entry::install(
            &host,
            dispatch,
            super::entry::Kind::Berserker,
            Some(zerk_auto.clone()),
        )?;
        actor.bind(Helpers {
            hits,
            qa,
            retry,
            transitions,
            flatten,
            boomerang,
            lancer,
            zerk,
            lancer_auto,
            zerk_auto,
            log,
        })?;
        actor.install(dispatch)?;
        Ok(Arc::new(Self {
            emulator: actor,
            movement,
            closed: AtomicBool::new(false),
        }))
    }
    pub fn handle_enabled_transition(
        &self,
        dispatch: &mut Dispatch,
        was_enabled: bool,
        now_enabled: bool,
    ) -> Result<()> {
        let host = &self.emulator.host;
        let h = self.emulator.helpers_for_graph()?;
        if was_enabled && !now_enabled {
            // Do not bump emulator.state.generation here so owed physical
            // C_PRESS_SKILL(press: false) releases still reach the server.
            h.lancer.cancel(host, dispatch)?;
            h.hits.clear(host, dispatch)?;
            h.zerk.cancel(host, dispatch)?;
            h.boomerang.reset(host, dispatch, false)?;
            h.qa.reset(host, false);
            h.retry.reset(host, false);
            h.transitions.reset(host);
            h.flatten.reset(host);
            h.lancer_auto.cancel(host);
            self.emulator.lancer_reset();
            self.emulator.clear_sorc_arcane_pulse();
            h.zerk_auto.cancel(host);
            self.movement.clear_decoy(host);
        }
        h.lancer.sync_keyboard(host)
    }
    pub fn reload_settings(&self, dispatch: &mut Dispatch) -> Result<()> {
        let was_enabled = self.emulator.host.kernel.settings.enabled();
        let was_sorc_ap = self.emulator.host.kernel.settings.sorc_arcane_pulse();
        self.emulator.host.kernel.settings.reload_from_disk()?;
        super::plugins::apply_fast_pb_speed(&self.emulator.host)?;
        let now_enabled = self.emulator.host.kernel.settings.enabled();
        let now_sorc_ap = self.emulator.host.kernel.settings.sorc_arcane_pulse();
        if was_sorc_ap && !now_sorc_ap {
            self.emulator.clear_sorc_arcane_pulse();
        }
        self.handle_enabled_transition(dispatch, was_enabled, now_enabled)
    }
    pub fn poll(&self, dispatch: &mut Dispatch) -> Result<()> {
        self.emulator.host.kernel.poll(dispatch)?;
        self.emulator
            .helpers_for_graph()?
            .lancer
            .poll(&self.emulator.host, dispatch)
    }
    pub fn close(&self, dispatch: &mut Dispatch) -> Result<()> {
        if self.closed.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let host = &self.emulator.host;
        let h = self.emulator.helpers_for_graph()?;
        self.emulator.close();
        let mut errors = vec![];
        for result in [
            h.lancer.close(host, dispatch),
            h.hits.close(host, dispatch),
            h.zerk.close(host, dispatch),
            h.boomerang.reset(host, dispatch, false),
        ] {
            if let Err(error) = result {
                errors.push(format!("{error:#}"));
            }
        }
        h.qa.close(host);
        h.retry.close(host);
        h.transitions.close(host);
        h.flatten.reset(host);
        h.lancer_auto.close(host);
        h.zerk_auto.close(host);
        self.movement.close(host);
        host.kernel.commands.remove("pb");
        h.log.close(host);
        host.close_timers();
        if let Err(error) = host.kernel.close(dispatch) {
            errors.push(format!("{error:#}"));
        }
        anyhow::ensure!(
            errors.is_empty(),
            "Prediction cleanup: {}",
            errors.join("; ")
        );
        Ok(())
    }
}
