#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
target="$root/target"
bundle="$target/maomao-cat.app"

cargo build --release --locked --manifest-path "$root/Cargo.toml" --target-dir "$target"
mkdir -p "$bundle/Contents/MacOS"
install -m 755 "$target/release/maomao-cat" "$bundle/Contents/MacOS/maomao-cat"
install -m 644 "$root/Info.plist" "$bundle/Contents/Info.plist"
plutil -lint "$bundle/Contents/Info.plist"
codesign --force --sign "${MAOMAO_SIGNING_IDENTITY:--}" "$bundle"
codesign --verify --strict "$bundle"
printf '%s\n' "$bundle"
