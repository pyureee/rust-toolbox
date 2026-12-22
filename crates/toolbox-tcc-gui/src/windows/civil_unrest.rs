//! The ranking of guilds in Civil Unrest (`CivilUnrestWindow`), shown only there.
use super::boss::guild_logo;
use crate::{frame::*, hub, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{civil_unrest::{self, Guild}, npc::one_decimal, Tcc, WindowId};

pub struct View { list: ScrollHandle }
impl Widget for View {
    const TITLE: &'static str = "Civil unrest";
    fn new(_: WindowId, _: &mut Context<Frame<Self>>) -> Self { Self { list: ScrollHandle::new() } }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Frame<Self>>) -> AnyElement {
        let cell = |width: f32| div().flex_none().w(u(width)).text_right().whitespace_nowrap();
        let guilds = civil_unrest::ranking(t).into_iter().map(|guild| div().row()
            .child(guild_logo(t, guild.id).flex_none().size(u(26.)).m(u(2.)).rounded_full().border_1().border_color(Color::rgb(0x999999)))
            .child(div().flex_1().min_w_0().mx(u(5.)).truncate().child(guild.name.clone()))
            .child(cell(50.).text_color(Color::rgb(0xAAAAAA)).child(format!("{}%", one_decimal(guild.tower_hp as f64 * 100.))))
            .child(cell(30.).pr(u(6.)).child(guild.towers_destroyed.to_string())));
        div().relative().m(u(4.)).w(u(250.)).h(u(310.)).col().text_size(u(12.)).text_color(theme::WHITE)
            .child(div().cover().opacity(0.5).bg(theme::REVAMP_BACKGROUND).border_1().border_color(theme::REVAMP_BORDER).drop_shadow())
            .child(shadowed("Civil Unrest").relative().flex_none().text_size(u(16.)).mt(u(7.)).mb(u(7.)).ml(u(11.)))
            .child(scroll("guilds", &self.list, div().col().children(guilds)).flex_1().min_h_0().mb(u(5.)))
            .on_mouse_down(MouseButton::Left, cx.listener(|frame, event: &MouseDownEvent, _, cx| {
                if event.click_count == 2 { hub::with(cx, civil_unrest::copy_ranking); } else { frame.start_drag(cx); }
            }))
            .into_any_element()
    }
    fn hidden(&self, t: &Tcc) -> bool { !t.game.civil_unrest_zone() }
    fn scene(t: &mut Tcc, name: &str) {
        t.game.zone = 152;
        let count = if name.contains("many") { 14 } else { 5 };
        let names = ["Velika Guard", "A guild with a very long name that never ends", "Popori Party", "", "Last Ones Standing"];
        t.civil_unrest.guilds = (0..count).map(|at| Guild { id: at as u32, name: names[at % 5].into(), tower_hp: 1. - at as f32 * 0.0637, towers_destroyed: at as u32 * 3 % 5 }).collect();
    }
}
