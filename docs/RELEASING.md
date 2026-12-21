# Releasing Rust Toolbox

Run from the repo root on main in PowerShell with Git, Cargo, the Windows SDK
and authenticated GitHub CLI. Set these paths once per checkout. The inputs
must include the verified DLL, meter assets and all five Ninja base files.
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

The script runs workspace tests in the test profile, then one release build
for all three binaries. It checks the launcher layout and native profile,
packages the portable ZIP and signed update, verifies hashes, commits changes,
pushes main and the tag together, then creates the GitHub release and verifies
all four asset names and sizes. Use -NotesFile for custom Markdown notes or
-ExtraFrom for additional update data. The Inno installer remains optional.

## Local verification

```powershell
.\scripts\release.ps1 -Test
```

This keeps the current version and signs local artifacts in a new dist/build-*
directory without staging, committing, pushing or publishing. Omit -Test to run
only the release build and packaging checks. -Offline affects Cargo only.
Some tests require external fixtures and return early when those are absent.

If the push succeeded but the upload failed, inspect the remote tag and any
GitHub draft before retrying. Complete that release with the four checked files
from the same build directory. Never overwrite a published tag.

## Manual packaging and optional installer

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
