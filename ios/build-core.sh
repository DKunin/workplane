#!/bin/bash
set -euo pipefail

export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
case "$PLATFORM_NAME" in
  iphoneos) target=aarch64-apple-ios ;;
  iphonesimulator)
    case "${CURRENT_ARCH:-${ARCHS%% *}}" in
      x86_64) target=x86_64-apple-ios ;;
      *) target=aarch64-apple-ios-sim ;;
    esac ;;
  *) echo "Unsupported iOS build platform: $PLATFORM_NAME" >&2; exit 1 ;;
esac
export IPHONEOS_DEPLOYMENT_TARGET
export CARGO_TARGET_DIR="${WORKPLANE_RUST_TARGET_DIR:-$DERIVED_FILE_DIR/workplane-rust}"
cargo build --manifest-path "$SRCROOT/Core/Cargo.toml" --locked --release --target "$target"
cp "$CARGO_TARGET_DIR/$target/release/libworkplane_ios_core.a" "$BUILT_PRODUCTS_DIR/"
