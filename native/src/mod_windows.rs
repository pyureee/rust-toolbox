//! The chat commands that open a mod's settings page in a window over the game.
use crate::settings::Bank;

/// What to type before "ui", and the mod whose page it opens.
pub const COMMANDS: [(&str, &str); 16] = [
    ("aacoin", "aacoin"),
    ("al", "auto-ice-lances"),
    ("bcards", "auto-boss-cards"),
    ("bn", "battle-notify"),
    ("cc", "camera-control"),
    ("dd", "dynamic-day"),
    ("swap", "emulator-swapper"),
    ("fps", "fps-utils"),
    ("mm", "macro-maker"),
    ("ngsp", "ngsp_100"),
    ("pinger", "pinger.js"),
    ("pr", "ping-remover-legacy"),
    ("tai", "translate-chat-ai"),
    ("guide", "tera-guide"),
    ("ten", "true-everful-nostrum"),
    ("scythe", "warrior-scythe-counter"),
];

/// Asks Toolbox for a window. Only Fps Utils needs to know which game asked; others use 0.
pub(crate) fn request(bank: &Bank, id: &str, game: u64) {
    bank.request_window(&format!("{id}@{game}"));
}
/// The mod and the game that asked, if `request` is for a window over the game.
pub fn requested(request: &str) -> Option<(&str, u64)> {
    let (id, game) = request.rsplit_once('@')?;
    Some((id, game.parse().ok()?))
}
/// Runs a "ui" command. It works while the mod is off too, so it can be set up first.
/// Without an app to open windows, the mod gets the command as before.
pub(crate) fn run(bank: &Bank, args: &[String]) -> bool {
    let [name, ui] = args else { return false };
    if !ui.eq_ignore_ascii_case("ui") || !bank.has_windows() {
        return false;
    }
    let Some((_, id)) = COMMANDS.iter().find(|(command, _)| command.eq_ignore_ascii_case(name)) else {
        return false;
    };
    // A running Fps Utils answers this itself, because it knows which game asked.
    if *id == "fps-utils" && !bank.desks.of(id).is_empty() {
        return false;
    }
    request(bank, id, 0);
    true
}
