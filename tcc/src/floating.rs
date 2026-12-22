//! The floating button: notification bubble and warnings about events starting soon (`FloatingButtonViewModel`).
use crate::{settings::Point, Event, Module, Read, Tcc, UiAction, WindowId};
#[derive(Clone, Debug, Default)]
pub struct State {
    /// Production points: now and at most.
    pub points: i32,
    pub max_points: i32,
    /// How many events start soon, while the player has not looked at them.
    pub pending: Option<usize>,
    /// When the bubble appeared; it pulses every two seconds from then on.
    pub pending_since: i64,
}
pub const MODULE: Module = Module {
    packets: &["S_FATIGABILITY_POINT"],
    on_packet: |t, p| {
        let points = (p.i32("current"), p.i32("max"));
        if (t.floating.points, t.floating.max_points) != points { (t.floating.points, t.floating.max_points) = points; t.touch(WindowId::FloatingButton); }
    },
    on_event: |t, event| if *event == Event::CoinsChanged { t.touch(WindowId::FloatingButton); },
    ..Module::new("floating button")
};
/// `WarnCloseEvents`: this many events start in a few minutes.
pub fn warn_close_events(t: &mut Tcc, count: usize) {
    if !t.settings.floating_button_settings.show_notification_bubble { return; }
    if t.floating.pending.is_none() { t.floating.pending_since = t.now; }
    t.floating.pending = Some(count);
    t.touch(WindowId::FloatingButton);
}
pub fn open_lfg(t: &mut Tcc) { t.ui(UiAction::Show(WindowId::Lfg)); }
pub fn open_settings(t: &mut Tcc) { t.ui(UiAction::Show(WindowId::Settings)); }
/// The dashboard lists the events, so the bubble has done its work.
pub fn open_dashboard(t: &mut Tcc) {
    t.ui(UiAction::Show(WindowId::Dashboard));
    t.floating.pending = None;
    t.touch(WindowId::FloatingButton);
}
/// It can't be moved: always at the left edge of the game's screen, half way down.
pub fn keep_in_place(t: &mut Tcc) {
    let place = t.settings.floating_button_settings.place_mut(crate::Class::Common);
    let wanted = Point { x: 0., y: 0.5 };
    if place.position != wanted { place.position = wanted; }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{testing, Action};
    #[test]
    fn the_bubble_stays_until_the_dashboard_opens() {
        let mut t = testing::tcc();
        warn_close_events(&mut t, 2);
        let since = t.now;
        t.tick(since + 5000);
        warn_close_events(&mut t, 3);
        assert_eq!((t.floating.pending, t.floating.pending_since), (Some(3), since));
        t.take_actions();
        open_dashboard(&mut t);
        assert_eq!(t.floating.pending, None);
        assert_eq!(t.take_actions(), [Action::Ui(UiAction::Show(WindowId::Dashboard))]);
    }
}
