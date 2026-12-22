//! "Notification area settings".
use super::common::*;
use crate::ui::*;
use gpui::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use toolbox_tcc::{enums::NotificationType, Tcc, WindowId};
use Common::*;

pub fn page(t: &Tcc, _: &Scrolling) -> Page {
    let (s, id) = (&t.settings.notification_area_settings, WindowId::NotificationArea);
    Page {
        left: rows![general(t, id, &[Enabled, ShowAlways, OffScreen, ClickThrough, Scale]),
            group("Actions", rows![center_one(id, s.enabled), action("Send test notification", s.enabled, test)])],
        right: rows![group("Specific settings", rows![
            number_row("Max notifications", s.max_notifications.into(), 1..=5, |value, t| t.edit_settings(|s| s.notification_area_settings.max_notifications = value as i32))
                .note(&[Word::P("Maximum amount of visible notifications (min:1, max:5)")]).enabled(s.enabled),
            number_row("Notification duration (sec)", s.default_notification_duration.into(), 1..=60,
                |value, t| t.edit_settings(|s| s.notification_area_settings.default_notification_duration = value as i32))
                .note(&[Word::P("Default duration for notifications in seconds. Some specific notifications ignore this setting.")]).enabled(s.enabled),
            tick_row("Background notifications", t.settings.background_notifications, |on, t| t.edit_settings(|s| s.background_notifications = on))
                .note(&[Word::P("Shows a notification when you are mentioned in chat or receive a whisper while TERA is background.")]),
        ])],
    }
}
/// The next of a few test notifications, one of every kind.
pub(super) fn test(t: &mut Tcc) {
    use NotificationType::*;
    const KINDS: [(NotificationType, &str); 5] = [(None, "This is what a plain notification looks like."), (Info, "Something you may want to know."),
        (Success, "Something went well."), (Warning, "Something needs your attention."), (Error, "Something went wrong. Not really, this is a test.")];
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let (kind, text) = KINDS[NEXT.fetch_add(1, Ordering::Relaxed) % KINDS.len()];
    t.notify("Test notification", text, kind);
}
