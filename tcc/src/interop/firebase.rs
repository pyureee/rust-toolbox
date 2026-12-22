//! Makes sure that of all the players with the same webhook only one sends each message (`Firebase`).
//! TCC's little server only gets the sums of the webhook's address and of the account name.
use super::{ask, discord::{self, Message}, Request};
use crate::{Event, HttpRequest, Tcc};

const SERVER: &str = "https://us-central1-tcc-global-events.cloudfunctions.net/";
#[derive(Clone, Debug, Default)]
pub struct State { /** Webhooks the server knows this player is online for. */ registered: Vec<Webhook> }
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Webhook { url: String, account: String }

fn account(t: &Tcc) -> String {
    let now = &t.game.account_name_hash;
    if now.is_empty() { t.settings.last_account_name_hash.clone() } else { now.clone() }
}
/// The headers are the original's, odd ones included: the server was written for them.
fn post(what: &str, body: serde_json::Value) -> HttpRequest {
    let headers = [("Content-Type", "text/plain; charset=utf-8"), ("ContentType", "application/json"), ("AcceptCharset", "utf-8")];
    HttpRequest { method: "POST", url: format!("{SERVER}{what}"), headers: headers.map(|(name, value)| (name.into(), value.into())).into(), body: Some(body.to_string()) }
}
/// Tell the server that this player can (or can no longer) send messages for a webhook. TCC does this by itself at login and logout;
/// the settings do it for a new webhook.
pub fn register_webhook(t: &mut Tcc, webhook: &str, online: bool) {
    let account = account(t);
    if webhook.is_empty() || account.is_empty() { return; }
    let entry = Webhook { url: webhook.into(), account };
    let known = t.interop.firebase.registered.contains(&entry) || t.interop.waiting.values().any(|w| *w == Request::Register(entry.clone()));
    if online && known { return; }
    register(t, entry, online);
}
fn register(t: &mut Tcc, entry: Webhook, online: bool) {
    if !online { t.interop.firebase.registered.retain(|w| w.url != entry.url); }
    let request = post("register_webhook", serde_json::json!({ "webhook_hash": crate::db::update::sum_of(entry.url.as_bytes()), "user": entry.account, "online": online }));
    ask(t, request, if online { Request::Register(entry) } else { Request::Unregister });
}
pub(super) fn registered(t: &mut Tcc, webhook: Webhook, result: Result<&str, &str>) {
    match result { Ok(_) => t.interop.firebase.registered.push(webhook), Err(error) => t.log(format!("Failed to register webhook. {error}")) }
}
/// This player is gone: let the others send the messages (`Firebase.Dispose`). Also for when TCC is closed.
pub fn unregister_all(t: &mut Tcc) {
    let mut gone = std::mem::take(&mut t.interop.firebase.registered);
    // A registration still under way must not count later either.
    for request in t.interop.waiting.values_mut() {
        if let Request::Register(webhook) = request { gone.push(webhook.clone()); *request = Request::Unregister; }
    }
    for webhook in gone { register(t, webhook, false); }
}

/// Ask whether this player is the one to send a message.
pub(super) fn request(t: &mut Tcc, message: Message) {
    let body = serde_json::json!({ "webhook_hash": crate::db::update::sum_of(message.webhook.as_bytes()), "user": account(t) });
    ask(t, post("fire_webhook", body), Request::MayFire(message));
}
pub(super) fn may_fire(t: &mut Tcc, message: Message, result: Result<&str, &str>) {
    let answer = result.map_err(str::to_owned).and_then(|text| {
        let answer: Option<bool> = serde_json::from_str::<serde_json::Value>(text).ok().and_then(|json| json["canFire"].as_bool());
        answer.ok_or_else(|| "Invalid webhook response format".into())
    });
    if let Err(error) = &answer { t.log(format!("Failed to request webhook execution. Webhook will be executed anyway: {error}")); }
    if answer.unwrap_or(true) { discord::send(t, message); }
}
pub(super) fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::LoggedIn => for webhook in [t.settings.webhook_url_guild_bam.clone(), t.settings.webhook_url_field_boss.clone()] { register_webhook(t, &webhook, true); },
        Event::LoggedOut | Event::Disconnected => unregister_all(t),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use crate::{testing, Action, Event, Tcc};
    /// The `online` of every registration waiting to be sent, which are then answered.
    fn answer(t: &mut Tcc) -> Vec<bool> {
        t.take_actions().into_iter().filter_map(|action| {
            let Action::Http { id, request } = action else { return None };
            t.event(Event::Http { id, result: Ok(String::new()) });
            Some(request.url.ends_with("/register_webhook") && request.body?.contains("\"online\":true"))
        }).collect()
    }
    #[test]
    fn a_player_is_registered_while_in_the_world() {
        let mut t = testing::tcc();
        t.settings.webhook_url_guild_bam = "https://x".into();
        t.event(Event::LoggedIn);
        assert!(answer(&mut t).is_empty(), "no account, no registration");
        t.settings.last_account_name_hash = "me".into();
        t.event(Event::LoggedIn);
        t.event(Event::LoggedIn);
        assert_eq!(answer(&mut t), [true]);
        t.event(Event::Disconnected);
        t.event(Event::LoggedOut);
        assert_eq!(answer(&mut t), [false]);
        t.event(Event::LoggedIn);
        t.event(Event::LoggedOut);
        assert_eq!(answer(&mut t), [true, false], "gone before the server answered");
        t.event(Event::LoggedOut);
        assert!(answer(&mut t).is_empty());
    }
}
