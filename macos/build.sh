#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
build="$PWD/target/gui-build"
app="$build/Rust in Peace.app"
# Keep the validated CLI in target/release independent of every GUI build.
CARGO_TARGET_DIR="$build" cargo build --locked --release
mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers" "$app/Contents/Resources"
cp LICENSE "$app/Contents/Resources/LICENSE"
cp macos/Info.plist "$app/Contents/Info.plist"
cp macos/branding/RustInPeace.icns "$app/Contents/Resources/"
cp macos/branding/RustInPeace.iconset/icon_512x512@2x.png "$app/Contents/Resources/The-Analogue-Within.png"
cp "$build/release/dsd-rust" "$app/Contents/Helpers/dsd-rust"
swiftc -swift-version 5 -O -parse-as-library -target "$(uname -m)-apple-macos13.0" \
  -module-cache-path "$build/swift-cache" macos/{Backend,Playlists,Player,Metadata,Artwork,Theme,AlbumMenu,SignalPath,SystemPlayback,AlbumDrag,PlaylistTable,App}.swift -o "$app/Contents/MacOS/DSDPlayer"
codesign --force --sign - "$app/Contents/Helpers/dsd-rust"
codesign --force --sign - "$app"
echo "$app"
