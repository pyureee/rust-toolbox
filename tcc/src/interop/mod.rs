//! Everything outside the game's own packets: Discord messages, shared webhook timing, Moongourd, notices, shortcuts and typing into the game.
use crate::{Event, Module, Tcc};
use std::collections::HashMap;
pub mod discord; pub mod firebase; pub mod hotkeys; pub mod input; pub mod moongourd; pub mod notices;
#[derive(Clone, Debug, Default)]
pub struct State {
    pub moongourd: moongourd::State, pub hotkeys: hotkeys::State, pub notices: notices::State, pub firebase: firebase::State,
    /// Web requests still under way, and what they are for.
    waiting: HashMap<u64, Request>,
    /// The favourite buffs that `db` already counts as special.
    favorites: Vec<u32>,
}
/// What an answer from the web belongs to.
#[derive(Clone, Debug, PartialEq)]
enum Request {
    /// Whether this player is the one to send this message.
    MayFire(discord::Message), Webhook, Register(firebase::Webhook), Unregister, Notices,
    /// Moongourd's list of runs, and one of the runs in it. The number tells a newer search from an older one.
    Search(u64), Run(u64, usize),
}
pub const MODULE: Module = Module { on_event, on_tick, ..Module::new("interop") };

fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::Http { id, result } => if let Some(request) = t.interop.waiting.remove(id) { answered(t, request, result.as_ref().map(String::as_str).map_err(String::as_str)); },
        Event::HotKey(key) => hotkeys::pressed(t, *key),
        Event::DbLoaded => { t.interop.favorites.clear(); favorites(t); }
        Event::Settings => favorites(t),
        _ => {}
    }
    firebase::on_event(t, event);
    notices::on_event(t, event);
}
fn on_tick(t: &mut Tcc) { notices::on_tick(t); }
fn favorites(t: &mut Tcc) {
    let mut applied = std::mem::take(&mut t.interop.favorites);
    crate::db::apply_favorites(t, &mut applied);
    t.interop.favorites = applied;
}
/// Send a request and remember what its answer is for.
fn ask(t: &mut Tcc, request: crate::HttpRequest, what: Request) { let id = t.http(request); t.interop.waiting.insert(id, what); }
fn get(url: String) -> crate::HttpRequest { crate::HttpRequest { method: "GET", url, headers: vec![], body: None } }
fn answered(t: &mut Tcc, request: Request, result: Result<&str, &str>) {
    match request {
        Request::MayFire(message) => firebase::may_fire(t, message, result),
        Request::Webhook => if let Err(error) = result { discord::failed(t, error); },
        Request::Register(webhook) => firebase::registered(t, webhook, result),
        Request::Unregister => if let Err(error) = result { t.log(format!("Failed to register webhook. {error}")); },
        Request::Notices => notices::received(t, result),
        Request::Search(number) => moongourd::found(t, number, result),
        Request::Run(number, index) => moongourd::run_read(t, number, index, result),
    }
}
/// Text as part of a web address.
fn encoded(text: &str) -> String {
    use std::fmt::Write;
    text.bytes().fold(String::new(), |mut out, byte| {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) { out.push(byte.into()) } else { let _ = write!(out, "%{byte:02X}"); }
        out
    })
}
