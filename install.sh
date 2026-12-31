#!/bin/sh
# Build and install Jarvis under /usr/local.  ./install.sh --remove undoes it.
set -eu
cd "$(dirname "$0")"

files="/usr/local/bin/jarvis
/usr/local/lib/jarvis/jarvis-helper
/usr/local/share/applications/jarvis.desktop
/usr/local/share/icons/hicolor/scalable/apps/jarvis.svg
/usr/share/polkit-1/actions/org.jarvis.helper.policy"

if [ "${1:-}" = "--remove" ]; then
    echo "$files" | xargs sudo rm -f
    sudo rmdir /usr/local/lib/jarvis 2>/dev/null || true
    echo "Removed. Your settings are still in ~/.config/jarvis"
    exit
fi

cargo build --release --locked
sudo install -Dm755 target/release/jarvis /usr/local/bin/jarvis
sudo install -Dm755 target/release/jarvis-helper /usr/local/lib/jarvis/jarvis-helper
sudo install -Dm644 assets/jarvis.desktop /usr/local/share/applications/jarvis.desktop
sudo install -Dm644 assets/jarvis.svg /usr/local/share/icons/hicolor/scalable/apps/jarvis.svg
sudo install -Dm644 assets/org.jarvis.helper.policy /usr/share/polkit-1/actions/org.jarvis.helper.policy
sudo gtk-update-icon-cache -qtf /usr/local/share/icons/hicolor 2>/dev/null || true
echo "Installed. Start it from the menu or run: jarvis"
