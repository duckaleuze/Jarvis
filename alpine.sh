#!/bin/sh
# Build dist/Jarvis-VERSION-ARCH-musl.tar.gz, the download for Alpine Linux, and
# its SHA-256 file. Run it on Alpine, which has another C library (musl) than most
# distributions. Everything else uses appimage.sh.
set -eu
cd "$(dirname "$0")"
[ -e /etc/alpine-release ] || { echo "This only works on Alpine Linux." >&2; exit 1; }

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
name="Jarvis-$version-$(uname -m)-musl"
target=${CARGO_TARGET_DIR:-target}
dir="$target/$name"

cargo build --release --locked --features static-dbus

rm -rf "$dir"
mkdir -p "$dir/licenses" dist
cp "$target/release/jarvis" "$target/release/jarvis-helper" LICENSE assets/jarvis.desktop assets/jarvis.svg \
    assets/org.jarvis.helper.policy "$dir/"

# Licences of the libraries built in.
cargo tree --locked --features static-dbus -e normal --prefix none --format '{p}' | sort -u | while read -r crate ver _; do
    ver=${ver#v}
    for f in "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/"$crate-$ver"/LICEN[SC]E* \
        "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/"$crate-$ver"/COPYING* \
        "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/"$crate-$ver"/vendor/dbus/COPYING; do
        if [ -f "$f" ]; then
            install -Dm644 "$f" "$dir/licenses/$crate-$ver/$(basename "$f")"
        fi
    done
done

tar -czf "dist/$name.tar.gz" -C "$target" "$name"
cd dist
sha256sum "$name.tar.gz" | tee "$name.tar.gz.sha256"
