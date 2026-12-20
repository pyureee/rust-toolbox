# Rust Toolbox

A pure-Rust native desktop proxy, mod host, and built-in Shinra DPS meter for
TERA on Windows. No Electron, Node.js, CLR/.NET, WPF, Npcap, or AutoHotkey is
required at runtime.

## Two-Program Release Layout

Shipping builds produce two Windows executables (both carrying an administrator
manifest and the Toolbox icon):

- `Rust Toolbox.exe` (`rust-toolbox-launcher`) — verifies the install folder,
  applies and rolls back signed updates, and launches `bin\electron.exe`.
- `bin\electron.exe` (`toolbox-native-gui`) — the pure-Rust GPUI desktop app,
  proxy engine, native mod runtime, and Shinra Meter overlay. It keeps the name
  `electron.exe` purely for ExitLag routing compatibility.

## Clean Default Behavior

Fresh installs start with conservative defaults:
- **Macro Maker:** `repeaterEnabled`, `repeaterOnlyInCombat`,
  `toggleRepeaterKeyEnabled`, and `repeaterStartSuspended` are all `false`, and
  all 13 class macro files start disabled with empty `skills`.
- **Ping Remover (`ping-remover-legacy`):** optional plugins (`easy_ohs`,
  `lancer_auto_block`, `zerk_auto_block`, `lancer_entry_precast`, `usingVPN`,
  `bpr`, `predictAttack`, `fakePing`, `debug`) are all `false`.
- **Shinra Meter (`shinra-meter-asura`):** upload credentials are blank and
  server uploads are disabled.

## Building & Running Tests

See [docs/BUILDING.md](docs/BUILDING.md) for prerequisites, building from
source, running tests, and assembling a portable release folder.

## Releasing & Updates

- [docs/RELEASING.md](docs/RELEASING.md) — version bump, assembly, installer,
  and signed GitHub release workflow.
- [docs/UPDATES.md](docs/UPDATES.md) — how signed automatic updates work.
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — overview of the workspace and
  runtime pipeline.

## Credits & Licensing

Rust Toolbox code is licensed under the [MIT License](LICENSE). See
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) for credits, bundled font and
library notices, and pending upstream mod license review notes.
