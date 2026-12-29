#!/bin/sh
# Put everything the deck needs for its first start into one folder and zip.
#
# Usage: desktop/packaging/build-stick.sh DEB_DIR FIRMWARE_DIR OUT_DIR
#   DEB_DIR       holds mv-deck_<version>_arm64.deb, and others that belong on the stick
#   FIRMWARE_DIR  holds mv-deck-panel.uf2, mv-deck-sensor-merged.bin and,
#                 if they were built, mv-deck-camera-merged.bin and
#                 mv-deck-probe.uf2
#   OUT_DIR       where to write mv-deck-stick.zip
set -eu
debs=$1 firmware=$2 out=$3
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
folder=$stage/MV-DECK-ZERO
mkdir -p "$folder" "$out"
cp "$debs"/mv-deck_*.deb "$folder/"
cp "$firmware/mv-deck-panel.uf2" "$firmware/mv-deck-sensor-merged.bin" "$folder/"
[ ! -e "$firmware/mv-deck-camera-merged.bin" ] || cp "$firmware/mv-deck-camera-merged.bin" "$folder/"
[ ! -e "$firmware/mv-deck-probe.uf2" ] || cp "$firmware/mv-deck-probe.uf2" "$folder/"
cp desktop/packaging/stick/install.sh "$folder/"
# Notepad on Windows shows lines apart only with a carriage return.
sed 's/$/\r/' desktop/packaging/stick/CITESTE.txt >"$folder/CITESTE.txt"
(cd "$folder" && sha256sum -- *.deb *.uf2 *.bin >SHA256SUMS)
out=$(cd "$out" && pwd)
rm -f "$out/mv-deck-stick.zip"
(cd "$stage" && zip -q -r -X "$out/mv-deck-stick.zip" MV-DECK-ZERO)
echo "$out/mv-deck-stick.zip"
