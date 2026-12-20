# Auto Wine — native Rust

Automatically uses Physical Wine (986420) or Magic Wine (986421) for your class during combat. Mystics also use wine during an active tracked boss fight while personally out of combat. The correct buff refreshes five seconds before expiry.

Keep wine in your bag or pockets. Item cooldowns, manual wine use, death, mounts and loading screens are respected.

Commands in Toolbox chat (`/8`):

- `wine` or `wine status`: show status, inventory, buff time and next check.
- `wine on` / `wine off`: enable or disable and save the choice.
- `autowine` is an alias for `wine`.

Settings: `config.json`, using `{"version":1,"data":{"enabled":true}}`. The same enabled setting is available through My Mods -> Auto Wine -> Settings. Stop the proxy before changing module settings in the launcher.

This module is compiled into Rust Toolbox.exe. It uses no JavaScript runtime, updater, background worker or recurring polling loop. Its timer and listeners are removed on unload/disconnect.

Ported from https://github.com/pyureee/auto-wine, commit aad3854c8bd3b2e91cc4c230e13c05514b3f2233 (v1.2.0). Offline packet/timing parity passed; a live game test of this Rust port is still needed.
