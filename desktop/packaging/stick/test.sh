#!/bin/bash
# Try the installer on a clean Ubuntu 24.04, in a container that is thrown away:
#
#   docker run --rm -v FOLDER_OF_THE_ZIP:/stick:ro -v "$PWD/desktop/packaging:/packaging:ro" \
#       ubuntu:24.04 bash /packaging/stick/test.sh
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
wrong() { echo "FAILED: $1" >&2; exit 1; }

(apt-get update -qq && apt-get install -y -qq unzip sudo tzdata) >/dev/null
useradd -m -s /bin/bash deck
echo 'deck ALL=(ALL) NOPASSWD: ALL' >/etc/sudoers.d/deck
echo 'Defaults env_keep += "http_proxy https_proxy DEBIAN_FRONTEND"' >>/etc/sudoers.d/deck
cd /home/deck
unzip -q /stick/mv-deck-stick.zip
cp -R MV-DECK-ZERO damaged
echo x >>damaged/mv-deck-panel.uf2
chown -R deck: MV-DECK-ZERO damaged

! su deck -c 'sh MV-DECK-ZERO/install.sh' || wrong "it installed on a PC without being asked to"
! su deck -c 'sh damaged/install.sh --anyway' || wrong "it accepted a damaged file"
! command -v mv-deck >/dev/null || wrong "something was installed after a refusal"

su deck -c 'sh MV-DECK-ZERO/install.sh --anyway' | grep -E '^(OK|DONE|FAIL|LOOK|NEXT|[1-4]\.)'
for group in dialout video; do
    case " $(id -nG deck) " in *" $group "*) ;; *) wrong "deck is not in $group" ;; esac
done
[ "$(stat -c %U /home/deck/.config/autostart/mv-deck.desktop)" = deck ] || wrong "the start-up entry is not the user's"
grep -q '^blacklist dvb_usb_rtl28xxu' /etc/modprobe.d/mv-deck-rtl-sdr.conf || wrong "the RTL-SDR is not kept free"
[ "$(date +%Z)" = EET ] || [ "$(date +%Z)" = EEST ] || wrong "the time zone was not set"
mv-deck --version

# Again: nothing is left to do.
! mv-deck-setup --user deck --timezone Europe/Bucharest | grep -E '^(DONE|FAIL)' || wrong "it is not finished after one run"
! mv-deck-setup --user root || wrong "it accepted root"
! mv-deck-setup --user deck --timezone Mars/Base || wrong "it accepted a wrong time zone"
echo "Installer OK"
