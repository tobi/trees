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
mkdir -p "$target" "$out/assets" "$out/gpu"
tmp=$(mktemp -d "$target/treegen-web.XXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
bindgen=(wasm-bindgen --target web --remove-name-section --remove-producers-section --no-typescript)

# Both Cargo feature sets produce treegen.wasm at the same path. Finish
# processing each build before the next one replaces that artifact.
build_editor() {
  local name=$1 destination=$2
  shift 2
  cargo build --locked --target wasm32-unknown-unknown --profile web --bin treegen "$@"
  "${bindgen[@]}" --out-dir "$tmp/$name" "$target/wasm32-unknown-unknown/web/treegen.wasm"
  cp "$tmp/$name/treegen.js" "$destination/"
  cp -R "$tmp/$name/snippets" "$destination/"
  gzip -n -6 -c "$tmp/$name/treegen_bg.wasm" > "$destination/engine.bin"
}
build_editor webgl "$out"
build_editor webgpu "$out/gpu" --no-default-features --features webgpu

CARGO_TARGET_DIR="$viewer_target" cargo build --locked --target wasm32-unknown-unknown --profile web -p treegen_web
"${bindgen[@]}" --out-dir "$tmp" "$viewer_target/wasm32-unknown-unknown/web/treegen_web.wasm"
cp "$tmp/treegen_web.js" "$out/"
gzip -n -6 -c "$tmp/treegen_web_bg.wasm" > "$out/viewer.bin"
cp web/{index.html,app.js,leaf.svg,web.css,performance.html} "$out/"
cp src/specimens.png "$out/assets/"
cp LICENSE src/ui_assets/*.txt "$out/"
if [[ "${TREEGEN_BUNDLE_SOURCE:-1}" == 1 ]]; then
  zip -q -r -1 "$tmp/TreeGen-Rust.zip" Cargo.toml Cargo.lock build-web.sh src crates examples tests web scripts LICENSE README.md Studio.png Nodes.png Forest.png Impostor.png LeafDetail.png Profiler.png Trackside.png
  mv "$tmp/TreeGen-Rust.zip" "$out/"
else
  if [[ -e "$out/TreeGen-Rust.zip" ]]; then
    echo "Use a fresh output directory when building without the source archive." >&2
    exit 1
  fi
  sed -e 's|<a href="TreeGen-Rust.zip" download>Rust source</a>|<a href="?mode=editor\&amp;view=racing">Racing demo</a>|' \
      -e 's| · <a href="TreeGen-Rust.zip" download>Download source</a>||' web/index.html > "$out/index.html"
fi
cp LeafDetail.png Profiler.png Trackside.png examples/*.json "$out/"
printf 'Static site ready in %s\n' "$out"
