//! The flight energy around the middle of the screen (`FlightDurationWindow`).
use crate::{anim::Glide, draw::arc, frame::*, theme, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{flight, FlightStackType, Tcc, WindowId};

const SIZE: f32 = 300.;
/// The gauge covers a quarter of its circle, on the right unless it is flipped or turned.
const QUARTER: f32 = 89.975;

pub struct View { energy: Option<Glide> }
impl Widget for View {
    const TITLE: &'static str = "Flight gauge";
    const BUTTONS: Buttons = Buttons::NONE;
    /// Only the gauge itself takes the mouse, not the big empty middle.
    const GAPS: bool = true;
    fn new(_: WindowId, _: &mut Context<Frame<Self>>) -> Self { Self { energy: None } }
    fn hidden(&self, t: &Tcc) -> bool { !t.flight.shown }
    fn animating(&self, _: &Tcc) -> Option<u64> { self.energy.filter(Glide::running).map(|_| 33) }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, _: &mut Context<Frame<Self>>) -> AnyElement {
        let settings = &t.settings.flight_gauge_window_settings;
        let (flip, turn) = (settings.flip, settings.rotation as f32);
        let energy = self.energy.get_or_insert_with(|| Glide::at(t.flight.energy));
        energy.go(t.flight.energy, flight::MOVE_MS);
        // Angles run clockwise from the top.
        let part = |start: f32, end: f32, side: f32, thickness, color| {
            let (start, end) = if flip { (360. - end, 360. - start) } else { (start, end) };
            let edge = (SIZE - side) / 2.;
            div().absolute().left(u(edge)).top(u(edge)).size(u(side)).child(arc(start + turn, end + turn, thickness, color).size_full())
        };
        let kind = match t.flight.kind.unwrap_or(FlightStackType::None) {
            FlightStackType::Air => theme::MP_LIGHT, FlightStackType::Fire => theme::HP, FlightStackType::Spark => theme::HP_DEBUFF_LIGHT, FlightStackType::None => theme::WHITE,
        };
        let stacks = (0..10).map(|i| part(127. - 9. * i as f32, 134. - 9. * i as f32, 280., 6., if i < t.flight.stacks { kind } else { kind.a(0.2) }));
        let grips = (0..9).map(|i| {
            let angle = 45. + 11.25 * i as f32;
            let (y, x) = ((if flip { 360. - angle } else { angle } + turn - 90.).to_radians()).sin_cos();
            div().absolute().left(u(150. + 144. * x - 12.)).top(u(150. + 144. * y - 12.)).size(u(24.)).child(solid(div().size_full()).size_full())
        });
        div().relative().size(u(SIZE))
            .child(part(135. - QUARTER * energy.value(), 135., 300., 6., theme::WHITE.a(0.333)))
            .child(part(45., 135., 288., 1., theme::WHITE.a(0.6)))
            .when(flight::mission_in_progress(t), |s| s.children(stacks))
            .children(grips).into_any_element()
    }
    /// `default`, `mission`, `flipped`.
    fn scene(t: &mut Tcc, name: &str) {
        (t.flight.shown, t.flight.energy) = (true, 0.6);
        match name {
            "mission" => {
                use toolbox_tcc::{db::{Db, Monster}, testing::packet, Species};
                let mut db = Db::default();
                db.monsters.insert((631, 1001), Monster { zone: 631, template: 1001, name: "Guardian".into(), max_hp: 1, is_boss: false, is_hidden: false, species: Species::Unknown });
                t.set_db(std::sync::Arc::new(db));
                t.game.nearby_npcs.insert(1, "Guardian".into());
                t.packet(&packet("S_DESPAWN_NPC", t.now, []));
                (t.flight.stacks, t.flight.kind) = (7, Some(FlightStackType::Fire));
            }
            "flipped" => { let s = &mut t.settings.flight_gauge_window_settings; (s.flip, s.rotation) = (true, 20.); }
            _ => {}
        }
    }
}
