# Releasing Rust Toolbox

Each GitHub release for `https://github.com/pyureee/rust-toolbox` publishes three
kinds of artifact:

1. Installer: `RustToolbox-Setup-<version>.exe`
2. Portable archive: `rust-toolbox-<version>-portable.zip`
3. Signed auto-update files (`rust-toolbox-update.zip`,
   `rust-toolbox-update.json`, `rust-toolbox-update.json.sig`)

## Steps

1. **Bump version:** update `version` under `[workspace.package]` in root
   `Cargo.toml`.
2. **Build & assemble:**
   ```powershell
   .\scripts\assemble-release.ps1 -ReleaseInputs <inputs-folder> -OutputDirectory dist\release
   ```
   Confirm `--check-layout` and `toolbox-native inspect` both succeed, and keep
   `dist\rust-toolbox-<version>-portable.zip`.
3. **Compile installer (requires Inno Setup 6):**
   ```powershell
   iscc /DMyAppVersion=<version> /DSourceDir=..\dist\release installer\rust-toolbox.iss
   ```
   Existing user settings (`profile.json`, root `.json` files, module
   `config.json`/`settings.json`, `hp.json`/`mp.json`, and
   `modules\macro-maker\macros\*.json`) use `onlyifdoesntexist` and
   `uninsneveruninstall` so upgrades never wipe user configuration.
4. **Build signed update package:**
   ```powershell
   .\scripts\make-update-package.ps1 -KeyFile <private-key-path> -OutputDirectory dist\update-<version>
   ```
   Keep the private signing key outside the repository and never commit it.
   Use `-ExtraFrom <folder>` if protocol data or other non-settings files
   changed in the release.
5. **Publish GitHub release:** create a release tagged `v<version>` (not draft
   or pre-release) and attach the installer, portable zip, and all three update
   package files.

See [UPDATES.md](UPDATES.md) for one-time signing key setup and updater
configuration.
