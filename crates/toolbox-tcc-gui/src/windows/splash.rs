//! The picture shown while TCC loads its tables (`TccSplashScreen`). It goes away by itself.
use crate::{anim::Glide, dialog::*, theme, ui::*};
use gpui::{prelude::*, *};
use std::{hash::{BuildHasher, Hasher}, path::PathBuf, time::{Duration, Instant}};
use toolbox_tcc::{settings::VERSION, Tcc, WindowId};

pub struct View {
    /// Picks the picture and the texts of this start.
    chance: u64,
    progress: Glide,
    since: Instant,
    picture: Option<Source>,
    leaving: bool,
}
#[derive(Clone)]
enum Source { File(PathBuf), Own(&'static str) }
/// A failed download must not leave this window on the screen for good.
const LONGEST: Duration = Duration::from_secs(30);
const LOADING: [&str; 4] = ["Pre-loading databases...", "WTB <Patch 28> /w me", "WTS <Mark of Bloodshed> 40k /w me", "Ok but where is my flying EX-TRM????"];
const STARTING: [&str; 3] = ["Starting", "Just move to Genshin Impact :kekw:", "Imagine unironically playing TERA :^)"];

fn chance() -> u64 { std::hash::RandomState::new().build_hasher().finish() }
/// Mostly the plain text, sometimes one of the jokes.
fn line(texts: &[&'static str], chance: u64) -> &'static str {
    if chance % 10 < 6 { texts[0] } else { texts[1 + (chance / 10) as usize % (texts.len() - 1)] }
}
impl View {
    /// One of the pictures in TCC's folder, or one of its two own.
    fn choose(&self, t: &Tcc) -> Source {
        let mut files: Vec<_> = std::fs::read_dir(t.folder.join("resources/images/splash")).into_iter().flatten().flatten().map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|end| end.eq_ignore_ascii_case("jpg"))).collect();
        if files.is_empty() { return Source::Own(["10kdays.jpg", "pleasestandby.jpg"][(self.chance / 100) as usize % 2]); }
        Source::File(files.swap_remove((self.chance / 100) as usize % files.len()))
    }
}
impl Dialog for View {
    const TITLE: &'static str = "TCC";
    const FOCUS: bool = false;
    fn new(_: WindowId, _: &mut Window, _: &mut Context<Sheet<Self>>) -> Self { Self { chance: chance(), progress: Glide::at(0.), since: Instant::now(), picture: None, leaving: false } }
    fn shown(&mut self, _: &mut Window, _: &mut Context<Sheet<Self>>) { *self = Self { chance: chance(), progress: Glide::at(0.), since: Instant::now(), picture: None, leaving: false }; }
    fn animating(&self, _: &Tcc) -> Option<u64> { Some(if self.progress.running() { 16 } else { 250 }) }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        let loaded = t.db.is_loaded();
        self.progress.go(if loaded { 1. } else { 0.5 }, 250);
        if (loaded || self.since.elapsed() > LONGEST) && !std::mem::replace(&mut self.leaving, true) {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(700)).await;
                let _ = this.update(cx, |this, cx| this.close(cx));
            }).detach();
        }
        if self.picture.is_none() { self.picture = Some(self.choose(t)); }
        let picture = match self.picture.clone() { Some(Source::File(path)) => Some(img(path)), Some(Source::Own(name)) => Some(crate::ui::picture(name)), None => None };
        let dark = theme::REVAMP_DARKER_BACKGROUND;
        let name = div().absolute().left(u(20.)).top(u(90.)).col()
            .child(div().flex().items_end().gap(u(7.)).text_color(theme::WHITE.a(0.6)).child(div().text_size(u(36.)).font_weight(FontWeight::SEMIBOLD).child("TCC"))
                .child(div().mb(u(3.)).text_size(u(26.)).font_weight(FontWeight::THIN).child(VERSION.trim_start_matches("TCC "))))
            .child(div().h(px(1.)).mr(u(-20.)).bg(theme::Color::argb(0x33AACCFF)))
            .child(div().mr(u(-20.)).text_right().font_weight(FontWeight::THIN).text_color(theme::WHITE.a(0.47)).child("toolbox mode"));
        div().m(u(20.)).w(u(480.)).col().rounded(u(5.)).overflow_hidden().bg(dark).glow(theme::BACKGROUND_DARK.a(0.5), 20.).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.start_drag()))
            .child(div().relative().h(u(250.)).w_full().overflow_hidden()
                .children(picture.map(|picture| picture.size_full().object_fit(ObjectFit::Cover).rounded_t(u(5.))))
                .child(div().absolute().top_0().bottom_0().left_0().w(relative(0.72)).rounded_tl(u(5.)).bg(theme::gradient(90., dark, dark.a(0.))))
                .child(name)
                .child(div().absolute().left_0().right_0().bottom_0().h(u(2.)).bg(theme::gradient(90., theme::TCC_NORMAL_GRADIENT0, theme::TCC_NORMAL_GRADIENT1))))
            .child(div().relative().py(u(10.)).child(div().absolute().top_0().bottom_0().left_0().w(relative(self.progress.value())).rounded_b(u(5.)).bg(theme::Color::argb(0x2299AAFF)))
                .child(div().text_center().italic().text_color(theme::WHITE.a(0.67)).child(line(if loaded { &STARTING } else { &LOADING }, self.chance))))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, name: &str) { if name == "loaded" { t.db = std::sync::Arc::new(toolbox_tcc::db::Db { language: "EU-EN".into(), ..Default::default() }); } }
}
#[cfg(test)]
mod tests {
    use super::{line, LOADING, STARTING};
    #[test]
    fn most_starts_show_the_plain_text() {
        assert_eq!((line(&LOADING, 5), line(&LOADING, 6), line(&LOADING, 29)), (LOADING[0], LOADING[1], LOADING[3]));
        for chance in 0..100 { line(&STARTING, chance); }
    }
}
