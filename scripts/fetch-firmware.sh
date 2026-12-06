#!/usr/bin/env bash
# Download Elgato Game Capture HD 2.11.14 (macOS) from Elgato, verify it, and install the HD60's
# bridge firmware from it for the current user. The firmware is Elgato's and is not redistributed
# by this project. Usage: fetch-firmware.sh [path/to/hd60]
set -euo pipefail
HD60=${1:-hd60}
URL="https://edge.elgato.com/egc/macos/egcm/2.11.14/final/Game_Capture_HD_2.11.14.zip"
SHA256="e00efce3433cad902400c610f4816fbecce414868a53aec70ef2d8ded9c1ba74"
LIB="Game Capture HD.app/Contents/Frameworks/BeddoLibrary.dylib"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
echo "Downloading Elgato Game Capture HD 2.11.14 (85 MB) from Elgato..."
curl -fL --progress-bar -o "$tmp/egc.zip" "$URL"
echo "$SHA256  $tmp/egc.zip" | sha256sum -c --quiet
unzip -p "$tmp/egc.zip" "$LIB" | "$HD60" firmware install -
