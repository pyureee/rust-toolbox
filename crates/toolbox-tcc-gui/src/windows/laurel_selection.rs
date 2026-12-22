//! Picks the laurel around the class in the character window (`LaurelSelectionWindow`).
use super::dashboard::pieces::*;
use crate::{dialog::*, theme, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{dashboard, CustomLaurel, Tcc, WindowId};

/// The laurel looked at, or none while it is still the one of the settings.
pub struct View { chosen: Option<CustomLaurel> }
impl Dialog for View {
    const TITLE: &'static str = "Custom laurel selection";
    fn new(_: WindowId, _: &mut Window, _: &mut Context<Sheet<Self>>) -> Self { Self { chosen: None } }
    fn closed(&mut self, _: &mut Context<Sheet<Self>>) { self.chosen = None; }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        let laurel = self.chosen.unwrap_or(t.settings.character_window_settings.custom_laurel);
        let title = window_title(Self::TITLE, None, cx);
        let turn = |id: &'static str, name: &'static str, step: isize| div().id(id).flex_none().center().size(u(48.)).rounded_full().bg(theme::WHITE.a(0.04)).cursor_pointer()
            .hover(|s| s.bg(theme::WHITE.a(0.1))).child(icon(name, pale(9)).size(u(24.)))
            .on_click(cx.listener(move |this, _, _, cx| { this.dialog.chosen = Some(dashboard::next_laurel(laurel, step)); cx.notify(); }));
        let class = dashboard::example_class(t);
        card().flex_none().w(u(280.)).border_color(theme::TCC_NORMAL_GRADIENT0).child(title)
            .child(panel().mx(u(10.)).py(u(10.)).px(u(8.)).row().justify_between().child(turn("back", "ChevronLeft", -1))
                .child(div().col().items_center().child(div().relative().size(u(110.)).child(picture("char_window_bg.png").cover().size(u(110.)))
                    .children(laurel_picture(laurel).map(|file| picture(&format!("Icon_Laurels/{file}.png")).cover().size(u(110.))))
                    .child(div().cover().center().child(icon(class.svg(), theme::MP_LIGHT.a(0.35)).size(u(52.)))).child(div().cover().center().child(icon(class.svg(), pale(14)).size(u(48.)))))
                    .child(div().mt(u(10.)).text_center().text_size(u(14.)).text_color(TEXT).child(laurel.label())))
                .child(turn("on", "ChevronRight", 1)))
            .child(div().flex().justify_center().my(u(10.)).child(button("confirm", "Confirm", theme::DEFENSIVE_STANCE).h(u(24.)).px(u(20.)).rounded(u(12.)).text_color(theme::BLACK.a(0.87))
                .on_click(act(move |t| dashboard::set_custom_laurel(t, laurel)))))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, name: &str) { t.settings.character_window_settings.custom_laurel = if name == "pink" { CustomLaurel::ChampionPink } else { CustomLaurel::Champion }; }
}
/// `LaurelImageConverter`; `Game` has none to show here.
fn laurel_picture(laurel: CustomLaurel) -> Option<&'static str> {
    Some(match laurel {
        CustomLaurel::None | CustomLaurel::Game => return None,
        CustomLaurel::Bronze => "bronze_kr_big", CustomLaurel::Silver => "silver_kr_big", CustomLaurel::Gold => "gold_kr_big", CustomLaurel::Diamond => "diamond_kr_big",
        CustomLaurel::Champion => "champion_kr_big", CustomLaurel::ChampionPink => "champion_kr_big_2", CustomLaurel::ChampionBlack => "champion_kr_big_black",
        CustomLaurel::RainbowBySnug => "rainbow_by_snug_big", CustomLaurel::WhitebyYngir => "champion_kr_big_white",
    })
}
