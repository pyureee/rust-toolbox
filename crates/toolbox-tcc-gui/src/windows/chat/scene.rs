//! Hand-made chats for pictures.
use toolbox_tcc::{chat::{self, tabs, windows, Body, Lfg, Money, Piece, PieceKind, Popup, Sender}, game::User, lfg::Listing, ChatChannel, Class, Tcc, TranslationMode};

pub fn fill(t: &mut Tcc, name: &str) {
    t.settings.chat_windows_settings = vec![windows::new_window(0.1, 0.5, windows::default_tabs())];
    let window = &mut t.settings.chat_windows_settings[0];
    (window.w, window.h) = if name == "settings" { (760., 560.) } else { (560., 330.) };
    window.lfg_on = name == "lfg";
    (window.can_collapse, window.stays_collapsed) = (name == "collapsed", name == "collapsed");
    windows::sync(t);
    let start = t.now;
    t.now = start - 60_000;
    let mut say = |channel, author: &str, text: &str| { let m = chat::create_from(t, channel, author, text, Sender::default()); chat::add_message(t, m); };
    for round in 0..12 { say(ChatChannel::Trade, "Merchant", &format!("WTS a stack of potions, number {round}")); }
    say(ChatChannel::Say, "Elleon", "Is anybody going to the arena?");
    say(ChatChannel::Party, "Popori", "Stand behind the boss, please, and do not use the big skill before the shield is broken, or all of this starts again from the beginning.");
    say(ChatChannel::Guild, "Castanic", "Look at <FONT color=\"#FF9900\">this</FONT> page: https://example.com/guides");
    say(ChatChannel::SentWhisper, "Friend", "on my way");
    say(ChatChannel::ReceivedWhisper, "Friend", "take your time");
    say(ChatChannel::Megaphone, "Loud", "A guild with nice people looks for more nice people!");
    say(ChatChannel::System, "System", "The server restarts in ten minutes.");
    let gm = chat::create_from(t, ChatChannel::Global, "Gamemaster", "Hello everyone", Sender { gm: true, ..Sender::default() });
    chat::add_message(t, gm);
    let piece = |kind: PieceKind, text: &str, color: &str| Piece { kind, text: text.into(), color: color.into(), ..Piece::default() };
    let item = || vec![piece(PieceKind::Link("1#####item".into()), "<Superior Noctenium Infusion>", "4DD0FF")];
    let mut loot = chat::create(t, ChatChannel::Loot, "System", "");
    loot.pieces = vec![piece(PieceKind::Text, "You sold ", ""), item().remove(0), piece(PieceKind::Text, " for ", ""), piece(PieceKind::Money(Money::new(12_345_678)), "", "")];
    chat::add_message(t, loot);
    match name {
        "bodies" => {
            let mut foreign = chat::create(t, ChatChannel::Area, "Reisender", "Wo ist der nächste Händler?");
            foreign.translation = Some(Box::new(chat::create(t, ChatChannel::Area, "Reisender", "Where is the next merchant?")));
            t.settings.translation_mode = TranslationMode::MergedOriginalFirst;
            chat::add_message(t, foreign);
            let mut offer = chat::create(t, ChatChannel::Bargain, "Buyer", "");
            offer.body = Body::Broker { player_id: 1, listing_id: 1, item: item(), amount: 20, seller_price: Money::new(5_000_000), offered_price: Money::new(4_250_050), handled: false };
            chat::add_message(t, offer);
            let mut apply = chat::create(t, ChatChannel::Apply, "Applicant", "");
            apply.body = Body::Apply { player_id: 1, server_id: 1, class: Class::Priest, level: 70, handled: false };
            chat::add_message(t, apply);
            let user = |name: &str, class| User { name: name.into(), class, ..User::default() };
            t.lfg.listings.push(Listing { leader_id: 5, server_id: 1, leader_name: "Leader".into(), message: "Hard mode, 3 more".into(), player_count: 2,
                players: vec![user("Leader", Class::Lancer), user("Second", Class::Mystic)], ..Listing::default() });
            let mut party = chat::create(t, ChatChannel::LFG, "Leader", "Hard mode, 3 more");
            party.body = Body::Lfg { author_id: 5, server_id: 1 };
            chat::add_message(t, party);
        }
        "lfg" => for (id, dungeon, age) in [(1, "RMHM", 10_000), (2, "AQ", 100), (3, "Guardian mission", 9_000)] {
            t.chat.lfgs.push(Lfg { id, dungeon: dungeon.into(), name: "Leader".into(), message: "come".into(), refreshed: start - age, ..Lfg::default() });
        },
        _ => {}
    }
    let pinned = t.chat.messages.iter().find(|m| m.author == "Castanic").map(|m| m.id);
    if let Some(id) = pinned.filter(|_| name == "pinned") { windows::toggle_pin(t, 0, id); }
    if name == "paused" { tabs::wheel(t, 0, true, 20); tabs::wheel(t, 0, true, 20); }
    if matches!(name, "important" | "tabs") {
        let mut call = chat::create(t, ChatChannel::Guild, "Castanic", "Where are you?");
        call.contains_player_name = true;
        let id = call.id;
        chat::add_message(t, call);
        t.chat.windows[0].tabs[0].important = vec![id];
        t.chat.windows[0].tabs[1].important = vec![id];
    }
    match name { "important" => tabs::set_popup(t, 0, Some(Popup::Important(0))), "settings" => tabs::set_popup(t, 0, Some(Popup::Settings)), _ => {} }
    match name { "tabs" => windows::select_tab(t, 0, 1), "system" => windows::select_tab(t, 0, 4), _ => {} }
    t.now = start;
}
