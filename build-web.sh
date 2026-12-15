#!/usr/bin/env bash
# Run from any directory. Requires Rust + wasm32-unknown-unknown, wasm-bindgen-cli,
# gzip and zip. The target directory may be shared with native builds.
set -euo pipefail
cd "$(dirname "$0")"
out=${1:-dist}
target=${CARGO_TARGET_DIR:-target}
viewer_target=${VIEWER_TARGET_DIR:-$target}
version=$(awk '/^name = "wasm-bindgen"$/{getline;gsub(/"/,"",$3);print $3;exit}' Cargo.lock)
if [[ "$(wasm-bindgen --version)" != "wasm-bindgen $version" ]]; then
  echo "Install with cargo install --locked wasm-bindgen-cli --version $version" >&2
  exit 1
fi
cargo build --locked --target wasm32-unknown-unknown --profile web --bin treegen
CARGO_TARGET_DIR="$viewer_target" cargo build --locked --target wasm32-unknown-unknown --profile web -p treegen_web
mkdir -p "$out/assets"
tmp=$(mktemp -d "$target/webgl.XXXXXX")
wasm-bindgen --target web --remove-name-section --remove-producers-section --no-typescript --out-dir "$tmp" "$target/wasm32-unknown-unknown/web/treegen.wasm"
wasm-bindgen --target web --remove-name-section --remove-producers-section --no-typescript --out-dir "$tmp" "$viewer_target/wasm32-unknown-unknown/web/treegen_web.wasm"
cp "$tmp/treegen.js" "$tmp/treegen_web.js" "$out/"
cp -R "$tmp/snippets" "$out/"
gzip -n -6 -c "$tmp/treegen_bg.wasm" > "$out/engine.bin"
gzip -n -6 -c "$tmp/treegen_web_bg.wasm" > "$out/viewer.bin"
cp web/{index.html,app.js,leaf.svg,web.css} "$out/"
cp src/specimens.png "$out/assets/"
cp LICENSE src/ui_assets/*.txt "$out/"
zip -q -r -1 "$tmp/TreeGen-Rust.zip" Cargo.toml Cargo.lock build-web.sh src crates examples tests web LICENSE README.md Studio.png Nodes.png Forest.png Impostor.png LeafDetail.png Profiler.png
cp LeafDetail.png Profiler.png examples/English-Oak-profile.json examples/software-sweep.json "$out/"
mv "$tmp/TreeGen-Rust.zip" "$out/"
printf 'Static site ready in %s\n' "$out"
