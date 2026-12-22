//! The stack of notifications (`NotificationAreaViewModel`): a few at a time, the rest wait their turn.
use crate::{enums::*, Event, Module, Packet, Read, Tcc, WindowId};
use std::collections::VecDeque;

#[derive(Clone, Debug, Default)]
pub struct State {
    pub shown: Vec<Notification>,
    pub queue: VecDeque<Notification>,
    next: i32,
    /// When a connection that never logged in is called lost.
    connection_until: Option<i64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub id: i32, pub title: String, pub text: String, pub kind: NotificationType, pub template: NotificationTemplate,
    pub duration_ms: i32, pub created: i64,
    /// For a progress notification: 0 to 100.
    pub progress: f64,
    /// Has a close button. A progress notification gets it once its work is done.
    pub can_close: bool,
    /// When it appeared, when its bar starts to run out and when it is due. `ends` is unset while there is no end in sight.
    pub appeared: i64, pub runs_from: i64, pub ends: Option<i64>,
    /// It is fading away since then.
    pub leaving: Option<i64>,
}
impl Notification {
    /// The part of its bar still left; full while the end is open.
    pub fn time_left(&self, now: i64) -> f64 {
        self.ends.map_or(1., |ends| ((ends - now) as f64 / (ends - self.runs_from).max(1) as f64).clamp(0., 1.))
    }
    pub fn moving(&self, now: i64) -> bool { self.leaving.is_some() || now - self.appeared < SLIDE_MS }
}
pub const MODULE: Module = Module { packets: &["C_LOGIN_ARBITER"], on_packet, on_event, on_tick, ..Module::new("notifications") };
/// Sliding in takes this long, and so do fading and shrinking away.
pub const SLIDE_MS: i64 = 250;
const CONNECTION: i32 = 10241024;

/// Show a notification. `duration_ms` and `forced_id` of -1 mean the default time and a new number.
pub fn add(t: &mut Tcc, title: &str, text: &str, kind: NotificationType, duration_ms: i32, template: NotificationTemplate, forced_id: i32) -> i32 {
    let id = if forced_id != -1 { forced_id } else { t.notifications.next += 1; t.notifications.next - 1 };
    let duration_ms = if duration_ms == -1 { t.settings.notification_area_settings.default_notification_duration.saturating_mul(1000) } else { duration_ms };
    let new = Notification { id, title: title.into(), text: text.into(), kind, template, duration_ms, created: t.now, progress: 0.,
        can_close: template != NotificationTemplate::Progress, appeared: 0, runs_from: 0, ends: None, leaving: None };
    t.notifications.queue.push_back(new);
    check_show(t);
    id
}
/// Take from the queue while there is room (`CheckShow`). A text that is already on the screen isn't shown twice.
fn check_show(t: &mut Tcc) {
    let (now, most, state) = (t.now, t.settings.notification_area_settings.max_notifications.max(0) as usize, &mut t.notifications);
    let before = state.shown.len();
    while state.shown.len() < most {
        let Some(mut next) = state.queue.pop_front() else { break };
        if state.shown.iter().any(|shown| shown.text == next.text) { continue; }
        next.appeared = now;
        if next.template != NotificationTemplate::Progress {
            next.runs_from = now + SLIDE_MS;
            next.ends = Some(next.runs_from + next.duration_ms.max(0) as i64);
        } else if let Some(ends) = next.ends {
            // Its work was done before it could be shown.
            next.ends = Some(ends.max(now));
        }
        state.shown.push(next);
    }
    if before != state.shown.len() { t.touch(WindowId::NotificationArea); }
}
/// `GetNotification`: shown, or still waiting.
pub fn get(t: &Tcc, id: i32) -> Option<&Notification> { t.notifications.shown.iter().chain(&t.notifications.queue).find(|n| n.id == id) }
/// Change a notification that is shown or still waits.
pub fn update(t: &mut Tcc, id: i32, change: impl FnOnce(&mut Notification)) {
    let state = &mut t.notifications;
    let Some(found) = state.shown.iter_mut().chain(&mut state.queue).find(|n| n.id == id) else { return };
    change(found);
    t.touch(WindowId::NotificationArea);
}
/// The work of a progress notification is done: it goes away after `delay_ms`, or when closed (`ProgressNotificationInfo.Dispose`).
pub fn finish(t: &mut Tcc, id: i32, delay_ms: i64) {
    let now = t.now;
    update(t, id, |n| if n.ends.is_none() { (n.runs_from, n.ends, n.can_close) = (now, Some(now + delay_ms.max(0)), delay_ms > 0 || n.can_close); });
}
/// Let it fade away now.
pub fn close(t: &mut Tcc, id: i32) {
    let now = t.now;
    t.notifications.queue.retain(|n| n.id != id);
    update(t, id, |n| { n.leaving.get_or_insert(now); });
}
fn on_tick(t: &mut Tcc) {
    if t.notifications.connection_until.is_some_and(|until| t.now >= until) {
        t.notifications.connection_until = None;
        update(t, CONNECTION, |n| {
            n.text = "Connection timed out. Reconnect or restart TCC if the issue persists.".into();
            n.kind = NotificationType::Warning;
        });
        finish(t, CONNECTION, 20_000);
    }
    if t.notifications.shown.is_empty() { return; }
    let (now, state) = (t.now, &mut t.notifications);
    let mut changed = false;
    for n in &mut state.shown { if n.leaving.is_none() && n.ends.is_some_and(|ends| now >= ends) { n.leaving = Some(now); changed = true; } }
    let before = state.shown.len();
    state.shown.retain(|n| !n.leaving.is_some_and(|since| now - since >= 2 * SLIDE_MS));
    changed |= before != state.shown.len();
    if changed { t.touch(WindowId::NotificationArea); }
    check_show(t);
}
fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::Connected => {
            let server = t.game.server.name.clone();
            t.notifications.shown.retain(|n| n.id != CONNECTION);
            let text = if server.is_empty() { "Connected to the server".into() } else { format!("Connected to {server}") };
            add(t, "TCC", &text, NotificationType::Success, -1, NotificationTemplate::Progress, CONNECTION);
            t.notifications.connection_until = Some(t.now + 10_000);
        }
        Event::Settings => check_show(t),
        _ => {}
    }
}
/// The game started to log in: the connection works.
fn on_packet(t: &mut Tcc, p: &Packet) {
    if t.notifications.connection_until.take().is_none() { return; }
    let version = p.i32("patchVersion");
    update(t, CONNECTION, |n| n.text += &format!("\nRelease Version: {}.{}", version / 100, version % 100));
    finish(t, CONNECTION, 3000);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    fn texts(t: &Tcc) -> Vec<&str> { t.notifications.shown.iter().map(|n| n.text.as_str()).collect() }

    #[test]
    fn a_few_at_a_time_and_none_twice() {
        let mut t = testing::tcc();
        t.settings.notification_area_settings.max_notifications = 2;
        for text in ["a", "a", "b", "c", "d"] { t.notify("TCC", text, NotificationType::Info); }
        assert_eq!(texts(&t), ["a", "b"]);
        assert_eq!(t.notifications.queue.len(), 2);
        // Five seconds to read, half a second to go.
        let start = t.now;
        t.tick(start + 5200);
        assert!(t.notifications.shown[0].leaving.is_none());
        assert!(t.notifications.shown[0].time_left(t.now) < 0.02);
        t.tick(start + 5250);
        assert!(t.notifications.shown[0].leaving.is_some());
        t.tick(start + 5750);
        assert_eq!(texts(&t), ["c", "d"]);
    }
    #[test]
    fn progress_stays_until_its_work_is_done() {
        let mut t = testing::tcc();
        let id = add(&mut t, "TCC", "Loading", NotificationType::Info, -1, NotificationTemplate::Progress, -1);
        assert_ne!(id, t.notify("TCC", "x", NotificationType::Info));
        let now = t.now + 60_000;
        t.tick(now);
        update(&mut t, id, |n| n.progress = 40.);
        assert!(get(&t, id).is_some_and(|n| n.progress == 40. && !n.can_close && n.leaving.is_none()));
        finish(&mut t, id, 3000);
        assert!(get(&t, id).unwrap().can_close);
        t.tick(now + 3000);
        t.tick(now + 3500);
        assert!(get(&t, id).is_none());
    }
    #[test]
    fn a_connection_that_never_logs_in_is_called_lost() {
        let mut t = testing::tcc();
        t.game.server.name = "Yurian".into();
        t.event(Event::Connected);
        assert_eq!(texts(&t), ["Connected to Yurian"]);
        let now = t.now;
        t.tick(now + 10_000);
        assert_eq!(t.notifications.shown[0].kind, NotificationType::Warning);
        t.event(Event::Connected);
        let login = testing::packet("C_LOGIN_ARBITER", t.now, [("patchVersion", toolbox_core::codec::FieldValue::Int32(10002))]);
        t.packet(&login);
        assert_eq!(texts(&t), ["Connected to Yurian\nRelease Version: 100.2"]);
        t.tick(now + 14_000);
        t.tick(now + 14_600);
        assert!(t.notifications.shown.is_empty());
    }
    #[test]
    fn closing_fades_it_away() {
        let mut t = testing::tcc();
        let id = t.notify("TCC", "x", NotificationType::Error);
        close(&mut t, id);
        let now = t.now;
        t.tick(now + 499);
        assert_eq!(t.notifications.shown.len(), 1);
        t.tick(now + 500);
        assert!(t.notifications.shown.is_empty());
    }
}
