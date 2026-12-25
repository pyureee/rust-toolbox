//! Skill-table readiness, local files and source loaded-event ownership.
use super::{metadata::Tables, table};
use crate::{
    library_state::Library,
    runtime::{Owner, Runtime},
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{HookOptions, RawHookOutcome};
use toolbox_plugin::Dispatch;
pub struct Data {
    pub ready: Arc<dyn Fn() -> bool + Send + Sync>,
    pub user: Arc<dyn Fn(u32) -> Option<Value> + Send + Sync>,
    pub error: Arc<dyn Fn() -> Option<String> + Send + Sync>,
}
#[derive(Default)]
pub struct Templates {
    next: AtomicU64,
    users: Mutex<HashMap<u32, HashSet<u64>>>,
}
impl Templates {
    fn reserve(&self) -> Result<u64> {
        self.next
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |value| {
                value.checked_add(1)
            })
            .map(|id| id + 1)
            .map_err(|_| anyhow::anyhow!("Prediction template owner exhausted"))
    }
    fn add(&self, id: u64, template: u32) {
        self.users
            .lock()
            .unwrap()
            .entry(template)
            .or_default()
            .insert(id);
    }
    fn release(&self, id: u64) {
        self.users.lock().unwrap().retain(|_, users| {
            users.remove(&id);
            !users.is_empty()
        });
    }
    pub fn snapshot(&self) -> Value {
        let users = self.users.lock().unwrap();
        let mut ids: Vec<_> = users.keys().copied().collect();
        ids.sort_unstable();
        Value::Object(
            ids.into_iter()
                .map(|id| (id.to_string(), json!(users[&id].len())))
                .collect(),
        )
    }
}
struct State {
    revision: u64,
    pending: Option<(u64, u32)>,
    closed: bool,
}
pub struct Manager {
    root: PathBuf,
    config: Value,
    pub tables: Arc<Tables>,
    library: Arc<Library>,
    data: Data,
    templates: Arc<Templates>,
    id: u64,
    state: Mutex<State>,
    runtime: Runtime,
    owner: Owner,
    log: Arc<dyn Fn(&str) + Send + Sync>,
}
fn component(value: &str) -> Result<()> {
    let path = Path::new(value);
    ensure!(
        !value.is_empty()
            && path.components().count() == 1
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "Invalid skill-table path component"
    );
    Ok(())
}
impl Manager {
    pub fn install(
        root: &Path,
        tables: Arc<Tables>,
        library: Arc<Library>,
        data: Data,
        templates: Arc<Templates>,
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
        log: Arc<dyn Fn(&str) + Send + Sync>,
    ) -> Result<Arc<Self>> {
        let config: Value = serde_json::from_slice(&std::fs::read(root.join("skills.json"))?)?;
        let manager = Arc::new(Self {
            root: root.to_owned(),
            config,
            tables,
            library,
            data,
            id: templates.reserve()?,
            templates,
            state: Mutex::new(State {
                revision: 0,
                pending: None,
                closed: false,
            }),
            runtime: runtime.clone(),
            owner: owner.clone(),
            log,
        });
        let state = manager.clone();
        runtime.hook_event(
            owner,
            dispatch,
            "S_LOGIN",
            HookOptions {
                order: -100.,
                ..Default::default()
            },
            move |dispatch, _| {
                if let Err(error) = state.refresh(dispatch) {
                    (state.log)(&format!("[PR] LOADING: {error:#}"));
                }
                None
            },
        )?;
        let state = manager.clone();
        runtime.hook_raw(
            owner,
            dispatch,
            "S_RETURN_TO_LOBBY",
            HookOptions::default(),
            move |_, _, _, _, _, _| {
                state.cancel_pending();
                RawHookOutcome::Pass
            },
        )?;
        Ok(manager)
    }
    fn template(&self) -> Option<u32> {
        self.library.player()["templateId"]
            .as_u64()
            .map(|id| id as u32)
    }
    fn valid(&self, revision: u64, template: u32) -> bool {
        let state = self.state.lock().unwrap();
        !state.closed
            && state.revision == revision
            && self.owner.is_active()
            && self.template() == Some(template)
    }
    pub fn refresh(&self, dispatch: &mut Dispatch) -> Result<()> {
        let Some(template) = self.template() else {
            self.tables.clear();
            return Ok(());
        };
        let revision = {
            let mut state = self.state.lock().unwrap();
            if state.closed || !self.owner.is_active() {
                return Ok(());
            }
            state.revision = state
                .revision
                .checked_add(1)
                .context("Skill load revision exhausted")?;
            state.pending = None;
            state.revision
        };
        if !(self.data.ready)() {
            {
                let mut state = self.state.lock().unwrap();
                if state.closed || state.revision != revision || !self.owner.is_active() {
                    return Ok(());
                }
                self.tables.clear();
                state.pending = Some((revision, template));
            }
            return self.poll(dispatch);
        }
        self.read_data(dispatch, revision, template)
    }
    pub fn poll(&self, dispatch: &mut Dispatch) -> Result<()> {
        let pending = self.state.lock().unwrap().pending;
        if let Some((revision, template)) = pending {
            if !self.valid(revision, template) {
                self.state.lock().unwrap().pending = None;
                return Ok(());
            }
            if let Some(error) = (self.data.error)() {
                self.state.lock().unwrap().pending = None;
                (self.log)(&format!("[PR] LOADING: {error}"));
                return Ok(());
            }
            if (self.data.ready)() {
                self.state.lock().unwrap().pending = None;
                self.read_data(dispatch, revision, template)?;
            }
        }
        Ok(())
    }
    fn read_data(&self, dispatch: &mut Dispatch, revision: u64, template: u32) -> Result<()> {
        let Some(user) = (self.data.user)(template).filter(|user| {
            user["class"]
                .as_str()
                .is_some_and(|class| !class.is_empty())
        }) else {
            if self.valid(revision, template) {
                self.tables.clear();
                (self.log)(&format!("[PR] Unknown character template {template}"));
            }
            return Ok(());
        };
        let result = (|| -> Result<(Arc<crate::compact_attributes::Pool>, Vec<(String, crate::compact_attributes::Cell)>)> {
            let class = user["class"].as_str().context("Missing skill class")?;
            let gender = user["gender"].as_str().context("Missing skill gender")?;
            let race = user["race"].as_str().context("Missing skill race")?;
            for part in [gender, race, class] {
                component(part)?;
            }
            if class == "Gunner" {
                return super::asura_gunner::load_packed(gender, race);
            }
            let base = self.root.join("skills").canonicalize()?;
            let path = base
                .join(gender)
                .join(race)
                .join(format!("{class}.json"))
                .canonicalize()?;
            ensure!(path.starts_with(&base), "Skill table escaped the module");
            let file = std::fs::File::open(path)?;
            ensure!(
                file.metadata()?.len() <= 16 * 1024 * 1024,
                "Skill table exceeds the import limit"
            );
            let mut bytes = vec![];
            file.take(16 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
            table::parse_into_pool(&bytes)
        })();
        let (pool, packed) = match result {
            Ok(data) => data,
            Err(error) => {
                if self.valid(revision, template) {
                    self.tables.clear();
                    (self.log)(&format!(
                        "[PR] Could not load skill table for template {template}: {error:#}"
                    ));
                }
                return Ok(());
            }
        };
        if !self.valid(revision, template) {
            return Ok(());
        }
        let class = user["class"].as_str().unwrap().to_lowercase();
        let config = if class == "gunner" {
            super::asura_gunner::skill_config()
        } else {
            self.config
                .get(&class)
                .filter(|value| crate::settings::truthy(value))
                .cloned()
                .unwrap_or_else(|| json!({}))
        };
        {
            let state = self.state.lock().unwrap();
            if state.closed || state.revision != revision || !self.owner.is_active() {
                return Ok(());
            }
            self.tables.replace_packed(pool, packed, config)?;
            self.templates.add(self.id, template);
        }
        self.runtime
            .clone()
            .emit(dispatch, "prediction.skills.loaded", &json!([]));
        Ok(())
    }
    pub fn cancel_pending(&self) {
        let mut state = self.state.lock().unwrap();
        state.revision = state.revision.wrapping_add(1);
        state.pending = None;
    }
    pub fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        state.revision = state.revision.wrapping_add(1);
        state.pending = None;
        drop(state);
        self.templates.release(self.id);
    }
}
impl Drop for Manager {
    fn drop(&mut self) {
        self.close();
    }
}
