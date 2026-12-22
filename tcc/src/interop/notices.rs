//! Messages from TCC's makers, read from a file on the net every five minutes (`NoticeChecker`).
use super::{ask, get, Request};
use crate::{enums::*, Event, Tcc};
use serde_json::Value;

const URL: &str = "https://raw.githubusercontent.com/Foglio1024/Tera-custom-cooldowns/master/messages.json";
const CHECK_EVERY_MS: i64 = 5 * 60 * 1000;
/// When a notice is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trigger { Startup = 0, Ready = 1, Connection = 2, Login = 3 }
#[derive(Clone, Debug, PartialEq)]
struct Notice { enabled: bool, fired: bool, trigger: i64, title: String, text: String, look: Look }
#[derive(Clone, Debug, PartialEq)]
enum Look { MessageBox, Notification { kind: NotificationType, seconds: i32 }, Unknown }
#[derive(Clone, Debug, Default)]
pub struct State { notices: Vec<Notice>, /** 0 until TCC is ready. */ next_check: i64, received: bool }

/// `App.ReadyEvent`: the tables are there, so TCC is up. The first check starts here.
pub(super) fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::DbLoaded if t.interop.notices.next_check == 0 => check(t),
        Event::Connected => fire(t, Trigger::Connection),
        Event::LoggedIn => fire(t, Trigger::Login),
        _ => {}
    }
}
pub(super) fn on_tick(t: &mut Tcc) { if t.interop.notices.next_check != 0 && t.now >= t.interop.notices.next_check { check(t); } }
fn check(t: &mut Tcc) {
    t.interop.notices.next_check = t.now + CHECK_EVERY_MS;
    ask(t, get(URL.into()), Request::Notices);
}
fn read(notice: &Value) -> Option<Notice> {
    let details = &notice["Details"];
    let look = match notice["Type"].as_str()? {
        "MessageBoxNotice" => Look::MessageBox,
        "NotificationNotice" => Look::Notification { kind: NotificationType::from_i32(details["NotificationType"].as_i64().unwrap_or(0) as i32).unwrap_or(NotificationType::None),
            seconds: details["Duration"].as_i64().unwrap_or(0).clamp(0, 3600) as i32 },
        _ => Look::Unknown,
    };
    Some(Notice { enabled: notice["Enabled"].as_bool()?, fired: false, trigger: notice["Trigger"].as_i64()?, title: details["Title"].as_str()?.into(),
        text: details["Content"].as_str()?.into(), look })
}
pub(super) fn received(t: &mut Tcc, result: Result<&str, &str>) {
    let json = match result.map_err(str::to_owned).and_then(|text| serde_json::from_str::<Value>(text).map_err(|error| error.to_string())) {
        Ok(json) => json,
        Err(error) => return t.log(format!("Failed to check for messages. {error}")),
    };
    let new: Vec<_> = json["notices"].as_array().into_iter().flatten().filter_map(read).collect();
    let state = &mut t.interop.notices;
    state.notices.retain(|old| new.iter().all(|n| n.text != old.text));
    state.notices.extend(new);
    if !std::mem::replace(&mut state.received, true) { fire(t, Trigger::Startup); fire(t, Trigger::Ready); }
}
fn fire(t: &mut Tcc, trigger: Trigger) {
    let due: Vec<_> = t.interop.notices.notices.iter_mut().filter(|n| n.enabled && !n.fired && n.trigger == trigger as i64).map(|n| { n.fired = true; n.clone() }).collect();
    for notice in due {
        match notice.look {
            Look::MessageBox => t.ask("notice", 0, &notice.title, &notice.text, MessageBoxType::Information),
            Look::Notification { kind, seconds } => { crate::notifications::add(t, &notice.title, &notice.text, kind, seconds * 1000, NotificationTemplate::Default, -1); }
            Look::Unknown => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{testing, Action};
    #[test]
    fn a_notice_waits_for_its_moment() {
        let mut t = testing::tcc();
        t.tick(t.now + 1);
        assert!(!t.has_actions(), "nothing is asked before TCC is ready");
        t.set_db(Default::default());
        let id = t.take_actions().into_iter().find_map(|a| if let Action::Http { id, .. } = a { Some(id) } else { None }).unwrap();
        t.event(Event::Http { id, result: Ok(r#"{"notices":[{"Enabled":true,"Type":"MessageBoxNotice","Trigger":3,"Details":{"Title":"A","Content":"B"}},
            {"Enabled":false,"Type":"MessageBoxNotice","Trigger":0,"Details":{"Title":"C","Content":"D"}},{"Type":"x"}]}"#.into()) });
        assert!(t.questions.is_empty());
        t.event(Event::LoggedIn);
        t.event(Event::LoggedIn);
        assert_eq!(t.questions.len(), 1);
        t.take_actions();
        t.tick(t.now + CHECK_EVERY_MS);
        assert!(t.has_actions(), "it looks again after five minutes");
    }
}
