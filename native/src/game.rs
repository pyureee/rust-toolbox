//! Root tera-game-state state machine. Inventory/me/party/glyph/talent/contract
//! submodules and client-side game data queries have separate port coverage.
use crate::{
    camera::Clock,
    runtime::{Owner, Runtime},
};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, Mutex},
    time::Instant,
};
use toolbox_core::{Dispatch, FieldValue, HookFilter, HookOptions, ParsedHookOutcome};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Invalid,
    CharacterLobby,
    Ingame,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    EnterCharacterLobby,
    LeaveCharacterLobby,
    EnterGame,
    LeaveGame,
    EnterLoadingScreen,
    LeaveLoadingScreen,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub state: State,
    pub loading: bool,
    pub is_tba: bool,
    pub language: Option<u32>,
    pub account_name: Option<String>,
    pub account_id: Option<u64>,
}
type Listener = Arc<dyn Fn(Event, Instant) + Send + Sync>;
pub struct GameState {
    state: Mutex<Snapshot>,
    listeners: Mutex<Vec<Listener>>,
    runtime: Mutex<Option<Runtime>>,
}
impl Default for GameState {
    fn default() -> Self {
        Self {
            state: Mutex::new(Snapshot {
                state: State::Invalid,
                loading: false,
                is_tba: false,
                language: None,
                account_name: None,
                account_id: None,
            }),
            listeners: Mutex::new(vec![]),
            runtime: Mutex::new(None),
        }
    }
}
impl GameState {
    pub fn snapshot(&self) -> Snapshot {
        self.state.lock().unwrap().clone()
    }
    pub fn subscribe(&self, listener: Listener) {
        self.listeners.lock().unwrap().push(listener);
    }
    fn emit(&self, events: Vec<Event>, now: Instant, dispatch: &mut Dispatch) {
        let listeners = self.listeners.lock().unwrap().clone();
        let runtime = self.runtime.lock().unwrap().clone();
        for event in events {
            for listener in &listeners {
                listener(event.clone(), now);
            }
            if let Some(mut runtime) = runtime.clone() {
                let name = match event {
                    Event::EnterCharacterLobby => "enter_character_lobby",
                    Event::LeaveCharacterLobby => "leave_character_lobby",
                    Event::EnterGame => "enter_game",
                    Event::LeaveGame => "leave_game",
                    Event::EnterLoadingScreen => "enter_loading_screen",
                    Event::LeaveLoadingScreen => "leave_loading_screen",
                };
                runtime.emit(dispatch, &format!("game.{name}"), &serde_json::json!([]));
            }
        }
    }
    fn set_state(&self, state: State, now: Instant, dispatch: &mut Dispatch) {
        let previous = self.state.lock().unwrap().state;
        if previous == state {
            return;
        }
        // Leave listeners observe the old state, enter listeners the new one.
        match previous {
            State::CharacterLobby => self.emit(vec![Event::LeaveCharacterLobby], now, dispatch),
            State::Ingame => self.emit(vec![Event::LeaveGame], now, dispatch),
            _ => {}
        }
        self.state.lock().unwrap().state = state;
        match state {
            State::CharacterLobby => self.emit(vec![Event::EnterCharacterLobby], now, dispatch),
            State::Ingame => self.emit(vec![Event::EnterGame], now, dispatch),
            _ => {}
        }
    }
    fn loading(&self, value: bool, now: Instant, dispatch: &mut Dispatch) {
        let changed = {
            let mut state = self.state.lock().unwrap();
            let changed = state.loading != value;
            state.loading = value;
            changed
        };
        if changed {
            self.emit(
                vec![if value {
                    Event::EnterLoadingScreen
                } else {
                    Event::LeaveLoadingScreen
                }],
                now,
                dispatch,
            );
        }
    }
    pub fn install(
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
        clock: Clock,
    ) -> Result<Arc<Self>> {
        let game = Arc::new(Self::default());
        *game.runtime.lock().unwrap() = Some(runtime.clone());
        let options = HookOptions {
            order: -9999.0,
            filter: HookFilter {
                fake: None,
                modified: None,
                silenced: None,
                incoming: None,
            },
            once: false,
        };
        for name in [
            "S_GET_USER_LIST",
            "S_RETURN_TO_LOBBY",
            "S_LOGIN",
            "S_LOAD_TOPO",
            "S_SPAWN_ME",
            "S_EXIT",
            "S_SELECT_USER",
            "S_TBA_SELECT_USER",
        ] {
            if dispatch.opcode_for_name(name).is_none() {
                continue;
            }
            if matches!(name, "S_SELECT_USER" | "S_TBA_SELECT_USER")
                && dispatch.major_patch_version < 99
            {
                continue;
            }
            let service = game.clone();
            let time = clock.clone();
            runtime.hook_event(owner, dispatch, name, options, move |dispatch, _| {
                let now = time();
                match name {
                    "S_GET_USER_LIST" => service.set_state(State::CharacterLobby, now, dispatch),
                    "S_RETURN_TO_LOBBY" => {
                        service.set_state(State::CharacterLobby, now, dispatch);
                        service.state.lock().unwrap().is_tba = false;
                    }
                    "S_LOGIN" => {
                        service.loading(true, now, dispatch);
                        service.set_state(State::Ingame, now, dispatch);
                    }
                    "S_LOAD_TOPO" => service.loading(true, now, dispatch),
                    "S_SPAWN_ME" => service.loading(false, now, dispatch),
                    "S_EXIT" => service.set_state(State::Invalid, now, dispatch),
                    "S_SELECT_USER" => service.state.lock().unwrap().is_tba = false,
                    "S_TBA_SELECT_USER" => service.state.lock().unwrap().is_tba = true,
                    _ => {}
                }
                None
            })?;
        }
        if dispatch.opcode_for_name("C_LOGIN_ARBITER").is_some() {
            let service = game.clone();
            runtime.hook_parsed(
                owner,
                dispatch,
                "C_LOGIN_ARBITER",
                2,
                options,
                move |_, event, _, _| {
                    let mut state = service.state.lock().unwrap();
                    if let Some(FieldValue::UInt32(value)) = event.get("language") {
                        state.language = Some(*value);
                    }
                    if let Some(FieldValue::String(value)) = event.get("name") {
                        state.account_name = Some(value.clone());
                    }
                    ParsedHookOutcome::Pass
                },
            )?;
        }
        if dispatch.opcode_for_name("S_LOGIN_ACCOUNT_INFO").is_some() {
            let service = game.clone();
            let version = if dispatch.major_patch_version >= 100 {
                3
            } else {
                2
            };
            runtime.hook_parsed(
                owner,
                dispatch,
                "S_LOGIN_ACCOUNT_INFO",
                version,
                options,
                move |_, event, _, _| {
                    if let Some(FieldValue::UInt64(value)) = event.get("accountId") {
                        service.state.lock().unwrap().account_id = Some(*value);
                    }
                    ParsedHookOutcome::Pass
                },
            )?;
        }
        Ok(game)
    }
    pub fn shutdown(&self, now: Instant, dispatch: &mut Dispatch) {
        self.set_state(State::Invalid, now, dispatch);
        self.listeners.lock().unwrap().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::Scope;
    use toolbox_core::{PaddingTable, ProtocolCatalog};
    #[test]
    fn leave_listeners_read_the_old_state_and_enter_listeners_read_the_new_state() {
        let mut context = Dispatch::new(
            Arc::new(ProtocolCatalog::default()),
            Arc::new(PaddingTable::default()),
            1,
            100,
            0,
            "pc",
            false,
        );
        let dispatch = &mut context;
        let game = Arc::new(GameState::default());
        let weak = Arc::downgrade(&game);
        let observed = Arc::new(Mutex::new(vec![]));
        let captured = observed.clone();
        game.subscribe(Arc::new(move |event, _| {
            captured
                .lock()
                .unwrap()
                .push((event, weak.upgrade().unwrap().snapshot().state));
        }));
        let now = Instant::now();
        game.set_state(State::Ingame, now, dispatch);
        game.set_state(State::CharacterLobby, now, dispatch);
        assert_eq!(
            *observed.lock().unwrap(),
            [
                (Event::EnterGame, State::Ingame),
                (Event::LeaveGame, State::Ingame),
                (Event::EnterCharacterLobby, State::CharacterLobby)
            ]
        );
        game.shutdown(now, dispatch);
    }
    #[test]
    fn transitions_are_synchronous_ordered_and_observe_fake_silenced_packets() {
        let mut dispatch = Dispatch::new(
            Arc::new(ProtocolCatalog::default()),
            Arc::new(PaddingTable::default()),
            1,
            100,
            0,
            "pc",
            false,
        );
        for (i, name) in [
            "S_GET_USER_LIST",
            "S_RETURN_TO_LOBBY",
            "S_LOGIN",
            "S_LOAD_TOPO",
            "S_SPAWN_ME",
            "S_EXIT",
            "S_SELECT_USER",
            "S_TBA_SELECT_USER",
        ]
        .iter()
        .enumerate()
        {
            dispatch.add_opcode(*name, (i + 1) as u16);
        }
        let now = Instant::now();
        let mut runtime = Runtime::default();
        let owner = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
        let game =
            GameState::install(&mut runtime, &owner, &mut dispatch, Arc::new(move || now)).unwrap();
        let events = Arc::new(Mutex::new(vec![]));
        let observed = events.clone();
        game.subscribe(Arc::new(move |event, _| {
            observed.lock().unwrap().push(event)
        }));
        for code in [1, 3, 5, 5, 8, 2, 6] {
            dispatch.handle(vec![4, 0, code, 0], true, true).unwrap();
        }
        assert_eq!(
            *events.lock().unwrap(),
            [
                Event::EnterCharacterLobby,
                Event::EnterLoadingScreen,
                Event::LeaveCharacterLobby,
                Event::EnterGame,
                Event::LeaveLoadingScreen,
                Event::LeaveGame,
                Event::EnterCharacterLobby,
                Event::LeaveCharacterLobby
            ]
        );
        assert_eq!(game.snapshot().state, State::Invalid);
        assert!(!game.snapshot().is_tba);
        assert!(!game.snapshot().loading);
        runtime.unload(&owner, &mut dispatch);
        dispatch.handle(vec![4, 0, 3, 0], true, false).unwrap();
        assert_eq!(game.snapshot().state, State::Invalid);
    }
}
