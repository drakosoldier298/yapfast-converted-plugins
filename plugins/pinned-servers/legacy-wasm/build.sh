#!/usr/bin/env bash
# Build Pinned Servers to plugin.wasm (what yapfast-plugin.json names).
set -euo pipefail
cd "$(dirname "$0")"

PDK="../yapfast-deck/pdk/rust"
if [ ! -d "$PDK/src" ]; then
  echo "error: yapfast-pdk not found at $PDK" >&2
  echo "This plugin builds against the PDK vendored in the sibling" >&2
  echo "yapfast-deck checkout; adjust the path in Cargo.toml to yours." >&2
  exit 1
fi

rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/yapfast_pinned_servers.wasm plugin.wasm
ls -lh plugin.wasm
echo "Install: YapFast -> Plugins -> Add -> from folder -> pick this directory."

if command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt -Oz plugin.wasm -o plugin.wasm
  echo "wasm-opt -Oz applied."
fi
