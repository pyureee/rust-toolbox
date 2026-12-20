# toolbox-meter

Native Shinra Meter combat model and data crate for Rust Toolbox.

- Combat engine and models: `src/`
- Toolbox runtime adapter: `native/src/shinra.rs`
- Feature-gated GPUI meter windows (`shinra-preview`): `crates/toolbox-native-gui/src/meter*.rs`

This crate stores typed hit records directly instead of loading a C# runtime or recreating an in-memory SQLite database.

See the repository root [README.md](../README.md), [BUILDING.md](../docs/BUILDING.md), and [ARCHITECTURE.md](../docs/ARCHITECTURE.md) for setup, builds, and layout.
