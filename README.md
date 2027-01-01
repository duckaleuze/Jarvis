# Jarvis

[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/jarvis/)

A tiny, fast and accurate task manager for Linux, written in Rust. The download is
about 4 MB, and Jarvis itself uses [13.5 MB of memory](#memory-and-cpu-use).

The interface uses egui and is drawn by the CPU, so no graphics driver is loaded into
the program; that is what keeps its memory low.

![Processes page](docs/processes.png)

| Performance | Settings |
| --- | --- |
| ![Performance page](docs/performance.png) | ![Settings](docs/settings.png) |

Four of the 22 themes:

![Catppuccin Mocha, Gruvbox Dark, Rosé Pine Dawn and Tokyo Night](docs/themes.png)

## Memory and CPU use

![Memory: Jarvis 13.5 MB, KDE System Monitor 131 MB, Mission Center 194 MB, Resources 88 MB, Windows 11 Task Manager about 46 MB. CPU: Jarvis 0.06%, KDE System Monitor 0.08%, Mission Center 0.26%, Resources 0.12%, Windows 11 Task Manager about 0.6%.](docs/comparison.png)

Linux apps: middle value of five one-minute runs of each on the same PC (i7-12700KF, December 2026), with
the process list open, default settings, a window of the same size and helper programs included.
Jarvis was measured again with version 0.2.4, later the same day as the other apps.
Memory is PSS; CPU is the share of the whole processor. Jarvis was installed normally; as an AppImage
it uses 28 MB, because another process keeps the AppImage open.

\* **Only Windows 11 Task Manager was measured on different PCs. Everything else was measured on
the same PC.** The Windows numbers come from other people's tests, so they are only a rough guide: memory from
[Windows Latest](https://www.windowslatest.com/2026/12/28/i-tested-a-free-rust-rebuild-of-windows-11s-shell-and-it-ran-up-to-10x-faster-than-microsofts-from-task-manager-to-file-explorer-and-the-taskbar/),
CPU from the middle of the 0.4% to 0.8% in
[this benchmark](https://praveentechworld.com/blog/tmog-vs-process-explorer-vs-task-manager).

## Install

### 1. Install script (recommended)

    curl -fsSL https://raw.githubusercontent.com/duckaleuze/Jarvis/main/install.sh | sh

It downloads the latest release, checks it and installs it to `/usr/local`, so it asks for
your password. **To update, run the same command again.** To uninstall:

    curl -fsSL https://raw.githubusercontent.com/duckaleuze/Jarvis/main/install.sh | sh -s -- --remove

### 2. AppImage

Nothing to install, so it is also the one for read-only systems such as SteamOS. Get it from the
[latest release](https://github.com/duckaleuze/Jarvis/releases/latest), make it executable and run it.
It uses more memory: 28 MB instead of 13 MB.

### 3. Binary

Get `Jarvis-*.tar.gz` from the [latest release](https://github.com/duckaleuze/Jarvis/releases/latest),
unpack it and run `jarvis`. Keep `jarvis-helper` next to it; it is used for administrator readings.

### Which file?

`x86_64` is for normal PCs (Intel and AMD). `aarch64` is for 64-bit ARM, such as a Raspberry Pi 4
or 5 with a 64-bit system (**needs testing**, see below). Everything needs a distribution from 2022 or
later (glibc 2.35), with D-Bus, fontconfig and libX11, which desktops normally have. Wayland and X11 both work.

GitHub builds and signs the releases from the code here ([how](.github/workflows/release.yml)).
To check a file you downloaded: `gh attestation verify FILE --repo duckaleuze/Jarvis`

### ARM users: please help test

The ARM version passes automatic tests on an ARM server, but nobody has opened its
window on a real ARM device yet. If you run it, please [open an issue](https://github.com/duckaleuze/Jarvis/issues) and say whether it
works, even if everything is fine. Useful to include: your device, your distribution
and desktop, whether the window opens, and which readings are missing or wrong. The
processor name, temperatures and GPU usage are the most likely to be missing.

## Build

Building needs Rust 1.95 or newer, a C compiler, pkg-config and the D-Bus and X11 development files:

| | |
| --- | --- |
| Arch, CachyOS | `sudo pacman -S --needed git base-devel rust dbus libx11` |
| Debian 13, Ubuntu 24.04 | `sudo apt install git gcc pkg-config libdbus-1-dev libx11-dev libx11-xcb-dev rustup && rustup default stable` |
| Fedora | `sudo dnf install git gcc pkgconf dbus-devel libX11-devel cargo` |
| openSUSE Tumbleweed | `sudo zypper install git gcc pkg-config dbus-1-devel libX11-devel cargo` |

Then, in the source code:

    cargo run --release      try it without installing
    ./install.sh --build     build it and install that
    ./appimage.sh            make an AppImage (needs appimagetool)

## Where the numbers come from

| Reading | Source | Why |
|---|---|---|
| Process memory | `smaps_rollup` (PSS) | The kernel walks the page tables. Shared memory is divided between the processes using it, so totals add up. Large processes are walked less often, and changes in their size are applied in between. Private (USS) and resident (RSS) can be chosen instead. |
| Memory in use | total − available | Same as `free`. Can be switched to htop's formula. |
| Process CPU | the scheduler's per process clock | Nanoseconds rather than the 10 ms steps of `/proc/PID/stat`. |
| Total CPU | idle time | Tracked precisely; busy time is only sampled and misses short bursts. |
| Process disk use | `/proc/PID/io` | Real storage traffic. Totals inherited from finished children are taken out, otherwise a finished copy shows up again in its parent. |
| Process GPU use | DRM `fdinfo` | Per engine busy time from the driver. |
| App network use | eBPF counter per cgroup | Counts every TCP and UDP packet. Needs administrator readings. |

A value starting with `~` is an estimate: Linux does not let normal users read
the exact memory of other users' processes. **⋯ > Administrator readings**
starts a small helper through polkit that can. It ends with the program.
The installed version asks for your password only the first time, and only *reading* is
remembered: ending or changing a system process still asks. Settings > General turns that off.

`jarvis --dump` prints one reading as text, and `tests/accuracy.py` compares
the program against workloads whose true usage is known.

## Customizing

Right-click column titles to choose columns, drag them to reorder, drag their
edges to resize, double-click an edge to fit. **Settings** has themes (Catppuccin,
Tokyo Night, Dracula, Solarized, Rosé Pine, Gruvbox, Everforest, Kanagawa and Nord,
with their variants),
colors, fonts, row height, units, pages and their order, graph style and more.
The CPU and GPU graphs are red for AMD, green for NVIDIA and blue for Intel unless
you pick a color. Right-click graphs for per-core view and kernel times. Double-click a graph for a
graph-only window. Settings are in `~/.config/jarvis/jarvis.conf`.

The Processes page has two views: **Apps** puts all processes of a program in one
row, **All processes** lists every process on its own.

Keys: Ctrl+F search, Ctrl+G switch between apps and all processes, Del end task,
Ctrl+N run new task, Ctrl+, settings, F10 menu, F5 refresh, Ctrl+Tab next page.

## Limits

- NVIDIA's proprietary driver and Intel's `xe` driver have no GPU usage readings yet.
- Exact detection of which programs have windows needs KDE Plasma. Elsewhere,
  apps are recognised by how they were started.
- The network column shows an app's total, not each of its processes.

## How it was made

Jarvis was made with the help of AI. Its readings are checked against workloads whose
true usage is known (`tests/accuracy.py`), and the code is all here to read. If something
looks wrong, please [open an issue](https://github.com/duckaleuze/Jarvis/issues).

## License

[GPL-3.0-or-later](LICENSE). This program comes with no warranty.
