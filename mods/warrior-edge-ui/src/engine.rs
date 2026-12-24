//! The mod's half: listens to the game and to `edgeui`.
use super::{explain_pictures, picture_folder, Order, Shown, ID, LAURELS};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
use toolbox_plugin::{
    api::Desk,
    chat::Chat,
    js_number,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::{Bank, Settings},
    Dispatch, FieldValue, HookOptions,
};

struct Mod {
    shown: Mutex<Shown>,
    /// Until the mod stops.
    desk: Mutex<Option<Arc<dyn Desk>>>,
    settings: Arc<Settings>,
    chat: Arc<Chat>,
    prefix: String,
    owner: Owner,
    bank: Arc<Bank>,
}
impl Mod {
    fn is_open(&self) -> bool {
        self.shown.lock().unwrap().open
    }
    /// Changes what the window shows, and rings for it.
    fn show(&self, change: impl FnOnce(&mut Shown)) {
        let mut shown = self.shown.lock().unwrap();
        change(&mut shown);
        if let Some(desk) = &*self.desk.lock().unwrap() {
            desk.show(json!(*shown));
        }
    }
    fn take_orders(&self, desk: &dyn Desk) {
        for order in desk.orders() {
            if let Ok(Order::Closed(times)) = serde_json::from_value(order) {
                let mut shown = self.shown.lock().unwrap();
                shown.open &= shown.times != times;
            }
        }
    }
    fn open(self: &Arc<Self>, runtime: &mut Runtime) -> Result<()> {
        self.show(|shown| *shown = Shown { open: true, edge: 0, times: shown.times + 1 });
        self.bank.wake_windows();
        let this = self.clone();
        runtime.timer(&self.owner, 500, None, move |_, dispatch, _| {
            let scale = this.settings.data_shared()["scale"].clone();
            if this.is_open() { this.resize(dispatch, js_number::number(&scale)) } else { Ok(()) }
        })?;
        Ok(())
    }
    fn close(&self) {
        self.show(|shown| shown.open = false);
        self.bank.wake_windows();
    }
    fn resize(&self, dispatch: &mut Dispatch, scale: f64) -> Result<()> {
        if scale > 0. && scale.is_finite() {
            self.settings.change("scale", json!(scale), true)?;
            self.show(|_| ());
        }
        self.say(dispatch, &format!("scale set to {}", js_number::display(scale)))
    }
    fn say(&self, dispatch: &mut Dispatch, text: &str) -> Result<()> {
        self.chat.message(dispatch, Some(&self.prefix), text)?;
        Ok(())
    }
    fn command(self: &Arc<Self>, runtime: &mut Runtime, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        let word = args.first().map(String::as_str);
        let value = args.get(1).map(String::as_str).unwrap_or("");
        if !self.is_open() {
            if matches!(word, None | Some("open" | "gui" | "ui")) {
                if !self.bank.has_windows() {
                    return self.say(dispatch, "needs the Toolbox window");
                }
                self.open(runtime)?;
            }
            return Ok(());
        }
        match word {
            Some("laurel") if LAURELS.iter().any(|(name, _)| *name == value) => {
                self.settings.change("laurel", json!(value), true)?;
                self.show(|_| ());
                self.say(dispatch, &format!("laurel set to {value}"))
            }
            Some("scale") => self.resize(dispatch, parse_float(value)),
            _ => Ok(()),
        }
    }
}
/// The number at the start of the text, like JavaScript's `parseFloat`.
fn parse_float(text: &str) -> f64 {
    let text = text.trim_start();
    (1..=text.len())
        .rev()
        .filter(|end| text.is_char_boundary(*end))
        .map(|end| &text[..end])
        .filter(|part| part.bytes().all(|byte| byte.is_ascii_digit() || b"+-.eE".contains(&byte)))
        .find_map(|part| part.parse().ok())
        .unwrap_or(f64::NAN)
}

pub fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let model = services.model.clone().context("Warrior Edge UI requires native game state")?;
    let settings = services.settings.get(ID)?;
    explain_pictures(&picture_folder(&root.join("modules")));
    let game = services.client.as_ref().map_or(0, |client| client.game_pid);
    let desk = services.settings.open_desk(ID, game.into());
    let this = Arc::new(Mod {
        shown: Mutex::default(),
        desk: Mutex::new(Some(desk.clone())),
        settings: settings.clone(),
        chat,
        prefix: services.label(ID, ID),
        owner: owner.clone(),
        bank: services.settings.clone(),
    });
    this.show(|_| ());
    // The desk keeps this closure, so it must not keep the desk.
    let (edge, orders) = (Arc::downgrade(&this), Arc::downgrade(&desk));
    desk.on_order(Arc::new(move || {
        if let (Some(edge), Some(desk)) = (edge.upgrade(), orders.upgrade()) {
            edge.take_orders(&*desk);
        }
    }));

    let (edge, me) = (this.clone(), model.me.clone());
    runtime.on(owner, "game.enter_game", false, move |runtime, dispatch, _| {
        if me.snapshot()["class"] == "warrior" && !edge.is_open() && edge.bank.has_windows() {
            return edge.command(runtime, dispatch, &[]);
        }
        Ok(())
    })?;
    let edge = this.clone();
    runtime.on(owner, "game.leave_game", false, move |_, _, _| {
        edge.close();
        Ok(())
    })?;

    let edge = this.clone();
    let version = if dispatch.major_patch_version() >= 93 { 14 } else { 13 };
    runtime.hook_parsed_readonly(owner, dispatch, "S_PLAYER_STAT_UPDATE", version, HookOptions::default(), move |_, event, _, _| {
        let now = event.get("edge").and_then(FieldValue::as_u64).unwrap_or(0) as u32;
        let changed = {
            let shown = edge.shown.lock().unwrap();
            shown.open && shown.edge != now
        };
        if changed {
            edge.show(|shown| shown.edge = now);
        }
        None
    })?;

    let edge = this.clone();
    runtime.register_command(owner, &["edgeui"], move |runtime, dispatch, args| {
        edge.command(runtime, dispatch, args)?;
        Ok(Value::Null)
    })?;
    Ok(Port {
        settings: Some(settings),
        cleanup: Some(Arc::new(move || {
            this.close();
            *this.desk.lock().unwrap() = None;
            this.bank.wake_windows();
        })),
        ..Port::new(owner)
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbers_are_read_like_parse_float() {
        for (text, number) in [("0.75", 0.75), (" 1.5x", 1.5), ("2", 2.), (".5", 0.5), ("1e", 1.), ("-3", -3.)] {
            assert_eq!(super::parse_float(text), number, "{text}");
        }
        for text in ["", "abc", "infinity", "nan"] {
            assert!(super::parse_float(text).is_nan(), "{text}");
        }
    }
}
