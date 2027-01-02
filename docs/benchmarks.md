# Compared to other task managers

[Back to Jarvis](../README.md)

![Speed in milliseconds, for KDE System Monitor, Mission Center, Resources and Jarvis. Opens: 659, 541, 377 and 108. Closes: 962, 6, 11 and 5. Switches page: 26, 66, 15 and 7. Searches: 19, 178, 174 and 8.](benchmark-speed.svg)

![In the same order. Shows a new program: 1.9, 1.5, 0.9 and 0.6 seconds. Notices one ended: 4.4, 1.4, 0.5 and 0.6 seconds. RAM: 126, 167, 93 and 13 MB. Video memory: 71, 26, 26 and 0 MB.](benchmark-updates-memory.svg)

![In the same order. CPU while open: 0.09, 0.24, 0.10 and 0.04%. CPU while minimized: 0.08, 0.19, 0.07 and 0.02%. CPU time to open: 0.53, 0.74, 0.35 and 0.08 seconds.](benchmark-cpu.svg)

\* Timed on the process counter of Resources instead of its list.

Jarvis needs little memory because its interface (egui) is drawn by the CPU, so no graphics driver is
loaded into the program.

## How this was measured

All measured on the same PC (i7-12700KF, January 2027) with default settings and windows of the same size:
Jarvis 0.2.4, Resources 51.0, Mission Center 1.2.0 and KDE System Monitor 6.8.4.

- **Times** are the middle value of repeated tries, 15 for opening and closing. "Opens" ends when the process list is ready,
  and so does the CPU time to open.
- **Memory and CPU use** are from two runs of each app with the process list open, helper programs included.
  Memory is PSS; CPU is the share of the whole processor.
- Jarvis was installed normally. As an AppImage it uses 28 MB, because another process keeps the AppImage open.
