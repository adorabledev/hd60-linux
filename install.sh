#!/usr/bin/env bash
# hd60-linux installer: builds the driver, installs the camera/audio service for this user and the
# system pieces it needs (udev rule, v4l2loopback config), and installs Elgato's firmware.
#
#   ./install.sh              install or update
#   ./install.sh --deps       also install build/runtime dependencies with apt
#   ./install.sh --uninstall  remove everything this script installed (firmware is kept)
set -euo pipefail
cd "$(dirname "$0")"

BINDIR="$HOME/.local/bin"
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
FW="${XDG_DATA_HOME:-$HOME/.local/share}/hd60/hd60-bridge.bin"
ELGATO_URL="https://edge.elgato.com/egc/macos/egcm/2.11.14/final/Game_Capture_HD_2.11.14.zip"
ELGATO_SHA256="e00efce3433cad902400c610f4816fbecce414868a53aec70ef2d8ded9c1ba74"
ELGATO_LIB="Game Capture HD.app/Contents/Frameworks/BeddoLibrary.dylib"
DEPS=(cargo pkg-config clang libclang-dev libavcodec-dev libavformat-dev libavutil-dev libswscale-dev
      libswresample-dev libpipewire-0.3-dev v4l2loopback-dkms v4l-utils curl unzip)

say() { printf '\033[1m==> %s\033[0m\n' "$*"; }

uninstall() {
    say "Stopping and removing the user service"
    systemctl --user disable --now hd60d.service 2>/dev/null || true
    rm -f "$UNIT_DIR/hd60d.service" "$BINDIR/hd60" "$BINDIR/hd60d"
    systemctl --user daemon-reload
    say "Removing system configuration (sudo)"
    sudo rm -f /etc/udev/rules.d/70-elgato-hd60.rules /etc/modprobe.d/hd60-v4l2loopback.conf \
               /etc/modules-load.d/hd60-v4l2loopback.conf
    sudo udevadm control --reload
    sudo modprobe -r v4l2loopback 2>/dev/null || echo "   (v4l2loopback still in use; it unloads at reboot)"
    say "Done. The firmware stays at $FW; delete it by hand if you want."
}

if [[ ${1:-} == --uninstall ]]; then uninstall; exit 0; fi
if [[ ${1:-} == --deps ]]; then
    say "Installing dependencies with apt (sudo)"
    sudo apt-get install -y "${DEPS[@]}"
fi

say "Building"
cargo build --release --locked
install -Dm755 target/release/hd60 "$BINDIR/hd60"
install -Dm755 target/release/hd60d "$BINDIR/hd60d"

say "Installing the udev rule and v4l2loopback configuration (sudo)"
sudo install -Dm644 udev/70-elgato-hd60.rules /etc/udev/rules.d/70-elgato-hd60.rules
sudo install -Dm644 packaging/hd60-v4l2loopback.conf /etc/modprobe.d/hd60-v4l2loopback.conf
sudo install -Dm644 packaging/hd60-v4l2loopback.modules-load /etc/modules-load.d/hd60-v4l2loopback.conf
sudo udevadm control --reload
if [[ ! -e /dev/video60 ]]; then
    if lsmod | grep -q '^v4l2loopback'; then
        echo "   v4l2loopback is loaded with other options; reload it or reboot to get /dev/video60"
    else
        sudo modprobe v4l2loopback
    fi
fi
# udev can race the first module load; re-apply permissions (and the card's, if plugged in).
sudo udevadm trigger --action=add --sysname-match=video60 || true
sudo udevadm trigger --action=change --subsystem-match=usb --attr-match=idVendor=0fd9 || true
sudo udevadm settle

if "$BINDIR/hd60" firmware status >/dev/null 2>&1; then
    say "Firmware already installed"
else
    say "Fetching the card's firmware from Elgato's Game Capture HD 2.11.14 download"
    echo "   The firmware is Elgato's; it is downloaded from Elgato and installed for your use only."
    tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
    curl -fL --progress-bar -o "$tmp/egc.zip" "$ELGATO_URL"
    echo "$ELGATO_SHA256  $tmp/egc.zip" | sha256sum -c --quiet
    unzip -p "$tmp/egc.zip" "$ELGATO_LIB" | "$BINDIR/hd60" firmware install -
fi

say "Installing the user service"
mkdir -p "$UNIT_DIR"
sed "s|@BINDIR@|$BINDIR|" packaging/hd60d.service.in > "$UNIT_DIR/hd60d.service"
systemctl --user daemon-reload
systemctl --user enable hd60d.service
systemctl --user restart hd60d.service
# Let WirePlumber see /dev/video60 as a camera now that hd60d has opened it.
systemctl --user restart wireplumber.service 2>/dev/null || true

say "Installed. \"Elgato HD60\" is now a camera and \"Elgato HD60 Audio\" a microphone."
echo "   Logs: journalctl --user -u hd60d -f      Record: hd60 record -o capture.ts (when the camera is not in use)"
