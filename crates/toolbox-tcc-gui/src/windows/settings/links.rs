//! "Links": TCC's pages and those of its friends.
use super::common::*;
use crate::{theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{actions::UiAction, Action, Tcc};

pub fn page(_: &Tcc, _: &Scrolling) -> Page {
    const TCC: Color = theme::DEFENSIVE_STANCE;
    Page {
        left: rows![
            group("TCC Github", rows![
                link("Wiki", "GitHub", TCC, "https://github.com/Foglio1024/Tera-custom-cooldowns/wiki"),
                link("Releases", "GitHub", TCC, "https://github.com/Foglio1024/Tera-custom-cooldowns/releases"),
                link("Issues", "GitHub", TCC, "https://github.com/Foglio1024/Tera-custom-cooldowns/issues"),
            ]),
            group("Discord", rows![
                link("Tera DPS (main TCC discord)", "Discord", TCC, "https://discord.gg/anUXQTp"), link("TERA Toolbox", "Discord", theme::TOOLBOX, "https://discord.gg/dUNDDtw"),
            ]),
            group("Other projects", rows![
                link("tcc-stub", "GitHub", TCC, "https://github.com/Foglio1024/tcc-stub"),
                link("S1UI_Chat2.gpk for TCC", "GitHub", TCC, "https://github.com/Foglio1024/S1UI_chat2/blob/master/p75/S1UI_Chat2.gpk"),
                link("TERA Modern UI", "GitHub", TCC, "https://github.com/Foglio1024/tera-modern-ui/wiki"),
                link("Guild BAM times", "OpenLink", TCC, "https://tcc-web-99a64.firebaseapp.com/"),
            ]),
        ],
        right: rows![group("Donate", rows![link("Paypal", "Paypal", theme::GOLD, "https://paypal.me/foglio1024")])],
    }
}
fn link(name: &'static str, mark: &str, color: Color, url: &'static str) -> Stateful<Div> {
    action_button(name, name, mark, color, true).on_click(act(move |t| t.act(Action::Ui(UiAction::OpenUrl(url.into())))))
}
