use anyhow::Result;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use toolbox_native::transport::WakeSlot;
use toolbox_plugin::web::{self, Answer, Reply, Web};
/// Answers what Translate Chat asks the internet.
pub struct Translator;
struct Ready(Mutex<Option<std::result::Result<Answer, String>>>);
impl Reply for Ready {
    fn poll(&self) -> Option<std::result::Result<Answer, String>> {
        self.0.lock().unwrap().take()
    }
}
fn translated(text: &str, source: &str, target: &str) -> std::result::Result<String, String> {
    if text == "network failure" {
        return Err("fixture network failure".into());
    }
    Ok(match (text, target) {
        ("какой это язык", _) => format!("from {source} to {target}"),
        ("hello world", "ja") => "こんにちは".into(),
        ("hello world", _) => "Hallo Welt".into(),
        ("Привет мир", _) => "Grüße von mir".into(),
        ("unchanged", _) => "unchanged".into(),
        ("format-only", _) => "你好".into(),
        _ => format!("translated:{text}"),
    })
}
/// One value of a form, readable again.
fn field(form: &str, name: &str) -> String {
    let value = form.split('&').find_map(|part| part.strip_prefix(name)?.strip_prefix('=')).unwrap();
    let mut bytes = value.bytes();
    let mut text = vec![];
    while let Some(byte) = bytes.next() {
        text.push(match byte {
            b'+' => b' ',
            b'%' => {
                let code = [bytes.next().unwrap(), bytes.next().unwrap()];
                u8::from_str_radix(std::str::from_utf8(&code).unwrap(), 16).unwrap()
            }
            byte => byte,
        });
    }
    String::from_utf8(text).unwrap()
}
impl Web for Translator {
    fn send(&self, request: web::Request, _wake: Option<toolbox_plugin::transport::Wake>) -> Result<Box<dyn Reply>> {
        let form = String::from_utf8(request.body)?;
        let answer = translated(&field(&form, "q"), &field(&form, "sl"), &field(&form, "tl"));
        let answer = answer.map(|text| Answer {
            status: 200,
            body: serde_json::json!({"sentences":[{"trans":text}]}).to_string().into_bytes(),
        });
        Ok(Box::new(Ready(Mutex::new(Some(answer)))))
    }
}

// This recorder cannot call Windows hooks/SendInput. Even an accidental PID
// supplied by an integration fixture only reaches this in-memory implementation.
#[derive(Default)]
pub struct InputRecorder {
    pub clients: Mutex<Vec<Arc<RecordedInput>>>,
    pub events: Arc<Mutex<Vec<serde_json::Value>>>,
    pub time: Arc<std::sync::atomic::AtomicU64>,
    pub independent_repeats: AtomicBool,
}
pub struct RecordedInput {
    pub repeats: Mutex<Vec<toolbox_native::input::RepeatRequest>>,
    independent_repeats: bool,
    pub global_control: Mutex<Option<toolbox_native::input::Binding>>,
    queue: Mutex<Vec<toolbox_native::input::Event>>,
    keys: Mutex<std::collections::HashSet<u16>>,
    pub closed: AtomicBool,
    pub focused: AtomicBool,
    events: Arc<Mutex<Vec<serde_json::Value>>>,
    time: Arc<std::sync::atomic::AtomicU64>,
}
impl InputRecorder {
    pub fn latest(&self) -> Arc<RecordedInput> {
        self.clients
            .lock()
            .unwrap()
            .last()
            .expect("Macro input was not opened")
            .clone()
    }
    pub fn take(&self) -> Vec<serde_json::Value> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
}
impl RecordedInput {
    pub fn event(&self, key: &str, down: bool) {
        let binding = toolbox_native::input::Binding::from_source_name(key).unwrap();
        let repeat = if down {
            !self.keys.lock().unwrap().insert(binding.key.code)
        } else {
            self.keys.lock().unwrap().remove(&binding.key.code);
            false
        };
        self.queue
            .lock()
            .unwrap()
            .push(toolbox_native::input::Event {
                code: binding.key.code,
                down,
                modifiers: binding.modifiers,
                focused: self.focused.load(Ordering::Acquire),
                repeat,
            });
    }
}
impl toolbox_native::input::Factory for InputRecorder {
    fn open(&self, _pid: u32, _wake: WakeSlot) -> Result<Arc<dyn toolbox_native::input::Session>> {
        let client = Arc::new(RecordedInput {
            repeats: Mutex::new(vec![]),
            independent_repeats: self.independent_repeats.load(Ordering::Acquire),
            global_control: Mutex::new(None),
            queue: Mutex::new(vec![]),
            keys: Mutex::new(Default::default()),
            closed: AtomicBool::new(false),
            focused: AtomicBool::new(true),
            events: self.events.clone(),
            time: self.time.clone(),
        });
        self.clients.lock().unwrap().push(client.clone());
        Ok(client)
    }
}
impl toolbox_native::input::Session for RecordedInput {
    fn start_repeat(&self, request: toolbox_native::input::RepeatRequest) -> Result<bool> {
        if !self.independent_repeats {
            return Ok(false);
        }
        self.repeats.lock().unwrap().push(request);
        Ok(true)
    }
    fn set_global_control(&self, binding: toolbox_native::input::Binding) {
        *self.global_control.lock().unwrap() = Some(binding);
    }
    fn poll(&self) -> Vec<toolbox_native::input::Event> {
        std::mem::take(&mut *self.queue.lock().unwrap())
    }
    fn send(
        &self,
        binding: &toolbox_native::input::Binding,
        gesture: toolbox_native::input::Gesture,
    ) -> Result<bool> {
        if self.closed.load(Ordering::Acquire) || !self.focused.load(Ordering::Acquire) {
            return Ok(false);
        }
        self.events.lock().unwrap().push(serde_json::json!({"time":self.time.load(Ordering::Acquire),"key":binding.source_name(),"gesture":gesture}));
        Ok(true)
    }
    fn physical_down(&self, key: u16) -> bool {
        self.keys.lock().unwrap().contains(&key)
    }
    fn focused(&self) -> bool {
        self.focused.load(Ordering::Acquire)
    }
    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.queue.lock().unwrap().clear();
    }
}
