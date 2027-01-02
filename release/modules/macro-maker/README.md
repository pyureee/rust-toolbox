# Macro Maker

Make macros: one key press does several things, or a held key repeats a skill.

## How to use it

1. Turn it on in My Mods.
2. Type `/8 mm ui`, or press **Mod settings**.
3. Pick your class and a skill. Give the skill the same key it has in the game.
4. Turn on **Repeater** to repeat the skill while you hold its key.
5. Add actions to let more happen when you press the key or when the skill is cast.

## Commands

| Type this | What it does |
| --- | --- |
| `/8 mm ui` | Opens the settings |
| `/8 macro` | Turns all macros on or off |
| `/8 macro debug` | Shows the number of every skill you cast, and the time since the last one |
| `/8 macro debug abnormal` | Shows the number of every buff you get |
| `/8 toolbox reload macro-maker` | Reads your macros again |

## Good to know

- If you hold several repeater keys, only the last one repeats.
- The repeater waits while you hold Alt, unless its own key uses Alt.
- With **Only in combat** on, nothing is pressed while your mouse cursor is showing, so the game's windows don't get stuck highlighted. It goes on once the cursor is hidden. Typing in chat still works as before.
- With **Use repeater toggle key** on, keys keep repeating while the cursor is showing, so you can test them in chat. Only mouse buttons wait.
- You don't need AutoHotkey.
- Do you want to write macro files yourself? [The long guide](https://github.com/pyureee/rust-toolbox/blob/main/release/modules/macro-maker/DETAILS.md) explains everything you can write in them.

Made by Matt: <https://github.com/Mkalo/macro-maker>. Rebuilt in Rust for Rust Toolbox.
