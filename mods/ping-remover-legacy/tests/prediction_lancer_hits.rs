use serde_json::json;
use std::sync::Arc;
use toolbox_mod_ping_remover_legacy::prediction::lancer_hits::{Guard, Input, Mark, Poll, View};
fn view(now: u64) -> View {
    View {
        now,
        job: 1,
        alive: true,
        special: false,
        can_cast: true,
        in_action: true,
        owner: 10,
        skill: 30100,
        supported: true,
        last_hit: Some(200.),
        speed: 1.,
        started: 1000.,
        position: Some(json!({"x":20,"y":30,"z":40})),
        divine_block: false,
    }
}
fn input(serial: u64, skill: u32, fake: bool) -> Input {
    Input {
        serial,
        name: "C_START_SKILL".into(),
        event: Arc::new(json!({"skill":{"id":skill},"loc":{"x":1,"y":2,"z":3},"dest":{"x":10,"y":20,"z":30},"w":1.2,"continue":false})),
        raw: None,
        wire_def: None,
        skill_id: skill,
        press: None,
        cont: false,
        unkn3: false,
        fake,
        hotkey: false,
    }
}
#[test]
fn newest_physical_input_keeps_final_hits_and_its_original_camera_aim() {
    let mut guard = Guard::default();
    assert_eq!(
        guard.before_input(input(1, 130100, false), &view(1100)),
        (true, true)
    );
    let old = guard.active_ticket().unwrap();
    // Held for the whole lock (1210) plus 250 ms, however early the press.
    assert_eq!(old.lock().unwrap().deadline, 1460);
    assert_eq!(
        guard.before_input(input(2, 250100, false), &view(1150)),
        (true, true)
    );
    let current = guard.active_ticket().unwrap();
    assert!(old.lock().unwrap().cancelled);
    assert_eq!(current.lock().unwrap().deadline, 1460);
    let (drop, _, _) = guard.before_request(input(3, 20200, true), &view(1160));
    assert!(drop);
    assert!(
        Arc::ptr_eq(&current, &guard.active_ticket().unwrap()),
        "Generated block replaced a newer physical input"
    );
    assert!(matches!(
        guard.poll(&view(1209), true, true, true),
        Poll::Wait(_)
    ));
    let Poll::Replay {
        input,
        ticket,
        entry,
    } = guard.poll(&view(1210), true, true, true)
    else {
        panic!("Entry should resume only after the final hit plus margin")
    };
    assert!(entry);
    assert_eq!(input.skill(), 250100);
    assert_eq!(input.event["w"], 1.2);
    assert_eq!(input.event["loc"], json!({"x":20,"y":30,"z":40}));
    assert_eq!(input.event["dest"], json!({"x":29.0,"y":48.0,"z":67.0}));
    assert!(Arc::ptr_eq(&ticket, &current));
}
#[test]
fn uncommitted_input_expires_but_committed_execution_is_not_cut_off_by_queue_deadline() {
    let mut guard = Guard::default();
    guard.before_input(input(1, 130100, false), &view(1100));
    let token = guard.active_ticket().unwrap();
    assert!(matches!(
        guard.poll(&view(1210), true, false, false),
        Poll::Wait(_)
    ));
    assert!(matches!(
        guard.poll(&view(1460), true, false, false),
        Poll::Cancelled { cancel_entry: true }
    ));
    assert!(token.lock().unwrap().cancelled);
    guard.before_input(input(2, 130100, false), &view(1100));
    let ticket = guard.active_ticket().unwrap();
    let mark = Mark {
        ticket: Some(ticket.clone()),
        bypass: false,
    };
    guard.commit(&input(2, 130100, true), Some(&mark));
    let mut later = view(2000);
    later.alive = false;
    assert!(
        guard.valid(Some(&ticket), &later),
        "Committed request was incorrectly limited by the input queue's deadline"
    );
    assert!(!guard.pending());
    guard.close();
    assert!(!guard.valid(Some(&ticket), &later));
}
#[test]
fn only_named_defenses_interrupt_and_unknown_timing_never_authorizes_an_early_cast() {
    for defensive in [80100, 260100, 290100, 300100] {
        let mut guard = Guard::default();
        guard.before_input(input(1, 130100, false), &view(1100));
        assert_eq!(
            guard.before_input(input(2, defensive, false), &view(1110)),
            (false, true)
        );
        assert!(!guard.pending());
    }
    let mut guard = Guard::default();
    let mut missing = view(1100);
    missing.last_hit = None;
    assert!(missing.remaining().is_infinite());
    assert_eq!(
        guard.before_input(input(1, 250100, false), &missing),
        (true, true)
    );
    assert!(matches!(
        guard.poll(&missing, true, false, true),
        Poll::Wait(_)
    ));
    let mut unsupported = view(1210);
    unsupported.owner = 11;
    assert!(matches!(
        guard.poll(&unsupported, true, false, true),
        Poll::Cancelled {
            cancel_entry: false
        }
    ));
}
