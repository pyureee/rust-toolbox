# Ninja Skill Effects for Rust Toolbox

Native port of cute-ninja 17.0.0. Edit `config.json` in this folder (UTF-8), or use the mod's
Settings in Rust Toolbox. The colors are read each time TERA starts, so close every TERA client,
save, then launch TERA again. Restarting Rust Toolbox is not needed for a color change.

## Color choices

- `"default"` leaves the original game effect in place. Missing and invalid values also use the
  original.
- A six-digit hex color such as `"#FF4400"` customizes that effect. Include the # and both quotation
  marks. Uppercase and lowercase are accepted.

For example, this makes Noctenium red, Skyfall orange and Inner Harmony blue. Hit effects keep their
game colors.

```json
{
  "skills": {
    "Noctenium": "#FF0000",
    "Hit Effect": "default",
    "Skyfall": "#FF4400",
    "Inner Harmony": "#0099FF"
  }
}
```

## What changes together

- Noctenium controls the hand glow, lightning and streak.
- Hit Effect controls 23 impact particles independently of cast colors.
- Inner Harmony controls the cast, lightning aura and screen border. The border is skipped if the
  shader package differs or another mod already overrides it.
- Burning Heart, Fire Avalanche, Boomerang Shuriken and Quick Attack each control their normal and
  Harmonious versions.

Some skills and other actors use the same particles. A custom color affects everyone using that
particle, even if their own setting is default. If more than one skill has a color set, the first
customized skill listed in the relevant row wins.

| Particle | Priority |
| --- | --- |
| Shot | Leaves on the Wind, Boomerang Shuriken |
| Jump | Shadow Jump, Chakra Thrust |
| Strike | One Thousand Cuts, Chakra Thrust |
| Teleports | Leaves on the Wind, Fire Avalanche, Burning Heart, Quick Attack |

## Inner Harmony screen border

The border keeps the game's own frame: the same textures, shape, alpha and brightness as the
unmodded game. Only its hue follows the Inner Harmony color (white gives a neutral frame, and a
darker color gives a dimmer glow). This differs from cute-ninja 17.0.0, which recolors the values an
older preset left in the package; those made the glow about twice as bright as the game's and turned
the sharp, flame-like edge into a soft colored blur. Apart from Burning Heart's flames, Quick
Attack's smoke, Inner Harmony's cast fire and the hit streaks (below), every other effect is
byte-for-byte the same as cute-ninja's.

## Burning Heart flames

cute-ninja tints only some of Burning Heart's flame layers, so most of the fire kept the game's
orange, and its tint made the dim red edges as bright as the yellow cores, which blurred the flames
together. Here every flame layer of Burning Heart and Harmonious Burning Heart follows the Burning
Heart color: the flame cores, the breath, the fire texture, the fade-outs and the glows. Each layer
keeps the brightness the game gives it, so the flames keep their bright cores and darker edges, which
is what shows their shape. Streaks are a little brighter and glows a little softer than the game's.
Sizes, timing and textures stay the game's, and a darker color gives dimmer flames.

## Quick Attack smoke

Quick Attack leaves an ink cloud along its path and on each hit, one version of the dash also leaves
a dark smoke trail, and each hit leaves a little ash. In the game the cloud and the ash break up and
fade within a second. cute-ninja's recolor stops them from breaking up, lights the dark trail, and with
light colors makes all three several times brighter than the game's, so they became a solid wall
(white was blinding). Here they break up and fade like the game's again, the trail is the game's dark
smoke, and their color follows Quick Attack's color (Hit Effect's for the hits) at half the game's
brightness.

## Inner Harmony cast fire

When Inner Harmony starts, a burst of fire swirls around the character. Its material is strongly
orange, and the game cancels that with a deep blue particle color, which makes the game's fire
blue-violet. cute-ninja's recolor turns that particle color white, so the fire showed the material's
orange and yellow at about two hundred times the game's brightness. Here the particle color cancels
the orange instead, so the fire takes the Inner Harmony color at the game's brightness. The fire
mixes two textures of different tints, so with white a few wisps stay faintly cyan or pink.

## Hit streaks

Quick Attack's hits (every version) and Boomerang Shuriken's hits throw a burst of streaks, which
follow the Hit Effect color. With light colors and reds, cute-ninja's recolor turns them solid black
for their whole life. Here those colors give see-through dark streaks, at most half as strong, that
fade out like the game's. Other colors (blues, greens, black) keep cute-ninja's streaks.

## Interface colors (Rust Toolbox only)

Two more names, which cute-ninja does not have, recolor parts of the interface:

- `"Chi Bar"`: the Ninja Chi gauge in the character window: the bar, its spark, the full-gauge
  frame, glow and shuriken, and the number's color and glow.
- `"Skill Borders"`: the glowing frame around a skill slot: Harmonious skills during Inner Harmony,
  Burning Heart when Chi is full, a toggled buff such as Focus, and chained skills. Every class's
  skill bar uses this one frame, so the color shows on every character and on every glowing slot.

Without an entry, both follow the Inner Harmony color. `"default"` keeps the game's. Like the screen
border they keep the game's brightness and shapes, and only the hue changes. They are built from the
game's own interface files at each launch; if a client patch changes those files, the color is
skipped with a line in `launch.log`, and the skill effects still load.

```json
{
  "skills": {
    "Inner Harmony": "#FF6300",
    "Chi Bar": "#FF6300",
    "Skill Borders": "default"
  }
}
```

## Loading and recovery

Textures and lighting can affect the visible result. Dark colors may make particles hard to see.
Check `launch.log` here for invalid settings and conflicts.

With all settings at default the mod installs no package and leaves the session maps untouched. For
custom colors the mod writes `data/selected.gpk` here; only customized effects are routed through
it, during play, from the temporary `_RustTB` folder. Original game files stay unchanged.

Keep `data/NinjaSkillColors.gpk`, `data/routes.json`, `data/palette.json` and `data/extra.bin`
together. The original `data/S1UI_CardComposeWindow.gpk` is required by the native bridge.
