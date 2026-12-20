# TERA Guide — native Rust

Guide always starts **off** after game login, relogging or restarting Toolbox. Once logged in, use `guide` in Toolbox chat (`/8`) to enable it for that session. A normal zone change keeps the session choice.

`guide gui` opens the in-game settings panel. Use Prev/Next to reach other dungeon settings. `guide help` shows commands. Colors, languages, voice/rate, notices, streamer mode, per-dungeon drawings/verbosity and debugging are supported. Speech keeps its saved preference and is disabled in the imported configuration unless you enable it.

Settings: `config.json` (version 1.19). My Mods loads the module so its command is available; that loaded state does not mean guide hints are enabled.

Depends on native `tera-guide-core`, which depends on `library`. Keep both installed. All 111 pinned guide files, including Asura/vanilla variants, are compiled into the native Rust bytecode image inside `bin\electron.exe`. New guide logic requires a rebuilt Rust executable. No JavaScript runtime or automatic updater is used.

Source: HSDN's installed tera-guide, version 11/25/2026, pinned 2026-12-07. License: MIT, included. Offline parity passed (13,683 events / 490,415 packets, 5,820 custom-hook probes / 519,440 packets, 44 UI/command checks); live rendering and speech still need gameplay qualification.
