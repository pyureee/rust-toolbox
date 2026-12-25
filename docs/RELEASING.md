# Releasing Rust Toolbox

Run from the repo root on main in PowerShell with Git, Cargo, the Windows SDK
and authenticated GitHub CLI. Set these paths once per checkout. The inputs
must include the verified DLL, the mod packs (`mod-packs\mod-*.zip`), and the
starter plugin files (`plugins\mods.json` and `plugins\ping-remover-legacy-*.dll`);
`scripts\get-release-inputs.ps1` gets them from the releases that are out.
Keep the key outside the repository. Use a clean, trusted inputs directory.

```powershell
git config --local toolbox.signingKey 'D:\path\to\update.key'
git config --local toolbox.releaseInputs 'D:\path\to\release-inputs'
```

## One-command release

```powershell
.\scripts\release.ps1 -Publish
```

This publishes publicly to pyureee/rust-toolbox. Review `git status` first.
All tracked edits and staged additions are included, including deletions.
The script includes scripts/release.ps1 and .cargo/config.toml on first use.
Use `git add` for other new files. Untracked files block publication.
The version advances by one patch from GitHub's latest stable version unless
you already set a higher X.Y.Z in Cargo.toml. Keep dependencies cached for the
offline lockfile refresh. A failed check may leave the bump and changes staged.

For a beta, set a version like `0.4.0-beta.1` and run the same command from the
`beta` branch. It is published as a pre-release. Final versions are never
offered those. Betas are offered newer betas, and the final version once it is
out. `0.4.0-beta.4` and `0.4.0-beta.5` can't find newer betas yet: people on
those download the next one by hand once.

Nothing that is built on this PC gets published. The script runs the workspace
tests, commits and pushes the branch, and waits until GitHub has built that
commit (`.github\workflows\app.yml`, which runs `scripts\build-release.ps1`:
all binaries, the layout and profile checks, the portable ZIP, the update ZIP and
the installer). It checks GitHub's signature on every file, signs the list of the
update with the key on this PC, pushes the tag, creates the GitHub release and
verifies all asset names and sizes. The key must never be put on GitHub, not even
as a secret. If a file fails that check, nothing is published.

Use -NotesFile for custom Markdown notes. The script adds which file to take and
a link to GitHub's proof, with [CHECK.md](CHECK.md) for people who want to check.
To give installed copies other files too, such as `data\data.json`, commit them in
`release\update-extra`, laid out like the install folder, and delete them again
after the release.

GitHub's build takes the mod packs, the starter plugin files (from the `mods`
release), and the game DLL from the releases that are already out, and only
accepts the ones this code names. So always leave one release with them on
GitHub, and publish the `mods` release before building an app release that needs
a new kit or starter plugin. When the big files of a mod change, run
`scripts\make-mod-packs.ps1`, put the new pack where the build finds it
(`gh release upload mods <pack>`), and commit `release\mod-packs.json`.

## Releasing a mod on its own

Mods in `mods\` are published without an app release. Raise `version` in the
mod's `Cargo.toml` and check it on this PC, without uploading:

```powershell
.\scripts\release-mods.ps1
```

Then commit, push to `main` or `beta`, and run:

```powershell
.\scripts\release-mods.ps1 -Publish
```

Nothing that is built on this PC gets published. GitHub builds the mods of every
pushed commit (`.github\workflows\mods.yml`) and signs that it did. The script
waits for the build of the current commit, checks that signature on every file,
signs the list with the key on this PC, and uploads both. `-GitHub` instead of
`-Publish` does all of it except uploading. Mods whose version didn't change are
left alone. The key must never be put on GitHub, not even as a secret.

People can check the files as described in [CHECK.md](CHECK.md).

`release.ps1 -Publish` stops when a mod that the app needs isn't published yet.
The app only runs mods made with the same kit. When the files in `SHARED` of
`crates/toolbox-plugin/build.rs`, the compiler or a library they share changes,
the kit gets another name by itself: publish the mods (`scripts\release-mods.ps1 -Publish`)
before the app so every mod has a build for the new kit. Older apps keep the
last versions that work with them.

## Local verification

```powershell
.\scripts\release.ps1 -Test
```

This keeps the current version and signs local artifacts in a new dist/build-*
directory without staging, committing, pushing or publishing. Omit -Test to run
only the release build and packaging checks. -Offline affects Cargo only.
Some tests require external fixtures and return early when those are absent.

If GitHub's build fails, fix it and run the command again: there is no tag yet, so
the version stays. If the tag was pushed but the upload failed, inspect the tag and
any GitHub draft before retrying. Complete that release with the five checked files
from the same build directory and the mod packs. Never overwrite a published tag.

## Manual packaging

For a copy of your own. Files made this way have no proof from GitHub, so don't
publish them.

1. **Bump version:** update `version` under `[workspace.package]` in root
   `Cargo.toml`.
2. **Build & assemble:**
   ```powershell
   .\scripts\assemble-release.ps1 -ReleaseInputs <inputs-folder> -OutputDirectory dist\release
   ```
   Confirm `--check-layout` and `toolbox-native inspect` both succeed, and keep
   `dist\rust-toolbox-<version>-portable.zip`.
3. **Make the installer (requires Inno Setup 6):**
   ```powershell
   .\scripts\make-installer.ps1 -SourceDirectory dist\release -Version <version> -OutputDirectory dist
   ```
   Installing over an older version replaces the programs, protocol data and
   big mod files. The list of mods, settings, events and macros are only
   written if they aren't there yet, and uninstalling asks before deleting them.
4. **Build signed update package:**
   ```powershell
   .\scripts\make-update-package.ps1 -KeyFile <private-key-path> -OutputDirectory dist\update-<version>
   ```
   Keep the private signing key outside the repository and never commit it.
   Use `-ExtraFrom <folder>` if protocol data or other non-settings files
   changed in the release.

See [UPDATES.md](UPDATES.md) for one-time signing key setup and updater
configuration.
