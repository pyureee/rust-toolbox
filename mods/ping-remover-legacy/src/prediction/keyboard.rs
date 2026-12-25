//! Read-only replacement for lancer_precast_keys.ahk. No synthetic input.
use super::host::{id, Host};
use crate::{
    input::{Binding, Factory, Session},
    transport::WakeSlot,
};
use anyhow::{Context, Result};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use toolbox_plugin::Dispatch;
pub struct Parameters {
    pub factory: Arc<dyn Factory>,
    pub pid: u32,
    pub wake: WakeSlot,
}
struct Active {
    session: Arc<dyn Session>,
    keys: Vec<(Binding, &'static str)>,
    config: Value,
    chat: bool,
    focused: bool,
}
pub struct Monitor {
    parameters: Parameters,
    active: Mutex<Option<Active>>,
}
impl Monitor {
    pub fn new(parameters: Parameters) -> Self {
        Self {
            parameters,
            active: Mutex::new(None),
        }
    }
    pub fn synchronize(&self, host: &Host) -> Result<()> {
        let settings = host.kernel.settings.shared();
        let enabled = host.kernel.settings.enabled()
            && settings["lancer_entry_precast"]["enabled"] != false
            && settings["lancer_entry_precast"]["keyboard"]["enabled"] == true
            && id(&host.kernel.library.player_shared()["job"]) == 1;
        let config = &settings["lancer_entry_precast"]["keyboard"];
        if !enabled {
            self.close();
            return Ok(());
        }
        if self
            .active
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|active| active.config == *config)
        {
            return Ok(());
        }
        self.close();
        let mut keys = vec![];
        for (key, action, required) in [
            ("spring", "spring", true),
            ("onslaught", "onslaught", true),
            ("backstep", "cancel", true),
            ("block", "cancel", true),
            ("wallop", "wallop", false),
            ("superleap", "superleap", false),
            ("divine", "divine", false),
        ] {
            let value = config[key].as_str().unwrap_or("").trim();
            if value.is_empty() {
                anyhow::ensure!(!required, "Configure the Lancer {key} key");
                continue;
            }
            anyhow::ensure!(!value.contains(['\r', '\n']), "Invalid Lancer {key} key");
            keys.push((
                Binding::from_source_name(value).with_context(|| format!("Lancer {key} key"))?,
                action,
            ));
        }
        let session = self
            .parameters
            .factory
            .open(self.parameters.pid, self.parameters.wake.clone())?;
        *self.active.lock().unwrap() = Some(Active {
            session,
            keys,
            config: config.clone(),
            chat: false,
            focused: false,
        });
        Ok(())
    }
    pub fn poll(
        &self,
        host: &Host,
        dispatch: &mut Dispatch,
        callback: impl Fn(&Host, &mut Dispatch, &str) -> Result<()>,
    ) -> Result<()> {
        let session = self
            .active
            .lock()
            .unwrap()
            .as_ref()
            .map(|active| active.session.clone());
        let Some(session) = session else {
            return Ok(());
        };
        let mut actions = vec![];
        {
            let mut state = self.active.lock().unwrap();
            let Some(active) = state
                .as_mut()
                .filter(|active| Arc::ptr_eq(&active.session, &session))
            else {
                return Ok(());
            };
            for event in session.poll() {
                if !event.down || !event.focused {
                    continue;
                }
                if event.code == 13 {
                    active.chat = !active.chat;
                    actions.push("cancel");
                    continue;
                }
                if event.code == 27 {
                    active.chat = false;
                    actions.push("cancel");
                    continue;
                }
                for (binding, action) in &active.keys {
                    if binding.matches(&event) && (*action == "cancel" || !active.chat) {
                        actions.push(*action);
                    }
                }
            }
            let focused = session.focused();
            if active.focused && !focused {
                actions.push("cancel");
            }
            active.focused = focused;
        }
        for action in actions {
            callback(host, dispatch, action)?;
        }
        Ok(())
    }
    pub fn close(&self) {
        let active = self.active.lock().unwrap().take();
        if let Some(active) = active {
            active.session.close();
        }
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.close();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Event, Gesture};
    use crate::prediction::test_support::Rig;
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, Ordering};
    #[derive(Default)]
    struct Recorder {
        events: Mutex<Vec<Event>>,
        focused: AtomicBool,
        closed: AtomicBool,
    }
    impl Session for Recorder {
        fn poll(&self) -> Vec<Event> {
            std::mem::take(&mut *self.events.lock().unwrap())
        }
        fn send(&self, _: &Binding, _: Gesture) -> Result<bool> {
            panic!("The Lancer observer must never synthesize input")
        }
        fn physical_down(&self, _: u16) -> bool {
            false
        }
        fn focused(&self) -> bool {
            self.focused.load(Ordering::Acquire)
        }
        fn close(&self) {
            self.closed.store(true, Ordering::Release);
        }
    }
    struct RecorderFactory(Arc<Recorder>);
    impl Factory for RecorderFactory {
        fn open(&self, pid: u32, _: WakeSlot) -> Result<Arc<dyn Session>> {
            assert_eq!(pid, 123);
            Ok(self.0.clone())
        }
    }
    #[test]
    fn native_observer_preserves_chat_escape_cancellation_and_focus_loss_without_ahk() {
        let Some(mut rig) = Rig::new(1) else { return; };
        rig.host.kernel.settings.mutate(|settings|settings["lancer_entry_precast"]=json!({"enabled":true,"keyboard":{"enabled":true,"ahkPath":"unused-legacy-path.exe","spring":"2","onslaught":"5","backstep":"6","block":"RButton"}}));
        let recorder = Arc::new(Recorder::default());
        recorder.focused.store(true, Ordering::Release);
        let monitor = Monitor::new(Parameters {
            factory: Arc::new(RecorderFactory(recorder.clone())),
            pid: 123,
            wake: Default::default(),
        });
        monitor.synchronize(&rig.host).unwrap();
        for code in [50, 13, 50, 2, 27, 50] {
            recorder.events.lock().unwrap().push(Event {
                code,
                down: true,
                modifiers: 0,
                focused: true,
                repeat: false,
            });
        }
        let calls = Mutex::new(vec![]);
        monitor
            .poll(&rig.host, &mut rig.dispatch, |_, _, key| {
                calls.lock().unwrap().push(key.to_owned());
                Ok(())
            })
            .unwrap();
        recorder.focused.store(false, Ordering::Release);
        monitor
            .poll(&rig.host, &mut rig.dispatch, |_, _, key| {
                calls.lock().unwrap().push(key.to_owned());
                Ok(())
            })
            .unwrap();
        assert_eq!(
            *calls.lock().unwrap(),
            ["spring", "cancel", "cancel", "cancel", "spring", "cancel"]
        );
        monitor.close();
        assert!(recorder.closed.load(Ordering::Acquire));
    }
}
