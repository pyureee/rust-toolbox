//! The class window (`ClassWindow`): one layout per class.
use crate::{frame::*, ui::*};
use gpui::{prelude::*, *};
use std::sync::Arc;
use toolbox_tcc::{class::{self, Layout}, db::Db, skill::Skill, Abnormality, Class, Event, Tcc, WindowId};
pub mod archer; pub mod berserker; pub mod brawler; pub mod gunner; pub mod lancer; pub mod mystic; pub mod ninja; pub mod priest;
pub mod pieces; pub mod reaper; pub mod slayer; pub mod sorcerer; pub mod valkyrie; pub mod warrior;

pub struct View;
impl Widget for View {
    const TITLE: &'static str = "Class window";
    /// The layouts have wide margins, which must not keep the mouse from the game.
    const GAPS: bool = true;
    fn new(_: WindowId, _: &mut Context<Frame<Self>>) -> Self { Self }
    fn render(&mut self, t: &mut Tcc, window: &mut Window, _: &mut Context<Frame<Self>>) -> AnyElement {
        let content = match &t.class.layout {
            Layout::None => div().into_any_element(), Layout::Warrior(c) => warrior::draw(c, t, window), Layout::Lancer(c) => lancer::draw(c, t, window),
            Layout::Slayer(c) => slayer::draw(c, t, window), Layout::Berserker(c) => berserker::draw(c, t, window), Layout::Sorcerer(c) => sorcerer::draw(c, t, window),
            Layout::Archer(c) => archer::draw(c, t, window), Layout::Priest(c) => priest::draw(c, t, window), Layout::Mystic(c) => mystic::draw(c, t, window),
            Layout::Reaper(c) => reaper::draw(c, t, window), Layout::Gunner(c) => gunner::draw(c, t, window), Layout::Brawler(c) => brawler::draw(c, t, window),
            Layout::Ninja(c) => ninja::draw(c, t, window), Layout::Valkyrie(c) => valkyrie::draw(c, t, window),
        };
        // The layouts are made with `pieces::Board`, which says itself where they are solid.
        div().p(u(20.)).child(content).into_any_element()
    }
    fn animating(&self, t: &Tcc) -> Option<u64> { t.class.layout.viewer().and_then(|class| class.animating(t)) }
    /// `warrior`, `warrior-arrow`, `lancer`...: a class and one of its scenes.
    fn scene(t: &mut Tcc, name: &str) {
        let (class, scene) = name.split_once('-').unwrap_or((name, "default"));
        match class {
            "lancer" => lancer::scene(t, scene), "slayer" => slayer::scene(t, scene), "berserker" => berserker::scene(t, scene),
            "sorcerer" => sorcerer::scene(t, scene), "archer" => archer::scene(t, scene), "priest" => priest::scene(t, scene),
            "mystic" => mystic::scene(t, scene), "reaper" => reaper::scene(t, scene), "gunner" => gunner::scene(t, scene), "brawler" => brawler::scene(t, scene),
            "ninja" => ninja::scene(t, scene), "valkyrie" => valkyrie::scene(t, scene), _ => warrior::scene(t, scene),
        }
    }
}
/// For pictures: a character of this class that knows these skills and effects, each with its icon.
pub fn log_in(t: &mut Tcc, class: Class, skills: &[(u32, &str)], effects: &[(u32, &str)]) {
    let mut db = Db::default();
    for own in [class, Class::Lancer] { db.skills.entry(own).or_default().extend(skills.iter().map(|(id, icon)| (*id, Skill::new(*id, own, "Skill", "", icon)))); }
    db.abnormalities.extend(effects.iter().map(|(id, icon)| (*id, Arc::new(Abnormality { id: *id, name: "Effect".into(), icon: icon.to_string(), is_show: true, ..Default::default() }))));
    (t.game.me.class, t.game.logged, t.game.me.is_in_combat) = (class, true, true);
    t.set_db(Arc::new(db));
    t.event(Event::LoggedIn);
    debug_assert!(!matches!(t.class.layout, class::Layout::None));
}
