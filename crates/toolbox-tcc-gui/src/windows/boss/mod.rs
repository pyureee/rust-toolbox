//! The NPC window (`BossWindow`): big gauges for bosses, small ones for the rest, guild towers, and the dragons of Harrowhold's first phase.
use crate::{anim::Glide, frame::*, hub, native, parts::abnormality::indicator, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::{collections::HashMap, time::{Duration, Instant}};
use toolbox_tcc::{npc::{self, Npc}, HarrowholdPhase, ShieldStatus, Tcc, WindowId};

mod gage;
mod paint;
mod scene;
mod small;
pub use small::guild_logo;

/// How long the menu button stays after the mouse left (`ShowMenuButtonTimer`).
const BUTTON_STAYS: Duration = Duration::from_secs(5);
/// The parts of an enemy that move, and whether the mouse is on it.
pub struct Look { hp: Glide, mark: Glide, mouse: bool, left_at: Option<Instant> }
impl Default for Look { fn default() -> Self { Self { hp: Glide::at(1.), mark: Glide::at(100.), mouse: false, left_at: None } } }
impl Look {
    fn follow(&mut self, npc: &Npc) {
        self.hp.go(npc.hp_factor() as f32, if npc.is_boss { 150 } else { 250 });
        self.mark.go(npc.enrage_mark() as f32, 250);
        if self.left_at.is_some_and(|at| at.elapsed() >= BUTTON_STAYS) { self.left_at = None; }
    }
    fn button(&self) -> bool { self.mouse || self.left_at.is_some() }
}
pub struct View { looks: HashMap<u64, Look>, menu: Option<u64> }
type Cx<'a> = Context<'a, Frame<View>>;

impl Widget for View {
    const TITLE: &'static str = "NPC window";
    const GAPS: bool = true;
    fn new(_: WindowId, cx: &mut Context<Frame<Self>>) -> Self {
        // The window can be switched off while its menu is open.
        cx.on_release(|frame, cx| if frame.widget.menu.is_some() { keep_order(cx, false) }).detach();
        Self { looks: HashMap::new(), menu: None }
    }
    fn render(&mut self, t: &mut Tcc, window: &mut Window, cx: &mut Cx) -> AnyElement {
        self.looks.retain(|entity, _| npc::find(t, *entity).is_some());
        for npc in t.npc.list.iter().filter(|npc| npc.visible || npc.is_dragon()) { self.looks.entry(npc.entity).or_default().follow(npc); }
        self.close_forgotten_menu(window, cx);
        let content = if t.npc.phase == HarrowholdPhase::Phase1 { self.dragons(t) } else { self.enemies(t, cx) };
        div().text_size(u(12.)).font_weight(FontWeight::NORMAL)
            // The menu is part of this window, so there must be room for it.
            .when(self.menu.is_some(), |s| s.pb(px(60.)).pr(px(120.)))
            .child(content)
            .on_mouse_down(MouseButton::Left, cx.listener(|frame, event: &MouseDownEvent, _, cx| {
                if event.click_count == 2 { hub::with(cx, npc::copy_hp); } else { frame.start_drag(cx); }
            }))
            .into_any_element()
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        if self.looks.values().any(|look| look.hp.running() || look.mark.running()) { return Some(33); }
        let npcs = t.npc.list.iter().filter(|npc| npc.visible || npc.is_dragon());
        let mut soonest = if self.menu.is_some() { 100 } else if self.looks.values().any(|look| look.left_at.is_some()) { 500 } else { u64::MAX };
        for npc in npcs {
            let effects = npc.effects.iter().filter(|effect| !effect.endless() && effect.left_ms(t.now) > 0).map(|effect| if effect.left_ms(t.now) > 20_000 { 900 } else { 100 });
            let own = [(npc.farewell(t.now) > 0., 33), (npc.enraged && !npc.pattern.stays && npc.pattern.duration != 0, 100), (npc.shield == ShieldStatus::On, 100),
                (npc.leaving.is_some(), 100), (npc.timer.is_some_and(|timer| timer.started.is_some()), 250)];
            soonest = own.into_iter().filter(|(on, _)| *on).map(|(_, ms)| ms).chain(effects).fold(soonest, u64::min);
        }
        (soonest != u64::MAX).then_some(soonest)
    }
    fn hidden(&self, t: &Tcc) -> bool { !t.npc.list.iter().any(|npc| npc.visible || npc.is_dragon()) }
    fn scene(t: &mut Tcc, name: &str) { scene::fill(t, name); }
}
impl View {
    /// `DefaultEnemyWindowLayout`. TCC has layouts for Harrowhold's other phases too, but never uses them.
    fn enemies(&self, t: &Tcc, cx: &mut Cx) -> Div {
        let (bosses, mobs, towers, compact) = (npc::bosses(t), npc::mobs(t), npc::towers(t), npc::is_compact(t));
        let look = |npc: &Npc| self.looks.get(&npc.entity);
        div().flex().items_start()
            .when(!bosses.is_empty(), |s| s.child(div().flex_none().col().max_h(u(340.)).overflow_hidden()
                .children(bosses.into_iter().filter_map(|npc| Some(self.enemy(npc, gage::gage(npc, look(npc)?, t), cx))))))
            .when(!mobs.is_empty(), |s| s.child(div().flex_none().flex().items_start().m(u(5.))
                .children(small::columns(mobs, compact).into_iter().map(|column| div().flex_none().col().items_start()
                    .children(column.into_iter().filter_map(|npc| Some(self.enemy(npc, small::mob(npc, look(npc)?, small::is_compact(npc, compact), t), cx))))))))
            .when(!towers.is_empty(), |s| s.child(div().flex_none().col().max_h(u(100.)).overflow_hidden()
                .children(towers.into_iter().filter_map(|npc| Some(solid(small::tower(npc, look(npc)?, t)))))))
    }
    /// `Phase1BossControl`: the four dragons, and below them the effects on the one the player fights.
    fn dragons(&self, t: &Tcc) -> Div {
        let selected = t.npc.selected_dragon.and_then(|entity| npc::find(t, entity));
        div().m(u(5.)).col().items_center()
            .child(solid(div().relative().child(div().cover().opacity(0.85).rounded(u(3.)).bg(Color::argb(0xDD22_2233)).border_1().border_color(Color::argb(0x8855_5555)).drop_shadow())
                .child(div().relative().flex().py(u(5.)).children(npc::dragons(t).filter_map(|npc| Some(small::dragon(npc, self.looks.get(&npc.entity)?, t)))))))
            .child(div().w_full().flex().items_start().py(u(5.))
                .children(selected.into_iter().flat_map(|npc| &npc.effects).map(|effect| solid(indicator(("effect", effect.abnormality.id as usize), effect, 30., t)).m(u(2.)))))
    }
    /// What every enemy has around its gauge: under the mouse it shows the button for its menu.
    fn enemy(&self, npc: &Npc, gauge: Div, cx: &mut Cx) -> Div {
        let (entity, is_boss) = (npc.entity, npc.is_boss);
        let (left, top, size) = if is_boss { (1., 0., 14.) } else { (0., -7., 12.) };
        let shown = self.menu == Some(entity) || self.looks.get(&entity).is_some_and(Look::button);
        let button = div().id("menu").absolute().left(u(left)).top(u(top)).size(u(size)).center().rounded_full().bg(theme::WHITE.a(0.2))
            .opacity(0.5).hover(|s| s.opacity(1.)).cursor_pointer().tip("Blacklist or change type").child(icon("DotsVertical", theme::WHITE).size(u(10.)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |frame, _, _, cx| frame.widget.open_menu(Some(entity), cx)));
        solid(div().id(("npc", entity)).child(gauge.when(shown, |s| s.child(button)).when(self.menu == Some(entity), |s| s.child(self.menu(entity, is_boss, (left, top + size), cx))))
            .on_hover(cx.listener(move |frame, inside: &bool, _, cx| {
                let look = frame.widget.looks.entry(entity).or_default();
                (look.mouse, look.left_at) = (*inside, (!inside).then(Instant::now));
                cx.notify();
            }))).flex_none()
    }
    fn menu(&self, entity: u64, is_boss: bool, (left, top): (f32, f32), cx: &mut Cx) -> Div {
        let item = |id: &'static str, name: &'static str, choose: fn(&mut Tcc, u64), cx: &mut Cx| div().id(id).pl(px(32.)).pr(px(30.)).py(px(5.)).cursor_pointer()
            .whitespace_nowrap().hover(|s| s.bg(theme::WHITE.a(0.2))).child(name)
            .on_click(cx.listener(move |frame, _, _, cx| { frame.widget.open_menu(None, cx); hub::with(cx, |t| choose(t, entity)); }));
        div().absolute().left(u(left)).top(u(top)).child(deferred(anchored().snap_to_window_with_margin(px(2.)).child(
            solid(div().occlude().text_size(px(12.)).line_height(px(15.)).text_color(theme::WHITE).bg(theme::REVAMP_DARKER_BACKGROUND).rounded(px(4.)).drop_shadow()
                .child(item("type", if is_boss { "Use small bar" } else { "Use boss bar" }, npc::toggle_boss, cx)).child(item("blacklist", "Blacklist", npc::blacklist, cx)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(|frame, _, _, cx| frame.widget.open_menu(None, cx))),
        )).with_priority(5))
    }
    /// While it is open no other window is raised above it (`TccContextMenu`).
    fn open_menu(&mut self, entity: Option<u64>, cx: &mut Cx) {
        if self.menu.is_some() != entity.is_some() { keep_order(cx, entity.is_some()); }
        self.menu = entity;
        cx.notify();
    }
    /// A click somewhere else, or the end of its enemy, closes the menu.
    fn close_forgotten_menu(&mut self, window: &Window, cx: &mut Cx) {
        let Some(entity) = self.menu else { return };
        let outside = || {
            let (x, y) = native::cursor();
            native::left_button_down() && native::handle(window).and_then(native::Handle::rect).is_some_and(|rect| !rect.contains(x, y))
        };
        if !self.looks.contains_key(&entity) || outside() { self.open_menu(None, cx); }
    }
}
/// Plain text in one line of the original's height.
fn text(value: String, size: f32) -> Div { div().whitespace_nowrap().text_size(u(size)).line_height(u(size * 1.2)).child(value) }
