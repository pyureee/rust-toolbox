# Mods

These are the mods that Rust Toolbox downloads. Each folder has all the code of one mod.

## Who makes the files

Windows can't run code directly, so each mod is turned into a DLL first. You can't
read a DLL, so here is how to know what is in it:

- **GitHub makes the DLLs, not the author.** Every time the code changes, GitHub's
  own computers build all mods from it, in public:
  [see the builds](https://github.com/pyureee/rust-toolbox/actions/workflows/mods.yml).
- **GitHub signs each file.** Its signature says exactly which code the file was made from:
  [see the signatures](https://github.com/pyureee/rust-toolbox/attestations).
- **The author's PC only signs the list of files.** That is how the app knows that a
  download is the real one. The files themselves stay as GitHub made them.

## Check a file yourself

Your mods are in the `plugins` folder of Rust Toolbox. You need
[GitHub's free tool](https://cli.github.com) and a GitHub account. Open PowerShell in that
folder and put in the name of the file you want to check:

```powershell
gh attestation verify .\afker-1.0.1-fb2cf808fb97.dll --repo pyureee/rust-toolbox
```

If it was made from the code here, the answer is **Verification succeeded**, together with
the build it came from. If a single byte was changed, it fails.

Without the tool, compare the fingerprint of your file with the one on the page of the build:

```powershell
Get-FileHash .\afker-1.0.1-fb2cf808fb97.dll
```

## What this doesn't cover

- It shows which code a file was made from, not whether that code is good. For that, read it.
- Files with version 1.0.0 are older and were built on the author's PC.
- The app itself (`Rust Toolbox.exe` and `bin\electron.exe`) is still built on the author's PC.
- The `mod-*.zip` packs aren't built. They have pictures, sounds and game data, not programs.
