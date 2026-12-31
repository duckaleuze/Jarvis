#!/usr/bin/env python3
"""Checks `jarvis --dump` against workloads whose true usage is known.

Usage: tests/accuracy.py [path/to/jarvis]
"""
import mmap, multiprocessing, os, subprocess, sys, tempfile, time

mp = multiprocessing.get_context("fork")
BIN = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(__file__), "../target/release/jarvis")
NCPU = os.cpu_count()
MB = 1 << 20
bad = 0


def dump(secs=2):
    out = subprocess.run([BIN, "--dump", str(secs)], capture_output=True, text=True, check=True).stdout
    head, _, procs = out.split("\n\n")
    top = {}
    for l in head.splitlines():
        k, v = l.split(" ", 1)
        top.setdefault(k, v)
    rows = {}
    for l in procs.splitlines()[1:]:
        f = l.split("\t")
        rows[int(f[0])] = dict(cpu=float(f[1]), pss=int(f[2]) / 1024, uss=int(f[3]) / 1024, rss=int(f[4]) / 1024,
                               read=float(f[5]), write=float(f[6]))
    return top, rows


def check(what, got, want, tol):
    global bad
    ok = abs(got - want) <= tol
    bad += not ok
    print(f"{'ok  ' if ok else 'FAIL'} {what:<52} got {got:10.2f}  expected {want:10.2f}  (+/- {tol:g})")


def spawn(f, *a):
    p = mp.Process(target=f, args=a, daemon=True)
    p.start()
    return p


def burn(duty):
    while True:
        t = time.perf_counter()
        while time.perf_counter() - t < 0.05 * duty:
            pass
        if duty < 1:
            time.sleep(max(0, 0.05 - (time.perf_counter() - t)))


def private(n):
    m = mmap.mmap(-1, n, flags=mmap.MAP_PRIVATE | mmap.MAP_ANONYMOUS)
    for i in range(0, n, 4096):
        m[i] = 1
    time.sleep(999)


def shared_child(m, n):
    s = 0
    for i in range(0, n, 4096):
        s += m[i]
    time.sleep(999)


def writer(path, rate):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_DIRECT, 0o600)
    buf = mmap.mmap(-1, MB)
    t, n = time.monotonic(), 0
    while True:
        os.pwrite(fd, buf, (n % 64) * MB)
        n += 1
        time.sleep(max(0, t + n / rate - time.monotonic()))


def nested_writer(path, rate, secs, depth):
    # A writer that ends while being watched, below several waiting parents.
    if depth:
        c = mp.Process(target=nested_writer, args=(path, rate, secs, depth - 1))
        c.start()
        c.join()
        time.sleep(99 if depth == 3 else 0)
        return
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_DIRECT, 0o600)
    buf = mmap.mmap(-1, MB)
    t = time.monotonic()
    for n in range(int(rate * secs)):
        os.pwrite(fd, buf, (n % 64) * MB)
        time.sleep(max(0, t + n / rate - time.monotonic()))


def stop(ps):
    for p in ps:
        p.kill()
        p.join()


base, _ = dump()
idle = float(base["cpu_total"].split("%")[0])

ps = [spawn(burn, 1) for _ in range(4)]
time.sleep(0.5)
# Ground truth: the kernel's own nanosecond accounting of the main thread.
rt = lambda p: int(open(f"/proc/{p.pid}/schedstat").read().split()[0])
a, t0 = [rt(p) for p in ps], time.monotonic()
top, rows = dump()
dt = time.monotonic() - t0
for p, x in zip(ps, a):
    check("CPU of one busy process (% of a core)", rows[p.pid]["cpu"], (rt(p) - x) / dt / 1e7, 1.0)
check("whole CPU with 4 busy processes (%)", float(top["cpu_total"].split("%")[0]), 400 / NCPU + idle, 1.5)
stop(ps)

p = spawn(burn, 0.3)
time.sleep(0.5)
a, t0 = rt(p), time.monotonic()
_, rows = dump()
check("CPU of a 30% duty process", rows[p.pid]["cpu"], (rt(p) - a) / (time.monotonic() - t0) / 1e7, 1.5)
stop([p])

base, _ = dump(0.5)
p = spawn(private, 600 * MB)
time.sleep(1.5)
top, rows = dump(0.5)
check("private memory of a 600 MB process (MB)", rows[p.pid]["uss"], 600, 15)
grow = lambda k: float(top[k].split()[0]) - float(base[k].split()[0])
check("growth of memory in use (MB)", grow("mem_in_use_mb"), 605, 60)
stop([p])

N = 300 * MB
m = mmap.mmap(-1, N)
for i in range(0, N, 4096):
    m[i] = 1
ps = [spawn(shared_child, m, N) for _ in range(3)]
time.sleep(1.5)
_, rows = dump(0.5)
ids = [os.getpid()] + [p.pid for p in ps]
check("300 MB shared by 4 processes, summed (MB)", sum(rows[i]["pss"] for i in ids), 300, 40)
print(f"     the same processes by plain RSS, as many monitors do: {sum(rows[i]['rss'] for i in ids):.0f} MB")
stop(ps)
m.close()

with tempfile.NamedTemporaryFile(dir=os.path.expanduser("~/.cache")) as f:
    p = spawn(writer, f.name, 40)
    time.sleep(1)
    w0, t0 = int(open(f"/proc/{p.pid}/io").read().split("write_bytes: ")[1].split()[0]), time.monotonic()
    _, rows = dump(3)
    w1, dt = int(open(f"/proc/{p.pid}/io").read().split("write_bytes: ")[1].split()[0]), time.monotonic() - t0
    check("process writing 40 MB/s to disk (MB/s)", rows[p.pid]["write"] / MB, (w1 - w0) / dt / MB, 2)
    check("the same against the intended rate (MB/s)", rows[p.pid]["write"] / MB, 40, 3)
    stop([p])

with tempfile.NamedTemporaryFile(dir=os.path.expanduser("~/.cache")) as f:
    p = mp.Process(target=nested_writer, args=(f.name, 100, 3, 3))
    p.start()
    time.sleep(1.5)
    before = {i for i in os.listdir("/proc") if i.isdigit()}
    dev = lambda: sum(int(l.split()[9]) * 512 for l in open("/proc/diskstats") if os.path.exists(f"/sys/block/{l.split()[2]}/device"))
    a = dev()
    _, rows = dump(3)
    wrote = (dev() - a) / MB
    total = sum(r["write"] for i, r in rows.items() if r["write"] > 0) * 3 / MB
    # 300 MB were written in all, about half before the reading started.
    check("I/O of a finished job is not counted again (MB)", total, wrote, 25)
    stop([p])

free = dict(zip(*[l.split()[-6:] if i == 0 else l.split()[1:] for i, l in enumerate(
    subprocess.run(["free", "-k"], capture_output=True, text=True, env={"LC_ALL": "C"}).stdout.splitlines()[:2])]))
top, _ = dump(0.2)
check("memory in use compared with `free` (MB)", float(top["mem_in_use_mb"].split()[0]), int(free["used"]) / 1024, 40)
print("\nall good" if not bad else f"\n{bad} checks failed")
sys.exit(bool(bad))
