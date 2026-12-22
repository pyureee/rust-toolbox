//! What the character window works out from the rest (`CharacterWindowViewModel`): the numbers are in `game.me`,
//! edge, stance and elements in the class's own layout.
use crate::{class::Layout, enums::*, Event, Module, Tcc, WindowId};

#[derive(Clone, Debug, Default)]
pub struct State {}
pub const MODULE: Module = Module { on_event, ..Module::new("character") };
fn on_event(t: &mut Tcc, event: &Event) {
    if matches!(event, Event::Combat(_) | Event::Group(_) | Event::LeaderChanged | Event::LoggedIn | Event::LoggedOut | Event::Alive(_)) { t.touch(WindowId::Character); }
}
/// `ShowRe`: the ring around the class for what it builds up.
pub fn show_resource(t: &Tcc) -> bool {
    matches!(t.my_class(), Class::Brawler | Class::Gunner | Class::Ninja | Class::Valkyrie) && t.settings.character_window_settings.show_stamina
}
pub fn show_elements(t: &Tcc) -> bool { t.my_class() == Class::Sorcerer && t.settings.character_window_settings.sorcerer_show_elements }
pub fn show_edge(t: &Tcc) -> bool { t.my_class() == Class::Warrior && t.settings.character_window_settings.warrior_show_edge }
/// `ShowLeaderIcon`.
pub fn am_i_leader(t: &Tcc) -> bool { t.game.group.am_i_leader(&t.game.me.name) }
/// The small bar under the mana (`StaminaBarVisibilityConverter`).
pub fn show_stamina_bar(t: &Tcc) -> bool { matches!(t.my_class(), Class::Warrior | Class::Lancer | Class::Archer) }
/// The laurel chosen in the settings, or the one the character has.
pub fn laurel(t: &Tcc) -> CustomLaurel {
    match t.settings.character_window_settings.custom_laurel { CustomLaurel::Game => t.game.me.laurel.into(), chosen => chosen }
}
pub fn edge(t: &Tcc) -> i32 { if let Layout::Warrior(warrior) = &t.class.layout { warrior.edge.value } else { 0 } }
/// The sorcerer's elements and which of them are boosted.
pub fn elements(t: &Tcc) -> (FusionElements, FusionElements) {
    if let Layout::Sorcerer(sorcerer) = &t.class.layout { (sorcerer.elements, sorcerer.boosts) } else { Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_class_shows_its_own_thing() {
        let mut t = crate::testing::tcc();
        let mut shown = |class| { t.game.me.class = class; (show_resource(&t), show_elements(&t), show_edge(&t), show_stamina_bar(&t)) };
        assert_eq!(shown(Class::Gunner), (false, false, false, false));
        assert_eq!(shown(Class::Valkyrie), (false, false, false, false));
        assert_eq!(shown(Class::Warrior), (false, false, false, true));
        t.edit_settings(|s| { let s = &mut s.character_window_settings; (s.warrior_show_edge, s.sorcerer_show_elements, s.show_stamina) = (true, true, true); });
        let mut shown = |class| { t.game.me.class = class; (show_resource(&t), show_elements(&t), show_edge(&t), show_stamina_bar(&t)) };
        assert_eq!([shown(Class::Valkyrie), shown(Class::Gunner)], [(true, false, false, false); 2]);
        assert_eq!(shown(Class::Warrior), (false, false, true, true));
        assert_eq!(shown(Class::Sorcerer), (false, true, false, false));
    }
    #[test]
    fn the_chosen_laurel_wins_over_the_real_one() {
        let mut t = crate::testing::tcc();
        t.game.me.laurel = Laurel::Gold;
        assert_eq!(laurel(&t), CustomLaurel::Gold);
        t.edit_settings(|s| s.character_window_settings.custom_laurel = CustomLaurel::ChampionPink);
        assert_eq!(laurel(&t), CustomLaurel::ChampionPink);
    }
}
