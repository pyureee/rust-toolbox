//! The windows of TERA Custom Cooldowns, drawn with GPUI. What they show is decided by `toolbox-tcc`.
#![allow(clippy::type_complexity)]
pub mod anim;
pub mod assets;
pub mod autosize;
pub mod dialog;
pub mod draw;
pub mod frame;
pub mod hub;
pub mod input;
pub mod native;
pub mod parts;
#[cfg(feature = "render")]
pub mod picture;
#[cfg(feature = "render")]
pub mod live;
pub mod text_field;
pub mod theme;
pub mod tooltip;
pub mod ui;
pub mod windows;
