# Using Jarvis

[Back to Jarvis](../README.md)

## Processes

- **Apps** puts all processes of a program in one row. **All processes** lists every process on its own.
- Right-click column titles to choose columns, drag them to reorder, drag their edges to resize, and
  double-click an edge to fit.

## Graphs

- Right-click a graph for the per-core view and kernel times.
- Double-click a graph for a graph-only window.
- The CPU and GPU graphs are red for AMD, green for NVIDIA and blue for Intel unless you pick a color.

## Settings

- **Themes:** Catppuccin, Tokyo Night, Dracula, Solarized, Rosé Pine, Gruvbox, Everforest, Kanagawa and Nord,
  with their variants.
- **Also:** colors, fonts, row height, units, pages and their order, graph style and more.
- They are saved in `~/.config/jarvis/jarvis.conf`.

## Keys

| Key | Action |
| --- | --- |
| Ctrl+F | Search |
| Ctrl+G | Switch between apps and all processes |
| Del | End task |
| Ctrl+N | Run new task |
| Ctrl+Tab | Next page |
| F5 | Refresh |
| F10 | Menu |
| Ctrl+, | Settings |

## Administrator readings

A value starting with `~` is an estimate: Linux does not let normal users read
the exact memory of other users' processes. **⋯ > Administrator readings**
starts a small helper through polkit that can. It ends with the program.
The installed version asks for your password only the first time, and only *reading* is
remembered: ending or changing a system process still asks. Settings > General turns that off.
