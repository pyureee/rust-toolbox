# Architecture Overview

Rust Toolbox is a pure-Rust implementation of the TERA Toolbox proxy, native
module host, and Shinra DPS meter on Windows.

## Repository Layout

```text
rust-toolbox/
├─ Cargo.toml, Cargo.lock, rust-toolchain.toml
├─ crates/
│  ├─ toolbox-core/        crypto, protocol .def codec, packet dispatch, profile helpers
│  └─ toolbox-native-gui/  GPUI desktop app (bin\electron.exe) + launcher (Rust Toolbox.exe)
├─ native/                 proxy engine, game bridge, runtime, ported mods (own Cargo.lock)
├─ meter/                  Shinra combat model, TSV/XML catalog, exports (own Cargo.lock)
├─ release/                clean defaults, protocol data, default mod files
├─ installer/              Inno Setup 6 script (rust-toolbox.iss)
├─ scripts/                build, assemble, update-package, and reference-test scripts
└─ docs/                   public documentation
```

## Startup & Runtime Pipeline

1. **Launcher (`Rust Toolbox.exe`):** built from
   `crates/toolbox-native-gui/src/launcher_main.rs`. Handles update rollback
   and installation, checks required layout files (`profile.json`,
   `game-client.json`, `data/data.json`, `bin/electron.exe`,
   `bin/tera-client-interface-64.dll`, `modules/`), and spawns
   `bin\electron.exe --profile <root>`.
2. **Desktop App & Meter (`bin\electron.exe`):** built from
   `crates/toolbox-native-gui` with features `shinra-preview,compact-pr-records`.
   Loads profile settings, initializes GPUI windows and tray icon, and hosts
   the Shinra Meter overlay and Discord IPC presence.
3. **Proxy Engine & Bridge (`native/`):** verifies `game-client.json` SHA-256
   against `bin\tera-client-interface-64.dll`, serves the loopback control
   channel (`127.0.0.10:9250`), detects newly launched game processes, handles
   connection redirects, and drives `ModSession`.
4. **Packet Pipeline (`crates/toolbox-core/`):** decrypts and frames TERA
   packets (`TeraCrypto`, `Sha0`, `PacketBuffer`), decodes/encodes `.def`
   schemas on demand (`ProtocolCatalog`, `CompiledDefinition`), and runs
   ordered hooks (`Dispatch`, `HookOptions`, `HookFilter`).
5. **Module Runtime (`native/src/runtime.rs`, `ports.rs`):** isolates every
   module/scope behind an `Owner` handle so hooks, timers, and slash commands
   revoke cleanly on unload or disconnect. Locks are never held across
   callbacks.
6. **Shinra Meter (`meter/`):** attaches read-only hooks at
   `order: -1_000_000.0` with `fake: Some(false)` so it observes authoritative
   packets before downstream modifiers and ignores predicted packets. Packets
   flow over a bounded channel to a dedicated processing thread.

## Reference-Data Test Gating

Tests that require external reference data, installed releases, or game client
files read environment variables through `toolbox_core::test_env` (re-exported
as `toolbox_native::test_env`):

- `RUST_TOOLBOX_REFERENCE`
- `RUST_TOOLBOX_RELEASE`
- `RUST_TOOLBOX_DOCS`
- `RUST_TOOLBOX_METER_REFERENCE`
- `RUST_TOOLBOX_METER_PARITY_STAGE`
- `RUST_TOOLBOX_GAME_COOKED_PC`
- `RUST_TOOLBOX_SKILL_SNAPSHOT`

When unset, those tests print a skip notice and pass cleanly.
