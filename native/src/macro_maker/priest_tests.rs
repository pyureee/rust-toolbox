use super::*;

fn state() -> View {
    View {
        now: 10000,
        me: 1,

        mana: 1000.,
        aspd: 1.,
        chain: false,
        edict: false,
    }
}
fn req(id: u32) -> Value {
    json!({"skill":{"id":id,"type":1},"loc":{"x":1,"y":2,"z":3},"w":1.0,"continue":false})
}
fn stage(p: &mut Priest, v: &View, id: u32, skill: u32, fake: bool) {
    p.observe(
        "S_ACTION_STAGE",
        json!({"gameId":1,"id":id,"stage":0,"skill":{"id":skill},"speed":1.25}),
        fake,
        v,
    );
}
fn end(p: &mut Priest, v: &View, id: u32, reason: u32, fake: bool) {
    p.observe(
        "S_ACTION_END",
        json!({"gameId":1,"id":id,"type":reason}),
        fake,
        v,
    );
}
fn cd(p: &mut Priest, v: &View, id: u32, ms: u64, fake: bool) {
    p.observe(
        "S_START_COOLTIME_SKILL",
        json!({"skill":{"id":id},"cooldown":ms}),
        fake,
        v,
    );
}
fn poll(p: &mut Priest, v: &View) -> Vec<(&'static str, Value)> {
    let mut out = Output::default();
    p.tick(v, &mut out);
    out.send
}
fn cast(p: &mut Priest, v: &View, id: u32) -> Output {
    p.observe(START, req(id), false, v)
}

#[test]
fn recorded_focus_release_decisions() {
    // Reduced to timing, skill, local/server flag and per-case action index.
    type Row = (u64, String, u32, bool, u32, u32, bool);
    let data: Vec<(bool, Vec<Row>)> =
        serde_json::from_str(include_str!("../../tests/fixtures/priest-focus-cases.json")).unwrap();
    let mut counts = [0usize; 2];
    for (i, (drop, rows)) in data.into_iter().enumerate() {
        let mut v = state();
        let mut p = Priest::default();
        let mut result = false;
        for (ms, name, sk, fake, id, reason, cont) in rows {
            v.now = 10000 + ms;
            match name.as_str() {
                "stage" => stage(&mut p, &v, id, sk, fake),
                "end" => end(&mut p, &v, id, reason, fake),
                START => {
                    let mut e = req(sk);
                    e["continue"] = json!(cont);
                    result = p.observe(START, e, false, &v).stop
                }
                _ => panic!(),
            }
        }
        assert_eq!(result, drop, "case {i}");
        counts[result as usize] += 1;
    }
    assert_eq!(counts, [243, 12]);
}
#[test]
fn focus_reset_expiry_and_priority() {
    for (age, new_target, should_hold) in [
        (0, false, true),
        (149, false, true),
        (150, false, false),
        (10, true, false),
    ] {
        let mut p = Priest::default();
        let mut v = state();
        stage(&mut p, &v, 1, 193000, true);
        end(&mut p, &v, 1, 6, true);
        assert_eq!(cast(&mut p, &v, 271110).replace, Some(111101));
        stage(&mut p, &v, 2, 111101, true);
        v.now += age;
        if new_target {
            assert!(!cast(&mut p, &v, 193000).stop)
        }
        assert_eq!(cast(&mut p, &v, 193010).stop, should_hold);
        assert_eq!(p.pending.is_some(), should_hold)
    }
}
#[test]
fn blast_pairing_latest_aim_cooldown_and_edict() {
    for main in [161110, 271110] {
        for edict in [false, true] {
            for cd_first in [false, true] {
                let mut p = Priest::default();
                let mut v = state();
                v.edict = edict;
                let first = if edict { 111102 } else { 111101 };
                assert_eq!(cast(&mut p, &v, main).replace, Some(first));
                let mut e = req(main);
                e["w"] = json!(-2.2);
                assert!(p.observe(START, e, false, &v).stop);
                p.observe("C_PLAYER_LOCATION", json!({"loc":{"x":29}}), false, &v);
                stage(&mut p, &v, 1, first, true);
                cd(&mut p, &v, first, 1000, true);
                if cd_first {
                    cd(&mut p, &v, first, 1000, false)
                }
                stage(&mut p, &v, 2, first, false);
                v.now += 319;
                assert!(poll(&mut p, &v).is_empty());
                v.now += 1;
                if !cd_first {
                    assert!(poll(&mut p, &v).is_empty());
                    cd(&mut p, &v, first, 1000, false)
                }
                let sent = poll(&mut p, &v);
                assert_eq!(sent.len(), 1);
                assert_eq!(skill(&sent[0].1), main + if edict { 10 } else { 0 });
                assert_eq!(sent[0].1["w"], -2.2);
                assert_eq!(sent[0].1["loc"]["x"], 29);
                assert!(poll(&mut p, &v).is_empty());
            }
        }
    }
}
#[test]
fn all_logged_sources_defer_blast() {
    for source in SOURCES {
        for id in [161110, 271110] {
            for edict in [false, true] {
                let mut p = Priest::default();
                let mut v = state();
                v.edict = edict;
                stage(&mut p, &v, 1, *source, true);
                stage(&mut p, &v, 2, *source, false);
                assert!(cast(&mut p, &v, id).stop);
                assert!(poll(&mut p, &v).is_empty());
                end(&mut p, &v, 1, 0, true);
                assert!(poll(&mut p, &v).is_empty());
                end(&mut p, &v, 2, 0, false);
                let sent = poll(&mut p, &v);
                assert_eq!(sent.len(), 1);
                assert_eq!(skill(&sent[0].1), if edict { 111102 } else { 111101 });
            }
        }
    }
}
#[test]
fn no_double_precast_or_delayed_dodge() {
    let mut p = Priest::default();
    let mut v = state();
    v.mana = 318.;
    assert_eq!(cast(&mut p, &v, 161110).replace, None);
    v.mana = 1000.;
    v.chain = true;
    assert_eq!(cast(&mut p, &v, 271120).replace, Some(271121));
    v.chain = false;
    for (main, source) in [
        (271110, 401010),
        (271110, 161111),
        (161110, 271111),
        (161110, 111101),
    ] {
        p.reset(true);
        stage(&mut p, &v, 1, source, false);
        assert_eq!(cast(&mut p, &v, main).replace, None);
    }
    for cancel in [380100, 30700, 193000, 261000] {
        p.reset(true);
        assert_eq!(cast(&mut p, &v, 271110).replace, Some(111101));
        assert!(!cast(&mut p, &v, cancel).stop);
        assert!(p.pending.is_none());
    }
    p.reset(true);
    p.learned = Some(0);
    assert_eq!(cast(&mut p, &v, 161110).replace, None);
    p.reset(true);
    cd(&mut p, &v, 161110, 401, false);
    assert_eq!(cast(&mut p, &v, 161110).replace, None);
}
#[test]
fn final_hit_before_shocking_and_vortex_after_main() {
    let mut p = Priest::default();
    let mut v = state();
    cast(&mut p, &v, 271110);
    stage(&mut p, &v, 21, 111101, false);
    cd(&mut p, &v, 111101, 1500, false);
    v.now += 320;
    assert_eq!(skill(&poll(&mut p, &v)[0].1), 271110);
    stage(&mut p, &v, 22, 271111, false);
    assert!(cast(&mut p, &v, 161111).stop);
    for action in [21, 22] {
        p.observe("S_EACH_SKILL_RESULT",json!({"id":action,"skill":{"id":271111},"source":1,"value":10,"type":1,"targeting":0,"time":418}),false,&v);
        let emitted = poll(&mut p, &v);
        if action == 21 {
            assert!(emitted.is_empty())
        } else {
            assert_eq!(skill(&emitted[0].1), 161110)
        }
    }
    stage(&mut p, &v, 23, 161111, false);
    assert!(cast(&mut p, &v, 401010).stop);
    assert!(poll(&mut p, &v).is_empty());
    end(&mut p, &v, 23, 0, false);
    assert_eq!(skill(&poll(&mut p, &v)[0].1), 401010)
}
#[test]
fn energy_waits_for_real_target_result() {
    for from in [401010, 401020, 423120, 423130] {
        for allowed in [true, false] {
            let mut p = Priest::default();
            let v = state();
            stage(&mut p, &v, 1, from, false);
            assert!(cast(&mut p, &v, 350400).stop);
            let mut query = req(350400);
            query["target"] = json!(5);
            assert!(p.observe(LOCK, query.clone(), false, &v).stop);
            let mut release = req(350410);
            release["target"] = json!(5);
            assert!(p.observe(START, release, false, &v).stop);
            assert!(poll(&mut p, &v).is_empty());
            end(&mut p, &v, 1, 0, false);
            assert_eq!(skill(&poll(&mut p, &v)[0].1), 350400);
            stage(&mut p, &v, 2, 350400, true);
            assert!(poll(&mut p, &v).is_empty());
            stage(&mut p, &v, 3, 350400, false);
            assert_eq!(poll(&mut p, &v)[0].0, LOCK);
            assert!(poll(&mut p, &v).is_empty());
            query["success"] = json!(allowed);
            let reply = p.observe("S_CAN_LOCKON_TARGET", query, false, &v);
            assert!(!reply.stop && reply.send.is_empty());
            let out = poll(&mut p, &v);
            assert_eq!(out.len(), 1);
            assert_eq!(out[0].0, if allowed { START } else { REJECT });
            if allowed {
                assert_eq!(skill(&out[0].1), 350410)
            }
        }
    }
}
#[test]
fn divine_charge_obeys_actual_hold() {
    for src in [401010, 401020, 50300] {
        for cancel in [true, false] {
            let mut p = Priest::default();
            let v = state();
            stage(&mut p, &v, 1, src, false);
            let mut e = req(280200);
            e["press"] = json!(true);
            assert!(p.observe(PRESS, e.clone(), false, &v).stop);
            if cancel {
                e["press"] = json!(false);
                assert!(p.observe(PRESS, e, false, &v).stop)
            }
            end(&mut p, &v, 1, 0, false);
            let out = poll(&mut p, &v);
            if cancel {
                assert!(out.is_empty())
            } else {
                assert_eq!(out[0].0, PRESS);
                assert_eq!(out[0].1["press"], true)
            }
        }
    }
}
#[test]
fn timeout_rejection_and_cleanup() {
    let mut p = Priest::default();
    let mut v = state();
    cast(&mut p, &v, 161110);
    p.observe(REJECT, req(111101), false, &v);
    v.chain = true;
    assert!(poll(&mut p, &v).is_empty());
    v.chain = false;
    assert_eq!(skill(&poll(&mut p, &v)[0].1), 161110);
    p.reset(true);
    cast(&mut p, &v, 161110);
    v.now += 1500;
    assert_eq!(skill(&poll(&mut p, &v)[0].1), 161110);
    p.reset(false);
    assert!(p.pending.is_none());
    assert!(poll(&mut p, &v).is_empty());
}
