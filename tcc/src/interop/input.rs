//! Typing into the game (`InputInjector`, `FocusManager.SendString`).
use crate::{actions::UiAction, Tcc};
/// Put `text` into the game's chat box and leave it there, ready to send. Opens the box when it is closed.
pub fn type_in_game(t: &mut Tcc, text: &str) {
    let enter_first = !t.game.in_game_chat_open;
    t.ui(UiAction::TypeInGame { text: text.into(), enter_first, enter_after: false });
}
