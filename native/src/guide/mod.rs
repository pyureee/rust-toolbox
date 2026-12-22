mod compiled;
mod core;
mod host;
pub mod menu;
mod names;
mod runtime;
mod shapes;
mod speech;
include!("engine.rs");
#[cfg(test)]
mod tests;
