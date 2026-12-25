//! Earlier messages of each channel, so that an AI knows what people are talking about.
//! They are only kept in memory.
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    time::{SystemTime, UNIX_EPOCH},
};

/// The most messages, for one translation and altogether.
pub const MOST: usize = 2000;
/// A message count from the settings. -1 means as many as possible.
pub fn count(value: &Value) -> usize {
    let number = match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => {
            let text = text.trim();
            let end = text.char_indices().find(|(at, c)| !(c.is_ascii_digit() || *at == 0 && matches!(c, '-' | '+')));
            text[..end.map_or(text.len(), |(at, _)| at)].parse().ok()
        }
        _ => None,
    };
    match number.map(f64::trunc) {
        Some(-1.) => MOST,
        Some(number) => number.clamp(0., MOST as f64) as usize,
        None => 0,
    }
}
/// The count from before a service that can't use one was picked.
pub fn saved_count(value: &Value) -> Option<usize> {
    let number = match value {
        Value::String(text) => text.trim().parse().ok()?,
        value => value.as_f64()?,
    };
    (number.fract() == 0. && number >= -1.).then(|| count(&json!(number)))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub message: String,
    /// What it was before the mod translated it.
    pub original: Option<String>,
    pub own: bool,
    /// Milliseconds since 1970.
    pub time: u64,
    order: u64,
}
#[cfg(test)]
impl Entry {
    pub fn sample(name: &str, message: &str, original: Option<&str>) -> Self {
        Self { name: name.into(), message: message.into(), original: original.map(str::to_owned), own: false, time: 0, order: 0 }
    }
}
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}
#[derive(Default)]
pub struct Context {
    channels: HashMap<String, Vec<Entry>>,
    next: u64,
    receive: usize,
    send: usize,
    originals: bool,
    /// Another number after every change.
    pub revision: u64,
}
impl Context {
    fn most(&self) -> usize {
        self.receive.max(self.send)
    }
    pub fn limit(&self, sending: bool) -> usize {
        if sending { self.send } else { self.receive }
    }
    pub fn total(&self) -> usize {
        self.channels.values().map(Vec::len).sum()
    }
    /// Takes over the settings.
    pub fn configure(&mut self, settings: &Value) {
        self.receive = count(&settings["receiveMaxMessages"]);
        self.send = count(&settings["sendMaxMessages"]);
        self.originals = settings["includeOriginal"] != false;
        self.trim();
    }
    fn trim(&mut self) {
        let before = self.total();
        let most = self.most();
        for list in self.channels.values_mut() {
            list.drain(..list.len().saturating_sub(most));
        }
        self.channels.retain(|_, list| !list.is_empty());
        for _ in MOST..self.total() {
            let oldest = self.channels.iter().min_by_key(|(_, list)| list[0].order).map(|(key, _)| key.clone());
            let Some(key) = oldest else { break };
            let list = self.channels.get_mut(&key).expect("It was just found");
            list.remove(0);
            if list.is_empty() {
                self.channels.remove(&key);
            }
        }
        if self.total() != before {
            self.revision += 1;
        }
    }
    pub fn add(&mut self, channel: &str, name: &str, message: &str, own: bool, original: Option<&str>) {
        let message = message.trim();
        if message.is_empty() || self.most() == 0 {
            return;
        }
        self.next += 1;
        let original = original.map(str::trim).filter(|original| !original.is_empty() && *original != message);
        self.channels.entry(channel.into()).or_default().push(Entry {
            name: if name.is_empty() { "Unknown" } else { name }.into(),
            message: message.into(),
            original: original.map(str::to_owned),
            own,
            time: now(),
            order: self.next,
        });
        self.trim();
        self.revision += 1;
    }
    /// What a translation in this channel gets to see, oldest first.
    pub fn of(&self, channel: Option<&str>, sending: bool) -> Vec<Entry> {
        let Some(list) = channel.and_then(|channel| self.channels.get(channel)) else { return vec![] };
        let mut entries = list[list.len().saturating_sub(self.limit(sending))..].to_vec();
        if !self.originals {
            entries.iter_mut().for_each(|entry| entry.original = None);
        }
        entries
    }
    /// Forgets one channel, or all of them.
    pub fn clear(&mut self, channel: Option<&str>) {
        let any = match channel {
            Some(channel) => self.channels.remove(channel).is_some(),
            None => !std::mem::take(&mut self.channels).is_empty(),
        };
        if any {
            self.revision += 1;
        }
    }
    /// One page for the settings, newest first. Pages start at 1.
    pub fn page(&self, channel: Option<&str>, page: usize, size: usize) -> Value {
        let mut channels: Vec<_> = self.channels.iter().map(|(key, list)| (key, list.len(), list[list.len() - 1].time)).collect();
        channels.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(b.0)));
        let channel = channel.filter(|channel| self.channels.contains_key(*channel));
        let mut entries: Vec<(&String, &Entry)> = self
            .channels
            .iter()
            .filter(|(key, _)| channel.is_none_or(|channel| channel == *key))
            .flat_map(|(key, list)| list.iter().map(move |entry| (key, entry)))
            .collect();
        entries.sort_by_key(|(_, entry)| std::cmp::Reverse(entry.order));
        let pages = entries.len().div_ceil(size).max(1);
        let page = page.clamp(1, pages);
        json!({
            "channels": channels.into_iter().map(|(key, count, _)| json!({"key":key,"count":count})).collect::<Vec<_>>(),
            "channel": channel,
            "page": page,
            "pages": pages,
            "total": entries.len(),
            "items": entries.into_iter().skip((page - 1) * size).take(size).map(|(key, entry)| json!({
                "channel": key,
                "name": entry.name,
                "message": entry.message,
                "original": entry.original,
                "own": entry.own,
                "time": entry.time,
            })).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(receive: usize, send: usize) -> Context {
        let mut context = Context::default();
        context.configure(&json!({"receiveMaxMessages":receive,"sendMaxMessages":send}));
        context
    }
    fn said(context: &Context, channel: &str, sending: bool) -> Vec<String> {
        context.of(Some(channel), sending).into_iter().map(|entry| entry.message).collect()
    }
    #[test]
    fn counts_are_read_like_the_original() {
        for (value, expected) in [
            (json!(5), 5), (json!(-1), MOST), (json!(-3), 0), (json!(9999), MOST), (json!(null), 0),
            (json!("12x"), 12), (json!("-1"), MOST), (json!("x"), 0), (json!(3.9), 3),
        ] {
            assert_eq!(count(&value), expected, "{value}");
        }
        assert_eq!([json!(2.5), json!(-2), json!("7"), json!(null)].map(|value| saved_count(&value)), [None, None, Some(7), None]);
    }
    #[test]
    fn each_way_sees_its_own_number_of_messages() {
        let mut context = context(2, 3);
        for text in ["1", "2", "3", "4"] {
            context.add("chat_0", "A", text, false, None);
        }
        assert_eq!(said(&context, "chat_0", false), ["3", "4"]);
        assert_eq!(said(&context, "chat_0", true), ["2", "3", "4"]);
        assert!(said(&context, "chat_1", true).is_empty() && context.of(None, true).is_empty());
        context.add("chat_1", "Me", "hallo", true, Some("hello"));
        assert_eq!(context.of(Some("chat_1"), true)[0].original.as_deref(), Some("hello"));
        context.configure(&json!({"receiveMaxMessages":1,"sendMaxMessages":0,"includeOriginal":false}));
        assert_eq!(context.of(Some("chat_1"), false)[0].original, None);
        assert_eq!(context.total(), 2);
        let page = context.page(None, 9, 1);
        assert_eq!((&page["page"], &page["pages"], &page["items"][0]["message"]), (&json!(2), &json!(2), &json!("4")));
        context.clear(Some("chat_0"));
        assert_eq!(context.page(Some("chat_0"), 1, 20)["total"], 1);
        context.configure(&json!({}));
        assert_eq!(context.total(), 0);
        context.add("chat_0", "A", "no", false, None);
        assert_eq!(context.total(), 0);
    }
    #[test]
    fn the_oldest_messages_go_first() {
        let mut context = context(MOST, 0);
        context.add("a", "A", "first", false, None);
        for n in 0..MOST {
            context.add(if n % 2 == 0 { "b" } else { "c" }, "A", &n.to_string(), false, None);
        }
        assert_eq!(context.total(), MOST);
        assert!(said(&context, "a", false).is_empty());
        assert_eq!(said(&context, "b", false)[0], "0");
    }
}
