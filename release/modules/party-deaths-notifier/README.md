# Party Deaths Notifier

Shows a beam of light where a party member died, so you can find them quickly. Only you see it. The beam goes away when they are alive again or leave the party.

It is off at first. Turn it on in My Mods.

Commands in the Toolbox chat channel:

- `pdn`: turn new beams on or off. Beams that are already there stay.
- `pdn clear`: remove all beams.
- `pdn class`: a different beam for tanks, healers and everyone else, or the same beam for all.

To pick other beams, change the item numbers under `beamsStyle` in `modules/party-deaths-notifier/settings/settings.json`.

Made by SaltyMonkey (MIT, see LICENSE): https://github.com/SaltyMonkey/party-deaths-notifier. Rebuilt in Rust for Rust Toolbox.
