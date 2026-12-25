use serde_json::{json, Value};
use toolbox_mod_ping_remover_legacy::prediction::ninja_retry::{policy, Actor, Cast, Tick, View};
fn view(
    now: u64,
    in_action: bool,
    skill: u32,
    id: u32,
    cooldown: Option<(f64, f64)>,
) -> View<'static> {
    View {
        now,
        active: true,
        can_cast: true,
        in_action,
        special: false,
        local_id: Some(id),
        local_skill: skill,
        local_time: now as f64,
        speed: 1.,
        server_id: Some(10),
        server_skill: 10100,
        server_time: 900.,
        server_speed: 1.,
        ping: 50.,
        jitter: 10.,
        samples: Some(&[40., 50., 60., 80.]),
        cooldown,
    }
}
#[test]
fn retry_actor_matches_source_send_rate_grant_pairs_confirmation_and_restrictions() {
    let Some(reference) =
        toolbox_native::test_env::docs_json("native-prediction-ninja-retry-reference.json")
    else {
        return;
    };
    assert_eq!(reference["runtime"]["electron"], "16.0.2");
    let mut actor = Actor::default();
    let (mut now, mut active, mut local_skill, mut id) = (1000, false, 10100, 1);
    let mut cooldown = None;
    let mut captured: Option<Cast> = None;
    let mut result = -1;
    let mut next = None;
    for (index, case) in reference["cases"].as_array().unwrap().iter().enumerate() {
        let mut response = Value::Null;
        let mut sends = vec![];
        match case["kind"].as_str().unwrap() {
            "capture" => {
                let skill = case["skill"].as_u64().unwrap() as u32;
                let input = json!({"skill":{"id":skill},"continue":case["grant"]==true,"press":true,"loc":{"x":1,"y":2,"z":3}});
                captured = Actor::capture(
                    "C_START_SKILL",
                    &input,
                    skill,
                    policy(skill, true, "normal", 100.),
                    Some(-1),
                    false,
                    false,
                    &view(now, active, local_skill, id, cooldown),
                );
                response = json!(captured.is_some());
            }
            "start" => {
                active = true;
                id = case["id"].as_u64().unwrap() as u32;
                local_skill = captured.as_ref().unwrap().skill;
                response = json!(actor.start(
                    captured.take(),
                    &view(now, active, local_skill, id, cooldown)
                ));
                next = actor.current.as_ref().map(|_| now + 10);
            }
            "advance" => {
                now = case["time"].as_u64().unwrap();
                if next.is_some_and(|next| next <= now) {
                    if let Tick::Send { packet, events } =
                        actor.tick(&view(now, active, local_skill, id, cooldown), Some(result))
                    {
                        for event in events {
                            sends.push(json!({"name":packet,"event":event}));
                            actor.observe_send(now);
                        }
                    }
                    next = actor.current.as_ref().map(|_| now + 10);
                }
            }
            "server" => actor.server_stage(
                now,
                case["skill"].as_u64().unwrap() as u32,
                case["id"].as_u64().unwrap() as u32,
                0,
                1.,
            ),
            "cooldown" => cooldown = Some((now as f64, 1000.)),
            "reset" => {
                actor.session_reset();
                cooldown = None;
                active = false;
                next = None;
            }
            "result" => result = case["value"].as_i64().unwrap() as i32,
            "input" => {
                actor.real_input(case["skill"].as_u64().unwrap() as u32);
                actor.observe_send(now);
            }
            kind => panic!("Unknown {kind}"),
        };
        assert_eq!(response, case["response"], "Retry response at {index}");
        assert_eq!(json!(sends), case["sends"], "Retry sends at {index}");
        assert_eq!(actor.stats.value(), case["stats"], "Retry stats at {index}");
    }
    actor.close();
    assert!(actor.current.is_none());
}
