use anyhow::Result;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use toolbox_native::{
    translate::backend::{Backend, BackendFactory, Completion, Request},
    transport::WakeSlot,
};
pub struct TranslationFactory;
struct Client {
    ready: Mutex<Vec<Completion>>,
    closed: AtomicBool,
}
pub fn translated(text: &str, target: &str) -> std::result::Result<Option<String>, String> {
    if text == "network failure" {
        return Err("fixture network failure".into());
    }
    Ok(Some(match (text, target) {
        ("hello world", "ja") => "こんにちは".into(),
        ("hello world", _) => "Hallo Welt".into(),
        ("Привет мир", _) => "Grüße von mir".into(),
        ("unchanged", _) => "unchanged".into(),
        ("format-only", _) => "你好".into(),
        _ => format!("translated:{text}"),
    }))
}
impl BackendFactory for TranslationFactory {
    fn create(&self, _wake: WakeSlot) -> Result<Arc<dyn Backend>> {
        Ok(Arc::new(Client {
            ready: Mutex::new(vec![]),
            closed: AtomicBool::new(false),
        }))
    }
}
impl Backend for Client {
    fn submit(&self, request: Request) -> Result<()> {
        anyhow::ensure!(
            !self.closed.load(Ordering::Acquire),
            "Closed fixture translator"
        );
        self.ready.lock().unwrap().push(Completion {
            id: request.id,
            result: if request.text == "какой это язык" {
                Ok(Some(format!("from {} to {}", request.source, request.target)))
            } else {
                translated(&request.text, &request.target)
            },
        });
        Ok(())
    }
    fn take(&self) -> Vec<Completion> {
        std::mem::take(&mut *self.ready.lock().unwrap())
    }
    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.ready.lock().unwrap().clear();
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
