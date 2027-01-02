# Where the numbers come from

[Back to Jarvis](../README.md)

`jarvis --dump` prints one reading as text, and `tests/accuracy.py` compares
the program against workloads whose true usage is known.

## The source of each reading, and why

| Reading | Source | Why |
|---|---|---|
| Process memory | `smaps_rollup` (PSS) | The kernel walks the page tables. Shared memory is divided between the processes using it, so totals add up. Large processes are walked less often, and changes in their size are applied in between. Private (USS) and resident (RSS) can be chosen instead. |
| Memory in use | total − available | Same as `free`. Can be switched to htop's formula. |
| Process CPU | the scheduler's per process clock | Nanoseconds rather than the 10 ms steps of `/proc/PID/stat`. |
| Total CPU | idle time | Tracked precisely; busy time is only sampled and misses short bursts. |
| Process disk use | `/proc/PID/io` | Real storage traffic. Totals inherited from finished children are taken out, otherwise a finished copy shows up again in its parent. |
| Process GPU use | DRM `fdinfo` | Per engine busy time from the driver. |
| App network use | eBPF counter per cgroup | Counts every TCP and UDP packet. Needs administrator readings. |
