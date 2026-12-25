use serde_json::{json, Value};
use toolbox_mod_ping_remover_legacy::prediction::{
    ninja_qa::{self, Actor, Tick, View},
    skills::resolve::Plan,
};
#[test]
fn quick_attack_matches_source_direct_retries_confirmation_projectiles_and_cleanup() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-prediction-ninja-qa-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    let mut actor = Actor::default();
    let mut view = View {
        now: 1000,
        enabled: true,
        can_cast: true,
        special: false,
        in_action: false,
        local_id: Some(1),
        location: None,
        server_id: Some(10),
        ping: 50.,
        jitter: 10.,
        cooldown: None,
    };
    let mut key = None;
    let mut next = None;
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let skill = case["skill"].as_u64().unwrap_or(0) as u32;
        let id = case["id"].as_u64().unwrap_or(0) as u32;
        let mut response = Value::Null;
        let mut sends = vec![];
        let mut effects = vec![];
        match case["kind"].as_str().unwrap() {
            "prepare" => {
                let plan = Plan::new(skill).flag("chain", case["chain"] == true);
                let event = json!({"skill":{"id":case["original"].as_u64().unwrap_or(skill as u64)},"continue":case["grant"]==true,"loc":{"x":1,"y":2,"z":3}});
                key = actor.prepare("C_START_SKILL", &event, &plan, Some(-1), &view);
                if key.is_some() {
                    next = None;
                }
                response = json!(key.is_some());
            }
            "direct" => {
                let event = key.and_then(|key| actor.direct(key, view.now));
                response = json!(event.is_some());
                if let Some((name, event)) = event {
                    sends.push(json!({"name":name,"event":event}));
                }
            }
            "start" => {
                view.in_action = true;
                view.local_id = Some(id);
                view.location = Some(json!({"x":4,"y":5,"z":6}));
                let started = key.is_some_and(|key| actor.start(key, &view));
                response = json!(started);
                if started {
                    next = Some(view.now + 10);
                }
            }
            "advance" => {
                view.now = case["time"].as_u64().unwrap();
                if next.is_some_and(|deadline| deadline <= view.now) {
                    next = None;
                    match actor.tick(&view) {
                        Tick::Idle => {}
                        Tick::Wait(delay) => next = Some(view.now + delay),
                        Tick::Stop(cast) => effects.push(json!({"stop":cast.skill})),
                        Tick::Send {
                            packet,
                            events,
                            delay,
                        } => {
                            for event in events {
                                sends.push(json!({"name":packet,"event":event}));
                            }
                            next = Some(view.now + delay);
                        }
                    }
                }
            }
            "server" => {
                if let Some(cast) =
                    actor.server_stage(skill, id, 0, &json!({"x":7,"y":8,"z":9}), &view)
                {
                    effects.push(json!({"reconcile":cast.skill,"actual":skill}));
                }
                if actor.current.as_ref().is_none_or(|cast| cast.confirmed) {
                    next = None;
                }
            }
            "cooldown" => view.cooldown = Some((view.now as f64, 1000.)),
            "reset" => {
                actor.session_reset();
                next = None;
                view.cooldown = None;
                view.in_action = false;
            }
            "input" => response = json!(actor.before_input(skill, true, &view)),
            "failure" => response = json!(actor.suppress_failure(skill, &view)),
            "arrow" => response = json!(actor.suppress_arrow(skill, &view)),
            "cancel" => {
                actor.cancel(skill);
                if actor.current.is_none() {
                    next = None;
                }
            }
            "localstage" => {
                view.local_id = Some(id);
                actor.local_stage(id);
                if actor.current.is_none() {
                    next = None;
                }
            }
            "localend" => {
                actor.local_end(id);
                if actor.current.is_none() {
                    next = None;
                }
            }
            "hit" => {
                response = json!({"loc":actor.projectile_origin(true).unwrap_or(json!({"x":0,"y":0,"z":0}))})
            }
            "projectile" => {
                let (speed, projectile_speed) = if actor
                    .confirmed_start
                    .as_ref()
                    .is_some_and(|(source, _)| source / 10000 == 22)
                {
                    ninja_qa::projectile(skill, view.ping, Some(800.), Some(1.))
                } else {
                    (Some(800.), Some(1.))
                };
                response =
                    json!({"skill":{"id":skill},"speed":speed,"projectileSpeed":projectile_speed});
            }
            kind => panic!("Unknown QA operation {kind}"),
        }
        assert_eq!(response, case["response"], "QA response at {index}: {case}");
        assert_eq!(json!(sends), case["sends"], "QA sends at {index}: {case}");
        assert_eq!(
            json!(effects),
            case["effects"],
            "QA effects at {index}: {case}"
        );
    }
    actor.close();
    assert!(actor.current.is_none());
    assert!(actor.confirmed_start.is_none());
}
