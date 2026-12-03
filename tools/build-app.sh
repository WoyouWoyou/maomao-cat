#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
target="$root/target"
bundle="$target/maomao-cat.app"
executable="$bundle/Contents/MacOS/maomao-cat"

if [ "$#" -gt 1 ] || { [ "$#" -eq 1 ] && [ "$1" != "--universal" ]; }; then
    printf 'Usage: %s [--universal]\n' "$0" >&2
    exit 2
fi

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
if [ "${1:-}" = "--universal" ]; then
    for architecture in aarch64-apple-darwin x86_64-apple-darwin; do
        cargo build --release --locked --manifest-path "$root/Cargo.toml" \
            --target-dir "$target" --target "$architecture"
    done
    lipo -create \
        "$target/aarch64-apple-darwin/release/maomao-cat" \
        "$target/x86_64-apple-darwin/release/maomao-cat" \
        -output "$executable"
    chmod 755 "$executable"
    lipo "$executable" -verify_arch arm64 x86_64
else
    cargo build --release --locked --manifest-path "$root/Cargo.toml" --target-dir "$target"
    install -m 755 "$target/release/maomao-cat" "$executable"
fi

install -m 644 "$root/Info.plist" "$bundle/Contents/Info.plist"
install -m 644 "$root/LICENSE" "$bundle/Contents/Resources/LICENSE.txt"
plutil -lint "$bundle/Contents/Info.plist"
codesign --force --sign "${MAOMAO_SIGNING_IDENTITY:--}" "$bundle"
codesign --verify --strict "$bundle"
printf '%s\n' "$bundle"
