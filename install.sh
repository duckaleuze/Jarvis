#!/bin/sh
# Install Jarvis under /usr/local, or update it to the latest release:
#
#   curl -fsSL https://raw.githubusercontent.com/duckaleuze/Jarvis/main/install.sh | sh
#
#   ... | sh -s -- --remove    uninstall
#   ./install.sh --build       build from this source code instead of downloading
set -eu

releases=${JARVIS_RELEASES:-https://github.com/duckaleuze/Jarvis/releases}
lib=/usr/local/lib/jarvis
policy=/usr/share/polkit-1/actions/org.jarvis.helper.policy
files="/usr/local/bin/jarvis
$lib/jarvis-helper
/usr/local/share/applications/jarvis.desktop
/usr/local/share/icons/hicolor/scalable/apps/jarvis.svg
$policy"

fail() {
    echo "$1" >&2
    exit 1
}

root() {
    if [ "$(id -u)" = 0 ]; then "$@"
    elif command -v sudo >/dev/null; then sudo "$@"
    else doas "$@"; fi
}

remove() {
    echo "$files" | while read -r f; do
        if [ -e "$f" ]; then root rm -f "$f" </dev/null; fi
    done
    if [ -d "$lib" ]; then root rmdir "$lib"; fi
    # Permissions to read without a password. Only root can list this folder.
    root sh -c 'rm -f /etc/polkit-1/rules.d/49-jarvis*.rules' </dev/null
    echo "Removed. Your settings are still in ~/.config/jarvis"
}

# Leaves the files to install in $from.
download() {
    arch=$(uname -m)
    case $arch in
    x86_64 | aarch64) ;;
    arm64) arch=aarch64 ;;
    *) fail "There is no download for $arch. Get the source code and run ./install.sh --build" ;;
    esac
    libc=$(getconf GNU_LIBC_VERSION 2>/dev/null | cut -d' ' -f2) || true
    musl=
    if [ -z "$libc" ] && [ -e "/lib/ld-musl-$arch.so.1" ]; then
        musl=-musl # Alpine Linux, which has its own download.
    elif [ -z "$libc" ] || [ "$(printf '%s\n' 2.35 "$libc" | sort -V | head -n 1)" != 2.35 ]; then
        fail "The download needs glibc 2.35 or newer (distributions from 2022 on). This system has ${libc:-another C library}.
Get the source code and run ./install.sh --build"
    fi

    new=${JARVIS_VERSION:-$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$releases/latest" | sed -n 's|.*/v||p')}
    [ -n "$new" ] || fail "Could not find the latest version."
    if [ "$old" = "$new" ]; then
        echo "Jarvis $old is already the latest version."
        exit
    fi

    name="Jarvis-$new-$arch$musl"
    echo "Downloading Jarvis $new..."
    cd "$tmp"
    curl -fsSLO "$releases/download/v$new/$name.tar.gz"
    curl -fsSLO "$releases/download/v$new/$name.tar.gz.sha256"
    sha256sum -c "$name.tar.gz.sha256" >/dev/null || fail "The download is damaged. Please try again."
    tar -xzf "$name.tar.gz"
    from="$tmp/$name"
}

build() {
    cd "$(dirname "$0")"
    [ -f Cargo.toml ] || fail "--build only works from the source code."
    cargo build --release --locked
    cp target/release/jarvis target/release/jarvis-helper assets/jarvis.desktop assets/jarvis.svg \
        assets/org.jarvis.helper.policy "$tmp/"
    from=$tmp
    new=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
}

# Everything is in functions, so nothing runs if only part of this arrives.
main() {
    if [ "${1:-}" = --remove ]; then
        remove
        exit
    fi
    case ${1:-} in
    "" | --build) ;;
    *) fail "Unknown option: $1. There are --build and --remove." ;;
    esac
    [ "$(id -u)" = 0 ] || command -v sudo >/dev/null || command -v doas >/dev/null || fail "This needs sudo or doas."
    old=
    if [ -e /usr/local/bin/jarvis ]; then
        [ -e "$lib/jarvis-helper" ] || fail "/usr/local/bin/jarvis belongs to another program. Nothing was changed."
        old=$(/usr/local/bin/jarvis --version 2>/dev/null | cut -d' ' -f2) || true
    fi
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    if [ "${1:-}" = --build ]; then build; else download; fi
    if [ -n "${musl:-}" ] && ! "$from/jarvis" --version >/dev/null 2>&1; then
        fail "Nothing was installed, because Jarvis needs a few libraries first. To get them:

    doas apk add libgcc libx11 fontconfig"
    fi
    if ! out=$("$from/jarvis" --version 2>&1); then
        case $out in
        *"shared libraries"*) fail "Nothing was installed, because this system lacks a library Jarvis needs:
$out" ;;
        esac
    fi

    root install -Dm755 "$from/jarvis" /usr/local/bin/jarvis ||
        fail "Could not write to /usr/local. If this system is read-only, use the AppImage: $releases/latest"
    root install -Dm755 "$from/jarvis-helper" "$lib/jarvis-helper"
    root install -Dm644 "$from/jarvis.desktop" /usr/local/share/applications/jarvis.desktop
    root install -Dm644 "$from/jarvis.svg" /usr/local/share/icons/hicolor/scalable/apps/jarvis.svg
    # Only gives the password question a better text, so a read-only /usr is fine.
    root install -Dm644 "$from/org.jarvis.helper.policy" "$policy" 2>/dev/null || true
    root gtk-update-icon-cache -qtf /usr/local/share/icons/hicolor 2>/dev/null || true

    if [ -n "$old" ] && [ "$old" != "$new" ]; then
        echo "Updated Jarvis from $old to $new. If it is open, close it and open it again."
    else
        echo "Installed Jarvis $new. Start it from the menu or run: jarvis"
    fi
}

main "$@"
