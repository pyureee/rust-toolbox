# Is my download the real one?

You don't have to know anything about tech for this.

A finished program can't be read like a text, so it's fair to ask what is in it. That's why nobody
makes these files on their own PC. **GitHub makes them**, straight from the code that everyone can
see here. GitHub also keeps a public list of every file it made.

Each file has a **fingerprint**: a long row of letters and numbers. If even one tiny thing in the
file changes, the fingerprint is a different one. So if your file has the same fingerprint as on
GitHub's list, it's the real one.

## Check it on the website

Takes a minute. No account needed, nothing to install.

1. Open the [release page](https://github.com/pyureee/rust-toolbox/releases) and find your file.
   Next to it is its fingerprint. It starts with `sha256:`. Click the copy button beside it.
2. In the text above the files, click **GitHub's proof**. That is GitHub's own list.
3. Press **Ctrl + F**, paste the fingerprint and press Enter.

**Found it?** Then GitHub made this file from the code here.

**Nothing found?** Don't open the file.

## Check a file you already have

For example one that somebody sent you, or a Toolbox that is already installed.

1. Open the folder with the file. For an installed Toolbox, that's the folder with `Rust Toolbox.exe`.
2. Click the empty space in the bar at the top that shows the folder's name, type `powershell` and
   press Enter. A window with text opens.
3. Copy this, paste it there and press Enter:

```powershell
Get-Item RustToolbox-*.exe, rust-toolbox-*.zip, 'Rust Toolbox.exe', bin\electron.exe, plugins\*.dll, *-1.*.dll -ErrorAction Ignore | ForEach-Object { $name = $_.Name; $print = (Get-FileHash $_).Hash.ToLower(); try { $null = Invoke-RestMethod "https://api.github.com/repos/pyureee/rust-toolbox/attestations/sha256:$print"; "REAL       $name" } catch { if ("$_" -match 'Not Found|404') { "NOT KNOWN  $name" } else { "TRY LATER  $name" } } }
```

It asks GitHub about each file and changes nothing on your PC.

| Answer | What it means |
| --- | --- |
| `REAL` | GitHub made this file from the code here. |
| `NOT KNOWN` | GitHub didn't make this file. It's an old version (see below), or somebody changed it. Download it again from the release page. |
| `TRY LATER` | GitHub couldn't be reached, or was asked too often. Try again in an hour. |

## Windows shows a blue warning. Is that bad?

"Windows protected your PC" comes up for every program whose maker didn't buy a certificate. It means
that Windows doesn't know the maker, not that it found something. Check the file as shown above
first. If it's the real one, click **More info**, then **Run anyway**.

## What this check can't tell you

- **Whether you like what the code does.** It shows that your file was made from the code here, not
  that the code is good. The code is public, so anyone who can read it can look, or ask somebody who can.
- **Older versions.** GitHub makes the app since version 0.4.0-beta.6 and the mods since version 1.0.1.
  Everything before that was made on the author's PC.
- **A few files that aren't made from code here.** These are only passed on:
  - `mod-....zip`: pictures, sounds and game data for four mods. No programs.
  - `tera-client-interface-64.dll`, which talks to the game. It's the same file that the original
    TERA Toolbox comes with.

  GitHub's build only accepts exactly the files that are named here with their fingerprint, in
  [mod-packs.json](../release/mod-packs.json) and [game-client.json](../release/defaults/game-client.json).

## For people who know tech

The app is built by [app.yml](../.github/workflows/app.yml) and the mods by
[mods.yml](../.github/workflows/mods.yml), both without a cache. Each file gets a signed
[attestation](https://docs.github.com/en/actions/concepts/security/artifact-attestations) that names
the workflow and the commit. With [GitHub CLI](https://cli.github.com), the signature itself is checked
on your PC:

```powershell
gh attestation verify .\RustToolbox-Setup-0.4.0-beta.10.exe --repo pyureee/rust-toolbox
```

Only the lists that the app checks before it installs anything (`rust-toolbox-update.json` and
`mods.json`) are signed on the author's PC, because that key must never be on GitHub.
