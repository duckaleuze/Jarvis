<div align="center">

<img src="assets/icon-papirus.svg" width="128" alt="">

# Jarvis

**A tiny, fast and accurate task manager for Linux.**

<a href="#install"><img src="docs/button-install.svg" height="44" alt="Install"></a>&nbsp;
<a href="docs/install.md#other-ways-to-get-it"><img src="docs/button-appimage.svg" height="44" alt="AppImage"></a>&nbsp;
<a href="https://www.youtube.com/watch?v=vBqcR4HlY1A"><img src="docs/button-video.svg" height="44" alt="Watch the video"></a>

<br>

<p><img src="docs/processes.png" alt="Processes page, with the processor, memory, disk and graphics use of each app"></p>

</div>

## What you get

<table>
<tr>
<td width="50%" align="center"><img src="docs/performance.png" alt="Performance page, with a graph of the processor"><br><b>See what is going on</b><br>Processor, memory, disks, network and graphics</td>
<td width="50%" align="center"><img src="docs/settings.png" alt="Settings window"><br><b>Set it up your way</b><br>Columns, units, fonts, graphs and pages</td>
</tr>
<tr>
<td width="50%" align="center"><img src="docs/themes.png" alt="Catppuccin Mocha, Gruvbox Dark, Rosé Pine Dawn and Tokyo Night"><br><b>Make it yours</b><br>22 themes and any accent color</td>
<td width="50%" align="center"><a href="https://www.youtube.com/watch?v=vBqcR4HlY1A"><img src="docs/video.webp" alt="Faster than a potato"></a><br><b>Faster than a potato</b><br>Watch the video (1:12)</td>
</tr>
</table>

Also: startup apps, services, users, app history, a compact view and [keyboard shortcuts](docs/usage.md#keys).

## Light on your computer

<img src="docs/compare.svg" alt="Memory: Jarvis 13 MB, Resources 93, Mission Center 167, KDE System Monitor 126. Time to open: 108, 377, 541 and 659 milliseconds. Processor use while open: 0.04, 0.10, 0.24 and 0.09 percent.">

Jarvis is written in Rust, and the download is about 4 MB.
[All the numbers, and how they were measured](docs/benchmarks.md)

It's accurate too: the readings are tested against programs whose real use is known.
[Where the numbers come from](docs/accuracy.md)

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/duckaleuze/Jarvis/main/install.sh | sh
```

Run it again to update. There's also an [AppImage and a plain program](docs/install.md#other-ways-to-get-it), and
[how to uninstall](docs/install.md).

It works on distributions from 2022 or later, on Wayland and X11, and has its own build for
[Alpine Linux](docs/install.md#which-file-and-what-it-needs). The ARM version is new, so please
[say whether it works for you](docs/help.md#arm-users-please-help-test).

---

<div align="center">

[Using Jarvis](docs/usage.md) · [Help and limits](docs/help.md) · [Build](docs/build.md) · [Releases](https://github.com/duckaleuze/Jarvis/releases)

Made with the help of AI. Free software under the [GPL-3.0-or-later](LICENSE), with no warranty.

[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/jarvis/)

</div>
