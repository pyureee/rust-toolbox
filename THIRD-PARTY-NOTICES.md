# Third-Party Notices

This file documents third-party projects, ported modules, fonts, and external
components referenced by Rust Toolbox.

> **Pending license review:** Upstream licensing and redistribution terms for
> several ported modules and external runtime components are still being
> reviewed before public release. This repository currently carries an MIT
> license for Rust Toolbox code pending that review.

## Core & Desktop

- **TERA Toolbox** (original protocol, proxy, and module ecosystem): Caali,
  Pinkie Pie, meishu, JKQ, and contributors (upstream ecosystem components
  commonly distributed under GPL-3.0).
- **Shinra Meter / ShinraMeter** (combat meter model and UI concepts):
  neowutran and contributors — MIT License (see `meter/LICENSE-MIT`).
- **GPUI** (`gpui`, `gpui_platform`): Zed Industries (pinned via git revision
  in `crates/toolbox-native-gui/Cargo.toml` and `Cargo.lock`).
- **Monaspace Neon font**: GitHub — SIL Open Font License 1.1 (see
  `release/defaults/bin/OFL-Monaspace-Neon.txt`).
- **Lucide icons** in the launcher: Lucide contributors and Cole Bemis (Feather)
  — ISC and MIT (see `release/defaults/bin/THIRD-PARTY-LICENSES.txt`).
- **Rust crate dependencies**: governed by their respective licenses as recorded
  in the workspace `Cargo.lock`.

## External Runtime Binary (Not Included in Git)

- `tera-client-interface-64.dll` is supplied externally via `-ReleaseInputs`
  when assembling a release folder and verified by SHA-256 against
  `release/defaults/game-client.json`. Bundled library notices (nlohmann/json
  MIT, asio Boost 1.0, protobuf BSD-3-Clause) are kept in
  `native/assets/bridge/THIRD-PARTY-LICENSES.txt`. It is byte for byte the file
  that TERA Toolbox ships in `tera-client-interface`. Upstream source/license
  verification for the DLL itself is pending.

## Ported Modules

Authors and licenses below reflect metadata shipped with the original modules
(a number of upstream mods ship without a license file and remain subject to
review and removal on request):

| Module | Author(s) | Upstream License |
| --- | --- | --- |
| `afker` | Owyn | GPL-3.0 (file included) |
| `auto-negotiate` | Midoriykawa | GPL-3.0 (file included) |
| `command` | Caali | GPL-3.0 (file included) |
| `no-more-delayed-buffs` | SaltyMonkey | GPL-3.0 (file included) |
| `packet-logger` | Kloct | GPL-3.0 (file included) |
| `backstabs-manager` | SaltyMonkey | MIT (file included) |
| `dynamic-day` | SaltyMonkey | MIT (file included) |
| `tera-guide` | HSDN | MIT (file included) |
| `tera-guide-core` | HSDN | MIT (file included) |
| `tera-swear-words` | — | MIT (file included) |
| `translate-chat` | Prav | bundled `language-detector` MIT; mod license unspecified |
| `translate-chat-ai` | hyacinth | MIT (file included), with parts of language-detector (MIT) and Efficient Language Detector (Apache-2.0) |
| `shinra-meter-asura` | Shinra contributors / Asura fork | MIT (base ShinraMeter); fork license unspecified |
| `anti-bodyblock` | Fruit | Unspecified |
| `auto-banker` | Snug / Prav / Seraph | Unspecified |
| `auto-boss-cards` | Vampic | Unspecified |
| `auto-cutscene` | Tsunpot / Baldera-Mods | Unspecified |
| `auto-pet` | HSDN / PsykoDev | Unspecified |
| `auto-pot` | Fukki | Unspecified |
| `auto-vanguard` | seraphinush / baldera-mods | Unspecified |
| `auto-wine`, `emulator-swapper` | Rust Toolbox contributor | MIT |
| `true-everful-nostrum` | Caali | GPL-3.0 (file included) |
| `tcc` | Foglio | MIT (file included), with parts of Nostrum (MIT) and the Noto Sans and Inconsolata fonts (OFL) |
| `battle-notify` | Caali / wuaw | Unspecified |
| `broker-watcher` | eemj / CEM | Unspecified |
| `bugfix` | Caali / Pinkie Pie | Unspecified |
| `camera-control` | Caali | Unspecified |
| `fps-utils` | Risenio | Unspecified |
| `friendlist-fix` | Regini | Unspecified |
| `generic-box-opener-item-user` | Owyn | Unspecified |
| `instant-everything` | Caali / Pinkie Pie / m0py / Snug / beng | Unspecified |
| `justspamf` | Snug | Unspecified |
| `lotus-cycle` | CEM | Unspecified |
| `macro-maker` | Matt | Unspecified |
| `no-more-motes` | Snug | Unspecified |
| `salt-remover` | SaltyMonkey | Unspecified |
| `party-deaths-notifier` | SaltyMonkey | MIT (file included) |
| `achievement-tracker` | Memenymous | Unspecified |
| `priest-colors` | Litok | Unspecified |
| `warrior-scythe-counter` | Dominic | Unspecified |
| `warrior-edge-ui` | Snug | Unspecified |
| `aacoin`, `sorc-arcane-pulse-charge` | dahlia | Unspecified |
| `sorc-fusion-counter` | Hail . Snug | Unspecified |
| `auto-ice-lances` | Salchy | Unspecified |
| `preset-switch` | omk-education | MIT (file included) |
| `tera-game-state` | Caali | Unspecified |
| `yarm` | Hail | Unspecified |
| `anywhere`, `auto-loot`, `barsetrum.js`, `card-fusion`, `external-interface`, `itemcachelight`, `library`, `ngsp_100`, `ninja-skill-effects`, `nomoreinventorylag-master`, `ping`, `ping-remover-legacy`, `pinger.js`, `resistance-tracker` | Community / various | Unspecified |

If you are the author of a module listed without a license and want it updated
or removed, please open an issue in this repository.
