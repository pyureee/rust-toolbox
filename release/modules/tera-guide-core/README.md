# TERA Guide Core — native Rust

Shared native implementation used by TERA Guide: event/packet handlers, conditional callbacks, owned timers, geometry, markers, text, commands, in-game settings panels and Windows SAPI speech.

Dependency chain: `tera-guide` -> `tera-guide-core` -> `library`. Disabling/unloading the core also disables/unloads the dependent guide. Core itself has no separate settings file; use TERA Guide's `config.json` and `/8 guide gui`.

The implementation is compiled into Rust Toolbox.exe. This folder needs only this README and LICENSE. No Node, JS execution, PowerShell speech process or updater is needed.

Original code by HSDN and the contributors named in the included MIT license. Pinned native port: 2026-11-18.
