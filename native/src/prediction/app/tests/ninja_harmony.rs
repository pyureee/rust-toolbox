//! Native PR graph tests for the Ninja Inner Harmony rotation:
//! Heart (150731/150732) -> 1st Shuriken (210112) -> Leaves (30840) ->
//! Avalanche (80251) -> 2nd Shuriken (210113) -> Leaves (30840) -> 3rd Shuriken (210151).
use super::*;
use crate::prediction::skills::evaluate::Request;
use serde_json::Value;

mod ihissue;
mod impact_bomb;
mod bs;
mod bs22;

const LOC: (f64, f64, f64) = (1.0, 2.0, 3.0);
const DEST: (f64, f64, f64) = (230.0, 2.0, 3.0);

fn loc_json() -> Value {
    json!({"x": LOC.0, "y": LOC.1, "z": LOC.2})
}

fn dest_json() -> Value {
    json!({"x": DEST.0, "y": DEST.1, "z": DEST.2})
}

#[derive(Debug, Default)]
struct TraceCounts {
    client_stages: Vec<(u64, u32, u32)>,
    client_arrows: Vec<(u64, u32)>,
    client_cannot: Vec<(u64, u32)>,
    // Generated S_ACTION_END packets sent to the client: (t, skill, type).
    client_ends: Vec<(u64, u32, u32)>,
    outbound_starts: Vec<(u64, u32, bool)>,
    // Every packet made for the server, and every cooldown the game was told: (t, skill, ms).
    outbound: Vec<(u64, Vec<u8>)>,
    client_cooldowns: Vec<(u64, u32, u32)>,
    server_skill_results: Vec<(u64, u32)>,
}

fn ninja_harmony() -> Option<(Rig, Arc<Graph>)> {
    let policies = Arc::new(ClassPolicies::default());
    let mut rig = Rig::with_policies(11, Some(policies.contracts(false)))?;
    for _ in 0..30 {
        rig.host.kernel.ping.add_result(157.0);
    }
    assert_eq!(rig.host.kernel.ping.values(), (157.0, 10.0));

    let root = crate::test_env::reference_path("mods/ping-remover-legacy")?;
    let config: Value =
        serde_json::from_slice(&std::fs::read(root.join("config.json")).unwrap()).unwrap();
    let skill_config: Value =
        serde_json::from_slice(&std::fs::read(root.join("skills.json")).unwrap()).unwrap();
    let table = crate::prediction::skills::table::parse(
        &std::fs::read(root.join("skills/female/elin/Ninja.json")).unwrap(),
    )
    .unwrap();

    // Seed abnormality records referenced by Ninja.json (matching replay.cjs).
    let mut records = serde_json::Map::new();
    let mut add = |id: u64| {
        if id > 0 {
            records.insert(
                id.to_string(),
                json!({"id": id, "time": 5000, "bySkillCategory": [], "AbnormalityEffect": []}),
            );
        }
    };
    for data in table.as_object().unwrap().values() {
        for field in ["abnormalityApply", "abnormalityRedirect"] {
            if let Some(items) = data.get(field).and_then(Value::as_array) {
                for item in items {
                    if let Some(id) = item["id"].as_u64() {
                        add(id);
                    }
                }
            }
        }
        for sub in ["stage", "end"] {
            if let Some(items) = data
                .get("abnormalityConsume")
                .and_then(|c| c.get(sub))
                .and_then(Value::as_array)
            {
                for item in items {
                    if let Some(id) = item["id"].as_u64() {
                        add(id);
                    }
                }
            }
        }
    }
    for id in [10154480u64, 10154481, 10154482, 10154483] {
        records[&id.to_string()]["time"] = json!(20000);
    }
    records["10154352"]["time"] = json!(1000);
    *rig.records.lock().unwrap() = json!({"abnormality": Value::Object(records)});

    rig.host.kernel.settings.mutate(|settings| {
        *settings = config.clone();
        settings["delay"] = json!(0);
        settings["lancer_entry_precast"]["keyboard"] = json!({"enabled": false});
    });

    let graph = graph(&mut rig, policies);
    rig.host
        .kernel
        .tables
        .replace(table.clone(), skill_config["ninja"].clone())
        .unwrap();
    rig.host
        .runtime
        .clone()
        .emit(&mut rig.dispatch, "prediction.skills.loaded", &Value::Null);

    rig.packet(
        "S_ITEMLIST",
        json!({
            "gameId": 111, "container": 14, "pocket": 0, "size": 12,
            "first": true, "more": false, "money": 1000,
            "items": [{"id": 200, "dbid": 2001, "slot": 1, "amount": 1, "crystals": [], "passivitySet": 0, "passivitySets": [{"passivities": []}]}]
        }),
        false,
    );
    rig.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({"hp": 100, "maxHp": 100, "mp": 5000, "maxMp": 5000, "stamina": 5000, "attackSpeed": 100, "attackSpeedBonus": 125}),
        false,
    );
    rig.packet(
        "C_PLAYER_LOCATION",
        json!({"loc": loc_json(), "w": 1.0, "type": 0}),
        false,
    );
    let learned: Vec<Value> = table
        .as_object()
        .unwrap()
        .keys()
        .filter_map(|k| k.parse::<u32>().ok())
        .filter(|id| id % 100 == 0)
        .map(|id| json!({"id": id, "active": true}))
        .collect();
    rig.packet("S_SKILL_LIST", json!({"skills": learned}), false);
    rig.dispatch.emitted_packets.clear();
    Some((rig, graph))
}

fn now_ms(rig: &Rig) -> u64 {
    rig.host.now() - 1700000001000
}

/// Rig time at which the running local stage ends by itself.
fn local_end_ms(rig: &Rig) -> u64 {
    let action = rig.host.kernel.core.action_snap();
    assert!(action.in_action, "no local stage is running");
    let length = rig
        .host
        .animation_length(
            action.last_stage_skill,
            action.last_stage_stage as usize,
            action.speed_real,
        )
        .unwrap();
    (action.last_stage_stage_time + length).ceil() as u64 - 1700000001000
}

fn drain_emitted(rig: &mut Rig, counts: &mut TraceCounts) {
    let t = now_ms(rig);
    let packets = rig.dispatch.emitted_packets.drain(..).collect::<Vec<_>>();
    for packet in packets {
        let opcode = u16::from_le_bytes([packet.data[2], packet.data[3]]);
        let (name, version) = rig.dispatch.resolve_message(opcode).unwrap();
        let (_, def) = rig
            .dispatch
            .get_compiled_definition(&name, Some(version))
            .unwrap();
        let fields = def.parse(&packet.data).unwrap();
        if packet.outgoing {
            counts.outbound.push((t, packet.data.to_vec()));
        }
        let val = crate::game_model::value(&toolbox_core::FieldValue::Object(fields));
        match (packet.outgoing, name.as_str()) {
            (false, "S_ACTION_STAGE") => {
                counts
                    .client_stages
                    .push((t, id(&val["skill"]), id(&val["id"])));
            }
            (false, "S_CONNECT_SKILL_ARROW") => {
                counts.client_arrows.push((t, id(&val["skill"])));
            }
            (false, "S_CANNOT_START_SKILL") => {
                counts.client_cannot.push((t, id(&val["skill"])));
            }
            (false, "S_ACTION_END") => {
                counts
                    .client_ends
                    .push((t, id(&val["skill"]), id(&val["type"])));
            }
            (false, "S_START_COOLTIME_SKILL" | "S_DECREASE_COOLTIME_SKILL") => {
                counts.client_cooldowns.push((t, id(&val["skill"]), id(&val["cooldown"])));
            }
            (true, "C_START_SKILL") => {
                counts.outbound_starts.push((
                    t,
                    id(&val["skill"]),
                    val["continue"] == true,
                ));
            }
            _ => {}
        }
    }
}

fn pump_at(rig: &mut Rig, t: u64, counts: &mut TraceCounts) {
    let now = 1700000001000 + t;
    rig.time.store(now, std::sync::atomic::Ordering::Release);
    for _ in 0..4096 {
        rig.host
            .runtime
            .clone()
            .advance(&mut rig.dispatch, now)
            .unwrap();
        drain_emitted(rig, counts);
        if rig
            .host
            .runtime
            .wait_duration(std::time::Duration::from_secs(1))
            != std::time::Duration::ZERO
        {
            break;
        }
    }
    assert!(
        rig.host.runtime.errors().is_empty(),
        "{:?}",
        rig.host.runtime.errors()
    );
}

fn advance_to(rig: &mut Rig, target: u64, counts: &mut TraceCounts) {
    let start = now_ms(rig);
    assert!(target >= start, "Clock moved backwards: {start} -> {target}");
    for t in start..=target {
        pump_at(rig, t, counts);
    }
}

fn feed_client_start(
    rig: &mut Rig,
    t: u64,
    skill: u32,
    cont: bool,
    counts: &mut TraceCounts,
) -> bool {
    advance_to(rig, t, counts);
    let forwarded = rig
        .packet(
            "C_START_SKILL",
            json!({
                "skill": skill, "loc": loc_json(), "w": 1.0,
                "dest": dest_json(), "moving": false, "continue": cont
            }),
            false,
        )
        .is_some();
    if forwarded {
        counts.outbound_starts.push((t, skill, cont));
    }
    pump_at(rig, t, counts);
    forwarded
}

fn feed_server_stage(
    rig: &mut Rig,
    t: u64,
    skill: u32,
    action_id: u32,
    stage: u32,
    speed: f64,
    counts: &mut TraceCounts,
) -> bool {
    advance_to(rig, t, counts);
    let forwarded = rig
        .packet(
            "S_ACTION_STAGE",
            json!({
                "gameId": 111, "templateId": 10112, "id": action_id,
                "skill": {"id": skill, "type": 1}, "stage": stage,
                "speed": speed, "projectileSpeed": speed, "effectScale": 1.0,
                "loc": loc_json(), "w": 1.0, "dest": loc_json(), "animSeq": []
            }),
            false,
        )
        .is_some();
    if forwarded {
        counts.client_stages.push((t, skill, action_id));
    }
    pump_at(rig, t, counts);
    forwarded
}

fn feed_server_end(
    rig: &mut Rig,
    t: u64,
    skill: u32,
    action_id: u32,
    kind: u32,
    counts: &mut TraceCounts,
) -> bool {
    advance_to(rig, t, counts);
    let forwarded = rig
        .packet(
            "S_ACTION_END",
            json!({
                "gameId": 111, "templateId": 10112, "id": action_id,
                "skill": {"id": skill, "type": 1}, "type": kind,
                "loc": loc_json(), "w": 1.0
            }),
            false,
        )
        .is_some();
    pump_at(rig, t, counts);
    forwarded
}

fn feed_server_buff(rig: &mut Rig, t: u64, abnorm_id: u32, duration: u64, counts: &mut TraceCounts) {
    advance_to(rig, t, counts);
    rig.packet(
        "S_ABNORMALITY_BEGIN",
        json!({"target": 111, "source": 111, "id": abnorm_id, "duration": duration, "stacks": 1}),
        false,
    );
    pump_at(rig, t, counts);
}

fn feed_server_unbuff(rig: &mut Rig, t: u64, abnorm_id: u32, counts: &mut TraceCounts) {
    advance_to(rig, t, counts);
    rig.packet(
        "S_ABNORMALITY_END",
        json!({"target": 111, "id": abnorm_id}),
        false,
    );
    pump_at(rig, t, counts);
}

fn feed_server_cd(
    rig: &mut Rig,
    t: u64,
    skill: u32,
    cooldown: u32,
    counts: &mut TraceCounts,
) -> bool {
    advance_to(rig, t, counts);
    let name = if cooldown > 0 {
        "S_START_COOLTIME_SKILL"
    } else {
        "S_DECREASE_COOLTIME_SKILL"
    };
    let forwarded = rig
        .packet(name, json!({"skill": skill, "cooldown": cooldown}), false)
        .is_some();
    pump_at(rig, t, counts);
    forwarded
}

fn feed_server_hit(rig: &mut Rig, t: u64, skill: u32, counts: &mut TraceCounts) {
    advance_to(rig, t, counts);
    let forwarded = rig
        .packet(
            "S_EACH_SKILL_RESULT",
            json!({
                "source": 111, "owner": 0, "target": 222, "templateId": 10112,
                "skill": {"id": skill, "type": 1}, "targeting": 0, "area": 0,
                "id": 900, "time": 0, "value": 50000, "type": 1, "noctEffect": 0,
                "crit": true, "stackExplode": false, "superArmor": false,
                "superArmorId": 0, "hitCylinderId": 0, "damageType": 1,
                "reaction": {
                    "enable": false, "push": false, "air": false, "airChain": false,
                    "loc": loc_json(), "w": 1.0, "skill": {"id": 0, "type": 0},
                    "stage": 0, "id": 0, "animSeq": []
                }
            }),
            false,
        )
        .is_some();
    if forwarded {
        counts.server_skill_results.push((t, skill));
    }
    pump_at(rig, t, counts);
}

fn seed_inner_harmony(rig: &mut Rig, counts: &mut TraceCounts) {
    feed_client_start(rig, 10, 230100, false, counts);
    feed_server_stage(rig, 179, 230100, 90, 0, 2.25, counts);
    feed_server_end(rig, 775, 230100, 90, 0, counts);
    for id in [10154480, 10154481, 10154482, 10154483] {
        feed_server_buff(rig, 776, id, 20000, counts);
    }
}

// The first Shuriken request now goes out 35 ms after Heart's own end,
// 312 to 324 ms later than the old type 4 chain at 1590. The rest of the
// rotation moves by a little more than that.
const SHIFT: u64 = 340;
const SECOND_SHURIKEN: u64 = 4279 + SHIFT;

#[derive(Clone, Copy)]
enum ResetMode {
    Early,
    Late,
    AfterNaturalEnd,
    None,
    WrongSkillId,
}

fn run_full_rotation(heart_variant: u32, reset_mode: ResetMode) -> Option<TraceCounts> {
    let (mut rig, graph) = ninja_harmony()?;
    let mut counts = TraceCounts::default();
    seed_inner_harmony(&mut rig, &mut counts);

    // Start either unchained (150731) or chained (150732) Harmonious Burning Heart.
    if heart_variant == 150731 {
        feed_client_start(&mut rig, 800, 150700, false, &mut counts);
        advance_to(&mut rig, 820, &mut counts);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 150731);
        feed_server_stage(&mut rig, 957, 150731, 91, 0, 2.25, &mut counts);
        feed_server_unbuff(&mut rig, 958, 10154481, &mut counts);
    } else {
        advance_to(&mut rig, 812, &mut counts);
        graph
            .emulator
            .advance(&mut rig.dispatch, 150732, false, Some(0))
            .unwrap();
        drain_emitted(&mut rig, &mut counts);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 150732);
        feed_server_stage(&mut rig, 957, 150732, 91, 0, 2.25, &mut counts);
    }

    // First Boomerang Shuriken inside Heart's pending window (1590ms -> elapsed ~1777 >= 1500).
    // Heart never chains into first-tier 210112 on the server, so the press
    // waits: Heart is not cut, and the throw starts on Heart's own end.
    let heart_end = local_end_ms(&rig);
    let sent = |counts: &TraceCounts, skill: u32| {
        counts
            .outbound_starts
            .iter()
            .filter_map(|&(t, s, _)| (s == skill).then_some(t))
            .collect::<Vec<_>>()
    };
    feed_client_start(&mut rig, 1590, 210100, false, &mut counts);
    let action = rig.host.kernel.core.action_snap();
    assert!(action.in_action && action.last_stage_skill == heart_variant);
    assert!(sent(&counts, 210100).is_empty(), "Shuriken sent during Heart: {counts:?}");

    // A press at +80 ms rides behind the held Shuriken. It must not spend
    // the speculative marker before the first Shuriken is accepted and
    // reaches its 588 / 2.25 ms chain window.
    feed_client_start(&mut rig, 1670, 30800, false, &mut counts);
    assert!(sent(&counts, 30800).is_empty());
    advance_to(&mut rig, heart_end - 1, &mut counts);
    assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, heart_variant);
    advance_to(&mut rig, heart_end, &mut counts);
    assert_eq!(
        rig.host.kernel.core.action_snap().last_stage_skill,
        210112,
        "Heart {heart_variant} must hand over to first-tier 210112, never 210113 or -5"
    );
    assert!(counts.client_ends.contains(&(heart_end, heart_variant, 0)), "{counts:?}");
    assert!(counts.client_stages.iter().any(|&(t, s, _)| (t, s) == (heart_end, 210112)));
    assert!(
        rig.host.kernel.effects.has_abnormality(10154352, false),
        "Predicted 210112 must apply 10154352 before first Leaves"
    );
    let wire = heart_end + 35;
    advance_to(&mut rig, wire, &mut counts);
    assert_eq!(sent(&counts, 210100), vec![wire]);

    // Server ends Heart naturally, then accepts 210112, buffs, 30840 stage, hit, cooldown, and end.
    feed_server_end(&mut rig, wire + 142, heart_variant, 91, 0, &mut counts);
    feed_server_stage(&mut rig, wire + 157, 210112, 92, 0, 2.25, &mut counts);
    feed_server_buff(&mut rig, wire + 173, 10154350, 5000, &mut counts);
    feed_server_buff(&mut rig, wire + 173, 10154460, 5000, &mut counts);
    feed_server_buff(&mut rig, wire + 173, 10154352, 1000, &mut counts);
    advance_to(&mut rig, wire + 261, &mut counts);
    assert!(sent(&counts, 30800).is_empty());
    let leaves = wire + 262;
    advance_to(&mut rig, leaves, &mut counts);
    assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 30840);
    feed_server_end(&mut rig, leaves + 156, 210112, 92, 4, &mut counts);
    feed_server_stage(&mut rig, leaves + 157, 30840, 93, 0, 2.25, &mut counts);
    assert_eq!(sent(&counts, 30800), vec![leaves]);
    assert_eq!(sent(&counts, 210100), vec![wire], "no recovery after an accepted throw");
    feed_server_hit(&mut rig, leaves + 280, 30840, &mut counts);
    feed_server_cd(&mut rig, leaves + 295, 30840, 12112, &mut counts);
    feed_server_end(&mut rig, leaves + 763, 30840, 93, 0, &mut counts);

    // Harmonious Fire Avalanche.
    feed_client_start(&mut rig, 2739 + SHIFT, 80200, false, &mut counts);
    feed_server_stage(&mut rig, 2896 + SHIFT, 80251, 94, 0, 2.25, &mut counts);
    feed_server_stage(&mut rig, 3874 + SHIFT, 80251, 94, 1, 2.25, &mut counts);
    feed_server_end(&mut rig, 4254 + SHIFT, 80251, 94, 0, &mut counts);

    // Second Boomerang Shuriken (210113).
    let second_shuriken = SECOND_SHURIKEN;
    feed_client_start(&mut rig, second_shuriken, 210100, false, &mut counts);
    assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 210113);

    if matches!(reset_mode, ResetMode::Early) {
        // Early reset arrives before the second Leaves press.
        feed_server_cd(&mut rig, second_shuriken + 60, 30840, 0, &mut counts);
    }

    // Second Leaves on the Wind pressed +85ms after second Shuriken.
    let second_leaves_press = second_shuriken + 85;
    let outbound_before_second_leaves = counts
        .outbound_starts
        .iter()
        .filter(|(_, s, _)| *s == 30800)
        .count();
    feed_client_start(&mut rig, second_leaves_press, 30800, false, &mut counts);

    if !matches!(reset_mode, ResetMode::Early) {
        assert_eq!(
            counts
                .outbound_starts
                .iter()
                .filter(|(_, s, _)| *s == 30800)
                .count(),
            outbound_before_second_leaves,
            "Early Leaves on -12 must be held until 30840 cooldown actually clears"
        );
        assert!(
            counts.client_cannot.iter().all(|(_, s)| *s != 30800),
            "Held early Leaves must not emit premature S_CANNOT_START_SKILL"
        );
    }

    // Server confirms 210113 and its buffs.
    feed_server_stage(&mut rig, second_shuriken + 157, 210113, 95, 0, 2.25, &mut counts);
    feed_server_unbuff(&mut rig, second_shuriken + 188, 10154350, &mut counts);
    feed_server_buff(&mut rig, second_shuriken + 188, 10154351, 5000, &mut counts);
    feed_server_buff(&mut rig, second_shuriken + 188, 10154460, 5000, &mut counts);
    feed_server_buff(&mut rig, second_shuriken + 203, 10154352, 1000, &mut counts);

    match reset_mode {
        ResetMode::Early => {
            feed_server_stage(&mut rig, second_leaves_press + 157, 30840, 96, 0, 2.25, &mut counts);
            feed_server_hit(&mut rig, second_leaves_press + 280, 30840, &mut counts);
            feed_server_cd(&mut rig, second_leaves_press + 295, 30840, 12112, &mut counts);
        }
        ResetMode::Late => {
            // Reset arrives while 210113 is still active locally (+423ms < 452ms).
            let reset_t = second_shuriken + 423;
            feed_server_cd(&mut rig, reset_t, 30840, 0, &mut counts);
            assert_eq!(
                rig.host.kernel.core.action_snap().last_stage_skill,
                30840,
                "Late 30840 reset must immediately release held Leaves"
            );
            feed_server_stage(&mut rig, reset_t + 157, 30840, 96, 0, 2.25, &mut counts);
            feed_server_hit(&mut rig, reset_t + 280, 30840, &mut counts);
            feed_server_cd(&mut rig, reset_t + 295, 30840, 12112, &mut counts);
        }
        ResetMode::AfterNaturalEnd => {
            // Local 210113 ends naturally with type 0 at +452ms; reset arrives at +480ms (bs.txt order).
            advance_to(&mut rig, second_shuriken + 465, &mut counts);
            assert!(!rig.host.kernel.core.action_snap().in_action);
            let reset_t = second_shuriken + 480;
            feed_server_cd(&mut rig, reset_t, 30840, 0, &mut counts);
            assert_eq!(
                rig.host.kernel.core.action_snap().last_stage_skill,
                30840,
                "Reset right after natural 210113 end must still release held Leaves"
            );
            feed_server_stage(&mut rig, reset_t + 157, 30840, 96, 0, 2.25, &mut counts);
            feed_server_hit(&mut rig, reset_t + 280, 30840, &mut counts);
            feed_server_cd(&mut rig, reset_t + 295, 30840, 12112, &mut counts);
        }
        ResetMode::WrongSkillId => {
            // Resetting 30800 alone leaves 30840 on cooldown and must not fire.
            feed_server_cd(&mut rig, second_shuriken + 423, 30800, 0, &mut counts);
            assert_ne!(rig.host.kernel.core.action_snap().last_stage_skill, 30840);
            advance_to(&mut rig, second_shuriken + 1100, &mut counts);
        }
        ResetMode::None => {
            // No reset arrives; held Leaves must expire cleanly without inventing a cast.
            advance_to(&mut rig, second_shuriken + 1100, &mut counts);
        }
    }

    // Third Boomerang Shuriken (210151).
    feed_server_end(&mut rig, second_shuriken + 1120, 210113, 95, 0, &mut counts);
    feed_client_start(&mut rig, second_shuriken + 1150, 210100, false, &mut counts);
    advance_to(&mut rig, second_shuriken + 1170, &mut counts);
    assert_eq!(
        rig.host.kernel.core.action_snap().last_stage_skill,
        210151,
        "Third Shuriken must still predict 210151 cleanly"
    );

    graph.close(&mut rig.dispatch).unwrap();
    rig.host
        .runtime
        .clone()
        .unload(&rig.host.owner, &mut rig.dispatch);
    assert!(rig.host.runtime.errors().is_empty());
    Some(counts)
}

#[test]
fn heart_never_predicts_a_chain_into_first_harmony_shuriken_across_variants_and_speeds() {
    for speed in [1.59f64, 2.25, 2.925] {
        for heart in [150731u32, 150732] {
            let Some((mut rig, graph)) = ninja_harmony() else { return; };
            let mut counts = TraceCounts::default();
            seed_inner_harmony(&mut rig, &mut counts);
            let bonus = (speed * 100.0).round() as i32 - 100;
            rig.packet(
                "S_PLAYER_STAT_UPDATE",
                json!({"hp": 100, "maxHp": 100, "mp": 5000, "maxMp": 5000, "stamina": 5000, "attackSpeed": 100, "attackSpeedBonus": bonus}),
                false,
            );
            advance_to(&mut rig, 800, &mut counts);
            graph
                .emulator
                .advance(&mut rig.dispatch, heart, false, Some(0))
                .unwrap();
            let base_t = now_ms(&rig);
            // The stat bonus rounds 2.925 to 2.93; measure from the real stage.
            let speed = rig.host.kernel.core.action_snap().speed_real;
            let req = Request {
                by_grant: false,
                press: None,
                original: Some(210100),
            };

            // Before Heart's pendingStartTime (1500, minus 90ms wiggle): active 10154480 must NOT cancel Heart early.
            let pending_open_age = ((1500.0 - 90.0) / speed).floor() as u64;
            for early_age in [50, 200, pending_open_age.saturating_sub(5)] {
                rig.time
                    .store(1700000001000 + base_t + early_age, std::sync::atomic::Ordering::Release);
                let (plan, result) = rig
                    .host
                    .evaluate(|e| {
                        let plan = e.new_skill(210100, req)?;
                        let result = e.can_cast_plan(&plan, req)?;
                        Ok((plan, result))
                    })
                    .unwrap();
                assert_eq!(plan.skill, Some(210112));
                assert!(
                    plan.has("failed") && result == Some(-5),
                    "Heart {heart} speed {speed} age {early_age} must not cancel early: plan={plan:?} res={result:?}"
                );
            }

            // Heart lists only 21-13. Inside its pending window, all the way
            // to its last frame, the first-tier press is never a chain: the
            // live server drops it (bs, bs2, bs22). It stays -5 until Heart's
            // last wiggle, then a "future" cast for Heart's end.
            let pending_start_age = (1500.0 / speed).ceil() as u64;
            let anim_end_age = (2400.0 / speed).floor() as u64;
            let mut future = 0;
            for legal_age in (pending_start_age..anim_end_age).step_by(3).chain([anim_end_age - 1]) {
                rig.time
                    .store(1700000001000 + base_t + legal_age, std::sync::atomic::Ordering::Release);
                let (plan, result) = rig
                    .host
                    .evaluate(|e| {
                        let plan = e.new_skill(210100, req)?;
                        let result = e.can_cast_plan(&plan, req)?;
                        Ok((plan, result))
                    })
                    .unwrap();
                assert_eq!(
                    plan.skill,
                    Some(210112),
                    "Heart {heart} speed {speed} age {legal_age} must map to first-tier 210112, not 210113"
                );
                assert!(
                    !plan.has("chain") && plan.kind.is_none(),
                    "Heart {heart} speed {speed} age {legal_age} predicted a chain: {plan:?}"
                );
                if plan.has("future") {
                    future += 1;
                    assert!(plan.has("noAction") && result == Some(-1), "{plan:?} {result:?}");
                } else {
                    assert!(plan.has("failed") && result == Some(-5), "{plan:?} {result:?}");
                }
            }
            assert!(future > 0, "Heart {heart} speed {speed}: no end-of-Heart cast");

            // Once 10154350 is active, 210100 resolves to second-tier 210113 (not hijacked by 210112 rule).
            rig.time
                .store(1700000001000 + base_t + pending_start_age, std::sync::atomic::Ordering::Release);
            rig.packet(
                "S_ABNORMALITY_BEGIN",
                json!({"target": 111, "source": 111, "id": 10154350, "duration": 5000, "stacks": 1}),
                false,
            );
            let (plan, _) = rig
                .host
                .evaluate(|e| {
                    let plan = e.new_skill(210100, req)?;
                    let result = e.can_cast_plan(&plan, req)?;
                    Ok((plan, result))
                })
                .unwrap();
            assert_eq!(plan.skill, Some(210113));

            graph.close(&mut rig.dispatch).unwrap();
        }
    }
}

#[test]
fn full_inner_harmony_rotation_succeeds_across_heart_variants_and_reset_modes() {
    for heart in [150731, 150732] {
        for mode in [ResetMode::Early, ResetMode::Late, ResetMode::AfterNaturalEnd] {
            let Some(counts) = run_full_rotation(heart, mode) else { return; };
            let leaves_stages: Vec<_> = counts
                .client_stages
                .iter()
                .filter(|(_, s, _)| *s == 30840)
                .collect();
            let leaves_30830_stages: Vec<_> = counts
                .client_stages
                .iter()
                .filter(|(_, s, _)| *s == 30830)
                .collect();
            let leaves_arrows: Vec<_> = counts
                .client_arrows
                .iter()
                .filter(|(_, s)| *s == 30830)
                .collect();
            let leaves_hits: Vec<_> = counts
                .server_skill_results
                .iter()
                .filter(|(_, s)| *s == 30840)
                .collect();
            let shuriken_stages: Vec<u32> = counts
                .client_stages
                .iter()
                .filter(|(_, s, _)| *s / 10000 == 21)
                .map(|(_, s, _)| *s)
                .collect();
            let outbound_leaves = counts
                .outbound_starts
                .iter()
                .filter(|(_, s, _)| *s == 30800)
                .count();

            assert_eq!(leaves_stages.len(), 2, "heart={heart} expected 2 client 30840 stages: {counts:?}");
            assert!(leaves_30830_stages.is_empty(), "heart={heart} unexpected 30830 stage: {counts:?}");
            assert!(leaves_arrows.is_empty(), "heart={heart} unexpected 30830 arrow: {counts:?}");
            assert_eq!(leaves_hits.len(), 2, "heart={heart} server results counted separately");
            assert!(outbound_leaves >= 2, "heart={heart} expected outbound 30800 requests for both casts");
            assert_eq!(shuriken_stages, vec![210112, 210113, 210151]);
        }
    }

    // No-reset and wrong-ID (30800-only) reset must never invent a second 30840 cast.
    for mode in [ResetMode::None, ResetMode::WrongSkillId] {
        let Some(counts) = run_full_rotation(150731, mode) else { return; };
        let leaves_stages: Vec<_> = counts
            .client_stages
            .iter()
            .filter(|(_, s, _)| *s == 30840)
            .collect();
        let leaves_hits: Vec<_> = counts
            .server_skill_results
            .iter()
            .filter(|(_, s)| *s == 30840)
            .collect();
        let second_leaves_sends: Vec<_> = counts
            .outbound_starts
            .iter()
            .filter(|(t, s, _)| *s == 30800 && *t >= SECOND_SHURIKEN)
            .collect();
        assert_eq!(leaves_stages.len(), 1, "must not invent a second 30840 stage");
        assert_eq!(leaves_hits.len(), 1);
        assert!(
            second_leaves_sends.is_empty(),
            "held Leaves must not send without 30840 cooldown clearing: {second_leaves_sends:?}"
        );
        assert!(
            counts.client_cannot.iter().any(|(t, s)| *s == 30800 && *t > SECOND_SHURIKEN + 85),
            "expired held Leaves must release client lock via S_CANNOT_START_SKILL"
        );
    }
}

#[test]
fn chained_leaves_under_harmony_redirects_30830_to_30840_with_or_without_arrow_continuation() {
    for with_continuation in [false, true] {
        let Some((mut rig, graph)) = ninja_harmony() else { return; };
        let mut counts = TraceCounts::default();
        seed_inner_harmony(&mut rig, &mut counts);

        // Start Harmonious Burning Heart (150731), WITHOUT 10154352 marker active.
        feed_client_start(&mut rig, 800, 150700, false, &mut counts);
        advance_to(&mut rig, 820, &mut counts);
        assert!(!rig.host.kernel.effects.has_abnormality(10154352, false));

        // Pressing 30800 BEFORE Heart's pending window must still fail (-5).
        let req = Request {
            by_grant: false,
            press: None,
            original: Some(30800),
        };
        advance_to(&mut rig, 1000, &mut counts);
        let (early_plan, early_res) = rig
            .host
            .evaluate(|e| {
                let p = e.new_skill(30800, req)?;
                let r = e.can_cast_plan(&p, req)?;
                Ok((p, r))
            })
            .unwrap();
        assert!(early_plan.has("failed") && early_res == Some(-5));

        // Without Boomerang Shuriken's 10154352 marker (only Inner Harmony 10154480),
        // chaining 30800 off Burning Heart resolves to ordinary 30830 (matching live
        // server captures ihbs.txt:18 and bhbs.txt:3,39) and must NOT invent 30840.
        advance_to(&mut rig, 1650, &mut counts);
        let plan_without_marker = rig
            .host
            .evaluate(|e| e.new_skill(30800, req))
            .unwrap();
        assert_eq!(plan_without_marker.skill, Some(30830));

        // Once Boomerang Shuriken's 10154352 marker IS active, pressing 30800 inside
        // Heart's pending window resolves directly to 30840 without emitting a 30830 arrow.
        feed_server_buff(&mut rig, 1655, 10154352, 1000, &mut counts);
        feed_client_start(&mut rig, 1670, 30800, false, &mut counts);
        advance_to(&mut rig, 1680, &mut counts);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 30840);
        assert!(
            counts.client_arrows.is_empty(),
            "Must not emit S_CONNECT_SKILL_ARROW(30830): {:?}",
            counts.client_arrows
        );
        assert!(
            rig.host.kernel.tables.arrow(30830).is_none(),
            "Must not cache a 30830 arrow when 10154352 selects 30840"
        );

        if with_continuation {
            // Even if a stray client continuation for 30830 arrives 23ms later,
            // it must never emit a 30830 stage or put 30830 on cooldown.
            feed_client_start(&mut rig, 1693, 30830, true, &mut counts);
            advance_to(&mut rig, 1850, &mut counts);
        }

        assert!(
            !counts.client_stages.iter().any(|(_, s, _)| *s == 30830),
            "30830 stage must never appear: {:?}",
            counts.client_stages
        );
        assert_eq!(
            counts.client_stages.iter().filter(|(_, s, _)| *s == 30840).count(),
            1
        );
        assert!(
            !rig.host.kernel.core.is_on_cooldown(30830, None).unwrap(),
            "30830 must not get a predicted cooldown"
        );
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn unpredicted_server_30840_reconciles_once_suppresses_duplicates_and_protects_newer_skills() {
    // 1. Unpredicted sent Leaves request -> server accepts 30840 -> show once, suppress duplicate, forward end.
    {
        let Some((mut rig, graph)) = ninja_harmony() else { return; };
        let mut counts = TraceCounts::default();
        seed_inner_harmony(&mut rig, &mut counts);

        // Start 150731 and press 30800 before pending window -> sent once to server, locally -5 (unpredicted).
        feed_client_start(&mut rig, 800, 150700, false, &mut counts);
        advance_to(&mut rig, 820, &mut counts);
        let heart_id = rig.host.kernel.core.action_snap().last_stage_id;
        feed_client_start(&mut rig, 1000, 30800, false, &mut counts);
        advance_to(&mut rig, 1020, &mut counts);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, heart_id);
        assert!(counts.outbound_starts.iter().any(|(_, s, _)| *s == 30800));
        assert!(!counts.client_stages.iter().any(|(_, s, _)| *s == 30840));

        // Server accepts 30840 (stage id 93): must forward ONCE and end prior Heart visual.
        assert!(feed_server_stage(&mut rig, 1180, 30840, 93, 0, 2.25, &mut counts));
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, 93);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 30840);
        // Duplicate server stage confirmation must be suppressed.
        assert!(!feed_server_stage(&mut rig, 1190, 30840, 93, 0, 2.25, &mut counts));
        assert_eq!(
            counts.client_stages.iter().filter(|(_, s, _)| *s == 30840).count(),
            1
        );
        // Matching server end passes through cleanly, and stage cannot resurrect after end.
        assert!(feed_server_end(&mut rig, 1780, 30840, 93, 0, &mut counts));
        assert!(!rig.host.kernel.core.action_snap().in_action);
        assert!(!feed_server_stage(&mut rig, 1790, 30840, 93, 0, 2.25, &mut counts));
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 2. Newer local skill started before server 30840 stage arrives -> must NOT interrupt newer skill.
    {
        let Some((mut rig, graph)) = ninja_harmony() else { return; };
        let mut counts = TraceCounts::default();
        seed_inner_harmony(&mut rig, &mut counts);

        feed_client_start(&mut rig, 800, 150700, false, &mut counts);
        advance_to(&mut rig, 820, &mut counts);
        feed_client_start(&mut rig, 1000, 30800, false, &mut counts);
        advance_to(&mut rig, 1020, &mut counts);

        // Newer skill (Harmonious Fire Avalanche 80251) starts locally before server 30840 arrives.
        advance_to(&mut rig, 1050, &mut counts);
        graph
            .emulator
            .advance(&mut rig.dispatch, 80251, false, Some(0))
            .unwrap();
        drain_emitted(&mut rig, &mut counts);
        let newer_id = rig.host.kernel.core.action_snap().last_stage_id;

        assert!(!feed_server_stage(&mut rig, 1180, 30840, 93, 0, 2.25, &mut counts));
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, newer_id);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 80251);
        assert!(!feed_server_end(&mut rig, 1780, 30840, 93, 0, &mut counts));
        assert!(rig.host.kernel.core.action_snap().in_action);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, newer_id);
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 3. Reconciled 30840 followed by a newer local skill -> late S_ACTION_END(30840) must NOT stop newer skill.
    {
        let Some((mut rig, graph)) = ninja_harmony() else { return; };
        let mut counts = TraceCounts::default();
        seed_inner_harmony(&mut rig, &mut counts);

        feed_client_start(&mut rig, 800, 150700, false, &mut counts);
        advance_to(&mut rig, 820, &mut counts);
        feed_client_start(&mut rig, 1000, 30800, false, &mut counts);
        advance_to(&mut rig, 1020, &mut counts);
        assert!(feed_server_stage(&mut rig, 1180, 30840, 93, 0, 2.25, &mut counts));

        // Player chains into 80251 locally.
        advance_to(&mut rig, 1450, &mut counts);
        graph
            .emulator
            .advance(&mut rig.dispatch, 80251, false, Some(0))
            .unwrap();
        drain_emitted(&mut rig, &mut counts);
        let newer_id = rig.host.kernel.core.action_snap().last_stage_id;

        assert!(!feed_server_end(&mut rig, 1780, 30840, 93, 9, &mut counts));
        assert!(rig.host.kernel.core.action_snap().in_action);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, newer_id);
        graph.close(&mut rig.dispatch).unwrap();
    }

    // 4. Already predicted 30840 chained into 80251 before server 30840 arrives -> must NOT replay 30840.
    {
        let Some((mut rig, graph)) = ninja_harmony() else { return; };
        let mut counts = TraceCounts::default();
        seed_inner_harmony(&mut rig, &mut counts);
        feed_server_buff(&mut rig, 800, 10154352, 1000, &mut counts);
        feed_client_start(&mut rig, 820, 30800, false, &mut counts);
        advance_to(&mut rig, 840, &mut counts);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 30840);

        advance_to(&mut rig, 1050, &mut counts);
        graph
            .emulator
            .advance(&mut rig.dispatch, 80251, false, Some(0))
            .unwrap();
        drain_emitted(&mut rig, &mut counts);
        let newer_id = rig.host.kernel.core.action_snap().last_stage_id;

        assert!(!feed_server_stage(&mut rig, 1060, 30840, 93, 0, 2.25, &mut counts));
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_id, newer_id);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 80251);
        graph.close(&mut rig.dispatch).unwrap();
    }
}

#[test]
fn early_leaves_cancels_on_different_input_interruption_death_or_server_acceptance() {
    #[derive(Clone, Copy)]
    enum CancelKind {
        DifferentInput,
        CancelPacket,
        ReactionInterrupt,
        Death,
        ServerAccepted,
    }

    for kind in [
        CancelKind::DifferentInput,
        CancelKind::CancelPacket,
        CancelKind::ReactionInterrupt,
        CancelKind::Death,
        CancelKind::ServerAccepted,
    ] {
        let Some((mut rig, graph)) = ninja_harmony() else { return; };
        let mut counts = TraceCounts::default();
        seed_inner_harmony(&mut rig, &mut counts);
        feed_server_buff(&mut rig, 780, 10154350, 5000, &mut counts);
        feed_server_cd(&mut rig, 790, 30840, 12000, &mut counts);

        // Start 2nd Harmony Shuriken (210113).
        feed_client_start(&mut rig, 800, 210100, false, &mut counts);
        advance_to(&mut rig, 820, &mut counts);
        assert_eq!(rig.host.kernel.core.action_snap().last_stage_skill, 210113);

        // Early Leaves pressed twice while 30840 is on cooldown: held once, zero sends.
        feed_client_start(&mut rig, 885, 30800, false, &mut counts);
        feed_client_start(&mut rig, 900, 30800, false, &mut counts);
        assert!(counts.outbound_starts.iter().all(|(_, s, _)| *s != 30800));

        match kind {
            CancelKind::DifferentInput => {
                feed_client_start(&mut rig, 950, 80200, false, &mut counts);
            }
            CancelKind::CancelPacket => {
                advance_to(&mut rig, 950, &mut counts);
                rig.packet("C_CANCEL_SKILL", json!({"skill": 210113, "type": 1}), false);
                drain_emitted(&mut rig, &mut counts);
            }
            CancelKind::ReactionInterrupt => {
                advance_to(&mut rig, 950, &mut counts);
                rig.packet(
                    "S_EACH_SKILL_RESULT",
                    json!({
                        "source": 222, "owner": 0, "target": 111, "templateId": 1000,
                        "skill": {"id": 1101, "type": 1, "npc": true, "huntingZoneId": 1},
                        "targeting": 0, "area": 0, "id": 900, "time": 0, "value": 100,
                        "type": 1, "noctEffect": 0, "crit": false, "stackExplode": false,
                        "superArmor": false, "superArmorId": 0, "hitCylinderId": 0,
                        "damageType": 1,
                        "reaction": {
                            "enable": true, "push": false, "air": false, "airChain": false,
                            "loc": loc_json(), "w": 1.0, "skill": {"id": 40100, "type": 2},
                            "stage": 0, "id": 700,
                            "animSeq": [{"duration": 1000, "xyRate": 1.0, "zRate": 1.0, "distance": 0.0}]
                        }
                    }),
                    false,
                );
                drain_emitted(&mut rig, &mut counts);
            }
            CancelKind::Death => {
                advance_to(&mut rig, 950, &mut counts);
                rig.packet(
                    "S_CREATURE_LIFE",
                    json!({"gameId": 111, "loc": loc_json(), "alive": false}),
                    false,
                );
                drain_emitted(&mut rig, &mut counts);
            }
            CancelKind::ServerAccepted => {
                // Server already accepted 30840 -> clears held Leaves so later reset never resends.
                feed_server_stage(&mut rig, 950, 30840, 99, 0, 2.25, &mut counts);
            }
        }

        // Now a 30840 cooldown reset arrives: must NOT send or cast 30800/30840.
        feed_server_cd(&mut rig, 1050, 30840, 0, &mut counts);
        advance_to(&mut rig, 1150, &mut counts);
        assert!(
            counts.outbound_starts.iter().all(|(_, s, _)| *s != 30800),
            "Cancelled/accepted early Leaves must never send 30800 after reset: {:?}",
            counts.outbound_starts
        );
        assert!(
            counts.client_stages.iter().all(|(_, s, _)| *s != 30840),
            "Cancelled early Leaves must not start 30840 after reset: {:?}",
            counts.client_stages
        );

        graph.close(&mut rig.dispatch).unwrap();
    }
}

fn ihbs_setup(second: bool, seed: u32) -> Option<(Rig, Arc<Graph>, TraceCounts)> {
    let (mut r, g) = ninja_harmony()?;
    let mut c = TraceCounts::default();
    r.host.kernel.settings.mutate(|settings| {
        settings["debug"] = json!(true);
    });
    seed_inner_harmony(&mut r, &mut c);
    r.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({
            "hp": 100, "maxHp": 100, "mp": 5000, "maxMp": 5000,
            "stamina": 5000, "attackSpeed": 100, "attackSpeedBonus": 105
        }),
        false,
    );
    r.host
        .kernel
        .ping
        .set_values(169.0, if second { 2.0 } else { 82.0 });
    if seed != 0 {
        feed_server_cd(&mut r, 800, seed, 12112, &mut c);
    }
    if second {
        feed_server_buff(&mut r, 820, 10154350, 5000, &mut c);
        feed_server_cd(&mut r, 850, 30800, 0, &mut c);
        feed_server_cd(&mut r, 850, 30830, 0, &mut c);
    }
    advance_to(&mut r, 1000, &mut c);
    let tier = if second { 210113 } else { 210112 };
    g.emulator
        .advance(&mut r.dispatch, tier, false, Some(0))
        .unwrap();
    pump_at(&mut r, 1000, &mut c);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, tier);
    assert!((r.host.kernel.core.action_snap().speed_real - 2.05).abs() < 1e-6);
    feed_server_stage(
        &mut r,
        if second { 1169 } else { 1019 },
        tier,
        952,
        0,
        2.05,
        &mut c,
    );
    let b = if second { 1195 } else { 1042 };
    if second {
        feed_server_unbuff(&mut r, 1194, 10154350, &mut c);
    }
    feed_server_buff(
        &mut r,
        b,
        if second { 10154351 } else { 10154350 },
        5000,
        &mut c,
    );
    feed_server_buff(&mut r, b, 10154460, 5000, &mut c);
    feed_server_buff(&mut r, b, 10154352, 1000, &mut c);
    if !second {
        feed_server_cd(&mut r, 1295, 30800, 0, &mut c);
        feed_server_cd(&mut r, 1295, 30830, 0, &mut c);
    }
    Some((r, g, TraceCounts::default()))
}

fn ihbs_attempt(r: &mut Rig, c: &mut TraceCounts, t: u64, moving: bool) {
    advance_to(r, t, c);
    let input = json!({
        "skill": 30800,
        "loc": loc_json(),
        "w": 1.0,
        "dest": dest_json(),
        "moving": moving,
        "continue": false
    });
    if r.packet("C_START_SKILL", input, false).is_some() {
        c.outbound_starts.push((t, 30800, false));
    }
    pump_at(r, t, c);
}

fn ihbs_starts(c: &TraceCounts) -> Vec<u64> {
    c.outbound_starts
        .iter()
        .filter(|(_, s, _)| *s == 30800)
        .map(|(t, _, _)| *t - 1000)
        .collect()
}

fn ihbs_stages(c: &TraceCounts) -> Vec<u64> {
    c.client_stages
        .iter()
        .filter(|(_, s, _)| *s == 30840)
        .map(|(t, _, _)| *t - 1000)
        .collect()
}

#[test]
fn ihbs_paired_reset_before_press_relays_once_without_prediction() {
    let Some((mut r, g, mut c)) = ihbs_setup(false, 30840) else { return; };
    ihbs_attempt(&mut r, &mut c, 1302, false);
    feed_server_end(&mut r, 1495, 210112, 952, 0, &mut c);
    ihbs_attempt(&mut r, &mut c, 1507, false);
    ihbs_attempt(&mut r, &mut c, 1713, false);
    feed_server_unbuff(&mut r, 2059, 10154352, &mut c);
    advance_to(&mut r, 2180, &mut c);

    assert_eq!(ihbs_starts(&c), vec![372]);
    assert!(ihbs_stages(&c).is_empty());
    assert!(!c.client_cannot.iter().any(|(_, s)| *s == 30800));
    assert!(r
        .host
        .kernel
        .core
        .is_on_cooldown(30840, Some(30800))
        .unwrap());

    let leaves_logs: Vec<_> = g
        .emulator
        .helpers_for_graph()
        .unwrap()
        .log
        .lines()
        .into_iter()
        .filter(|line| line.contains("[LEAVES_HARMONY]"))
        .collect();
    assert!(
        leaves_logs.iter().any(|l| {
            l.contains("decision:sent_conflict")
                && l.contains("req:30800 resolved:30840")
                && l.contains("serverId:952")
                && l.contains("cd30800:0(real:decrease)")
                && l.contains("cd30830:0(real:decrease)")
                && l.contains("(real:start)")
        }),
        "Expected structured sent_conflict log with provenance, got: {leaves_logs:?}"
    );
    assert!(
        leaves_logs.iter().any(|l| l.contains("decision:merged_relayed")),
        "Expected coalesced repeat log, got: {leaves_logs:?}"
    );
    assert!(
        leaves_logs.iter().any(|l| l.contains("decision:expired_relayed")),
        "Expected relayed timeout cleanup log, got: {leaves_logs:?}"
    );

    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn ihbs_local_end_then_server_end_preserves_owner_and_reconciles_once() {
    let Some((mut r, g, mut c)) = ihbs_setup(true, 30840) else { return; };
    ihbs_attempt(&mut r, &mut c, 1297, true);
    ihbs_attempt(&mut r, &mut c, 1504, false);
    assert!(feed_server_end(&mut r, 1648, 210113, 952, 0, &mut c));
    ihbs_attempt(&mut r, &mut c, 1709, false);
    ihbs_attempt(&mut r, &mut c, 1720, false);

    let forwarded = feed_server_stage(&mut r, 1880, 30840, 953, 0, 2.05, &mut c);
    assert!(forwarded);
    // Late server rejection after acceptance must not cancel the accepted 30840 stage.
    advance_to(&mut r, 1890, &mut c);
    r.packet("S_CANNOT_START_SKILL", json!({"skill": 30800}), false);
    assert!(r.host.kernel.core.action_snap().in_action);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 30840);

    feed_server_cd(&mut r, 2023, 30840, 12112, &mut c);
    let end_forwarded = feed_server_end(&mut r, 2539, 30840, 953, 0, &mut c);
    assert!(end_forwarded);

    assert_eq!(ihbs_starts(&c), vec![297]);
    assert_eq!(ihbs_stages(&c), vec![880]);
    assert!(!c.client_cannot.iter().any(|(_, s)| *s == 30800));
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn ihbs_exact_reset_or_no_carried_cd_still_predicts_normally() {
    for seed in [0, 30830, 30840] {
        let Some((mut r, g, mut c)) = ihbs_setup(false, seed) else { return; };
        if seed == 30840 {
            feed_server_cd(&mut r, 1296, 30840, 0, &mut c);
        }
        ihbs_attempt(&mut r, &mut c, 1302, false);
        advance_to(&mut r, 1390, &mut c);
        assert!(!ihbs_starts(&c).is_empty(), "seed={seed}");
        assert_eq!(ihbs_stages(&c).len(), 1, "seed={seed}");
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn ihbs_exact_reset_after_conflict_relay_never_resends() {
    let Some((mut r, g, mut c)) = ihbs_setup(false, 30840) else { return; };
    ihbs_attempt(&mut r, &mut c, 1302, false);
    feed_server_cd(&mut r, 1430, 30840, 0, &mut c);
    advance_to(&mut r, 1435, &mut c);

    assert_eq!(ihbs_starts(&c), vec![372]);
    assert!(ihbs_stages(&c).is_empty());
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn ihbs_two_window_same_session_replay_relays_once_per_window() {
    let Some((mut r, g, mut c)) = ihbs_setup(false, 30840) else { return; };
    let clock = |stamp: u64| stamp - 55854 + 1000;

    ihbs_attempt(&mut r, &mut c, clock(56156), false);
    feed_server_end(&mut r, clock(56349), 210112, 952, 0, &mut c);
    for t in [56361, 56567] {
        ihbs_attempt(&mut r, &mut c, clock(t), false);
    }
    feed_server_unbuff(&mut r, clock(56913), 10154352, &mut c);
    advance_to(&mut r, clock(57553), &mut c);
    r.host.kernel.ping.set_values(169.0, 2.0);
    for id in [
        210100, 210111, 210112, 210113, 210115, 210116, 210117, 210118, 210150, 210151,
    ] {
        r.packet(
            "S_START_COOLTIME_SKILL",
            json!({"skill": id, "cooldown": 0}),
            false,
        );
    }
    feed_client_start(&mut r, clock(57561), 210100, false, &mut c);
    assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 210113);
    feed_server_stage(&mut r, clock(57730), 210113, 953, 0, 2.05, &mut c);
    feed_server_unbuff(&mut r, clock(57755), 10154350, &mut c);
    for id in [10154351, 10154460, 10154352] {
        feed_server_buff(
            &mut r,
            clock(57756),
            id,
            if id == 10154352 { 1000 } else { 5000 },
            &mut c,
        );
    }
    for t in [57858, 58065] {
        ihbs_attempt(&mut r, &mut c, clock(t), t == 57858);
    }
    assert!(feed_server_end(&mut r, clock(58209), 210113, 953, 0, &mut c));
    for t in [58270, 58281] {
        ihbs_attempt(&mut r, &mut c, clock(t), false);
    }
    assert!(feed_server_stage(
        &mut r,
        clock(58441),
        30840,
        954,
        0,
        2.05,
        &mut c
    ));
    advance_to(&mut r, clock(58451), &mut c);
    r.packet("S_CANNOT_START_SKILL", json!({"skill": 30800}), false);
    feed_server_cd(&mut r, clock(58584), 30840, 12112, &mut c);
    feed_server_unbuff(&mut r, clock(58771), 10154352, &mut c);
    feed_server_end(&mut r, clock(59100), 30840, 954, 0, &mut c);

    let starts: Vec<_> = ihbs_starts(&c).into_iter().map(|t| t + 55854).collect();
    let stages: Vec<_> = ihbs_stages(&c).into_iter().map(|t| t + 55854).collect();
    let denied: Vec<_> = c
        .client_cannot
        .iter()
        .filter(|(_, s)| *s == 30800)
        .map(|(t, _)| *t - 1000 + 55854)
        .collect();
    assert_eq!(starts, vec![56226, 57858]);
    assert_eq!(stages, vec![58441]);
    assert!(denied.is_empty());
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn ihbs_server_rejection_passes_through_clears_state_and_blocks_stale_pair_resends() {
    let Some((mut r, g, mut c)) = ihbs_setup(false, 30840) else { return; };
    ihbs_attempt(&mut r, &mut c, 1302, false);
    advance_to(&mut r, 1541, &mut c);
    assert_eq!(ihbs_starts(&c), vec![372]);

    let forwarded = r
        .packet("S_CANNOT_START_SKILL", json!({"skill": 30800}), false)
        .is_some();
    assert!(forwarded);

    // Repeating 30800 after the server rejected this paired reset must NOT relay it again.
    ihbs_attempt(&mut r, &mut c, 1560, false);
    advance_to(&mut r, 2300, &mut c);
    assert_eq!(ihbs_starts(&c), vec![372]);
    assert!(ihbs_stages(&c).is_empty());
    assert!(r
        .host
        .kernel
        .core
        .is_on_cooldown(30840, Some(30800))
        .unwrap());
    assert!(
        g.emulator
            .helpers_for_graph()
            .unwrap()
            .log
            .lines()
            .iter()
            .any(|l| l.contains("[LEAVES_HARMONY]") && l.contains("decision:rejected"))
    );
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn ihbs_newer_authoritative_cooldown_blocks_conflict_relay() {
    let Some((mut r, g, mut c)) = ihbs_setup(false, 30840) else { return; };
    feed_server_cd(&mut r, 1298, 30840, 12112, &mut c);
    ihbs_attempt(&mut r, &mut c, 1302, false);
    advance_to(&mut r, 2200, &mut c);

    assert!(ihbs_starts(&c).is_empty());
    assert!(ihbs_stages(&c).is_empty());
    assert!(r
        .host
        .kernel
        .core
        .is_on_cooldown(30840, Some(30800))
        .unwrap());
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn ihbs_conflicting_pair_arriving_while_held_relays_once_on_second_reset() {
    let Some((mut r, g)) = ninja_harmony() else { return; };
    let mut c = TraceCounts::default();
    seed_inner_harmony(&mut r, &mut c);
    r.packet(
        "S_PLAYER_STAT_UPDATE",
        json!({
            "hp": 100, "maxHp": 100, "mp": 5000, "maxMp": 5000,
            "stamina": 5000, "attackSpeed": 100, "attackSpeedBonus": 105
        }),
        false,
    );
    r.host.kernel.ping.set_values(169.0, 2.0);
    feed_server_cd(&mut r, 800, 30840, 12112, &mut c);
    advance_to(&mut r, 1000, &mut c);
    g.emulator
        .advance(&mut r.dispatch, 210112, false, Some(0))
        .unwrap();
    pump_at(&mut r, 1000, &mut c);
    feed_server_stage(&mut r, 1019, 210112, 952, 0, 2.05, &mut c);
    feed_server_buff(&mut r, 1042, 10154350, 5000, &mut c);
    feed_server_buff(&mut r, 1042, 10154460, 5000, &mut c);
    feed_server_buff(&mut r, 1042, 10154352, 1000, &mut c);
    c = TraceCounts::default();

    // Press BEFORE any reset arrives: must hold with zero sends.
    ihbs_attempt(&mut r, &mut c, 1300, false);
    assert!(ihbs_starts(&c).is_empty());

    // Lone 30800 reset must NOT release.
    feed_server_cd(&mut r, 1340, 30800, 0, &mut c);
    assert!(ihbs_starts(&c).is_empty());

    // Paired 30830 reset arrives: must relay ONCE without prediction.
    feed_server_cd(&mut r, 1342, 30830, 0, &mut c);
    assert_eq!(ihbs_starts(&c), vec![342]);
    assert!(ihbs_stages(&c).is_empty());

    // Exact 30840 reset afterwards must NOT resend.
    feed_server_cd(&mut r, 1400, 30840, 0, &mut c);
    advance_to(&mut r, 1450, &mut c);
    assert_eq!(ihbs_starts(&c), vec![342]);
    g.close(&mut r.dispatch).unwrap();
}

#[test]
fn ihbs_stale_pre_harmony_pair_skipped_legality_and_reset_cleanup() {
    // 1. Paired reset before Inner Harmony (10154480) begins must NOT trigger relay.
    {
        let Some((mut r, g)) = ninja_harmony() else { return; };
        let mut c = TraceCounts::default();
        r.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({
                "hp": 100, "maxHp": 100, "mp": 5000, "maxMp": 5000,
                "stamina": 5000, "attackSpeed": 100, "attackSpeedBonus": 105
            }),
            false,
        );
        r.host.kernel.ping.set_values(169.0, 2.0);
        feed_server_cd(&mut r, 200, 30840, 12112, &mut c);
        feed_server_cd(&mut r, 300, 30800, 0, &mut c);
        feed_server_cd(&mut r, 300, 30830, 0, &mut c);
        // Inner Harmony begins AFTER the stale paired reset.
        feed_server_buff(&mut r, 500, 10154480, 20000, &mut c);
        advance_to(&mut r, 1000, &mut c);
        g.emulator
            .advance(&mut r.dispatch, 210112, false, Some(0))
            .unwrap();
        pump_at(&mut r, 1000, &mut c);
        feed_server_stage(&mut r, 1019, 210112, 952, 0, 2.05, &mut c);
        feed_server_buff(&mut r, 1042, 10154350, 5000, &mut c);
        feed_server_buff(&mut r, 1042, 10154460, 5000, &mut c);
        feed_server_buff(&mut r, 1042, 10154352, 1000, &mut c);
        c = TraceCounts::default();

        ihbs_attempt(&mut r, &mut c, 1302, false);
        advance_to(&mut r, 2200, &mut c);
        assert!(ihbs_starts(&c).is_empty());
        g.close(&mut r.dispatch).unwrap();
    }

    // 2. Non-cooldown legality skipped after evaluate.rs:788 (no weapon / fear) blocks relay.
    for block_fear in [false, true] {
        let Some((mut r, g, mut c)) = ihbs_setup(false, 30840) else { return; };
        if block_fear {
            r.host.kernel.core.fear(111, true);
        } else {
            r.packet(
                "S_ITEMLIST",
                json!({
                    "gameId": 111, "container": 14, "pocket": 0, "size": 12,
                    "first": true, "more": false, "money": 1000, "items": []
                }),
                false,
            );
        }
        ihbs_attempt(&mut r, &mut c, 1302, false);
        advance_to(&mut r, 1500, &mut c);
        assert!(
            ihbs_starts(&c).is_empty(),
            "block_fear={block_fear} must block conflicting relay"
        );
        assert!(
            c.client_cannot.iter().any(|(_, s)| *s == 30800),
            "block_fear={block_fear} should report local failure immediately"
        );
        g.close(&mut r.dispatch).unwrap();
    }

    // 3. Abnormal server end (type != 0), map change (S_LOAD_TOPO), character switch
    //    (S_RETURN_TO_LOBBY), and PR disable clear pending state cleanly.
    for mode in ["server_interrupt", "map_change", "character_switch", "disable"] {
        let Some((mut r, g)) = ninja_harmony() else { return; };
        let mut c = TraceCounts::default();
        seed_inner_harmony(&mut r, &mut c);
        r.host.kernel.ping.set_values(169.0, 2.0);
        feed_server_cd(&mut r, 800, 30840, 12112, &mut c);
        advance_to(&mut r, 1000, &mut c);
        g.emulator
            .advance(&mut r.dispatch, 210112, false, Some(0))
            .unwrap();
        pump_at(&mut r, 1000, &mut c);
        feed_server_stage(&mut r, 1019, 210112, 952, 0, 2.25, &mut c);
        feed_server_buff(&mut r, 1042, 10154350, 5000, &mut c);
        feed_server_buff(&mut r, 1042, 10154460, 5000, &mut c);
        feed_server_buff(&mut r, 1042, 10154352, 1000, &mut c);
        c = TraceCounts::default();

        ihbs_attempt(&mut r, &mut c, 1300, false);
        assert!(ihbs_starts(&c).is_empty());

        match mode {
            "map_change" => {
                advance_to(&mut r, 1330, &mut c);
                r.packet(
                    "S_LOAD_TOPO",
                    json!({"zone": 7005, "loc": loc_json(), "quick": false}),
                    false,
                );
                drain_emitted(&mut r, &mut c);
            }
            "character_switch" => {
                advance_to(&mut r, 1330, &mut c);
                r.packet("S_RETURN_TO_LOBBY", json!({}), false);
                drain_emitted(&mut r, &mut c);
            }
            "disable" => {
                advance_to(&mut r, 1330, &mut c);
                r.host.kernel.settings.mutate(|settings| {
                    settings["enabled"] = json!(false);
                });
            }
            _ => {
                // Abnormal server S_ACTION_END (type: 9 interrupt) on owner server ID.
                feed_server_end(&mut r, 1330, 210112, 952, 9, &mut c);
            }
        }

        // Subsequent paired reset must NOT send after interrupt / reset / disable.
        feed_server_cd(&mut r, 1350, 30800, 0, &mut c);
        feed_server_cd(&mut r, 1350, 30830, 0, &mut c);
        feed_server_cd(&mut r, 1360, 30840, 0, &mut c);
        advance_to(&mut r, 1500, &mut c);
        assert!(
            ihbs_starts(&c).is_empty(),
            "mode={mode} must clear held Leaves"
        );
        g.close(&mut r.dispatch).unwrap();
    }
}

#[test]
fn bhbs_fake_30840_cooldown_reaped_and_210116_to_210112_tier_matches() {
    // 1. Reproduce bhbs.txt: predicted 30840 triggers fake 20000ms cooldown while
    //    server actually casts 30800 (12112ms CD) and later resets only 30800 to 0.
    //    finish_reset must reap the unconfirmed fake 30840 cooldown so 30840 casts
    //    cleanly after 2nd Shuriken (210113) instead of hitting fake:start -12.
    {
        let Some((mut r, g)) = ninja_harmony() else { return; };
        let mut c = TraceCounts::default();
        seed_inner_harmony(&mut r, &mut c);
        r.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({
                "hp": 100, "maxHp": 100, "mp": 5000, "maxMp": 5000,
                "stamina": 5000, "attackSpeed": 100, "attackSpeedBonus": 105
            }),
            false,
        );
        r.host.kernel.ping.set_values(160.0, 10.0);

        // Predicted 30840 starts locally at t=1000; cooldown delay 309/2.05 ≈ 151ms -> fake 30840:20000 at ~1151.
        advance_to(&mut r, 1000, &mut c);
        g.emulator
            .advance(&mut r.dispatch, 30840, false, Some(0))
            .unwrap();
        pump_at(&mut r, 1000, &mut c);
        advance_to(&mut r, 1152, &mut c);
        assert!(r.host.kernel.core.is_on_cooldown(30840, None).unwrap());
        assert!(r.host.kernel.core.cooldown_snap(30840, false).unwrap().fake);

        // Server actually ran 30800 (line 3) and sent real 30800:12112 (line 17).
        feed_server_stage(&mut r, 1155, 30800, 900, 0, 2.05, &mut c);
        feed_server_cd(&mut r, 1249, 30800, 12112, &mut c);

        // Chained 1st Shuriken: local 210116 -> server confirms 210112 (lines 27, 45).
        feed_client_start(&mut r, 1274, 210100, false, &mut c);
        feed_server_end(&mut r, 1374, 30800, 900, 4, &mut c);
        feed_server_stage(&mut r, 1426, 210112, 901, 0, 2.05, &mut c);
        feed_server_buff(&mut r, 1452, 10154350, 5000, &mut c);
        feed_server_buff(&mut r, 1452, 10154460, 5000, &mut c);
        feed_server_buff(&mut r, 1455, 10154352, 1000, &mut c);

        // By t=1500 (past packet_buffer after 1151), finish_reset must have reaped fake 30840
        // while keeping real server 30800 cooldown intact.
        advance_to(&mut r, 1500, &mut c);
        assert!(
            !r.host.kernel.core.is_on_cooldown(30840, None).unwrap(),
            "Unconfirmed fake 30840 cooldown must be reaped after server sent only 30800 CD"
        );
        assert!(
            r.host.kernel.core.is_on_cooldown(30800, None).unwrap(),
            "Real 30800 cooldown must remain active until server resets it"
        );

        // Server resets only 30800 to 0 (line 91), then 2nd Shuriken 210113 fires (line 226).
        feed_server_cd(&mut r, 1707, 30800, 0, &mut c);
        feed_server_end(&mut r, 1850, 210112, 901, 0, &mut c);
        advance_to(&mut r, 3200, &mut c);
        for id in [
            210100, 210111, 210112, 210113, 210115, 210116, 210117, 210118, 210150, 210151,
        ] {
            r.packet(
                "S_START_COOLTIME_SKILL",
                json!({"skill": id, "cooldown": 0}),
                false,
            );
        }
        c = TraceCounts::default();

        feed_client_start(&mut r, 3315, 210100, false, &mut c);
        assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 210113);
        feed_server_stage(&mut r, 3472, 210113, 902, 0, 2.05, &mut c);
        feed_server_unbuff(&mut r, 3499, 10154350, &mut c);
        feed_server_buff(&mut r, 3500, 10154351, 5000, &mut c);
        feed_server_buff(&mut r, 3500, 10154460, 5000, &mut c);
        feed_server_buff(&mut r, 3500, 10154352, 1000, &mut c);

        // Pressing 30800 during 210113 (line 259): must predict and send 30840 immediately!
        ihbs_attempt(&mut r, &mut c, 3610, false);
        advance_to(&mut r, 3625, &mut c);
        assert!(
            c.outbound_starts.iter().any(|(_, s, _)| *s == 30800),
            "Leaves must be sent immediately after 2nd Shuriken"
        );
        assert_eq!(
            c.client_stages.iter().filter(|(_, s, _)| *s == 30840).count(),
            1,
            "Leaves must predict 30840 cleanly without zombie fake cooldown"
        );
        assert!(!c.client_cannot.iter().any(|(_, s)| *s == 30800));
        g.close(&mut r.dispatch).unwrap();
    }

    // 2. Verify local 210116 / server 210112 tier matching AND fake-only 30840 defense-in-depth
    //    when a press arrives while an unconfirmed fake 30840 entry is still present and only
    //    30800 was reset by the server (cd30830:none).
    {
        let Some((mut r, g)) = ninja_harmony() else { return; };
        let mut c = TraceCounts::default();
        seed_inner_harmony(&mut r, &mut c);
        r.packet(
            "S_PLAYER_STAT_UPDATE",
            json!({
                "hp": 100, "maxHp": 100, "mp": 5000, "maxMp": 5000,
                "stamina": 5000, "attackSpeed": 100, "attackSpeedBonus": 105
            }),
            false,
        );
        r.host.kernel.ping.set_values(160.0, 2.0);

        // Fake-only 30840 cooldown (never confirmed by server) + real 30800 reset (no 30830).
        advance_to(&mut r, 800, &mut c);
        r.packet(
            "S_START_COOLTIME_SKILL",
            json!({"skill": 30840, "cooldown": 20000}),
            true,
        );
        feed_server_cd(&mut r, 850, 30800, 0, &mut c);

        // Local chained 1st Harmony Shuriken (210116), confirmed by server as 210112!
        advance_to(&mut r, 1000, &mut c);
        g.emulator
            .advance(&mut r.dispatch, 210116, false, Some(0))
            .unwrap();
        pump_at(&mut r, 1000, &mut c);
        assert_eq!(r.host.kernel.core.action_snap().last_stage_skill, 210116);
        feed_server_stage(&mut r, 1120, 210112, 952, 0, 2.05, &mut c);
        feed_server_buff(&mut r, 1140, 10154350, 5000, &mut c);
        feed_server_buff(&mut r, 1140, 10154460, 5000, &mut c);
        feed_server_buff(&mut r, 1140, 10154352, 1000, &mut c);
        c = TraceCounts::default();

        // Press 30800 inside 210116 pending window: must match server 210112 tier and relay once!
        ihbs_attempt(&mut r, &mut c, 1300, false);
        assert_eq!(ihbs_starts(&c), vec![300]);
        assert!(ihbs_stages(&c).is_empty());
        assert!(!c.client_cannot.iter().any(|(_, s)| *s == 30800));
        g.close(&mut r.dispatch).unwrap();
    }
}
