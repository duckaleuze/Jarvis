# Build Jarvis

[Back to Jarvis](../README.md)

Building needs Rust 1.95 or newer, a C compiler, pkg-config and the D-Bus and X11 development files:

| | |
| --- | --- |
| Arch, CachyOS | `sudo pacman -S --needed git base-devel rust dbus libx11` |
| Debian 13, Ubuntu 24.04 | `sudo apt install git gcc pkg-config libdbus-1-dev libx11-dev libx11-xcb-dev rustup && rustup default stable` |
| Fedora | `sudo dnf install git gcc pkgconf dbus-devel libX11-devel cargo` |
| Alpine Linux 3.25 | `doas apk add git build-base cargo pkgconf dbus-dev libx11-dev` |

Then, in the source code:

    cargo run --release      try it without installing
    ./install.sh --build     build it and install that
    ./appimage.sh            make an AppImage (needs appimagetool)
