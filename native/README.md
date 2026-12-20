# toolbox-native

Core runtime engine, CLI, ported module implementations, bridge support, and updater for Rust Toolbox.

## CLI

```powershell
.\toolbox-native.exe import-profile --from "C:\path\to\Toolbox" --profile .\native-profile --protocol 376012 --major 100 --minor 2
.\toolbox-native.exe inspect --profile .\native-profile
```

- `import-profile` imports a profile directory while omitting legacy executable scripts.
- `inspect` validates a release or profile folder (`ready_to_start`, `native_game_bridge`, `startup_blocker`).

## Build and Test

```powershell
cargo test --manifest-path native/Cargo.toml --features shinra-preview --locked
```

Optional parity tests run when the `RUST_TOOLBOX_*` reference environment variables are set (see `scripts/test-with-reference.ps1`). External runtime binaries such as `tera-client-interface-64.dll` are not stored in git; supply them via `-ReleaseInputs` when assembling a release.

See the repository root [README.md](../README.md), [BUILDING.md](../docs/BUILDING.md), [RELEASING.md](../docs/RELEASING.md), and [ARCHITECTURE.md](../docs/ARCHITECTURE.md).
