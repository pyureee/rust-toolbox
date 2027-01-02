# Broker Watcher

Searches the Trade Broker for the items you want and tells you when one is listed.

## How to use it

1. Type `/8 bw watch`, a space, then the item's link or number.
2. Search for this exact item once in the broker, so the mod learns the search.
3. If it asks you to, type `/8 bw confirm`.
4. Close the broker. From now on it looks for the item by itself.

## Only the ones with the right options

For Mythical Mahtnan gear you can choose what it must have:

1. Open the mod's settings in My Mods. Your item is under Watched Items.
2. Pick the support options you want, like Storm Suppressor, and the ranks.
3. Pick the support stats you want. Both stats of the item must be ones you picked.

**Any** means you take everything in that row. All three start on Any.

## Commands

| Type this | What it does |
| --- | --- |
| `/8 bw` or `/8 bw status` | Shows how things stand |
| `/8 bw on` | Starts looking |
| `/8 bw off` | Stops looking |
| `/8 bw watch [item link]` | Adds an item |
| `/8 bw remove 123` | Removes the item with that number |
| `/8 bw list` | Shows your items and their numbers |
| `/8 bw confirm` | Keeps the search it just learned |
| `/8 bw cancel` | Stops learning a search |
| `/8 bw scan` | Looks right now |
| `/8 bw interval 60` | Looks every 60 seconds. Pick any number from 10 to 3600 |
| `/8 bw reload` | Reads the settings file again |
| `/8 bw capture on` | Records the broker for 90 seconds, to find a mistake. `off` ends it |

You can also type `brokerwatch` instead of `bw`.

## Good to know

- To get an item link, hold Shift and left-click the item while you type.
- It waits while you have the broker open yourself.

Made by eemj and CEM. Rebuilt in Rust for Rust Toolbox.
