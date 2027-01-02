# Help

[Back to Jarvis](../README.md)

Something wrong? [Open an issue](https://github.com/duckaleuze/Jarvis/issues) and say what happened, your
distribution and your desktop.

## Limits

- NVIDIA's proprietary driver and Intel's `xe` driver have no GPU usage readings yet.
- Exact detection of which programs have windows needs KDE Plasma. Elsewhere,
  apps are recognised by how they were started.
- The network column shows an app's total, not each of its processes.

## ARM users: please help test

The ARM version passes automatic tests on an ARM server, but nobody has opened its
window on a real ARM device yet. If you run it, please [open an issue](https://github.com/duckaleuze/Jarvis/issues) and say whether it
works, even if everything is fine. Useful to include: your device, your distribution
and desktop, whether the window opens, and which readings are missing or wrong. The
processor name, temperatures and GPU usage are the most likely to be missing.
