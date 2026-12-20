# Updates from GitHub

Installed copies of Rust Toolbox update themselves from GitHub releases
(`https://github.com/pyureee/rust-toolbox`). Each copy needs one manual install
of a build that includes the launcher updater; after that, releases download
and apply automatically.

## How It Works

1. The app checks GitHub for the latest release in the background at startup.
   **Settings → About → Check for updates** triggers a manual check.
2. When a newer version is found with an attached update package, the app
   downloads and verifies the Ed25519 signature, version ordering, archive
   size/SHA-256, and every file hash into `update\staged\`.
3. **Settings → About** displays a **Restart now** button (hidden while the
   proxy engine is running). Updates also apply automatically on the next
   launch.
4. `Rust Toolbox.exe` (the launcher) replaces the listed files before starting
   `bin\electron.exe`, backing up replaced files to `update\backup\` and
   recording progress in `update\journal.json`.
5. Once the new app opens its window, the journal and backup are removed. If it
   exits first or fails to open within 90 seconds, the launcher rolls back to
   the previous version and records it in `update\skipped-version.txt`.

## Files Updates Never Touch

- Top-level `.json` settings (`profile.json`, `game-client.json`,
  `fast-connect.json`, `camera-control.json`, `desktop-ui.json`,
  `module-catalog.json`)
- Any `config.json` or `settings.json`
- `.lock` files
- `logs\` and `update\`

## One-Time Maintainer Setup

1. Generate an Ed25519 signing key outside the repository:
   ```powershell
   cargo run --manifest-path native\Cargo.toml --bin toolbox-native --locked -- update-keygen <path-to-new.key>
   ```
2. Set `RELEASES_REPOSITORY` (`https://github.com/pyureee/rust-toolbox`) and
   `UPDATE_PUBLIC_KEY` in `native/src/updates.rs`, or pass
   `RUST_TOOLBOX_RELEASES_REPOSITORY` and `RUST_TOOLBOX_UPDATE_PUBLIC_KEY` at
   build time. Until both are set, the app reports that updates are not yet
   configured and makes no network requests.
3. Back up the private key securely and never commit it.

## Each Release

1. Raise `version` in `[workspace.package]` of `Cargo.toml`.
2. Run:
   ```powershell
   .\scripts\make-update-package.ps1 -KeyFile <private-key-path> -OutputDirectory dist\update-<version>
   ```
3. Attach `rust-toolbox-update.zip`, `rust-toolbox-update.json`, and
   `rust-toolbox-update.json.sig` (plus the installer and portable zip) to a
   GitHub release tagged `v<version>`.

## Code Map

| File | Responsibility |
| --- | --- |
| `native/src/updates.rs` | Release checks, version comparison, build-time settings |
| `native/src/updates/manifest.rs` | Package format, Ed25519 signing/verification, keygen |
| `native/src/updates/stage.rs` | Download, verify, stage |
| `native/src/updates/install.rs` | Apply, confirm, rollback, launcher lock |
| `crates/toolbox-native-gui/src/launcher_main.rs` | `Rust Toolbox.exe` launcher |
