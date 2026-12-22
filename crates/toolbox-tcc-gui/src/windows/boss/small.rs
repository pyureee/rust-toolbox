//! The smaller ways to show an enemy: small ones (`SmallMobControl`), Harrowhold's dragons (`DragonControl`) and guild towers (`GuildTowerControl`).
use super::{paint::*, text, Look};
use crate::{draw::{arc, paint_arc, paint_polygon, shape}, parts::abnormality::indicator, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::{cell::RefCell, collections::HashMap, f32::consts::PI, sync::Arc};
use toolbox_tcc::{game::GuildLogo, npc::{self, grouped, one_decimal, Npc}, ShieldStatus, Species, Tcc};

/// How many effects fit next to each other under a small enemy.
const EFFECTS_IN_ROW: usize = 14;
fn mob_height(npc: &Npc, compact: bool) -> f32 {
    if compact { 38. } else { (29.2 + 27. * npc.effects.len().div_ceil(EFFECTS_IN_ROW) as f32).max(38.) }
}
pub fn is_compact(npc: &Npc, all: bool) -> bool { all || npc.hp == 0. }
/// Columns of at most 270, filled from top to bottom.
pub fn columns<'a>(mobs: Vec<&'a Npc>, compact: bool) -> Vec<Vec<&'a Npc>> {
    let mut columns: Vec<Vec<&Npc>> = vec![];
    let mut room = 0.;
    for mob in mobs {
        let height = mob_height(mob, is_compact(mob, compact));
        if columns.is_empty() || height > room { columns.push(vec![]); room = 270.; }
        room -= height;
        if let Some(column) = columns.last_mut() { column.push(mob); }
    }
    columns
}
fn colours(npc: &Npc) -> (Color, Color) {
    if npc.enraged { (theme::TCC_RED_GRADIENT0, theme::TCC_RED_GRADIENT1) } else { (theme::TCC_NORMAL_GRADIENT0, theme::TCC_NORMAL_GRADIENT1) }
}

pub fn mob(npc: &Npc, look: &Look, compact: bool, t: &Tcc) -> Div {
    let (height, hp, colours) = (mob_height(npc, compact), look.hp.value(), colours(npc));
    let farewell = npc.farewell(t.now) as f32;
    let whole = div().relative().flex_none().w(u(if compact { 38. } else { 262. })).h(u(height * (1. - farewell))).when(farewell > 0., |s| s.overflow_hidden());
    let portrait = picture("kr_mob_icon.png").absolute().left(u(2.)).top(u(4.)).size(u(34.)).object_fit(ObjectFit::Contain);
    if compact { return whole.child(shape(move |bounds, window| rhomb_ring(bounds, window, hp, colours)).cover()).child(portrait); }
    whole.child(portrait)
        .child(text(if npc.species == Species::Unknown { "" } else { npc.species.label() }.to_owned(), 9.).absolute().left(u(36.)).top(u(-2.)).text_color(Color::rgb(0xAAAAAA)))
        .child(div().absolute().left(u(36.)).top(u(6.8)).w(u(216.)).h(u(14.4)).line_height(u(14.4)).row().text_size(u(12.))
            .child(div().min_w_0().truncate().mr(u(8.)).text_color(theme::WHITE.a(0.8)).child(npc.name.clone()))
            .child(div().flex_none().whitespace_nowrap().mr(u(4.)).text_size(u(11.)).text_color(theme::WHITE.a(0.3333)).child(grouped(npc.hp)))
            .child(div().flex_1())
            .child(div().flex_none().whitespace_nowrap().text_size(u(11.)).font_weight(FontWeight::BOLD).text_color(theme::WHITE.a(0.8)).child(format!("{:.0} %", npc.percentage()))))
        .child(shape(move |bounds, window| {
            // The edge stays in place at its lower right corner, the filling at its own.
            let mut pen = Pen::new(bounds, window, 29.2);
            pen.framed_bar(28., 21.2, 224., 8., 2., theme::REVAMP_BACKGROUND, theme::REVAMP_BORDER);
            pen.pivot = 27.2;
            pen.gradient_bar(33., 23.2, 218. * hp, 4., colours, false);
        }).cover())
        .child(div().absolute().left(u(34.)).top(u(29.2)).w(u(218.)).flex().flex_wrap().items_start()
            .children(npc.effects.iter().map(|effect| indicator(("effect", effect.abnormality.id as usize), effect, 20., t).ml(u(-6.)))))
}
/// The health of an enemy that is only an icon: a thick ring cut to a rhomb, clockwise from the top.
fn rhomb_ring(bounds: Bounds<Pixels>, window: &mut Window, part: f32, (from, to): (Color, Color)) {
    const REACH: f32 = 18.38;
    let unit = unit(window);
    if part <= 0.001 { return; }
    let (center, end) = (bounds.origin + point(px(19. * unit), px(21. * unit)), 2. * PI * part.min(0.9997));
    let steps = (end / 0.07).ceil() as usize;
    let at = |step: usize, rhomb: bool| {
        let (sin, cos) = (end * step as f32 / steps as f32).sin_cos();
        let reach = unit * if rhomb { REACH / (sin.abs() + cos.abs()) } else { 10. };
        center + point(px(sin * reach), px(-cos * reach))
    };
    let points: Vec<_> = (0..=steps).map(|step| at(step, true)).chain((0..=steps).rev().map(|step| at(step, false))).collect();
    // The original's ring is 80 wide, so only the middle of its colours is seen.
    paint_polygon(window, &points, linear_gradient(135., linear_color_stop(Hsla::from(from), -1.037), linear_color_stop(Hsla::from(to), 2.037)));
}

/// One of the four dragons: health as a ring, its shield as a disc behind the number.
pub fn dragon(npc: &Npc, look: &Look, t: &Tcc) -> Div {
    let color = match npc.template { 1100 => theme::IGNIDRAX, 1101 => theme::TERRADRAX, 1102 => theme::UMBRADRAX, 1103 => theme::AQUADRAX, _ => theme::TRANSPARENT };
    let shield = match npc.shield {
        ShieldStatus::Off => None,
        ShieldStatus::On => Some((theme::MP, ((t.now - npc.shield_since) as f32 / npc::DRAGON_SHIELD_MS as f32).clamp(0., 1.))),
        ShieldStatus::Broken => Some((theme::GREEN, 1.)),
        ShieldStatus::Failed => Some((Color::rgb(0xFF0000), 1.)),
    };
    let ring = |size: f32| div().absolute().left(u(31. - size / 2.)).top(u(29. - size / 2.)).size(u(size));
    let red = Color::rgb(0xFF0000);
    let (hp, mark, rage) = (look.hp.value(), look.mark.value() / 100. * 2. * PI, npc.rage_left(t.now) as f32);
    div().flex_none().m(u(2.)).px(u(4.)).col().items_center().opacity(if npc.selected { 1. } else { 0.45 })
        .child(text(npc.name.clone(), 12.).w(u(62.)).mb(u(5.)).overflow_hidden().text_center())
        .child(div().relative().w(u(62.)).h(u(58.))
            .child(ring(54.).rounded_full().bg(theme::WHITE.a(0.0667)))
            .children(shield.map(|(color, part)| ring(48.).child(arc(0., 360. * part, 24., color).size_full())))
            .child(ring(50.).child(arc(0., 360. * hp, 4., color).size_full()))
            .child(ring(58.).child(shape(move |bounds, window| {
                // The mark points inwards at the health at which it rages next.
                let (center, unit) = (bounds.center(), unit(window));
                let at = |x: f32, y: f32| center + point(px((x * mark.cos() - y * mark.sin()) * unit), px((x * mark.sin() + y * mark.cos()) * unit));
                paint_polygon(window, &[at(-4., -30.), at(4., -30.), at(0., -26.)], red);
            }).size_full()))
            .when(npc.enraged, |s| s.child(ring(58.).child(shape(move |bounds, window| { let width = 3. * unit(window); paint_arc(window, bounds, 0., 360. * rage, width, red) }).size_full())))
            .child(div().cover().center().pr(u(2.)).pb(u(1.)).text_size(u(20.)).child(one_decimal(npc.percentage()))))
}

/// A tower of Civil Unrest with the picture of its guild.
pub fn tower(npc: &Npc, look: &Look, t: &Tcc) -> Div {
    div().flex_none().m(u(5.)).h(u(38.)).flex().opacity(0.85).bg(Color::argb(0xDD22_2233)).border_1().border_color(Color::argb(0x8855_5555)).rounded_tr(u(10.)).drop_shadow()
        .child(guild_logo(t, npc::guild_of(t, npc.entity)).flex_none().size(u(36.)))
        .child(div().relative().flex_1().h(u(36.)).px(u(2.)).flex()
            .child(text(npc.name.clone(), 18.).flex_1().h(u(36.)).line_height(u(36.)).font_weight(FontWeight::THIN))
            .child(div().flex_none().col().items_end()
                .child(text(format!("{:.0}%", npc.percentage()), 16.).font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE.a(0.8)))
                .child(text(grouped(npc.hp), 10.).self_center().mt(u(-4.)).mr(u(2.)).text_color(theme::WHITE.a(0.4667))))
            .child(div().absolute().left_0().right_0().bottom_0().h(u(2.)).bg(theme::BLACK.a(0.25))
                .child(div().h_full().w(relative(look.hp.value())).bg(Color::rgb(0xFFA500)))))
}
/// The picture of a guild, or the usual one while the game hasn't sent it (`LogoInfoToImageConverter`).
pub fn guild_logo(t: &Tcc, guild: u32) -> Img {
    thread_local! { static KNOWN: RefCell<HashMap<u32, (Arc<GuildLogo>, Arc<Image>)>> = RefCell::default(); }
    let Some(logo) = t.game.guild_logos.get(&guild) else { return picture("default_guild_logo.png") };
    KNOWN.with_borrow_mut(|known| {
        if !known.get(&guild).is_some_and(|(old, _)| Arc::ptr_eq(old, logo)) {
            known.insert(guild, (logo.clone(), Arc::new(Image::from_bytes(ImageFormat::Bmp, bitmap(logo)))));
        }
        known.get(&guild).map_or_else(|| picture("default_guild_logo.png"), |(_, image)| img(image.clone()))
    })
}
/// The picture as a BMP file, the simplest thing GPUI reads: rows from the bottom up, blue first.
fn bitmap(logo: &GuildLogo) -> Vec<u8> {
    const SIDE: usize = GuildLogo::SIZE;
    const HEAD: u32 = 54;
    let length = (SIDE * SIDE * 3) as u32;
    let mut file = b"BM".to_vec();
    for number in [HEAD + length, 0, HEAD, 40, SIDE as u32, SIDE as u32, 1 | 24 << 16, 0, length, 0, 0, 0, 0] { file.extend(number.to_le_bytes()); }
    for row in logo.rgba.chunks_exact(SIDE * 4).rev() { for pixel in row.chunks_exact(4) { file.extend([pixel[2], pixel[1], pixel[0]]); } }
    file
}
