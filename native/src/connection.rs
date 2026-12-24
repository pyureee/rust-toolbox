//! One connection of the game: what every mod in it is built on.
use crate::{
    game::{Clock, GameState},
    runtime::{Runtime, Scope},
};
use anyhow::Result;
use std::sync::Arc;
use toolbox_core::ProxyConnection;

pub(crate) struct GameConnection {
    pub(crate) proxy: ProxyConnection,
    pub(crate) runtime: Runtime,
    pub(crate) game: Arc<GameState>,
    clock: Clock,
}
impl GameConnection {
    pub(crate) fn new(mut proxy: ProxyConnection, clock: Clock) -> Result<Self> {
        let mut runtime = Runtime::default();
        let owner = runtime.load("tera-game-state", Scope::Network(1))?;
        let game = GameState::install(&mut runtime, &owner, &mut proxy.dispatch, clock.clone())?;
        Ok(Self { proxy, runtime, game, clock })
    }
    pub(crate) fn dispatch_mut(&mut self) -> &mut toolbox_core::Dispatch {
        &mut self.proxy.dispatch
    }
}
impl Drop for GameConnection {
    fn drop(&mut self) {
        self.game.shutdown((self.clock)(), &mut self.proxy.dispatch);
        self.runtime.shutdown(&mut self.proxy.dispatch);
    }
}
