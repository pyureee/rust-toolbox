# Preset Switch

Saves your equipment, costumes, servant, cards, talents, glyphs and advancements as presets, and puts
them all back with one click. Made by omk-education; this is a native port.

1. Set everything up in game, then open the window: `preset gui`, or the gear on the button bar.
2. Type a name, such as `tank`, and press "Save current".
3. Switch with the buttons over the game, a hotkey, or in chat: `preset tank`.

Only what differs is changed, and nothing is changed in combat. In a preset's editor you choose what it
switches, its icon, color and hotkey, and whether your other characters have the button too.

Chat commands (`preset` alone lists them):

- `preset <name>`: switch to a preset
- `preset save <name>`, `preset copy <name> [new name]`, `preset del <name>`
- `preset list`, `preset show <name>`, `preset status`
- `preset part <name> <part> on` (or `off`): what a preset switches. The parts are `equip`, `costume`,
  `servant`, `cards`, `talents`, `crests` and `polish`
- `preset backup`, `preset export <name>`, `preset import <file>`: files are kept in `backups` in this folder
- `preset gui`, `preset bar`, `preset lock`: the window, the button bar, and whether the bar can be moved
- `preset lang en` (or `ru`), `preset on`, `preset off`
- `preset forget`, `preset debug`, `preset bardebug`, `preset bartest`, `preset barreset`: for finding problems
