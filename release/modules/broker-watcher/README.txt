Broker Watcher for TERA Asura (protocol 376012)

Native Rust port of Broker Watcher. Periodically searches configured Trade Broker
items in the background, verifies Mythical equipment Support Options and Support
Rolls via tooltip requests, and announces matching listings in Toolbox chat (/8).

Default configured watch:
- Item 981035: Occult Mahtnan Shuriken (Mythical)
- Support Option: Storm Suppressor V (5160089)
- Support Rolls (2 slots, duplicates and all ranks allowed):
  Magic Amplification, Magic Piercing, Ignore Magic Resistance
- Scan interval: 60 seconds
- Pre-seeded search query: "occult shuriken mythical" (scope: gf/500/eur/376012)

Commands (/8 bw or /8 brokerwatch):
  status              Show state, interval, counts, and verified/unverified details
  list                List watched items and query readiness
  on / off            Enable or disable background watching
  scan                Trigger a scan when idle
  interval <10-3600>  Set delay between full scan cycles in seconds
  watch <ID>          Add an item and learn its next manual broker search
  confirm / cancel    Save or cancel the captured broker search
  remove <ID>         Remove a watched item
  reload              Validate and reload settings.json from disk
  capture on / off    Record native broker/tooltip packets to logs/ (90s / 4 MB max)

Settings: modules/broker-watcher/settings.json (also editable in My Mods -> Settings)
History:  modules/broker-watcher/state.json (deduplication, bounded to 10,000 / 7 days)
