//! The dashboard (`DashboardWindow`): all characters, their dungeons, today's events and the details of one character.
use crate::{anim::Glide, dialog::*, hub, text_field::{TextEvent, TextField}, theme, ui::*};
use gpui::{prelude::*, *};
use std::collections::HashMap;
use toolbox_tcc::{dashboard::{self, events, Page}, enums::RareGrade, game::{Character, Location, SavedBuff}, Abnormality, Tcc, WindowId};

mod details;
mod dungeons;
mod general;
pub mod pieces;
mod timeline;
use pieces::*;

const PAGES: [(Page, &str); 3] = [(Page::General, "General"), (Page::Dungeons, "Dungeons"), (Page::Timeline, "Timeline (temp)")];

pub struct View {
    /// The lines under the tabs' names.
    marks: [Glide; 3],
    details: Glide,
    /// The bars of the first page by character and place; they grow from nothing when they first show.
    bars: HashMap<(u32, usize), Glide>,
    /// Pictures are taken at once, so nothing may still be growing.
    still: bool,
    menu: bool,
    rows: UniformListScrollHandle,
    dungeon_rows: UniformListScrollHandle,
    /// How far the dungeon table is moved to the left.
    columns_at: f32,
    /// The cell under the mouse: character and dungeon.
    cell: Option<(u32, u32)>,
    event: Option<(usize, usize)>,
    search: Entity<TextField>,
    bag: ScrollHandle,
    dungeon_list: ScrollHandle,
}
impl Dialog for View {
    const TITLE: &'static str = "Dashboard";
    fn new(_: WindowId, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> Self {
        let search = cx.new(|cx| TextField::new("Search...", cx));
        cx.subscribe(&search, |_, _, event, cx| if let TextEvent::Changed(_) = event { cx.notify(); }).detach();
        let still = hub::is_fixture(cx);
        Self { marks: [Glide::at(0.); 3], details: Glide::at(0.), bars: HashMap::new(), still, menu: false, rows: UniformListScrollHandle::new(),
            dungeon_rows: UniformListScrollHandle::new(), columns_at: 0., cell: None, event: None, search, bag: ScrollHandle::new(), dungeon_list: ScrollHandle::new() }
    }
    /// Closing the original's window saves the characters.
    fn closed(&mut self, cx: &mut Context<Sheet<Self>>) { self.menu = false; self.bars.clear(); hub::with(cx, dashboard::save_characters); }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        let bars = t.dashboard.page == Page::General && self.bars.values().any(Glide::running);
        (bars || self.details.running() || self.marks.iter().any(Glide::running)).then_some(16)
    }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        let ms = if self.still { 0 } else { 200 };
        for (mark, (page, _)) in self.marks.iter_mut().zip(PAGES) { mark.go(if page == t.dashboard.page { 1. } else { 0. }, ms); }
        self.details.go(if t.dashboard.show_details && dashboard::selected(t).is_some() { 1. } else { 0. }, ms);
        let open = self.details.value();
        let page = match t.dashboard.page { Page::General => self.general(t, cx), Page::Dungeons => self.dungeons(t, cx), Page::Timeline => self.timeline(t, cx) };
        let more = icon_button("more", "DotsVertical", 32., theme::WHITE).opacity(0.9).on_click(cx.listener(|this, _, _, cx| { this.dialog.menu ^= true; cx.notify(); }))
            .when(self.menu, |s| s.child(self.unhide_menu(t, cx)));
        card().flex_none().w(u(1200.)).h(u(630.))
            .child(div().relative().flex_none().child(window_title(Self::TITLE, Some(more.into_any_element()), cx))
                .child(div().absolute().top_0().bottom_0().left(u(400.)).w(u(400.)).flex().justify_center().children(PAGES.iter().enumerate().map(|(at, (page, name))| {
                    let (page, grown) = (*page, self.marks[at].value());
                    div().id(*name).relative().h_full().px(u(20.)).center().cursor_pointer().text_color(pale(9)).child(*name)
                        .hover(|s| s.bg(theme::gradient(180., BACK.a(0.), BACK)))
                        .child(div().absolute().bottom_0().left(relative(0.5 - grown / 2.)).w(relative(grown)).h(u(3.)).bg(theme::DEFENSIVE_STANCE))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.dialog.close_details(cx);
                            hub::with(cx, |t| dashboard::show_page(t, page));
                        }))
                }))))
            .child(div().relative().flex_1().min_h_0().px(u(5.)).pb(u(5.)).col().child(page)
                .when(open > 0., |s| s.children(self.details(t, cx).map(|details| details.opacity(open).top(u(30. + 20. * (1. - open)))
                    .bottom(u(35. - 20. * (1. - open)))))))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, name: &str) { scene(t, name) }
}
impl View {
    fn close_details(&mut self, cx: &mut Context<Sheet<Self>>) {
        self.search.update(cx, |field, cx| field.set_text(String::new(), cx));
        hub::with(cx, dashboard::hide_details);
        cx.notify();
    }
    /// "Unhide character": the ones taken off the list.
    fn unhide_menu(&self, t: &Tcc, cx: &mut Context<Sheet<Self>>) -> impl IntoElement {
        let hidden = dashboard::characters(t, true);
        deferred(anchored().snap_to_window_with_margin(px(4.)).child(div().id("hidden").occlude().mt(u(16.)).min_w(u(170.)).max_h(u(400.)).overflow_y_scroll().rounded(u(4.)).py(u(4.))
            .bg(theme::DEFAULT_BACKGROUND).border_1().border_color(theme::WHITE.a(0.1)).drop_shadow().text_color(TEXT)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| { this.dialog.menu = false; cx.notify(); }))
            .child(div().px(u(10.)).py(u(3.)).text_color(pale(6)).child("Unhide character"))
            .when(hidden.is_empty(), |s| s.child(div().px(u(10.)).py(u(3.)).text_color(pale(4)).child("Nobody is hidden")))
            .children(hidden.into_iter().map(|c| {
                let id = c.id;
                div().id(("unhide", id as usize)).row().px(u(10.)).py(u(4.)).cursor_pointer().hover(|s| s.bg(theme::WHITE.a(0.08)))
                    .child(icon(c.class.svg(), theme::WHITE.a(0.7)).size(u(15.))).child(div().ml(u(7.)).child(c.name.clone()))
                    .on_click(act(move |t| dashboard::set_hidden(t, id, false)))
            })))).with_priority(10)
    }
}

// ---- pictures
pub(super) fn scene(t: &mut Tcc, name: &str) {
    use toolbox_tcc::{db::{self, Dungeon}, Class, Laurel, ResetMode};
    t.settings.last_language = if name == "na" { "NA".into() } else { "EU-EN".into() };
    let items = [(99, "Golden Plate", RareGrade::Superior), (98, "Silver Plate", RareGrade::Rare), (50, "Strong Canephora Potion", RareGrade::Uncommon),
        (51, "Everful Nostrum", RareGrade::Common), (52, "Dragonwing Scale", RareGrade::Heroic)];
    db::edit(t, |db| {
        let shown = ["AN", "AA", "RK9", "RR", "CS", "GV", "TS", "TSH", "DFH", "BP", "LK", "VSH", "FG", "MM", "SF", "DF", "KN", "CC", "IC", "AW", "PV", "SC", "HH", "KH", "NQ", "GL", "TR",
            "EE", "RM", "BC", "DS", "VH", "WH", "OP"];
        for (at, short) in shown.iter().enumerate() {
            let id = 9000 + at as u32;
            db.dungeons.insert(id, Dungeon { short_name: (*short).into(), item_level: [412, 431, 439, 446, 453, 455, 456][at * 7 / shown.len()], show: true, has_def: true, index: at as i32,
                max_base_runs: 1 + at as i32 % 3, cost: 250 * (at as i32 % 5), reset_mode: if at % 4 == 0 { ResetMode::Weekly } else { ResetMode::Daily }, doubles_on_elite: at % 3 == 0,
                ..Dungeon::new(id, &format!("{} ({short})", ["Antaroth's Abyss", "Red Refuge", "Corrupted Skynest", "Grotto of Lost Souls"][at % 4])) });
        }
        for id in 9100..9140 { db.dungeons.insert(id, Dungeon { index: -1, ..Dungeon::new(id, &format!("Abandoned dungeon {}", id - 9099)) }); }
        for (id, name, grade) in items { db.items.insert(id, db::Item { id, name: name.into(), grade, exp_id: 0, cooldown: 0, icon: String::new() }); }
        for id in 4030..4036 { db.abnormalities.insert(id, std::sync::Arc::new(Abnormality { id, name: format!("Blessing {id}"), ..Abnormality::default() })); }
    });
    let who = [("Foglia", Class::Ninja, 456.5), ("Nymphadora", Class::Mystic, 446.), ("Kelsier", Class::Warrior, 439.), ("Averylongcharactername", Class::Lancer, 431.),
        ("Brisa", Class::Archer, 453.), ("Tiny", Class::Brawler, 412.), ("Moon", Class::Valkyrie, 101.)];
    for (at, (name, class, item_level)) in who.into_iter().enumerate() {
        let n = at as i32;
        let mut c = Character { id: at as u32 + 1, position: n, name: name.into(), class, item_level, level: 70 - n, server_name: "Yurian".into(), guild_name: "Nostrum".into(),
            laurel: Laurel::Gold, hidden: at == 6, coins: 4000, max_coins: 8000, elleon_marks: 130 * n, dragonwing_scales: n, pieces_of_dragon_scroll: 5 * n, last_online: t.now / 1000 - 5000,
            last_location: Location { world: 1, guard: 2, section: 3 }, ..Character::default() };
        (c.vanguard_info.credits, c.vanguard_info.dailies_done, c.vanguard_info.weeklies_done, c.vanguard_info.weeklies_max) = (98_000 - 14_000 * n, 2 * n % 9, 3 * n, 16);
        (c.guardian_info.credits, c.guardian_info.cleared, c.guardian_info.claimed) = (71_000 - 9000 * n, 40 + n, 12 * n);
        c.buffs = (4030..4036).map(|id| SavedBuff { id, duration: (id - 4029) * 1_400_000, stacks: 1 }).collect();
        c.inventory = (0..40).map(|i| toolbox_tcc::game::InventoryItem { slot: i, id: items[i as usize % 5].0 + 1000 * (i / 5), amount: (i as i32 * 37) % 1400 + 1 }).collect();
        for item in &mut c.inventory { if item.id >= 1000 { item.id = 50 + item.slot; } }
        c.dungeon_info.fill(&t.db, false);
        c.dungeon_info.update_available_entries(c.coins, c.max_coins);
        for (i, d) in c.dungeon_info.dungeon_list.iter_mut().enumerate() { d.clears = (i * 13 % 90) as i32; if (i + at) % 3 == 0 { d.entries = 0; } }
        t.game.account.characters.push(c);
    }
    t.game.account.current = Some(2);
    t.dashboard.page = match name { "dungeons" => Page::Dungeons, "timeline" => Page::Timeline, _ => Page::General };
    dashboard::load_events(t);
    if name == "timeline" {
        let group = |t: &Tcc, name: &str, starts: &[(i64, i64, &str)]| events::EventGroup { name: name.into(), remote: false, tooltip: format!("{name} (permanent)"),
            events: starts.iter().map(|(start, length, color)| events::DailyEvent::new(name, color, toolbox_tcc::game::daily::server_time(t).date(), start * 60, length * 60)).collect() };
        let more = vec![group(t, "Civil Unrest", &[(1, 2, "5599ff"), (20, 9, "ff9955")]), group(t, "Guild BAM", &[(14, 0, "ff5566")]), group(t, "Battleground", &[(9, 5, "55cc77"), (16, 3, "55cc77")])];
        t.dashboard.event_groups.extend(more);
    }
    if name == "details" { dashboard::select_character(t, 1); }
}

#[cfg(test)]
mod tests {
    use super::{pieces::*, View};
    use crate::{dialog::Dialog, theme};
    use toolbox_tcc::dashboard;
    #[test]
    fn the_scene_has_something_on_every_page() {
        let mut t = toolbox_tcc::testing::tcc();
        View::scene(&mut t, "details");
        assert_eq!((dashboard::characters(&t, false).len(), dashboard::characters(&t, true).len(), dashboard::dungeons(&t.db).len()), (6, 1, 34));
        assert_eq!(dashboard::selected(&t).unwrap().name, "Foglia");
        assert_eq!(dashboard::merged_inventory(&t, "").len(), 40);
    }
    #[test]
    fn runs_left_have_their_colour() { assert!(entries(3, 3) == theme::GREEN && entries(0, 3) == theme::ASSAULT_STANCE && entries(1, 3) == theme::TIER3_DUNGEON); }
}
