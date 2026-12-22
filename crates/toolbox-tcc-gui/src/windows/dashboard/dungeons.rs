//! The dungeon table (`DungeonView`): a column per dungeon with the runs every character has left.
//! The original switched its tab off in this version; it is back here.
use super::{pieces::*, View};
use crate::{dialog::Sheet, theme, ui::*};
use gpui::{prelude::*, *};
use std::rc::Rc;
use toolbox_tcc::{dashboard, db::Dungeon, Tcc, UiAction, WindowId};

const COLUMN: f32 = 34.;
const NAMES: f32 = 181.;
/// The width left for the columns, in the window's units.
const WIDTH: f32 = 1200. - 2. - 10. - 2. - NAMES;

impl View {
    pub(super) fn dungeons(&mut self, t: &Tcc, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        let columns = dashboard::dungeons(&t.db);
        let hidden = (columns.len() as f32 * COLUMN - WIDTH).max(0.);
        self.columns_at = self.columns_at.min(hidden);
        // Only columns in sight are made.
        let (first, at) = ((self.columns_at / COLUMN) as usize, self.columns_at);
        let columns: Rc<Vec<(usize, u32)>> = Rc::new(columns.iter().enumerate().skip(first).take((WIDTH / COLUMN) as usize + 2).map(|(at, d)| (at, d.id)).collect());
        let ids: Vec<u32> = dashboard::characters(t, false).iter().map(|c| c.id).collect();
        let lit = self.cell.map(|(_, dungeon)| dungeon);
        let heads = columns.iter().filter_map(|(place, id)| Some(head(t.db.dungeon(*id)?, *place as f32 * COLUMN - at, lit == Some(*id)))).collect::<Vec<_>>();
        panel().flex_1().min_h_0().mt(u(4.)).col().overflow_hidden()
            .child(div().flex().flex_none().h(u(26.)).pl(u(NAMES)).child(div().relative().flex_1().h_full().overflow_hidden().children(heads)))
            .child(separator(LINE))
            .child(long_list("dungeon rows", ids.len(), &self.dungeon_rows.clone(), cx, move |view, row, t, cx| {
                let c = t.game.account.character(*ids.get(row)?)?;
                let (id, cell) = (c.id, view.cell);
                let current = t.game.account.current == Some(id);
                let cells = columns.iter().filter_map(|(place, dungeon)| {
                    let d = t.db.dungeon(*dungeon)?;
                    let runs = c.dungeon_info.dungeon_list.iter().find(|r| r.id == *dungeon);
                    let (left, max) = runs.map_or((0, 0), |r| (r.available_entries(d), r.max_available_entries(d, t.game.account.is_elite)));
                    let (color, spot) = (entries(left, max), (id, *dungeon));
                    Some(div().id(("cell", *dungeon as usize)).absolute().top_0().left(u(*place as f32 * COLUMN - at)).w(u(COLUMN)).h_full().center()
                        .when(lit_column(cell, *dungeon), |s| s.bg(LINE.a(0.07)))
                        .child(div().center().size(u(22.)).rounded_full().bg(color.a(0.1)).text_size(u(15.)).font_weight(FontWeight::SEMIBOLD).text_color(color).child(left.to_string()))
                        .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                            let now = if *inside { Some(spot) } else if this.dialog.cell == Some(spot) { None } else { return };
                            if now != this.dialog.cell { this.dialog.cell = now; cx.notify(); }
                        })))
                }).collect::<Vec<_>>();
                Some(character_row(current).child(character_name(c, current, cell.is_some_and(|(who, _)| who == id)))
                    .child(div().relative().flex_1().h(u(30.)).overflow_hidden().children(cells)).into_any_element())
            }).on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                // Sideways with a touch pad, with Shift, or when all characters are in sight anyway.
                let moved = event.delta.pixel_delta(px(COLUMN));
                let upright = this.dialog.dungeon_rows.0.borrow().base_handle.max_offset().y > px(1.) && !event.modifiers.shift;
                let by = f32::from(if upright || !moved.x.is_zero() { moved.x } else { moved.y }) / unit(window);
                let to = (this.dialog.columns_at - by).clamp(0., hidden);
                if to != this.dialog.columns_at { this.dialog.columns_at = to; cx.notify(); }
            })))
            .child(div().row().flex_none().h(u(30.)).pl(u(NAMES)).child(div().flex_1().when(hidden > 0., |s| {
                let view = cx.weak_entity();
                s.child(slider("columns", at as f64, 0. ..=hidden as f64, 0., 400., move |to, _, cx| { let _ = view.update(cx, |this, cx| { this.dialog.columns_at = to as f32; cx.notify(); }); }))
            })).child(icon_button("edit", "Pen", 30., theme::WHITE).tip("Edit dungeons").on_click(act(|t| t.ui(UiAction::Show(WindowId::DungeonEdit))))))
            .into_any_element()
    }
}
fn lit_column(cell: Option<(u32, u32)>, dungeon: u32) -> bool { cell.is_some_and(|(_, d)| d == dungeon) }
/// A column's name (`DungeonColumnHeaderTemplate`).
fn head(d: &Dungeon, left: f32, lit: bool) -> Stateful<Div> {
    let color = dungeon_color(d);
    div().id(("head", d.id as usize)).absolute().top_0().left(u(left)).w(u(COLUMN)).h_full().center().bg(color.a(if lit { 0.25 } else { 0.1 })).whitespace_nowrap().text_size(u(11.)).text_color(color)
        .child(d.short_name.clone()).when(lit, |s| s.child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(color)))
        .tip_bare(dungeon_tip(d.id, "Max runs:", true))
}
