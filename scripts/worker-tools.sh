#!/usr/bin/env bash
# The programs worker-build fetches from GitHub's releases (wasm-bindgen, binaryen's wasm-opt), fetched with this run's
# token (GH_TOKEN) and handed to it (WASM_BINDGEN_BIN, WASM_OPT_BIN in GITHUB_ENV): fetched without a token, as
# worker-build does, GitHub refuses at times (403), and a Worker's build failed with it. The versions are those
# worker-build 0.8.7 takes: wasm-bindgen as Cargo.lock's, binaryen its own.
set -euo pipefail
bindgen=$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/[^0-9.]/, ""); print; exit }' Cargo.lock)
binaryen=132
case "$(uname -m)" in x86_64) b=x86_64-unknown-linux-musl; o=x86_64-linux ;; aarch64) b=aarch64-unknown-linux-musl; o=aarch64-linux ;; *) echo "No worker-build programs for $(uname -m)." >&2; exit 1 ;; esac
dir="${RUNNER_TEMP:-/tmp}/worker-tools"
mkdir -p "$dir"
# A reset while streaming to tar left a partially unpacked tool on a runner.
# Retry only the download, and extract once the complete gzip stream has been checked.
archive=$(mktemp "$dir/download.XXXXXXXX")
trap 'rm -f "$archive"' EXIT
download_tool() {
  local repo=$1 tag=$2 asset=$3 attempt
  for attempt in 1 2 3; do
    if gh release download "$tag" -R "$repo" -p "$asset" -O - > "$archive" && gzip -t "$archive"; then
      tar xzf "$archive" -C "$dir"
      return
    fi
    echo "Could not download $asset (attempt $attempt of 3)" >&2
    if [ "$attempt" = 3 ]; then return 1; fi
    sleep "$attempt"
  done
}
download_tool wasm-bindgen/wasm-bindgen "$bindgen" "wasm-bindgen-$bindgen-$b.tar.gz"
download_tool WebAssembly/binaryen "version_$binaryen" "binaryen-version_$binaryen-$o.tar.gz"
"$dir/wasm-bindgen-$bindgen-$b/wasm-bindgen" --version
"$dir/binaryen-version_$binaryen/bin/wasm-opt" --version
echo "WASM_BINDGEN_BIN=$dir/wasm-bindgen-$bindgen-$b/wasm-bindgen" >> "$GITHUB_ENV"
echo "WASM_OPT_BIN=$dir/binaryen-version_$binaryen/bin/wasm-opt" >> "$GITHUB_ENV"
