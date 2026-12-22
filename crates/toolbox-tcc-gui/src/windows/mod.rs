//! Every window of TCC.
use crate::{dialog::{self, Dialog}, frame::{self, Widget}, hub::Entry};
use gpui::App;
use toolbox_tcc::{Tcc, WindowId};

pub mod abnormal_config;
pub mod boss;
pub mod buffs;
pub mod character;
pub mod chat;
pub mod chat_settings;
pub mod civil_unrest;
pub mod class;
pub mod cooldowns;
pub mod dashboard;
pub mod dungeon_edit;
pub mod flight;
pub mod floating_button;
pub mod friend_message;
pub mod fubh;
pub mod group;
pub mod laurel_selection;
pub mod lfg;
pub mod lfg_filter;
pub mod loot;
pub mod loot_filter;
pub mod merged_inventory;
pub mod message_box;
pub mod moongourd;
pub mod new_dungeon;
pub mod notification_area;
pub mod perf_monitor;
pub mod player_menu;
pub mod settings;
pub mod skill_config;
pub mod splash;
pub mod system_messages;
pub mod welcome;

pub fn is_widget(id: WindowId) -> bool { WindowId::WIDGETS.contains(&id) || matches!(id, WindowId::Chat(_)) }

/// Something to do with the type of a window.
trait Visitor { type Out; fn widget<W: Widget>(self) -> Self::Out; fn dialog<D: Dialog>(self) -> Self::Out; }
fn visit<V: Visitor>(id: WindowId, visitor: V) -> V::Out {
    use WindowId as W;
    match id {
        W::Cooldowns => visitor.widget::<cooldowns::View>(), W::Character => visitor.widget::<character::View>(), W::Boss => visitor.widget::<boss::View>(),
        W::Buffs => visitor.widget::<buffs::View>(), W::Group => visitor.widget::<group::View>(), W::Class => visitor.widget::<class::View>(),
        W::CivilUnrest => visitor.widget::<civil_unrest::View>(), W::FloatingButton => visitor.widget::<floating_button::View>(),
        W::NotificationArea => visitor.widget::<notification_area::View>(), W::Flight => visitor.widget::<flight::View>(),
        W::PerfMonitor => visitor.widget::<perf_monitor::View>(), W::LootDistribution => visitor.widget::<loot::View>(), W::Chat(_) => visitor.widget::<chat::View>(),
        W::Lfg => visitor.dialog::<lfg::View>(), W::Dashboard => visitor.dialog::<dashboard::View>(), W::Settings => visitor.dialog::<settings::View>(),
        W::SkillConfig => visitor.dialog::<skill_config::View>(), W::SelfAbnormalConfig | W::GroupAbnormalConfig => visitor.dialog::<abnormal_config::View>(),
        W::SystemMessagesConfig => visitor.dialog::<system_messages::View>(), W::LfgFilterConfig => visitor.dialog::<lfg_filter::View>(),
        W::LootFilterConfig => visitor.dialog::<loot_filter::View>(), W::DungeonEdit => visitor.dialog::<dungeon_edit::View>(),
        W::NewDungeon => visitor.dialog::<new_dungeon::View>(), W::LaurelSelection => visitor.dialog::<laurel_selection::View>(),
        W::MergedInventory => visitor.dialog::<merged_inventory::View>(), W::PlayerMenu => visitor.dialog::<player_menu::View>(),
        W::MessageBox => visitor.dialog::<message_box::View>(), W::Welcome => visitor.dialog::<welcome::View>(), W::Splash => visitor.dialog::<splash::View>(),
        W::Fubh => visitor.dialog::<fubh::View>(), W::FriendMessage => visitor.dialog::<friend_message::View>(), W::Moongourd => visitor.dialog::<moongourd::View>(),
        W::ChatSettings(_) => visitor.dialog::<chat_settings::View>(),
    }
}
pub(crate) fn open(id: WindowId, cx: &mut App) -> anyhow::Result<Option<Entry>> {
    struct Open<'a>(WindowId, &'a mut App);
    impl Visitor for Open<'_> {
        type Out = anyhow::Result<Option<Entry>>;
        fn widget<W: Widget>(self) -> Self::Out { frame::open::<W>(self.0, self.1) }
        fn dialog<D: Dialog>(self) -> Self::Out { dialog::open::<D>(self.0, self.1) }
    }
    visit(id, Open(id, cx))
}
/// Fill the state with a made-up scene of a window, for pictures and tests.
pub fn scene(id: WindowId, t: &mut Tcc, name: &str) {
    struct Scene<'a>(&'a mut Tcc, &'a str);
    impl Visitor for Scene<'_> {
        type Out = ();
        fn widget<W: Widget>(self) { W::scene(self.0, self.1) }
        fn dialog<D: Dialog>(self) { D::scene(self.0, self.1) }
    }
    visit(id, Scene(t, name))
}
/// `Boss`, `Chat0`, `ChatSettings1`...
pub fn by_name(name: &str) -> Option<WindowId> {
    use WindowId as W;
    let plain = WindowId::WIDGETS.iter().copied().chain([W::Lfg, W::Dashboard, W::Settings, W::SkillConfig, W::SelfAbnormalConfig, W::GroupAbnormalConfig,
        W::SystemMessagesConfig, W::LfgFilterConfig, W::LootFilterConfig, W::DungeonEdit, W::NewDungeon, W::LaurelSelection, W::MergedInventory, W::PlayerMenu,
        W::MessageBox, W::Welcome, W::Splash, W::Fubh, W::FriendMessage, W::Moongourd]).find(|id| format!("{id:?}") == name);
    plain.or_else(|| Some(W::ChatSettings(name.strip_prefix("ChatSettings")?.parse().ok()?))).or_else(|| Some(W::Chat(name.strip_prefix("Chat")?.parse().ok()?)))
}
