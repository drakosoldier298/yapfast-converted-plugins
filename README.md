# YapFast converted plugins (API 1 / WASM → API 2 / QuickJS)

AI-translated copies of YapFast plugins, translated from the old Rust/WASM
(API 1) sources to the new QuickJS system (API 2, `plugin.js` +
`yapfast-plugin.json` with `"api": 2`) by an AI assistant (Muse Ember) on
behalf of the repo owner — not hand-converted. Behaviour was matched to the
originals and verified against them, but treat these as AI translations:
review before trusting, and prefer upstream releases where they exist.

Each folder is self-contained and installs by folder: **Settings → Plugins → Add → from folder** (or
*Load development folder*), then enable it. Settings and storage from the
API 1 install carry over — plugin ids are unchanged.

| Plugin folder | What it is | Notes |
| --- | --- | --- |
| `plugins/better-folders/` | Better Folders 1.1.0 (local build) | Upstream plus the local tweak: right-click a folder → *Move up/down in the folder column*, order kept in storage. Source: `main.ts`, built with Bun against the API 2 SDK kit. |
| `plugins/pinned-servers/` | Pinned Servers 0.2.0 | A second server bar beside the rail for favourite servers, pinned from the server menus. |
| `plugins/deck-bridge/` | Deck Bridge 0.3.0 companion | The YapFast half of the Stream Deck bridge. The full two-part project (with the OpenDeck binary plugin) lives in [yapfast-deck](https://github.com/drakosoldier298/yapfast-deck); this copy is just the companion. |

The old Rust sources are kept under each plugin's `legacy-wasm/`.

## YapFast build requirement (Better Folders icons)

On stock API 2 builds as of Dec 2026, server icons inside the Better
Folders column fall back to initials: the window's picture prefetch only
walks rail items, and a closed folder's rail preview reaches only its
first four servers, so icons only the column shows are never fetched.

[`patches/001-column-icon-prefetch.patch`](patches/001-column-icon-prefetch.patch)
fixes that in `crates/yapfast-iced/src/sync.rs` (include plugin-column
items in the prefetch). Apply it to a YapFast checkout (verified against
`yapfast/yapfast@7ed06526`) and build with the Nix dev shell:

```sh
git apply patches/001-column-icon-prefetch.patch
nix --extra-experimental-features "nix-command flakes" develop path:./nix \
  --command cargo build --profile fast -p yapfast -p yapfast-plugin-host
```

The built `yapfast` binary needs `yapfast-plugins` beside it and the Nix
library path at runtime (it dlopens Wayland/X11 libraries); an AppImage
build from the same tree works too.

[`patches/002-column-drag.patch`](patches/002-column-drag.patch) lets a
plugin column's real rows (folder faces, servers in or out of a folder)
drag like the rail's: a drop commits as a rail drop (`FileServer`), beside
the row it lands on or into the folder it lands in the middle of. Plugin
`item` rows never drag. Ported from the local column-drag work
(`Refs yapfast/yapfast#685`); includes the column-drop unit test.

## Verifying a checkout

```sh
node --check plugins/*/plugin.js
python3 -c "import json,glob; [json.load(open(f)) for f in glob.glob('plugins/*/yapfast-plugin.json')]; print('manifests OK')"
```
