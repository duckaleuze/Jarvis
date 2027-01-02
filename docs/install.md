# Install Jarvis

[Back to Jarvis](../README.md)

curl -fsSL https://raw.githubusercontent.com/duckaleuze/Jarvis/main/install.sh | sh

This command downloads the latest release, checks it and installs it to `/usr/local`, so it asks for your password.

- **Update:** run the same command again.
- **Uninstall:** `curl -fsSL https://raw.githubusercontent.com/duckaleuze/Jarvis/main/install.sh | sh -s -- --remove`

## Other ways to get it

Both are in the [latest release](https://github.com/duckaleuze/Jarvis/releases/latest).

| Download | How | Good to know |
| --- | --- | --- |
| **AppImage** | Make it executable and run it. | Nothing to install, so it also works on read-only systems such as SteamOS. Uses 28 MB of memory instead of 13 MB. Not for Alpine Linux. |
| **Binary** | Unpack `Jarvis-*.tar.gz` and run `jarvis`. | Keep `jarvis-helper` next to it; it is used for administrator readings. On Alpine Linux, take the one ending in `-musl`. |

Or [build it yourself](build.md).

## Which file, and what it needs

- **`x86_64`** is for normal PCs (Intel and AMD).
- **`aarch64`** is for 64-bit ARM, such as a Raspberry Pi 4 or 5 with a 64-bit system. It [needs testing](help.md#arm-users-please-help-test).
- **Your system:** a distribution from 2022 or later (glibc 2.35), with D-Bus, fontconfig and libX11, which
  desktops normally have. Wayland and X11 both work.
- **Alpine Linux** has its own builds, for both kinds of computer, because it uses musl instead of glibc.
  The install script picks the right one; it needs `curl`, and Jarvis needs `libgcc`, `libx11` and `fontconfig`
  (`doas apk add curl libgcc libx11 fontconfig`).

GitHub builds and signs the releases from the code here ([how](../.github/workflows/release.yml)).
To check a file you downloaded: `gh attestation verify FILE --repo duckaleuze/Jarvis`
