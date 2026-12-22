//! Which dungeons the dashboard has, in which order and with how many runs (`DungeonEditWindow`).
use super::dashboard::{self as window, pieces::*};
use crate::{dialog::*, hub, text_field::{TextEvent, TextField}, theme, ui::*};
use gpui::{prelude::*, *};
use std::{collections::HashMap, path::PathBuf, time::Duration};
use toolbox_tcc::{dashboard, db::Dungeon, ItemLevelTier, ResetMode, Tcc, UiAction, WindowId};

const ROW: f32 = 42.;
const WIDTHS: [f32; 7] = [54., 205., 76., 86., 86., 118., 100.];

/// What the player types for a dungeon.
struct Fields { short: Entity<TextField>, runs: Entity<TextField> }
/// The dungeon being dragged by its picture.
struct Dragged(u32);

pub struct View {
    fields: HashMap<u32, Fields>,
    /// Counts typing: it is taken over once it stops for a moment.
    typed: u32,
    /// The dragged dungeon and its place for now.
    moved: Option<(u32, usize)>,
    list: ScrollHandle,
}
impl Dialog for View {
    const TITLE: &'static str = "Edit dungeons";
    fn new(_: WindowId, _: &mut Window, _: &mut Context<Sheet<Self>>) -> Self { Self { fields: HashMap::new(), typed: 0, moved: None, list: ScrollHandle::new() } }
    fn closed(&mut self, cx: &mut Context<Sheet<Self>>) { self.take_over(cx); self.fields.clear(); }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        // Wherever the mouse was let go, the drag ends with a new picture.
        if !cx.has_active_drag() { if let Some((id, to)) = self.moved.take() { dashboard::move_dungeon(t, id, to); } }
        let mut shown = dashboard::dungeons(&t.db);
        if let Some((id, to)) = self.moved {
            if let Some(from) = shown.iter().position(|d| d.id == id) { let dungeon = shown.remove(from); shown.insert(to.min(shown.len()), dungeon); }
        }
        self.fields.retain(|id, _| shown.iter().any(|d| d.id == *id));
        for d in &shown { if !self.fields.contains_key(&d.id) { self.fields.insert(d.id, Fields { short: field(d.short_name.clone(), cx), runs: field(d.max_base_runs.to_string(), cx) }); } }
        let count = shown.len();
        let rows = shown.iter().filter_map(|d| Some(row(d, dashboard::dungeon_picture(t, d), self.fields.get(&d.id)?, self.moved.is_some_and(|(id, _)| id == d.id)))).collect::<Vec<_>>();
        let heads = ["", "Name", "Short name", "Required ilvl", "Base entries", "Double elite entries", "Reset frequency"];
        card().flex_none().w(u(790.)).h(u(530.)).child(window_title(Self::TITLE, None, cx))
            .child(panel().flex_1().min_h_0().mx(u(10.)).mb(u(10.)).col().overflow_hidden()
                .child(div().flex().flex_none().h(u(24.)).items_center().text_size(u(11.)).text_color(pale(5)).children(heads.iter().zip(WIDTHS).enumerate()
                    .map(|(at, (name, width))| div().flex_none().w(u(width)).when(at > 1, |s| s.text_center()).child(*name))))
                .child(separator(LINE))
                .child(scroll("dungeons", &self.list, div().id("rows").col().children(rows).on_drag_move(cx.listener(move |this, event: &DragMoveEvent<Dragged>, window, cx| {
                    let to = f32::from(event.event.position.y - event.bounds.top()) / (ROW * unit(window));
                    let place = Some((event.drag(cx).0, (to.max(0.) as usize).min(count.saturating_sub(1))));
                    if place != this.dialog.moved { this.dialog.moved = place; cx.notify(); }
                }))).flex_1()))
            .child(div().flex().flex_none().justify_center().mb(u(10.)).child(div().id("add").center().size(u(35.)).rounded_full().cursor_pointer().bg(theme::DEFENSIVE_STANCE).drop_shadow()
                .hover(|s| s.bg(theme::DEFENSIVE_STANCE.mix(theme::WHITE, 0.15))).child(icon("AddCircle", theme::WHITE).size(u(22.))).tip("Add dungeon")
                .on_click(act(|t| t.ui(UiAction::Show(WindowId::NewDungeon))))))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, _: &str) { window::scene(t, "") }
}
impl View {
    /// Save what was typed. Runs that are no number stay as they were.
    fn take_over(&self, cx: &mut Context<Sheet<Self>>) {
        let typed: Vec<(u32, String, Option<i32>)> = self.fields.iter()
            .map(|(id, f)| (*id, f.short.read(cx).text.trim().replace(['\t', '\n', '\r'], " "), f.runs.read(cx).text.trim().parse().ok().filter(|runs| *runs >= 0))).collect();
        hub::with(cx, |t| for (id, short, runs) in typed {
            let Some(d) = t.db.dungeon(id) else { continue };
            let runs = runs.unwrap_or(d.max_base_runs);
            if (d.short_name.as_str(), d.max_base_runs) == (short.as_str(), runs) { continue; }
            dashboard::edit_dungeon(t, id, |d| (d.short_name, d.max_base_runs) = (short, runs));
        });
    }
}
fn field(text: String, cx: &mut Context<Sheet<View>>) -> Entity<TextField> {
    let field = cx.new(|cx| { let mut field = TextField::new("", cx); field.set_text(text, cx); field });
    cx.subscribe(&field, |this, _, event, cx| {
        if !matches!(event, TextEvent::Changed(_)) { return; }
        this.dialog.typed += 1;
        let typed = this.dialog.typed;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let _ = this.update(cx, |this, cx| if this.dialog.typed == typed { this.dialog.take_over(cx); });
        }).detach();
    }).detach();
    field
}
fn row(d: &Dungeon, picture: Option<PathBuf>, fields: &Fields, dragged: bool) -> Div {
    let id = d.id;
    let cell = |at: usize| div().flex_none().w(u(WIDTHS[at])).center();
    let input = |field: &Entity<TextField>| div().w(u(56.)).px(u(5.)).rounded(u(3.)).bg(theme::WHITE.a(0.05)).text_color(TEXT).child(field.clone());
    let key = |name: &'static str| (name, id as usize);
    div().row().flex_none().h(u(ROW)).border_b_1().border_color(BACK).when(dragged, |s| s.bg(theme::WHITE.a(0.07)))
        .child(cell(0).child(div().id(key("drag")).size(u(35.)).center().rounded_full().bg(BACK).border_1().border_color(dungeon_color(d).a(0.5)).cursor_ns_resize()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_drag(Dragged(id), |_, _, _, cx| cx.new(|_| Empty)).tip("Drag to change the order")
            .children(picture.map(|file| img(file).size_full().rounded_full()))))
        .child(div().flex_none().w(u(WIDTHS[1])).pr(u(6.)).child(div().truncate().text_color(TEXT).child(d.name.clone())).child(div().text_size(u(9.)).line_height(u(11.)).text_color(pale(3)).child(id.to_string())))
        .child(cell(2).child(input(&fields.short)))
        .child(cell(3).child(div().text_color(dungeon_color(d)).child(select(key("ilvl"), ItemLevelTier::ALL.iter().map(|tier| tier.label()),
            ItemLevelTier::ALL.iter().position(|tier| tier.id() == d.item_level), move |at, _, cx| hub::with(cx, |t| dashboard::edit_dungeon(t, id, |d| d.item_level = ItemLevelTier::ALL[at].id()))).width(70.))))
        .child(cell(4).child(input(&fields.runs)))
        .child(cell(5).child(check_box(key("elite"), d.doubles_on_elite, 18., move |on, _, cx| hub::with(cx, |t| dashboard::edit_dungeon(t, id, |d| d.doubles_on_elite = on)))))
        .child(cell(6).child(select_enum(key("reset"), d.reset_mode, ResetMode::ALL, |mode| mode.label(), move |mode, t| dashboard::edit_dungeon(t, id, |d| d.reset_mode = mode)).width(90.)))
        .child(icon_button(key("remove"), "Close", 24., theme::HP).tip("Remove").on_click(act(move |t| dashboard::remove_dungeon(t, id))))
}

#[cfg(test)]
mod tests {
    use super::{dashboard, View};
    use crate::dialog::Dialog;
    #[test]
    fn a_dungeon_can_leave_and_come_back_at_the_end() {
        let mut t = toolbox_tcc::testing::tcc();
        View::scene(&mut t, "");
        let first = dashboard::dungeons(&t.db)[0].id;
        dashboard::remove_dungeon(&mut t, first);
        dashboard::add_dungeon(&mut t, first);
        assert_eq!(dashboard::dungeons(&t.db).last().unwrap().id, first);
    }
}
