//! Every dungeon of the game, to put more of them into the dashboard (`NewDungeonDialog`).
use super::dashboard::{self as window, pieces::*};
use crate::{dialog::*, theme, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{dashboard, Db, Tcc, WindowId};

pub struct View { list: UniformListScrollHandle }
impl Dialog for View {
    const TITLE: &'static str = "Add dungeon";
    fn new(_: WindowId, _: &mut Window, _: &mut Context<Sheet<Self>>) -> Self { Self { list: UniformListScrollHandle::new() } }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        let all = by_name(&t.db);
        card().flex_none().w(u(360.)).h(u(330.)).child(window_title(Self::TITLE, None, cx))
            .child(panel().flex_1().min_h_0().mx(u(10.)).mb(u(10.)).col().overflow_hidden().child(long_list("all", all.len(), &self.list.clone(), cx, move |_, at, t, _| {
                let d = t.db.dungeon(*all.get(at)?)?;
                let id = d.id;
                Some(div().row().w_full().h(u(36.)).pl(u(10.)).pr(u(12.)).border_b_1().border_color(BACK)
                    .child(div().flex_1().min_w_0().child(div().truncate().text_color(TEXT).child(d.name.clone()))
                        .child(div().text_size(u(9.)).line_height(u(11.)).text_color(pale(3)).child(id.to_string())))
                    .when(!d.show, |s| s.child(icon_button(("add", id as usize), "AddCircle", 28., theme::WHITE).on_click(act(move |t| dashboard::add_dungeon(t, id))))).into_any_element())
            })))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, _: &str) { window::scene(t, "") }
}
fn by_name(db: &Db) -> Vec<u32> {
    let mut all: Vec<_> = db.dungeons.values().collect();
    all.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    all.into_iter().map(|d| d.id).collect()
}
