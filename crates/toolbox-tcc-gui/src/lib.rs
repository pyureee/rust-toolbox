//! The windows of TERA Custom Cooldowns, drawn with GPUI. What they show is decided by `toolbox-tcc`.
//! Without the feature `tcc` there are only general parts for windows over the game, which the app uses too.
#![allow(clippy::type_complexity)]
pub mod anim;
#[cfg(feature = "tcc")]
pub mod assets;
pub mod autosize;
#[cfg(feature = "tcc")]
pub mod dialog;
#[cfg(feature = "tcc")]
pub mod draw;
#[cfg(feature = "tcc")]
pub mod frame;
#[cfg(feature = "tcc")]
pub mod hub;
#[cfg(feature = "tcc")]
pub mod input;
pub mod native;
#[cfg(feature = "tcc")]
pub mod parts;
#[cfg(feature = "render")]
pub mod picture;
#[cfg(feature = "render")]
pub mod live;
#[cfg(feature = "tcc")]
pub mod text_field;
#[cfg(feature = "tcc")]
pub mod theme;
#[cfg(feature = "tcc")]
pub mod tooltip;
#[cfg(feature = "tcc")]
pub mod ui;
#[cfg(feature = "tcc")]
pub mod windows;
