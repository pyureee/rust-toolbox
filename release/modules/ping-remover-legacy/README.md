# Just Better Ping Remover

Use these commands in game. `<ms>` and `<value>` are required inputs; `[name]` is optional.

| Command | Description |
| --- | --- |
| `pr` | Toggle Ping Remover on or off. |
| `pr on` | Turn Ping Remover on. |
| `pr off` | Turn Ping Remover off. |
| `pr block` | Toggle smooth block. |
| `pr jaunt` | Toggle smooth jaunt. |
| `pr delay <ms>` | Set artificial delay in milliseconds. |
| `pr dash <ms>` | Set dash delay in milliseconds. |
| `pr desync <value>` | Set desync tolerance. |
| `pr debug` | Toggle debug output. |
| `pr save [name]` | Save the recent log, optionally using the given name. |
| `pr tracker` | Show average jitter, delay, and chain delay. |
| `ping` | Show your ping and jitter. |
| `pr dc` | Toggle Priest Divine Charge emulation. |
| `pr priest entry` | Toggle Priest skill re-entry. |

## Updating the mod

Toolbox loads JavaScript entry points from `libs/classes`, `libs/plugins`, `libs/custom_plugins`, and `libs/user_plugins`. Put reusable code in `libs/helpers` and import it from its owner. Give each plugin a unique filename across the three plugin directories. Register cleanup for listeners, commands, and child processes in its `destructor`. The wrapper releases its own hooks and timers.

Saving a plugin or its imported helper reloads the affected entries after the save finishes. Restart Toolbox after changing the entry point, shared enums, the module wrapper, or a class marked `DisableReloading`. Class skill tables in `skills/<gender>/<race>/<Class>.json` load on login. Restart Toolbox after changing the shared `skills.json` switches.

After editing distributed files, run `node scripts/manifest.cjs` and then `node scripts/check.cjs` from the mod directory. The check validates the update manifest, starts and shuts down the mod in an isolated fixture, and exercises every installed skill table and its class overrides in both server modes.
