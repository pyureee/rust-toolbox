# Building Rust Toolbox

## Prerequisites

- Windows 10/11 (x64)
- Rust toolchain pinned by `rust-toolchain.toml` (`rustup` installs it automatically)
- Windows 10 or 11 SDK (provides `fxc.exe`, `rc.exe`, and `mt.exe`)
- Git (Cargo downloads Zed's GPUI from GitHub on the first build; ~2.5 GB total)
- Optional: Inno Setup 6 (`iscc`) for compiling `installer/rust-toolbox.iss`

`scripts/build-native-release.ps1` locates the newest installed Windows SDK
`fxc.exe` and `mt.exe` automatically if `GPUI_FXC_PATH` is not already set.

## Build the App, Launcher and Packaging Tool

```powershell
.\scripts\build-native-release.ps1 -CompactPrRecords
```

The root workspace builds all four crates with one lockfile and one target directory. The helper `target/release/toolbox-native.exe` stays local for inspection and signing. Shipped outputs (each verified with `requireAdministrator` manifest and icon resource 101):
- `target\release\toolbox-native-gui.exe` — ship as `bin\electron.exe`
- `target\release\rust-toolbox-launcher.exe` — ship as `Rust Toolbox.exe`

Add `-Offline` once your Cargo cache is populated to skip network checks.
`--locked` is always enforced so builds match the committed lockfiles.

## Run Tests

Without private reference files, parity tests that depend on external fixtures
print a skip message and pass:

```powershell
cargo test --workspace --features shinra-preview,compact-pr-records --locked
```

If you have local reference data, use `scripts/test-with-reference.ps1` (it sets
`RUST_TOOLBOX_REFERENCE`, `RUST_TOOLBOX_RELEASE`, `RUST_TOOLBOX_DOCS`,
`RUST_TOOLBOX_METER_REFERENCE`, and `RUST_TOOLBOX_METER_PARITY_STAGE`, and
optionally `-GameCookedPc` / `-SkillSnapshot`).

## Assemble a Portable Release Folder

`scripts\get-release-inputs.ps1 -OutputDirectory <inputs-folder>` gets the files
that aren't in this repository, and `scripts\build-release.ps1` makes everything
that is published out of them. That is what GitHub runs. Step by step:

Supply a folder containing `bin\tera-client-interface-64.dll` (matching the
SHA-256 in `release\defaults\game-client.json`) and `mod-packs\` with the packs
listed in `release\mod-packs.json`. To make the packs, the folder also needs
`modules\ping-remover-legacy\skills` and `skills.json`,
`modules\shinra-meter-asura\resources\{data,icons,img,sound}`, the 5 base
files in `modules\ninja-skill-effects\data\`, and the 3 in
`modules\priest-colors\data\`; then run `scripts\make-mod-packs.ps1`:

```powershell
.\scripts\assemble-release.ps1 -ReleaseInputs <inputs-folder> -OutputDirectory dist\release
```

The script verifies `Rust Toolbox.exe --check-layout`, runs
`toolbox-native inspect` (`ready_to_start: true`), rejects disallowed file
extensions, writes `SHA256SUMS.txt`, and builds
`dist\rust-toolbox-<version>-portable.zip`.
