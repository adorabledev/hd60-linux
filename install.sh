#!/usr/bin/env bash
# hd60-linux installer: builds the driver, installs the camera/audio service for this user and the
# system pieces it needs (udev rule, v4l2loopback config), and installs Elgato's firmware.
set -euo pipefail
cd "$(dirname "$0")"

usage() {
    cat <<'EOF'
Usage: ./install.sh [--deps | --uninstall | --help]

  (no option)   build and install (or update) for the current user
  --deps        also install the build and runtime packages with apt (Debian/Ubuntu)
  --uninstall   remove what this script installed (the firmware is kept)
  --help        show this help

The udev rule and the v4l2loopback configuration are installed with sudo.
EOF
}

BINDIR="$HOME/.local/bin"
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
FW="${XDG_DATA_HOME:-$HOME/.local/share}/hd60/hd60-bridge.bin"
DEPS=(cargo pkg-config clang libclang-dev libavcodec-dev libavformat-dev libavutil-dev libswscale-dev
      libswresample-dev libavdevice-dev libavfilter-dev libpipewire-0.3-dev v4l-utils curl unzip)

say() { printf '\033[1m==> %s\033[0m\n' "$*"; }
warn() { printf '\033[1;33m!!  %s\033[0m\n' "$*"; }

uninstall() {
    say "Stopping and removing the user service"
    systemctl --user disable --now hd60d.service 2>/dev/null || true
    rm -f "$UNIT_DIR/hd60d.service" "$BINDIR/hd60" "$BINDIR/hd60d"
    systemctl --user daemon-reload
    say "Removing system configuration (sudo)"
    sudo rm -f /etc/udev/rules.d/70-elgato-hd60.rules /etc/modprobe.d/hd60-v4l2loopback.conf \
               /etc/modules-load.d/hd60-v4l2loopback.conf
    sudo udevadm control --reload
    echo "   v4l2loopback stays loaded (other programs may use it); its hd60 devices go away at reboot"
    say "Done. The firmware stays at $FW; delete it by hand if you want."
}

case "${1:-}" in
    "") ;;
    --deps)
        say "Installing dependencies with apt (sudo)"
        sudo apt-get update
        sudo apt-get install -y "${DEPS[@]}"
        # The v4l2loopback kernel module: Ubuntu ships it precompiled and signed per kernel
        # (no DKMS build, no Secure Boot key needed); DKMS only where there is no such package.
        if modinfo v4l2loopback >/dev/null 2>&1; then
            say "v4l2loopback is already available for this kernel"
        elif apt-cache show "linux-main-modules-v4l2loopback-$(uname -r)" >/dev/null 2>&1; then
            flavour_meta="linux-modules-v4l2loopback-${KERNEL_FLAVOUR:-$(uname -r | sed 's/^[0-9.]*-[0-9]*-//')}"
            say "Installing Ubuntu's signed v4l2loopback module for $(uname -r)"
            sudo apt-get install -y "linux-main-modules-v4l2loopback-$(uname -r)"
            apt-cache show "$flavour_meta" >/dev/null 2>&1 && sudo apt-get install -y "$flavour_meta" || true
        else
            say "Installing v4l2loopback-dkms (built for this kernel)"
            sudo apt-get install -y v4l2loopback-dkms
        fi
        ;;
    --uninstall) uninstall; exit 0 ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac

say "Building"
cargo build --release --locked
install -Dm755 target/release/hd60 "$BINDIR/hd60"
install -Dm755 target/release/hd60d "$BINDIR/hd60d"

say "Installing the udev rule and v4l2loopback configuration (sudo)"
sudo install -Dm644 udev/70-elgato-hd60.rules /etc/udev/rules.d/70-elgato-hd60.rules
sudo install -Dm644 packaging/hd60-v4l2loopback.conf /etc/modprobe.d/hd60-v4l2loopback.conf
sudo install -Dm644 packaging/hd60-v4l2loopback.modules-load /etc/modules-load.d/hd60-v4l2loopback.conf
sudo udevadm control --reload
if [[ ! -e /dev/video60 || ! -e /dev/video61 ]]; then
    # Not loaded, or loaded with other options: (re)load it, unless another program uses it.
    systemctl --user stop hd60d.service 2>/dev/null || true
    if ! lsmod | awk '$1 == "v4l2loopback" {exit 1}'; then
        if ! sudo modprobe -r v4l2loopback 2>/dev/null; then
            warn "v4l2loopback is in use by another program; reboot to get /dev/video60"
        fi
    fi
    sudo modprobe v4l2loopback || warn "could not load v4l2loopback (with Secure Boot it must be signed with an enrolled key)"
fi
# udev can race the first module load; re-apply permissions (and the card's, if plugged in).
sudo udevadm trigger --action=add --sysname-match=video60 || true
sudo udevadm trigger --action=change --subsystem-match=usb --attr-match=idVendor=0fd9 || true
sudo udevadm settle

if "$BINDIR/hd60" firmware status >/dev/null 2>&1; then
    say "Firmware already installed"
else
    say "Fetching the card's firmware from Elgato (it is Elgato's; installed for your use only)"
    scripts/fetch-firmware.sh "$BINDIR/hd60"
fi

say "Installing the user service"
mkdir -p "$UNIT_DIR"
sed "s|@BINDIR@|$BINDIR|" packaging/hd60d.service.in > "$UNIT_DIR/hd60d.service"
systemctl --user daemon-reload
systemctl --user enable hd60d.service
systemctl --user restart hd60d.service
# Let WirePlumber see /dev/video60 as a camera now that hd60d has opened it.
systemctl --user restart wireplumber.service 2>/dev/null || true

if [[ ! -e /dev/video60 ]]; then
    warn "/dev/video60 is missing, so the camera can't start yet. Reboot, then run: hd60 doctor"
    exit 1
fi
say "Installed. \"Elgato HD60\" is now a camera and \"Elgato HD60 Audio\" a microphone."
echo "   Check the setup:  $BINDIR/hd60 doctor"
echo "   Logs:             journalctl --user -u hd60d -f"
case ":$PATH:" in
    *":$BINDIR:"*) ;;
    *) echo "   Note: $BINDIR is not on your PATH yet; log out and in (or add it) to run hd60 by name." ;;
esac
