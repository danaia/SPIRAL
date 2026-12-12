#!/usr/bin/env bash
set -euo pipefail

project_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd -- "$project_dir"

spiral_pi_bin="${XDG_DATA_HOME:-$HOME/.local/share}/spiral-runtime/node_modules/.bin"
if [[ -x "$spiral_pi_bin/pi" ]]; then
    export PATH="$spiral_pi_bin:$PATH"
fi

for dependency in pi herdr; do
    if ! command -v "$dependency" >/dev/null; then
        printf 'SPIRAL requires %s on PATH.\n' "$dependency" >&2
        exit 1
    fi
done

if cargo --version >/dev/null 2>&1 && rustc --version >/dev/null 2>&1; then
    cargo_command=(cargo)
elif command -v mise >/dev/null && mise x rust@stable -- cargo --version >/dev/null 2>&1; then
    cargo_command=(mise x rust@stable -- cargo)
else
    printf 'SPIRAL requires a working Rust toolchain with Cargo.\n' >&2
    exit 1
fi

npm run build
exec "${cargo_command[@]}" run --locked --manifest-path src-tauri/Cargo.toml
