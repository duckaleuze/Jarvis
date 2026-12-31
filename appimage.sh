#!/bin/sh
# Build dist/Jarvis-VERSION-ARCH.AppImage and its SHA-256 file. ARCH is this
# computer's, or set ARCH=aarch64 to build for 64-bit ARM elsewhere; that needs
# a cross compiler, set up through the usual CARGO_TARGET_... variables.
# Needs what building needs, plus a C compiler and appimagetool (set
# APPIMAGETOOL to its path, and RUNTIME to a runtime file to work offline).
# The result runs on systems with the same or a newer glibc than this one, so
# build it on an old distribution.
set -eu
cd "$(dirname "$0")"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
arch=${ARCH:-$(uname -m)}
triple="$arch-unknown-linux-gnu"
out="Jarvis-$version-$arch.AppImage"
target=${CARGO_TARGET_DIR:-target}/$triple
dir="$target/AppDir"

cargo build --release --locked --features static-dbus --target "$triple"

rm -rf "$dir"
install -Dm755 "$target/release/jarvis" "$dir/usr/bin/jarvis"
install -Dm755 "$target/release/jarvis-helper" "$dir/usr/bin/jarvis-helper"
install -Dm644 assets/jarvis.desktop "$dir/usr/share/applications/jarvis.desktop"
install -Dm644 assets/jarvis.svg "$dir/usr/share/icons/hicolor/scalable/apps/jarvis.svg"
install -Dm644 LICENSE "$dir/usr/share/doc/jarvis/LICENSE"
cp assets/jarvis.desktop assets/jarvis.svg "$dir/"
ln -s jarvis.svg "$dir/.DirIcon"
ln -s usr/bin/jarvis "$dir/AppRun"

# Licences of the libraries built in.
cargo tree --locked --features static-dbus --target "$triple" -e normal --prefix none --format '{p}' | sort -u |
while read -r name ver _; do
    ver=${ver#v}
    for f in "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/"$name-$ver"/LICEN[SC]E* \
        "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/"$name-$ver"/COPYING* \
        "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/"$name-$ver"/vendor/dbus/COPYING; do
        if [ -f "$f" ]; then
            install -Dm644 "$f" "$dir/usr/share/doc/jarvis/libraries/$name-$ver/$(basename "$f")"
        fi
    done
done

mkdir -p dist
ARCH="$arch" "${APPIMAGETOOL:-appimagetool}" --no-appstream ${RUNTIME:+--runtime-file "$RUNTIME"} "$dir" "dist/$out"
cd dist
sha256sum "$out" > "$out.sha256"
cat "$out.sha256"
