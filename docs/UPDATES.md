# Updates from GitHub

Installed copies of Rust Toolbox update themselves from GitHub releases
(`https://github.com/pyureee/rust-toolbox`). Each copy needs one manual install
of a build that includes the launcher updater. Checking for a new version
only retrieves release information.

## How It Works

1. Opening the Toolbox window checks GitHub in the background. A newer release
   appears in a banner. **Settings → About → Turn Off Auto Updates** disables
   that check and banner. **Check for updates** always works manually and
   shows its result in About.
2. Review the short summary or open **Full release notes**. Choose **Later**
   to dismiss the offer until the next check, or **Download update** to start.
   The app downloads and verifies the Ed25519 signature, version ordering, archive
   size/SHA-256, and every file hash into `update\staged\`.
   Downloads run through `Rust Toolbox.exe` (outside `bin\electron.exe` so game
   route optimizers like NoPing/ExitLag do not stall them), allow 30 seconds of
   inactivity per read, and retry temporary network failures up to twice (after
   one and two seconds), resuming with HTTP `Range` when supported. Signature or
   hash failures stop the update.
3. In About, **Download Update** changes to **Install and Restart** after
   verification. Stop Toolbox to enable restart without interrupting the game.
   Staged updates also install on the next launch.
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
   .\scripts\make-update-package.ps1 -KeyFile <private-key-path> -ReleaseInputs <inputs-folder> -OutputDirectory dist\update-<version>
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
