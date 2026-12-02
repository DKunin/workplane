#!/bin/sh
set -eu

project_dir=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$project_dir"
target_dir=${CARGO_TARGET_DIR:-"$project_dir/target"}
mkdir -p "$target_dir"
target_dir=$(CDPATH= cd -- "$target_dir" && pwd)
export CARGO_TARGET_DIR="$target_dir"

platform=aarch64-apple-darwin
output=${1:-"$target_dir/Workplane-macOS-arm64.zip"}
mkdir -p "$(dirname -- "$output")"
cargo build --release --locked --target "$platform"
version=$(awk -F '"' '/^version = "/ { print $2; exit }' Cargo.toml)

stage=$(mktemp -d "${TMPDIR:-/tmp}/workplane-package.XXXXXXXX")
app="$stage/Workplane.app"
iconset="$stage/Workplane.iconset"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$iconset"
cp -X "$target_dir/$platform/release/workplane" "$app/Contents/MacOS/"
cp -X macos/Info.plist "$app/Contents/"
cp -X LICENSE THIRD_PARTY_NOTICES.txt "$app/Contents/Resources/"
cp -X assets/fonts/LibreBaskerville-OFL.txt "$app/Contents/Resources/"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $version" "$app/Contents/Info.plist"

for size in 16 32 128 256 512; do
    double=$((size * 2))
    sips -z "$size" "$size" assets/icon.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
    sips -z "$double" "$double" assets/icon.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/Workplane.icns"
codesign -fs - "$app"
codesign --verify --strict "$app"
ditto -c -k --norsrc --noextattr --keepParent "$app" "$stage/Workplane-macOS-arm64.zip"
mv -f "$stage/Workplane-macOS-arm64.zip" "$output"
printf '%s\n' "$output"
