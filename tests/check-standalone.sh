#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
app="target/gui-build/Rust in Peace.app"
folder=$(mktemp -d /private/tmp/rust-in-peace.XXXXXXXX)
trap 'rm -rf -- "$folder"' EXIT
ditto "$app" "$folder/Rust in Peace.app"
cd "$folder"
contents="Rust in Peace.app/Contents"
codesign --verify --deep --strict "Rust in Peace.app"
plutil -lint "$contents/Info.plist"
test "$(plutil -extract LSMinimumSystemVersion raw "$contents/Info.plist")" = "13.0"
test "$(plutil -extract CFBundleDocumentTypes.0.LSHandlerRank raw "$contents/Info.plist")" = Alternate
for asset in LICENSE RustInPeace.icns The-Analogue-Within.png; do
  test -s "$contents/Resources/$asset"
done
for binary in "$contents/MacOS/DSDPlayer" "$contents/Helpers/dsd-rust"; do
  test -x "$binary"
  otool -L "$binary" | awk 'NR > 1 && $1 !~ /^\/(System\/Library|usr\/lib)\// { print "Unexpected dependency", $1; exit 1 }'
done
mkdir logs
printf 'HELLO\t1\nOUTPUTS\nSTATUS_DETAIL\nQUIT\n' |
  env PATH=/usr/bin:/bin DSD_PLAYER_LOG_DIR="$folder/logs" "$contents/Helpers/dsd-rust" gui-bridge >reply
awk -F '\t' '
  NR == 1 && $1 == "READY" && $2 == "1" { ok++ }
  NR == 2 && $1 == "OUTPUTS" { ok++ }
  NR == 3 && $1 == "STATUS" && $2 == "stopped" && $13 == "DIAGNOSTICS" && $14 == "1" { ok++ }
  NR == 4 && $1 == "BYE" { ok++ }
  END { exit !(NR == 4 && ok == 4) }
' reply
echo "Standalone copy, resources, signing, system linkage and idle worker lifecycle passed"
