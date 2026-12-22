//! Achievement Tracker, by Memenymous: one message for every step of an achievement.
//!
//! The names and goals come from the game itself. Everything here runs between
//! packets, so a slow answer never holds up the game.
use crate::{
    chat::Chat,
    game_model::Model,
    js_number, packet,
    ports::{Port, Services},
    query::{Broker, Request, Ticket, WakeRegistration},
    runtime::{Owner, Runtime},
    settings::Settings,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{Dispatch, FieldValue, HookOptions};

pub(crate) const ID: &str = "achievement-tracker";
pub(crate) const NAME: &str = "Achievement Tracker";
/// Where a message appears.
pub const SCREEN: &str = "screen";
pub const CHAT: &str = "chat";

/// Questions to the game that may be open at the same time.
const ASKING: usize = 8;
/// How many ids one question may hold.
const IDS: usize = 400;
/// Updates that may wait for an answer. Only a game that stopped answering gets here.
const WAITING: usize = 256;

pub(crate) fn defaults() -> Value {
    json!({"enabled":true,"screen":true,"chat":true})
}
/// The settings file for a folder without one. The original has no settings.
pub(crate) fn settings_file() -> Value {
    json!({"version":1,"data":defaults()})
}

/// The requirements of one achievement as the server sent them: (index, amount).
type Amounts = Vec<(i32, i32)>;
type Update = Vec<(i32, Amounts)>;

#[derive(Serialize, Deserialize)]
struct Condition {
    id: Option<f64>,
    max: Option<f64>,
    /// `None`: the game has no text for it.
    text: Option<i64>,
}
#[derive(Serialize, Deserialize)]
struct Achievement {
    name: i64,
    conditions: Vec<Condition>,
}
#[derive(Serialize, Deserialize)]
enum Entry {
    Known(Achievement),
    /// The game does not know this achievement: it is remembered, but never shown.
    Missing,
    /// Its texts are not in the usual form. The original failed on these each time,
    /// so an update that contains one is ignored.
    Broken,
}

/// The number in `@Achievement:123`.
fn text_id(value: &Value) -> Option<i64> {
    let digits = value.as_str()?.strip_prefix("@Achievement:")?;
    (!digits.is_empty() && digits.bytes().all(|digit| digit.is_ascii_digit()))
        // No text has a number this large, so it is asked for and not found.
        .then(|| digits.parse().unwrap_or(-1))
}
impl Achievement {
    fn read(row: &Value) -> Option<Self> {
        let name = text_id(&row["attributes"]["name"])?;
        let mut conditions = Vec::new();
        for child in row["children"].as_array()? {
            let data = child["attributes"].as_object()?;
            if child["name"] != "Condition" || data.get("type").is_some_and(|kind| kind == "check") {
                continue;
            }
            conditions.push(Condition {
                id: data.get("id").and_then(Value::as_f64),
                max: data.get("max").map(js_number::number),
                text: match data.get("string") {
                    Some(text) => Some(text_id(text)?),
                    None => None,
                },
            });
        }
        Some(Self { name, conditions })
    }
}

enum Question {
    Achievements(Vec<i32>),
    Texts(Vec<i64>),
}
enum Next {
    Ask(Question),
    Compare,
    Ignore,
}

/// Everything the mod remembers. A reload keeps it, a new connection starts empty.
#[derive(Default, Serialize, Deserialize)]
struct Memory {
    achievements: HashMap<i32, Entry>,
    texts: HashMap<i64, String>,
    /// By character name, then by achievement.
    progress: HashMap<String, HashMap<i32, Amounts>>,
}
impl Memory {
    fn next(&self, update: &Update) -> Next {
        let unknown: BTreeSet<i32> = update
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| !self.achievements.contains_key(id))
            .take(IDS)
            .collect();
        if !unknown.is_empty() {
            return Next::Ask(Question::Achievements(unknown.into_iter().collect()));
        }
        let mut texts = BTreeSet::new();
        for (id, _) in update {
            match &self.achievements[id] {
                Entry::Known(achievement) => texts.extend(
                    std::iter::once(achievement.name)
                        .chain(achievement.conditions.iter().filter_map(|condition| condition.text))
                        .filter(|text| !self.texts.contains_key(text)),
                ),
                Entry::Missing => {}
                Entry::Broken => return Next::Ignore,
            }
        }
        if texts.is_empty() {
            Next::Compare
        } else {
            Next::Ask(Question::Texts(texts.into_iter().take(IDS).collect()))
        }
    }
    fn learn(&mut self, question: Question, rows: &[Value]) {
        match question {
            Question::Achievements(ids) => {
                for row in rows {
                    let id = row["attributes"]["id"].as_i64().and_then(|id| i32::try_from(id).ok());
                    if let Some(id) = id {
                        let entry = Achievement::read(row).map_or(Entry::Broken, Entry::Known);
                        self.achievements.insert(id, entry);
                    }
                }
                for id in ids {
                    self.achievements.entry(id).or_insert(Entry::Missing);
                }
            }
            Question::Texts(ids) => {
                for row in rows {
                    let data = &row["attributes"];
                    if let (Some(id), Some(text)) = (data["id"].as_i64(), data["string"].as_str()) {
                        self.texts.entry(id).or_insert_with(|| text.into());
                    }
                }
                for id in ids {
                    self.texts.entry(id).or_default();
                }
            }
        }
    }
    fn compare(&mut self, character: &str, update: Update, messages: &mut Vec<String>) {
        let progress = self.progress.entry(character.into()).or_default();
        let text = |id: i64| self.texts.get(&id).map_or("", String::as_str);
        for (id, amounts) in update {
            if let (Some(before), Some(Entry::Known(achievement))) =
                (progress.get(&id), self.achievements.get(&id))
            {
                for &(index, amount) in &amounts {
                    let went_up = before
                        .iter()
                        .find(|(known, _)| *known == index)
                        .is_some_and(|(_, before)| *before < amount);
                    if !went_up {
                        continue;
                    }
                    let condition = achievement
                        .conditions
                        .iter()
                        .find(|condition| condition.id == Some(index.into()));
                    let Some(condition) = condition else { continue };
                    let Some(max) = condition.max.filter(|max| f64::from(amount) <= *max) else {
                        continue;
                    };
                    messages.push(format!(
                        "{}: {} ({amount}/{})",
                        text(achievement.name),
                        // What the original shows for a condition without a text.
                        condition.text.map_or("undefined", text),
                        js_number::display(max)
                    ));
                }
            }
            progress.insert(id, amounts);
        }
    }
}

struct Waiting {
    update: Update,
    asked: Option<(Question, Ticket)>,
}
#[derive(Default)]
struct State {
    memory: Memory,
    /// Updates that have not been compared yet, oldest first.
    updates: Vec<Waiting>,
}
struct Tracker {
    state: Mutex<State>,
    /// There is an update to look at.
    busy: AtomicBool,
    settings: Arc<Settings>,
    settings_seen: AtomicU64,
    model: Arc<Model>,
    chat: Arc<Chat>,
    prefix: String,
    owner: Owner,
    client: Option<(Arc<Broker>, u64, WakeRegistration)>,
}
impl Tracker {
    fn receive(&self, update: Update) {
        let mut state = self.state.lock().unwrap();
        if state.updates.len() < WAITING {
            state.updates.push(Waiting { update, asked: None });
            self.busy.store(true, Ordering::Release);
        }
    }
    fn ask(&self, question: &Question) -> Option<Ticket> {
        let (broker, client, _) = self.client.as_ref()?;
        let request = match question {
            Question::Achievements(ids) => Request {
                query: "/AchievementList/Achievement@id=?/".into(),
                arguments: json!([ids]),
                find_all: true,
                children: true,
                attribute_filter: Value::Null,
            },
            Question::Texts(ids) => Request {
                query: "/StrSheet_Achievement/String@id=?/".into(),
                arguments: json!([ids]),
                find_all: true,
                children: false,
                attribute_filter: json!(["id", "string"]),
            },
        };
        broker.request(*client, &self.owner, request, 30_000).ok()
    }
    fn poll(&self, dispatch: &mut Dispatch) -> Result<()> {
        let revision = self.settings.revision();
        if self.settings_seen.swap(revision, Ordering::AcqRel) != revision
            && !self.settings.enabled("enabled")
        {
            // Off is the same as not being loaded: nothing is remembered or still to come.
            *self.state.lock().unwrap() = State::default();
            self.busy.store(false, Ordering::Release);
        }
        if !self.busy.load(Ordering::Acquire) {
            return Ok(());
        }
        for message in self.work() {
            self.show(dispatch, &message)?;
        }
        Ok(())
    }
    /// Moves every waiting update as far as it can go. Each one waits for its own
    /// answers only, so an update without unknown achievements is never held up.
    fn work(&self) -> Vec<String> {
        let mut messages = Vec::new();
        let character = std::cell::LazyCell::new(|| {
            self.model.me.snapshot()["name"].as_str().unwrap_or("null").to_owned()
        });
        let mut state = self.state.lock().unwrap();
        let State { memory, updates } = &mut *state;
        let mut asking = updates.iter().filter(|waiting| waiting.asked.is_some()).count();
        updates.retain_mut(|waiting| {
            if let Some((_, ticket)) = &waiting.asked {
                let Some(answer) = ticket.poll() else {
                    return true;
                };
                asking -= 1;
                let asked = waiting.asked.take();
                // Without an answer the update is dropped, and the next one asks again.
                let (Some((question, _)), Ok(Value::Array(rows))) = (asked, answer) else {
                    return false;
                };
                memory.learn(question, &rows);
            }
            match memory.next(&waiting.update) {
                Next::Ask(question) => {
                    if asking < ASKING {
                        let Some(ticket) = self.ask(&question) else {
                            return false;
                        };
                        asking += 1;
                        waiting.asked = Some((question, ticket));
                    }
                    true
                }
                Next::Compare => {
                    memory.compare(&character, std::mem::take(&mut waiting.update), &mut messages);
                    false
                }
                Next::Ignore => false,
            }
        });
        self.busy.store(!updates.is_empty(), Ordering::Release);
        messages
    }
    fn show(&self, dispatch: &mut Dispatch, message: &str) -> Result<()> {
        if self.settings.enabled(SCREEN) {
            packet::send(
                dispatch,
                "S_DUNGEON_EVENT_MESSAGE",
                2,
                json!({"type":33,"chat":false,"channel":0,"message":message}),
            )?;
        }
        if self.settings.enabled(CHAT) {
            self.chat.message(dispatch, Some(&self.prefix), message)?;
        }
        Ok(())
    }
    fn save(&self) -> Value {
        let state = self.state.lock().unwrap();
        let updates: Vec<_> = state.updates.iter().map(|waiting| &waiting.update).collect();
        json!([state.memory, updates])
    }
    fn restore(&self, saved: Value) {
        let Ok((memory, updates)) = serde_json::from_value::<(Memory, Vec<Update>)>(saved) else {
            return;
        };
        self.busy.store(!updates.is_empty(), Ordering::Release);
        *self.state.lock().unwrap() = State {
            memory,
            // What was still being looked up is looked up again.
            updates: updates.into_iter().map(|update| Waiting { update, asked: None }).collect(),
        };
    }
}

/// `None` if the packet is not the expected list.
fn update(event: &BTreeMap<String, FieldValue>) -> Option<Update> {
    fn list<'a>(
        event: &'a BTreeMap<String, FieldValue>,
        key: &str,
    ) -> Option<impl Iterator<Item = &'a BTreeMap<String, FieldValue>>> {
        let Some(FieldValue::Array(rows)) = event.get(key) else {
            return None;
        };
        Some(rows.iter().filter_map(FieldValue::as_object))
    }
    fn number(event: &BTreeMap<String, FieldValue>, key: &str) -> Option<i32> {
        match event.get(key) {
            Some(FieldValue::Int32(value)) => Some(*value),
            _ => None,
        }
    }
    list(event, "achievements")?
        .map(|achievement| {
            let amounts = list(achievement, "requirements")?
                .map(|requirement| Some((number(requirement, "index")?, number(requirement, "amount")?)))
                .collect::<Option<_>>()?;
            Some((number(achievement, "id")?, amounts))
        })
        .collect()
}

pub(crate) fn install(
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    services: &Services,
) -> Result<Port> {
    let model = services
        .model
        .clone()
        .context("Achievement Tracker requires native game state")?;
    let settings = services.settings.get(ID)?;
    let client = match &services.client {
        Some(client) => {
            let wake = client.queries.bind_waker(owner, services.wake.clone())?;
            Some((client.queries.clone(), client.client_id, wake))
        }
        None => None,
    };
    let tracker = Arc::new(Tracker {
        state: Mutex::default(),
        busy: AtomicBool::new(false),
        settings_seen: AtomicU64::new(settings.revision()),
        settings: settings.clone(),
        model,
        chat,
        prefix: services.label(ID, ID),
        owner: owner.clone(),
        client,
    });
    let this = tracker.clone();
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "S_UPDATE_ACHIEVEMENT_PROGRESS",
        1,
        HookOptions::default(),
        move |dispatch, view, _, _| {
            if this.settings.enabled("enabled") {
                if let Some(update) = view.parsed(dispatch).ok().and_then(update) {
                    this.receive(update);
                }
            }
            None
        },
    )?;
    let (poll, save, restore) = (tracker.clone(), tracker.clone(), tracker);
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: false,
        cleanup: None,
        poll: Some(Arc::new(move |dispatch| poll.poll(dispatch))),
        save_state: Some(Arc::new(move || save.save())),
        restore_state: Some(Arc::new(move |saved| restore.restore(saved))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn condition(data: Value) -> Value {
        json!({"name":"Condition","attributes":data})
    }
    fn achievement(id: i32, name: Value, children: Vec<Value>) -> Value {
        json!({"name":"Achievement","attributes":{"id":id,"name":name},"children":children})
    }
    fn known(rows: &[Value], ids: &[i32]) -> Memory {
        let mut memory = Memory::default();
        memory.learn(Question::Achievements(ids.into()), rows);
        memory.texts = [(1, "Slayer"), (2, "Kill monsters"), (3, "Kill bosses")]
            .map(|(id, text)| (id, text.to_owned()))
            .into();
        memory
    }
    fn compare(memory: &mut Memory, character: &str, id: i32, amounts: &[(i32, i32)]) -> Vec<String> {
        let mut messages = Vec::new();
        memory.compare(character, vec![(id, amounts.to_vec())], &mut messages);
        messages
    }

    #[test]
    fn only_texts_in_the_usual_form_are_read() {
        for (text, id) in [
            (json!("@Achievement:12"), Some(12)),
            (json!("@Achievement:0012"), Some(12)),
            (json!("@Achievement:99999999999999999999"), Some(-1)),
            (json!("@Achievement:"), None),
            (json!("@Achievement:12 "), None),
            (json!("@Achievement:12\n"), None),
            (json!("@achievement:12"), None),
            (json!(" @Achievement:12"), None),
            (json!("@Achievement:-1"), None),
            (json!("@Achievement:١"), None),
            (json!("Slayer"), None),
            (json!(12), None),
            (Value::Null, None),
        ] {
            assert_eq!(text_id(&text), id, "{text}");
        }
    }

    #[test]
    fn checks_and_other_children_are_left_out_and_odd_rows_are_broken() {
        let row = achievement(
            7,
            json!("@Achievement:1"),
            vec![
                condition(json!({"id":1,"max":10,"string":"@Achievement:2","type":"count"})),
                condition(json!({"id":2,"max":1,"string":"not a number","type":"check"})),
                json!({"name":"RewardList","attributes":{},"children":[]}),
                condition(json!({"id":3})),
            ],
        );
        let read = Achievement::read(&row).unwrap();
        assert_eq!(read.name, 1);
        let conditions: Vec<_> = read.conditions.iter().map(|c| (c.id, c.max, c.text)).collect();
        assert_eq!(conditions, [(Some(1.), Some(10.), Some(2)), (Some(3.), None, None)]);

        for broken in [
            achievement(7, json!("Slayer"), vec![]),
            achievement(7, Value::Null, vec![]),
            achievement(7, json!("@Achievement:1"), vec![condition(json!({"id":1,"string":"Kill"}))]),
            json!({"attributes":{"id":7,"name":"@Achievement:1"}}),
        ] {
            assert!(Achievement::read(&broken).is_none(), "{broken}");
        }
    }

    #[test]
    fn a_message_needs_a_higher_amount_up_to_the_goal() {
        let rows = [achievement(
            7,
            json!("@Achievement:1"),
            vec![
                condition(json!({"id":1,"max":10,"string":"@Achievement:2"})),
                condition(json!({"id":2,"max":5})),
                condition(json!({"id":3,"string":"@Achievement:3"})),
                condition(json!({"id":4,"max":5,"string":"@Achievement:4"})),
            ],
        )];
        let mut memory = known(&rows, &[7]);
        let nothing: [&str; 0] = [];
        // The first time is only remembered.
        assert_eq!(compare(&mut memory, "Me", 7, &[(1, 3), (2, 1), (3, 1), (4, 1), (9, 1)]), nothing);
        assert_eq!(compare(&mut memory, "Me", 7, &[(1, 3), (2, 0)]), nothing);
        assert_eq!(compare(&mut memory, "Me", 7, &[(1, 4)]), ["Slayer: Kill monsters (4/10)"]);
        assert_eq!(compare(&mut memory, "Me", 7, &[(1, 10)]), ["Slayer: Kill monsters (10/10)"]);
        assert_eq!(compare(&mut memory, "Me", 7, &[(1, 11)]), nothing, "past the goal");
        assert_eq!(compare(&mut memory, "Me", 7, &[(1, 2)]), nothing, "started over");
        // The new list replaced the old one, so requirement 2 is new again.
        assert_eq!(compare(&mut memory, "Me", 7, &[(1, 3), (2, 2)]), ["Slayer: Kill monsters (3/10)"]);
        // Two steps at once, in the order of the update. A condition without a text and a
        // text the game does not have look like this in the original too.
        memory.texts.insert(4, String::new());
        compare(&mut memory, "Me", 7, &[(1, 1), (2, 1), (3, 1), (4, 1), (9, 1)]);
        assert_eq!(
            compare(&mut memory, "Me", 7, &[(4, 2), (9, 2), (3, 2), (2, 2), (1, 2)]),
            ["Slayer:  (2/5)", "Slayer: undefined (2/5)", "Slayer: Kill monsters (2/10)"]
        );
        // Each character has its own progress.
        assert_eq!(compare(&mut memory, "Other", 7, &[(1, 5)]), nothing);
        assert_eq!(compare(&mut memory, "Other", 7, &[(1, 6)]), ["Slayer: Kill monsters (6/10)"]);
        assert_eq!(compare(&mut memory, "Me", 7, &[(1, 5)]), ["Slayer: Kill monsters (5/10)"]);
    }

    #[test]
    fn each_achievement_is_asked_for_once() {
        let mut memory = Memory::default();
        let update = |ids: &[i32]| ids.iter().map(|id| (*id, vec![])).collect::<Update>();
        let Next::Ask(question) = memory.next(&update(&[9, 7, 8, 7])) else { panic!() };
        assert!(matches!(&question, Question::Achievements(ids) if *ids == [7, 8, 9]));
        let name = json!("@Achievement:1");
        let conditions = vec![condition(json!({"id":1,"string":"@Achievement:2"}))];
        memory.learn(question, &[achievement(7, name, conditions), achievement(8, json!("Odd"), vec![])]);
        // 8 is broken and 9 is not in the game. Neither is asked for again.
        assert!(matches!(memory.next(&update(&[7, 8])), Next::Ignore));
        assert!(matches!(memory.next(&update(&[9])), Next::Compare));
        let Next::Ask(question) = memory.next(&update(&[7, 9])) else { panic!() };
        assert!(matches!(&question, Question::Texts(ids) if *ids == [1, 2]));
        memory.learn(question, &[json!({"attributes":{"id":1,"string":"Slayer"}})]);
        assert!(matches!(memory.next(&update(&[7, 9])), Next::Compare));
        assert_eq!(memory.texts, [(1, "Slayer".to_owned()), (2, String::new())].into());

        // A very long list is asked for in parts.
        let many = update(&(1000..2000).collect::<Vec<_>>());
        for expected in [400, 400, 200] {
            let Next::Ask(question) = memory.next(&many) else { panic!() };
            assert!(matches!(&question, Question::Achievements(ids) if ids.len() == expected));
            memory.learn(question, &[]);
        }
        assert!(matches!(memory.next(&many), Next::Compare));
    }
}
