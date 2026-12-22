//! One character in full (`DashboardDetailsView`), over the page it was picked on.
use super::{pieces::{Line, *}, View};
use crate::{assets, dialog::Sheet, hub, parts::abnormality, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{dashboard, game::{self, Character, DungeonCooldown, GuardianInfo, SavedBuff, VanguardInfo}, text, Tcc, UiAction, WindowId};

impl View {
    /// `None` when the character is gone.
    pub(super) fn details(&self, t: &Tcc, cx: &mut Context<Sheet<Self>>) -> Option<Div> {
        let c = dashboard::selected(t)?;
        let id = c.id;
        let online = chrono::DateTime::from_timestamp(c.last_online, 0).map_or(String::new(), |time| time.with_timezone(&chrono::Local).format("%H:%M:%S %d/%m/%Y").to_string());
        let place = &c.last_location;
        let place = if place.section == 0 { String::new() } else { game::section_name(t, place.world, place.guard, place.section) };
        let level = if c.level >= 70 { theme::MP_LIGHT } else { theme::HP_LIGHT };
        let fact = |name: &'static str, value: String| div().flex().justify_end().gap(u(4.)).child(name).child(div().text_color(pale(12)).child(value));
        let header = div().flex().flex_none().w_full().h(u(114.))
            .child(icon(c.class.svg(), pale(9)).size(u(70.)).m(u(15.)))
            .child(div().flex_1().min_w_0().mt(u(14.)).col()
                .child(div().truncate().text_size(u(45.)).line_height(u(48.)).font_weight(FontWeight::THIN).text_color(theme::WHITE.a(0.7)).child(c.name.clone()))
                .child(separator(LINE).w(u(360.)).my(u(3.)))
                .child(div().row().text_size(u(15.)).text_color(pale(5)).child(format!("{} -  lv.", c.server_name)).child(div().text_color(level).child(c.level.to_string())).child(" -  ilv.")
                    .child(div().text_color(tier(Some(c.item_level_tier()))).child(format!("{:.2}", c.item_level)))))
            .child(div().flex_none().mt(u(14.)).mr(u(40.)).col().text_size(u(14.)).text_color(pale(6)).child(fact("Last online:", online)).child(fact("Last location:", place))
                .child(fact("Guild:", c.guild_name.clone()))
                .child(div().flex().justify_end().mt(u(4.)).child(button("remove", "Remove character", theme::HP).h(u(22.)).rounded(u(11.)).on_click(cx.listener(move |this, _, _, cx| {
                    hub::with(cx, |t| dashboard::set_hidden(t, id, true));
                    this.dialog.close_details(cx);
                })))));
        let first = div().flex_1().min_w_0().col().gap(u(5.))
            .child(section("Vanguard Initiative").children(quests(c)))
            .child(section("Guardian Legion").children(legion(c)))
            .child(section("Buffs").relative().flex_1().min_h_0().overflow_hidden()
                .child(div().id("info").absolute().top(u(8.)).right(u(8.)).child(icon("Info", pale(5)).size(u(14.))).tip("Buffs are only updated when teleporting, logging out or disconnecting."))
                .child(div().flex().flex_wrap().children(c.buffs.iter().enumerate().filter_map(|(at, buff)| saved_buff(t, at, buff)))));
        let search = &self.search;
        let items = dashboard::inventory(c, &t.db, search.read(cx).text.trim());
        let bag = panel().flex_1().min_w_0().col().overflow_hidden()
            .child(div().relative().flex_none().pt(u(5.)).child(heading("Inventory"))
                .child(div().absolute().top(u(5.)).right(u(5.)).child(icon_button("merged", "OpenLink", 25., theme::WHITE).tip("Open merged inventory")
                    .on_click(act(|t| t.ui(UiAction::Show(WindowId::MergedInventory)))))))
            .child(scroll("bag", &self.bag, div().flex().flex_wrap().content_start().px(u(6.)).children(items.into_iter().map(|item| {
                let name = t.db.item(item.id).map_or_else(|| format!("Unknown item ({})", item.id), |i| i.name.clone());
                slot(("item", item.id as usize), &t.db, item.id, item.amount as i64, grade(&t.db, item.id)).tip(name)
            }))).flex_1())
            .child(super::pieces::search(search.clone()));
        let runs = dashboard::dungeons(&t.db).into_iter().filter_map(|d| Some((d, c.dungeon_info.dungeon_list.iter().find(|r| r.id == d.id)?)));
        let runs = runs.map(|(d, r)| dungeon(d, r, t.game.account.is_elite)).collect::<Vec<_>>();
        let dungeons = panel().flex_1().min_w_0().col().overflow_hidden().child(div().flex_none().pt(u(5.)).child(heading("Dungeons")))
            .child(scroll("runs", &self.dungeon_list, div().col().px(u(8.)).children(runs)).flex_1());
        Some(div().absolute().left(u(185.)).right(u(5.)).occlude().col().rounded(u(5.)).bg(theme::REVAMP_BACKGROUND).border_1().border_color(theme::REVAMP_BORDER).drop_shadow()
            .child(header).child(div().flex_1().min_h_0().flex().gap(u(5.)).p(u(5.)).child(first).child(bag).child(dungeons))
            .child(div().absolute().top(u(6.)).right(u(6.)).child(icon_button("close details", "Close", 20., theme::WHITE).on_click(cx.listener(|this, _, _, cx| this.dialog.close_details(cx))))))
    }
}
fn heading(name: &'static str) -> Div { div().text_center().text_size(u(20.)).line_height(u(26.)).font_weight(FontWeight::THIN).text_color(pale(5)).child(name) }
fn section(name: &'static str) -> Div { panel().px(u(10.)).pt(u(5.)).pb(u(8.)).col().child(heading(name)) }
fn line(name: &'static str, value: i32, max: i32, color: Color) -> Div {
    div().mt(u(3.)).child(div().flex().justify_between().text_color(pale(9)).child(name).child(div().text_color(pale(7)).child(value.to_string())))
        .child(gauge(Line::new(name, value, max, color).part(), 4., color).w_full().mt(u(1.)))
}
fn quests(c: &Character) -> [Div; 3] {
    let (v, color) = (&c.vanguard_info, theme::ASSAULT_STANCE);
    [line("Credits", v.credits, VanguardInfo::MAX_CREDITS, color), line("Daily quests", v.dailies_done, VanguardInfo::MAX_DAILIES, color), line("Weekly quests", v.weeklies_done, v.weeklies_max, color)]
}
fn legion(c: &Character) -> [Div; 3] {
    let (g, color) = (&c.guardian_info, theme::DEFENSIVE_STANCE);
    [line("Credits", g.credits, GuardianInfo::MAX_CREDITS, color), line("Claimed quests", g.claimed, GuardianInfo::MAX_DAILIES, color), line("Cleared quests", g.cleared, GuardianInfo::MAX_DAILIES, color)]
}
fn saved_buff(t: &Tcc, at: usize, buff: &SavedBuff) -> Option<AnyElement> {
    let effect = t.db.abnormality(buff.id)?.clone();
    let color = theme::abnormality(effect.kind);
    let endless = buff.duration >= i32::MAX as u32;
    Some(div().id(("buff", at)).relative().flex_none().size(u(40.)).m(u(3.)).mb(u(12.)).rounded(u(3.)).border(ua(1.5)).border_color(color)
        .children(assets::icon_file(&effect.icon).map(|file| img(file).size_full().rounded(u(2.))))
        .when(!endless, |s| s.child(div().absolute().left_0().right_0().bottom(u(-10.)).flex().justify_center().child(div().px(u(4.)).rounded(u(3.)).bg(Color::rgb(0xEEEEEE)).border_1()
            .border_color(color).text_size(u(9.)).line_height(u(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::BLACK.a(0.85)).child(text::format_duration(buff.duration as i64)))))
        .tip_bare(move |_| abnormality::tooltip(&effect)).into_any_element())
}
/// A dungeon with the runs left and how often it was cleared (hidden in the original's version of this view).
fn dungeon(d: &toolbox_tcc::db::Dungeon, runs: &DungeonCooldown, elite: bool) -> Stateful<Div> {
    let id = d.id as usize;
    let left = runs.available_entries(d);
    div().id(("run", id)).row().flex_none().h(u(24.)).border_b_1().border_color(BACK).tip_bare(dungeon_tip(d.id, "Max daily runs:", false))
        .child(div().flex_none().w(u(45.)).text_color(dungeon_color(d)).child(d.short_name.clone()))
        .child(div().flex_1().min_w_0().truncate().text_color(Color::rgb(0xCCCCCC)).child(d.name.clone()))
        .child(div().flex_none().w(u(24.)).text_right().text_size(u(15.)).font_weight(FontWeight::SEMIBOLD).text_color(entries(left, runs.max_available_entries(d, elite))).child(left.to_string()))
        .child(div().flex_none().w(u(36.)).mr(u(6.)).text_right().text_size(u(13.)).text_color(theme::GOLD.a(0.7)).child(runs.clears.to_string()))
}
