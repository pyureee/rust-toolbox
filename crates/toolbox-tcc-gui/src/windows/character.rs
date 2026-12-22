//! The character's own bars around the picture of the class (`CharacterWindow`).
use crate::{anim::Glide, draw::{paint_line, paint_polygon, rhomb, shape}, frame::*, theme::{self, gradient, Color}, ui::*};
use super::class::{pieces::*, sorcerer};
use gpui::{prelude::*, *};
use toolbox_tcc::{character::*, class::{warrior_stance, Layout}, Class, CustomLaurel, Tcc, WindowId, WarriorStance};

/// The bars glide: what was lost stays behind for a moment, what is gained fills up behind a light bar.
struct Bars { hp: Glide, mp: Glide, st: Glide, shield: Glide, combat: Glide, compact: bool, mode: Glide }
pub struct View { bars: Option<Bars> }
/// How long the bars take.
const MOVE_MS: u64 = 200;
const DARK: Color = Color::argb(0xBB222233);
const SHIELD: Color = Color::rgb(0x018743);
const SHIELD_LIGHT: Color = Color::rgb(0x00FF7F);
/// The side of the class rhomb between the bars.
const MIDDLE: f32 = 100.;

impl Widget for View {
    const TITLE: &'static str = "Character window";
    const GAPS: bool = true;
    fn new(_: WindowId, _: &mut Context<Frame<Self>>) -> Self { Self { bars: None } }
    fn animating(&self, _: &Tcc) -> Option<u64> {
        let bars = self.bars.as_ref()?;
        [bars.hp, bars.mp, bars.st, bars.shield, bars.combat, bars.mode].iter().any(Glide::running).then_some(33)
    }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, _: &mut Context<Frame<Self>>) -> AnyElement {
        let me = &t.game.me;
        let compact = t.settings.character_window_settings.compact_mode;
        let [hp, mp, st, shield] = [me.hp_factor(), me.mp_factor(), me.st_factor(), me.shield_factor()].map(|part| part.clamp(0., 1.) as f32);
        let combat = if me.is_in_combat { 1. } else { 0. };
        let bars = self.bars.get_or_insert_with(|| Bars { hp: Glide::at(hp), mp: Glide::at(mp), st: Glide::at(st), shield: Glide::at(shield), combat: Glide::at(combat), compact, mode: Glide::at(1.) });
        for (glide, to) in [(&mut bars.hp, hp), (&mut bars.mp, mp), (&mut bars.st, st), (&mut bars.shield, shield), (&mut bars.combat, combat)] { glide.go(to, MOVE_MS); }
        if std::mem::replace(&mut bars.compact, compact) != compact { bars.mode = Glide::at(0.); bars.mode.go(1., 300); }

        // Compact puts everything to the right of the rhomb, otherwise the health is on its left.
        let (wide, left) = if compact { (350., 0.) } else { (300., 300.) };
        let at = Place { x: 25., y: 20., hp: if compact { MIDDLE } else { 0. }, mp: left + MIDDLE, wide };
        let shown = |to: f32, glide: &Glide| (to.min(glide.value()), to.max(glide.value()));
        let (hp_color, hp_light) = if me.is_debuffed() { (theme::HP_DEBUFF, theme::HP_DEBUFF_LIGHT) } else { (theme::HP, theme::HP_LIGHT) };
        let (now, behind) = shown(hp, &bars.hp);
        let health = Fill { now, behind, trail: theme::WHITE.a(0.7), color: hp_color, light: hp_light, from: if compact { 0.6 } else { 0. }, high: if compact { 12. } else { 10. }, reverse: !compact, y: 0. };
        let (now, behind) = shown(mp, &bars.mp);
        let mana = Fill { now, behind, trail: theme::MP.a(0.5), color: theme::MP, light: theme::MP_LIGHT, from: 0., high: health.high, reverse: false, y: 0. };
        let (now, behind) = shown(st, &bars.st);
        let stamina_bar = show_stamina_bar(t);
        let gray = Color::rgb(0xDDDDDD);
        let stamina = Fill { now, behind, trail: gray.a(0.3), color: gray, light: gray, from: 1., high: 5., reverse: false, y: mana.high + 3. };
        let guard = Fill { now: bars.shield.value(), behind: 0., trail: SHIELD, color: SHIELD, light: SHIELD_LIGHT, from: 0.6, high: 8., reverse: !compact, y: 0. };
        let (hp_at, shield_at) = if compact { ((-18., 31.), (-33., 16.)) } else { ((0., 50.), (14., 65.)) };
        let mana_high = if stamina_bar { mana.high + 8. } else { mana.high };
        let mana_fills = if stamina_bar { vec![mana, stamina] } else { vec![mana] };

        let whole = div().relative().w(u(left + MIDDLE + wide + 35.)).h(u(MIDDLE + 40.)).opacity(bars.mode.value())
            .child(bar(at.x + at.hp + hp_at.0, at.y + hp_at.1, wide, 1., health.high, vec![health]))
            .when(me.has_shield(), |s| s.child(bar(at.x + at.hp + shield_at.0, at.y + shield_at.1, wide, 1., 8., vec![guard])))
            .child(bar(at.x + at.mp, at.y + 50., wide, -1., mana_high, mana_fills));
        at.texts(whole, t, compact)
            .child(div().absolute().left(u(at.x + left)).top(u(at.y)).size(u(MIDDLE)).child(solid(class_rhomb(t, bars)))).into_any_element()
    }
    /// `compact`, `wide`, `shield`, `wide-shield`, `edge`, `elements`, `ninja`, `fight`.
    fn scene(t: &mut Tcc, name: &str) {
        let class = match name { "edge" => Class::Warrior, "elements" => Class::Sorcerer, "ninja" => Class::Ninja, "fight" => Class::Archer, _ => Class::Lancer };
        super::class::log_in(t, class, &[], &[]);
        let settings = &mut t.settings.character_window_settings;
        settings.compact_mode = !name.starts_with("wide");
        (settings.warrior_show_edge, settings.sorcerer_show_elements, settings.show_stamina) = (true, true, true);
        settings.custom_laurel = if name == "fight" { CustomLaurel::Champion } else { CustomLaurel::Game };
        let me = &mut t.game.me;
        (me.name, me.level, me.item_level, me.crit_factor, me.is_in_combat) = ("Foglio".into(), 70, 452.7, 212., name == "fight");
        (me.hp, me.max_hp, me.mp, me.max_mp, me.st, me.max_st) = (143_250., 191_000, 2360., 3100, if name == "ninja" { 100. } else { 740. }, if name == "ninja" { 100 } else { 1200 });
        if name.ends_with("shield") { (me.shield, me.max_shield) = (30_000., 42_000); }
        if name == "fight" { me.debuff_ids.push(1); }
        let now = t.now;
        match &mut t.class.layout {
            Layout::Warrior(warrior) => { warrior.stance = WarriorStance::Assault; warrior.edge.set(7, now); }
            Layout::Sorcerer(sorcerer) => sorcerer.set_elements(toolbox_tcc::FusionElements { flame: true, frost: false, arcane: true }),
            _ => {}
        }
    }
}

// ---- the bars
/// What fills a bar, from `y` on inside of its frame.
#[derive(Clone, Copy)]
struct Fill { now: f32, behind: f32, trail: Color, color: Color, light: Color, /** where it starts to get lighter */ from: f32, high: f32, /** from right to left */ reverse: bool, y: f32 }
/// A leaning bar with its frame; `lean` 1 moves the bottom to the right, -1 to the left, by as much as it is high.
fn bar(x: f32, y: f32, wide: f32, lean: f32, inner: f32, fills: Vec<Fill>) -> Div {
    let high = inner + 6.;
    let paint = shape(move |bounds, window| {
        let unit = unit(window);
        let area = move |x0: f32, x1: f32, y0: f32, y1: f32| [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| bounds.origin + point(px((x + lean * y) * unit), px(y * unit)));
        paint_polygon(window, &area(0., wide, 0., high), DARK);
        // The frame, 2 wide on the sides and 1 above and below.
        for (x0, x1, y0, y1) in [(0., wide, 0., 1.), (0., wide, high - 1., high), (0., 2., 1., high - 1.), (wide - 2., wide, 1., high - 1.)] { paint_polygon(window, &area(x0, x1, y0, y1), theme::REVAMP_BORDER); }
        let full = wide - 10.;
        for fill in fills {
            let (top, bottom) = (3. + fill.y, 3. + fill.y + fill.high);
            // From one part of a filled length to another, counted from where the bar begins.
            let part = |length: f32, from: f32, to: f32| {
                let (a, b) = (length * full * from, length * full * to);
                if fill.reverse { area(wide - 5. - b, wide - 5. - a, top, bottom) } else { area(5. + a, 5. + b, top, bottom) }
            };
            if fill.behind > fill.now { paint_polygon(window, &part(fill.behind, 0., 1.), fill.trail); }
            if fill.now * full < 0.5 { continue; }
            paint_polygon(window, &part(fill.now, 0., 1.), fill.color);
            if fill.from >= 1. { continue; }
            paint_polygon(window, &part(fill.now, fill.from, 1.), if fill.reverse { gradient(90., fill.light, fill.color) } else { gradient(90., fill.color, fill.light) });
            // The bright tip. A gradient would not lean with the bar, so it is made of a few steps on top of each other.
            for step in 0..4 { paint_polygon(window, &part(fill.now, 0.98 + 0.005 * step as f32, 1.), fill.light.mix(theme::WHITE, (step as f32 + 0.5) / 4.)); }
        }
    });
    // Each bar's own row takes the mouse, also where it leans out.
    div().absolute().left(u(x)).top(u(y)).w(u(wide)).h(u(high)).child(solid(paint.size_full()).size_full())
}

// ---- the texts
/// Where the two sides begin.
struct Place { x: f32, y: f32, hp: f32, mp: f32, wide: f32 }
/// How a text lies in its column.
#[derive(Clone, Copy)]
enum Side { Left(f32), Middle(f32), Right(f32) }
impl Place {
    /// A row of texts in the column beginning at `column`, its middle at the height `y`.
    fn row(&self, column: f32, y: f32, side: Side, texts: impl IntoElement) -> Div {
        let row = div().absolute().top(u(self.y + y - 12.)).h(u(24.)).row();
        let row = match side {
            Side::Left(gap) => row.left(u(self.x + column + gap)),
            Side::Middle(shift) => row.left(u(self.x + column + shift)).w(u(self.wide)).justify_center(),
            Side::Right(gap) => row.left(u(self.x + column)).w(u(self.wide - gap)).justify_end(),
        };
        row.child(texts)
    }
    fn texts(&self, whole: Div, t: &Tcc, compact: bool) -> Div {
        let me = &t.game.me;
        let pair = |now: f32, max: i64| div().row().child(text(format!("{now:.0}"), 16., 0xEEEEEE)).child(text("/", 13., 0xCCCCCC).ml(u(3.)).mr(u(2.))).child(text(max.to_string(), 13., 0xCCCCCC));
        let percent = {
            let digits = format!("{:.1}", me.hp_factor() * 100.);
            format!("{} %", digits.strip_suffix(".0").unwrap_or(&digits))
        };
        let shielded = me.has_shield();
        let (total, share, mana) = if compact { ((41., Side::Middle(0.)), (40., Side::Right(30.)), (58.5, Side::Middle(0.))) } else { ((44.5, Side::Right(5.)), (43.5, Side::Middle(0.)), (43., Side::Left(5.))) };
        let (x, bottom) = match (compact, shielded) { (true, false) => (-12., 32.), (true, true) => (-20., 17.), (false, false) => (20., 85.), (false, true) => (34., 100.) };
        let guard = |color| text(format!("{:.0} / {}", me.shield, me.max_shield), 14., color);
        whole.child(self.row(self.hp, bottom - 10., Side::Left(x), solid(about(t))).when(shielded, |s| s.opacity(0.5)))
            .child(self.row(self.hp, share.0, share.1, text(percent, 16., 0xEEEEEE)))
            .child(self.row(self.hp, total.0, total.1, pair(me.total_hp(), me.max_hp)))
            .child(self.row(self.mp, mana.0, mana.1, pair(me.mp, me.max_mp.into())))
            .when(show_stamina_bar(t), |s| s.child(self.row(self.mp, if compact { 84. } else { 82. }, Side::Right(if compact { 28. } else { 25. }), text(format!("{:.0}", me.st), 16., 0xEEEEEE))))
            .when(shielded, |s| s.child(if compact { self.row(self.hp, 22., Side::Middle(5.), guard(0xDDDDDD)) } else { self.row(self.hp, 71., Side::Middle(20.), guard(0xDDDDDD)) }))
    }
}
fn text(text: impl Into<SharedString>, size: f32, color: u32) -> Div { shadowed(text).text_size(u(size)).line_height(u(size * 1.3)).text_color(Color::rgb(color)) }
/// Level, name, whether they lead the group, item level and crit factor.
fn about(t: &Tcc) -> Div {
    let me = &t.game.me;
    let sign = |id: &'static str, name, tip| div().id(id).flex_none().size(u(15.)).mr(u(3.)).child(icon(name, Color::rgb(0xEEEEEE)).size_full()).tip(tip);
    div().row().child(text(format!("Lv.{}", me.level), 14., 0xCCCCCC)).child(text(me.name.clone(), 16., 0xEEEEEE).ml(u(5.)))
        // The crown keeps its place while it isn't shown.
        .child(div().flex_none().size(u(15.)).ml(u(5.)).when(am_i_leader(t), |s| s.child(icon("Crown", Color::rgb(0xFFA500)).size_full())))
        .child(div().ml(u(10.)).child(sign("item-level", "Weapon", "Item level"))).child(text(format!("{:.1}", me.item_level), 14., 0xCCCCCC))
        .child(div().ml(u(20.)).child(sign("crit", "CrossedSwords", "Current crit factor"))).child(text(format!("{:.0}", me.crit_factor), 14., 0xCCCCCC))
}

// ---- the class
fn class_rhomb(t: &Tcc, bars: &Bars) -> Div {
    let (class, combat, stamina) = (t.my_class(), bars.combat.value(), bars.st.value());
    let (resource, with_elements, with_edge) = (show_resource(t), show_elements(t), show_edge(t));
    let middle = |side: f32| div().absolute().left(u((MIDDLE - side) / 2.)).top(u((MIDDLE - side) / 2.)).size(u(side)).center();
    let (light, color) = match class {
        Class::Gunner => (theme::WILLPOWER_LIGHT, theme::WILLPOWER), Class::Brawler => (theme::RAGE_LIGHT, theme::RAGE), Class::Ninja => (theme::ARCANE_LIGHT, theme::ARCANE), _ => (theme::WHITE, theme::WHITE),
    };
    let full = resource && t.game.me.st_factor() >= 1.;
    let sign_glow = if t.game.me.is_in_combat { theme::TCC_RED_GRADIENT1 } else { theme::MP_LIGHT };
    let sign = |color: Color| icon(&format!("Class{}", class.name()), color).size(u(28.));
    // Shadows only come in boxes: the sign's glow is the sign itself, a little shifted all around.
    let glow = (0..16).map(|i| {
        let (y, x) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
        let far = if i < 8 { 1.5 } else { 3. };
        sign(sign_glow.a(if i < 8 { 0.12 } else { 0.06 })).absolute().left(u(x * far)).top(u(y * far))
    });
    let (elements, boosts) = elements(t);
    div().relative().size(u(MIDDLE))
        .when(full, |s| s.child(middle(MIDDLE - 6.).child(shape(move |bounds, window| { let reach = 16. * unit(window); paint_soft_rhomb(window, bounds, reach, color.a(0.75)); }).size_full())))
        .child(middle(MIDDLE).child(backdrop(if with_elements { "char_window_bg_sorc.png" } else { "char_window_bg.png" }, MIDDLE)))
        .child(middle(MIDDLE).child(backdrop("char_window_fg.png", MIDDLE)))
        .when(combat > 0.01, |s| s.child(middle(46. * std::f32::consts::SQRT_2).opacity(combat).child(shape(|bounds, window| {
            // The glow only goes inwards.
            let unit = unit(window);
            for (i, alpha) in [0.5, 0.36, 0.25, 0.16, 0.09, 0.04].into_iter().enumerate() {
                paint_line(window, &rhomb(bounds, (1.4 + 2.8 * i as f32) * unit), 2. * unit, true, theme::TCC_RED_GRADIENT1.a(alpha));
            }
            paint_line(window, &rhomb(bounds, 0.7 * unit), unit, true, theme::TCC_RED_GRADIENT1);
        }).size_full())))
        .when(resource, |s| s.child(middle(82.).opacity(if full { 1. } else { 0.8 }).child(rhomb_arc(222., 222. + 276. * stamina, 4., light, Some((color, 10.))).size_full())))
        .children(laurel_picture(laurel(t)).map(|file| picture(&format!("Icon_Laurels/{file}.png")).absolute().left(u(-3.)).top(u(-2.)).size(u(106.))))
        .when(with_elements, |s| s.child(middle(MIDDLE).child(sorcerer::elements(elements, boosts, &sorcerer::ElementSizes::CHARACTER))))
        .when(with_edge, |s| s.child(middle(MIDDLE).child(EdgeRhomb { value: edge(t), stance: warrior_stance(t) })))
        .when(class != Class::None, |s| s.child(middle(28.).child(div().relative().size_full().opacity(if with_edge { 0.2 } else { 1. }).children(glow).child(sign(Color::rgb(0xEEEEEE)).absolute().left_0().top_0()))))
        .when(resource, |s| s.child(div().absolute().left_0().right_0().top(u(-18.)).flex().justify_center().child(text(format!("{:.0}", t.game.me.st), 20., 0xFFFFFF).opacity(0.87))))
}
/// `LaurelImageConverter` for the big rhomb.
fn laurel_picture(laurel: CustomLaurel) -> Option<&'static str> {
    Some(match laurel {
        CustomLaurel::None | CustomLaurel::Game => return None,
        CustomLaurel::Bronze => "bronze_kr_big", CustomLaurel::Silver => "silver_kr_big", CustomLaurel::Gold => "gold_kr_big", CustomLaurel::Diamond => "diamond_kr_big",
        CustomLaurel::Champion => "champion_kr_big", CustomLaurel::ChampionPink => "champion_kr_big_2", CustomLaurel::ChampionBlack => "champion_kr_big_black",
        CustomLaurel::RainbowBySnug => "rainbow_by_snug_big", CustomLaurel::WhitebyYngir => "champion_kr_big_white",
    })
}
