#!/usr/bin/env bash
set -euo pipefail

project_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd -- "$project_dir"

spiral_system="$(uname -s)"
spiral_pi_bin="${XDG_DATA_HOME:-$HOME/.local/share}/spiral-runtime/node_modules/.bin"
if [[ -x "$spiral_pi_bin/pi" ]]; then
    export PATH="$spiral_pi_bin:$PATH"
fi

case "$spiral_system" in
    Darwin)
        # The app bundle provides the native AVFoundation microphone recorder.
        ;;
    Linux)
        if ! command -v pw-record >/dev/null; then
            printf 'Dictation is unavailable until you install PipeWire’s pw-record utility (pipewire-bin on Ubuntu).\n' >&2
        fi
        ;;
    *)
        printf 'SPIRAL supports macOS and Linux. Detected %s.\n' "$spiral_system" >&2
        exit 1
        ;;
esac

for dependency in pi herdr; do
    if ! command -v "$dependency" >/dev/null; then
        printf 'SPIRAL requires %s on PATH.\n' "$dependency" >&2
        exit 1
    fi
done

minimum_rust="$(sed -n 's/^rust-version = "\([0-9]*\.[0-9]*\)"$/\1/p' src-tauri/Cargo.toml)"
IFS=. read -r minimum_major minimum_minor <<< "$minimum_rust"

compatible_rustc() {
    local version
    version="$("$@" --version 2>/dev/null)" || return 1
    [[ "$version" =~ ^rustc[[:space:]]([0-9]+)\.([0-9]+)\. ]] || return 1
    (( BASH_REMATCH[1] > minimum_major ||
       (BASH_REMATCH[1] == minimum_major && BASH_REMATCH[2] >= minimum_minor) ))
}

cargo_command=()
if cargo --version >/dev/null 2>&1 && compatible_rustc rustc; then
    cargo_command=(cargo)
elif command -v rustup >/dev/null; then
    while read -r toolchain _; do
        cargo_path="$(rustup which --toolchain "$toolchain" cargo 2>/dev/null)" || continue
        toolchain_bin="${cargo_path%/*}"
        if compatible_rustc "$toolchain_bin/rustc"; then
            export PATH="$toolchain_bin:$PATH"
            cargo_command=("$cargo_path")
            break
        fi
    done < <(rustup toolchain list)
fi

if (( ${#cargo_command[@]} == 0 )) && command -v mise >/dev/null &&
    mise x rust@stable -- cargo --version >/dev/null 2>&1 &&
    compatible_rustc mise x rust@stable -- rustc; then
    cargo_command=(mise x rust@stable -- cargo)
fi

if (( ${#cargo_command[@]} == 0 )); then
    printf 'SPIRAL requires Rust %s or newer with Cargo. Install it with rustup update stable.\n' "$minimum_rust" >&2
    exit 1
fi

if [[ "$spiral_system" == Darwin && -z "${DEVELOPER_DIR:-}" && -z "${SDKROOT:-}" ]] &&
    ! xcrun --sdk macosx --show-sdk-path >/dev/null 2>&1 &&
    spiral_sdk="$(DEVELOPER_DIR=/Library/Developer/CommandLineTools xcrun --sdk macosx --show-sdk-path 2>/dev/null)"; then
    export DEVELOPER_DIR=/Library/Developer/CommandLineTools
    export SDKROOT="$spiral_sdk"
    export CC="${CC:-$DEVELOPER_DIR/usr/bin/clang}"
    export CXX="${CXX:-$DEVELOPER_DIR/usr/bin/clang++}"
fi

if [[ "$spiral_system" == Darwin ]]; then
    if [[ ! -x node_modules/.bin/tauri ]]; then
        printf 'SPIRAL requires its local Tauri CLI. Run npm ci, then ./start.sh.\n' >&2
        exit 1
    fi
    node_modules/.bin/tauri build --debug --bundles app -- --locked
    target_dir="$(
        cd src-tauri
        "${cargo_command[@]}" metadata --locked --no-deps --format-version 1 |
            node -p 'JSON.parse(require("fs").readFileSync(0, "utf8")).target_directory'
    )"
    app_bundle="$target_dir/debug/bundle/macos/SPIRAL.app"
    if ! /usr/bin/codesign --verify --strict "$app_bundle" 2>/dev/null; then
        /usr/bin/codesign --force --sign - "$app_bundle"
    fi
    exec /usr/bin/open --env "PATH=$PATH" "$app_bundle"
fi

npm run build
exec "${cargo_command[@]}" run --locked --manifest-path src-tauri/Cargo.toml
