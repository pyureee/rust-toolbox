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

## Betas

A beta, such as `0.4.0-beta.6`, is offered the highest version there is: a newer
beta or a final version. Both checks work the same way as in a final version,
which is never offered a beta. `0.4.0-beta.4` and `0.4.0-beta.5` can't find newer
betas yet: download the next one by hand once.

## Files Updates Never Touch

- Top-level `.json` settings (`profile.json`, `game-client.json`,
  `fast-connect.json`, `camera-control.json`, `desktop-ui.json`,
  `module-catalog.json`)
- Any `config.json` or `settings.json`
- `.lock` files
- `logs\`, `update\` and `plugins\`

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
   .\scripts\release.ps1 -Publish
   ```
   GitHub builds the files, this PC signs the list of them. See
   [RELEASING.md](RELEASING.md). The release has `rust-toolbox-update.zip`,
   `rust-toolbox-update.json` and `rust-toolbox-update.json.sig`, plus the
   installer, the portable zip and the mod packs, and is tagged `v<version>`.

## Mods and Their Files

Core mods (`CORE` in `native/src/profile.rs`: Command, Tera Game State, Library,
External Interface, Bugfix and Shinra Meter) are part of every install and always
on. A new install also comes with Ping Remover, switched on (`STARTERS` in
`native/src/mod_store.rs`); it is a downloaded mod in `mods\`, bundled into fresh
installs from the `mods` release and updated separately from the app. **Get Mods**
adds the others, together with the mods they need, and switches them on. If a mod
can't be on together with one that already is, it stays off and the Log page says
why. Turning it on in My Mods turns the other one off. Ping Remover and NGSP are
such a pair. Each measures the ping by itself while it is on. Installed mods keep
their place on that page, dimmed and marked **Installed**. One whose files are
missing has the **Install** button, which gets them again.

A download of several mods and packs counts as one: the bar goes from 0 to 100
once. The amount and the speed (the average of the last two seconds) are measured
in `native/src/transfer.rs`, for mods and app updates alike.

The big files of a few mods are mod packs, `mod-<id>.zip`, downloaded from the
release with the same version as the app. Their sizes and SHA-256 hashes are
built into the app (`release/mod-packs.json`), so anything else is refused.

- Updates never add or remove a mod. Someone who had every mod keeps them all.
- Files from before mod packs are used as they are when they match.
- When an update changes the files of a pack, the app gets the new ones for
  mods that are on. For the others, turning the mod on downloads them first.
- Removing a mod keeps its settings in `desktop-history\`. Its big files are
  deleted at once, unless another mod uses them. Getting it again, or undoing
  the removal, downloads them again.
- A pack placed in `mod-packs\` in the install folder is used instead of a
  download, for trying a build that isn't on GitHub.

## Downloaded Mods

Mods in `mods\` aren't in the app. Each one is a small DLL that the app loads
into itself, so it gets game messages directly and its settings, switch and chat
commands work like those of any other mod. They may use what core mods offer,
but no other mod. Starter plugins (like Ping Remover) are placed in `plugins\`
when building a fresh portable zip or installer, while app updates never touch
`plugins\`.

What the app itself shows of such a mod (its settings page, its window over the
game) comes from the same folder: the parts outside of the crate's `mod` feature
are built into the app, the rest only into the DLL.

TCC draws its windows by itself: its DLL has its own copy of GPUI, on a thread of
its own (`crates/toolbox-plugin/src/windows.rs`). The manifest in the DLL
(`mods/tcc/windows.manifest`) keeps that copy apart from the app's.

They have their own releases, separate from the app:

- All of them are attached to one GitHub pre-release with the tag `mods`:
  `<mod>-<version>.dll` files and `mods.json`, the list of the newest versions
  and their SHA-256 hashes, signed with the update key.
- GitHub builds the DLLs from the pushed code and signs which commit they came from.
  The update key only signs the list. See [how to check a file](CHECK.md).
- The app reads that list when it opens, unless automatic updates are off, and
  with **Check for Mod Updates** in My Mods. This never looks at app releases,
  and an app update check never looks at this list. One can fail without the other.
- A mod update is only installed when somebody presses it. It needs no restart
  of the app: the next Start uses it.
- Mods that are on and have no file are fetched together when the app opens, for
  example after an app update. Start waits for them; pressing it again doesn't.
  Without its file only that mod is off.
- Files are in `plugins\`, which app updates don't touch. The signature and the
  hash are checked again every time a mod is loaded.
- `mods.json` and the DLLs in `mod-packs\` of the install folder are used as
  well, to try mods before they are published.

To add one, copy `mods\afker`, and add it to `IDS` in `native/src/plugins.rs`, to
`native/tests/support/built_in.rs` and to the dev-dependencies in
`native/Cargo.toml`. To publish, see [Releasing](RELEASING.md).

## Code Map

| File | Responsibility |
| --- | --- |
| `native/src/updates.rs` | Release checks, version comparison, build-time settings |
| `native/src/updates/manifest.rs` | Package format, Ed25519 signing/verification, keygen |
| `native/src/updates/stage.rs` | Download, verify, stage |
| `native/src/updates/install.rs` | Apply, confirm, rollback, launcher lock |
| `native/src/updates/packs.rs` | Mod packs: make, check, download, put in place |
| `native/src/mod_store.rs` | What Get Mods offers, adding mods, freeing space |
| `native/src/transfer.rs` | How far a download is and how fast |
| `native/src/updates/plugins.rs` | The signed mod list, mod downloads and updates |
| `native/src/plugins.rs` | Loading downloaded mods |
| `native/src/plugins/host.rs` | What the app offers them |
| `crates/toolbox-plugin` | What a downloaded mod is written with (the kit) |
| `crates/toolbox-native-gui/src/launcher_main.rs` | `Rust Toolbox.exe` launcher |
