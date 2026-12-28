#!/bin/sh
# MV-DECK ZERO: install everything on the deck from this folder.
#
#   sh install.sh [--timezone AREA/CITY] [--anyway]
#
# Needs a network once, because Linux fetches a few libraries.
set -eu
cd "$(dirname "$0")"

zone=Europe/Bucharest
anyway=
while [ $# -gt 0 ]; do
    case $1 in
    --timezone) zone=${2:?--timezone needs a zone}; shift ;;
    --anyway) anyway=yes ;;
    -h | --help) sed -n '2,6s/^# \{0,1\}//p' "$0"; exit 0 ;;
    *) echo "Unknown option $1" >&2; exit 2 ;;
    esac
    shift
done

echo "1. Checking the files"
sha256sum --check --quiet SHA256SUMS || {
    echo "A file is damaged. Copy the folder to the stick again." >&2
    exit 1
}

arch=$(dpkg --print-architecture)
model=$(tr -d '\0' 2>/dev/null </proc/device-tree/model || true)
echo "2. This computer: ${model:-an ordinary PC}, $arch"
set -- mv-deck_*_"$arch".deb
[ -e "$1" ] || { echo "There is no package for $arch here." >&2; exit 1; }
case $model in
*R76S*) ;;
*) [ -n "$anyway" ] || {
    echo "This is not a NanoPi R76S. To install here all the same: sh install.sh --anyway" >&2
    exit 1
} ;;
esac

me=$(id -un)
as_root=
[ "$(id -u)" = 0 ] || as_root=sudo
[ "$me" != root ] || me=${SUDO_USER:-}
[ -n "$me" ] || { echo "Run it as the person who uses the deck, not as root." >&2; exit 1; }

# apt reads a local package as the user _apt, who may not look into a stick.
copy=$(mktemp -d)
trap 'rm -rf "$copy"' EXIT
chmod 0755 "$copy"
cp "$1" "$copy/"

echo "3. Installing $1"
$as_root apt-get update -qq
$as_root apt-get install -y "$copy/$(basename "$1")" librtlsdr2 mesa-utils

echo "4. Setting the computer up for $me"
$as_root mv-deck-setup --user "$me" --timezone "$zone"
