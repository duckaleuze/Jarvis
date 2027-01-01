//! Low level /proc readers shared by the main program and the root helper.

use std::ffi::CString;

pub const ENGINES: usize = 6;
pub const ENGINE_NAMES: [&str; ENGINES] = ["3D", "Compute", "Copy", "Video Decode", "Video Encode", "JPEG"];

/// Monotonic clock in nanoseconds (does not advance during suspend).
pub fn now_ns() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

/// CPU time consumed by a whole process, in nanoseconds, straight from the
/// scheduler. Unlike utime/stime in /proc/PID/stat this is not rounded to
/// 10 ms, it is readable for every user's processes, and it includes threads
/// that have already exited.
pub fn cpu_clock_ns(pid: i32) -> Option<u64> {
    const CPUCLOCK_SCHED: i32 = 2;
    let id = ((!pid) << 3) | CPUCLOCK_SCHED;
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    if unsafe { libc::clock_gettime(id, &mut t) } == 0 {
        Some(t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64)
    } else {
        None
    }
}

fn errno() -> i32 {
    unsafe { *libc::__errno_location() }
}

/// Read a whole file into `buf`, reusing its allocation.
pub fn slurp<'a>(path: &str, buf: &'a mut Vec<u8>) -> Result<&'a [u8], i32> {
    let c = CString::new(path).map_err(|_| libc::EINVAL)?;
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(errno());
    }
    buf.clear();
    let res = loop {
        if buf.capacity() - buf.len() < 2048 {
            buf.reserve(8192);
        }
        let n = unsafe {
            libc::read(fd, buf.as_mut_ptr().add(buf.len()) as *mut libc::c_void, buf.capacity() - buf.len())
        };
        if n < 0 {
            let e = errno();
            if e == libc::EINTR {
                continue;
            }
            break Err(e);
        }
        if n == 0 {
            break Ok(());
        }
        unsafe { buf.set_len(buf.len() + n as usize) };
    };
    unsafe { libc::close(fd) };
    res.map(|_| buf.as_slice())
}

pub fn read_str(path: &str) -> Option<String> {
    let mut b = Vec::new();
    let s = slurp(path, &mut b).ok()?;
    Some(String::from_utf8_lossy(s).trim().to_string())
}

pub fn read_u64(path: &str) -> Option<u64> {
    read_str(path)?.parse().ok()
}

pub fn num(b: &[u8]) -> u64 {
    let mut v = 0u64;
    let mut seen = false;
    for &c in b {
        if c.is_ascii_digit() {
            v = v.wrapping_mul(10).wrapping_add((c - b'0') as u64);
            seen = true;
        } else if seen {
            break;
        }
    }
    v
}

pub fn readlink(path: &str) -> Option<String> {
    std::fs::read_link(path).ok().map(|p| p.to_string_lossy().into_owned())
}

pub struct Stat {
    pub comm: String,
    pub state: u8,
    pub ppid: i32,
    pub flags: u64,
    pub nice: i32,
    pub threads: u32,
    pub start: u64,
    pub rss_pages: u64,
    /// Page faults that needed no disk, such as the first write to shared memory.
    pub faults: u64,
}

pub fn stat(pid: i32, buf: &mut Vec<u8>) -> Option<Stat> {
    let s = slurp(&format!("/proc/{pid}/stat"), buf).ok()?;
    let a = s.iter().position(|&c| c == b'(')?;
    let b = s.iter().rposition(|&c| c == b')')?;
    let comm = String::from_utf8_lossy(&s[a + 1..b]).into_owned();
    let mut st = Stat { comm, state: b'?', ppid: 0, flags: 0, nice: 0, threads: 0, start: 0, rss_pages: 0, faults: 0 };
    for (i, f) in s[b + 1..].split(|&c| c == b' ').filter(|f| !f.is_empty()).enumerate() {
        match i {
            0 => st.state = f[0],
            1 => st.ppid = num(f) as i32,
            6 => st.flags = num(f),
            7 => st.faults = num(f),
            16 => st.nice = num(f) as i32 * if f[0] == b'-' { -1 } else { 1 },
            17 => st.threads = num(f) as u32,
            19 => st.start = num(f),
            21 => {
                st.rss_pages = num(f);
                break;
            }
            _ => {}
        }
    }
    Some(st)
}

/// Memory of one process in bytes.
#[derive(Clone, Copy, Default, Debug)]
pub struct Mem {
    /// Proportional: shared pages divided by the number of processes sharing them.
    pub pss: u64,
    /// Private: memory that would be freed if the process ended.
    pub uss: u64,
    /// Resident: every page mapped, shared pages counted in full.
    pub rss: u64,
    pub swap: u64,
}

/// Exact figures obtained by the kernel walking the page tables.
pub fn smaps(pid: i32, buf: &mut Vec<u8>) -> Result<Mem, i32> {
    let s = slurp(&format!("/proc/{pid}/smaps_rollup"), buf)?;
    let mut m = Mem::default();
    let mut swap = 0;
    let mut swap_pss = None;
    for l in s.split(|&c| c == b'\n') {
        let Some(p) = l.iter().position(|&c| c == b':') else { continue };
        let v = || num(&l[p..]) * 1024;
        match &l[..p] {
            b"Rss" => m.rss = v(),
            b"Pss" => m.pss = v(),
            b"Private_Clean" | b"Private_Dirty" | b"Private_Hugetlb" => m.uss += v(),
            b"Swap" => swap = v(),
            b"SwapPss" => swap_pss = Some(v()),
            _ => {}
        }
    }
    m.swap = swap_pss.unwrap_or(swap);
    Ok(m)
}

/// Exact memory of one process, without walking its page tables every time.
///
/// That walk takes milliseconds for a browser, while the resident size comes
/// for free with `stat`. Memory that appears or goes away is nearly always
/// private, so between two walks the last result is moved by that difference.
#[derive(Default)]
pub struct MemTrack {
    start: u64,
    mem: Mem,
    rss: u64,
    at: u64,
    cost: u64,
    /// A relative that may share this memory has started or ended.
    pub doubt: bool,
    /// The last walk found something the size did not tell.
    pub surprise: bool,
    faults: u64,
}

impl MemTrack {
    /// `rest` is how long a result lasts, in seconds, when nothing changes.
    pub fn read(&mut self, pid: i32, st: &Stat, now: u64, rest: u64, buf: &mut Vec<u8>) -> Result<Mem, i32> {
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096);
        let moved = (st.rss_pages as i64 - self.rss as i64) * page;
        // Even with no difference, it may have been swapped or shared.
        const SECOND: u64 = 1_000_000_000;
        let faults = st.faults.saturating_sub(self.faults) * page as u64;
        let wait = if moved == 0 && (self.doubt || faults * 16 > self.mem.rss) {
            self.cost * 1000
        } else if moved == 0 {
            (rest + pid as u64 % 8) * SECOND
        } else if moved.unsigned_abs() * 16 > self.mem.rss {
            self.cost * 100
        } else {
            (self.cost * 2000).min(30 * SECOND)
        };
        if self.at == 0 || self.start != st.start || now - self.at > wait {
            let t = now_ns();
            let mem = smaps(pid, buf)?;
            *self = Self {
                start: st.start,
                surprise: self.at != 0 && (self.mem.pss as i64 + moved).abs_diff(mem.pss as i64) > 1 << 20,
                mem,
                rss: st.rss_pages,
                faults: st.faults,
                at: now,
                cost: now_ns() - t,
                doubt: false,
            };
        }
        let moved = (st.rss_pages as i64 - self.rss as i64) * page;
        let adj = |v: u64| (v as i64 + moved).max(0) as u64;
        Ok(Mem { pss: adj(self.mem.pss), uss: adj(self.mem.uss), rss: adj(self.mem.rss), swap: self.mem.swap })
    }
}

/// World readable approximation for processes whose smaps we may not read.
/// Anonymous memory only, so shared libraries are never counted twice.
pub fn status_mem(pid: i32, buf: &mut Vec<u8>) -> Option<Mem> {
    let s = slurp(&format!("/proc/{pid}/status"), buf).ok()?;
    let mut m = Mem::default();
    for l in s.split(|&c| c == b'\n') {
        if l.starts_with(b"VmRSS:") {
            m.rss = num(l) * 1024;
        } else if l.starts_with(b"RssAnon:") {
            m.uss = num(l) * 1024;
            m.pss = m.uss;
        } else if l.starts_with(b"VmSwap:") {
            m.swap = num(l) * 1024;
            break;
        }
    }
    Some(m)
}

/// Bytes really read from / written to storage (not page cache hits).
pub fn io(pid: i32, buf: &mut Vec<u8>) -> Result<(u64, u64), i32> {
    let s = slurp(&format!("/proc/{pid}/io"), buf)?;
    let (mut r, mut w) = (0, 0);
    for l in s.split(|&c| c == b'\n') {
        if l.starts_with(b"read_bytes:") {
            r = num(l);
        } else if l.starts_with(b"write_bytes:") {
            w = num(l);
        }
    }
    Ok((r, w))
}

#[derive(Clone, Default, Debug)]
pub struct GpuClient {
    pub id: u64,
    pub eng: [u64; ENGINES],
    pub vram: u64,
    pub gtt: u64,
}

#[derive(Default)]
pub struct GpuFds {
    fds: Vec<u32>,
    scanned: u64,
}

fn engine_index(name: &[u8]) -> Option<usize> {
    let has = |s: &[u8]| name.starts_with(s);
    Some(if has(b"gfx") || has(b"render") || has(b"gpu") {
        0
    } else if has(b"compute") {
        1
    } else if has(b"dma") || has(b"copy") {
        2
    } else if has(b"enc") || has(b"video-enhance") {
        4
    } else if has(b"dec") || has(b"video") {
        3
    } else if has(b"jpeg") {
        5
    } else {
        return None;
    })
}

fn size_field(l: &[u8]) -> u64 {
    let n = num(l);
    if l.ends_with(b"KiB") {
        n << 10
    } else if l.ends_with(b"MiB") {
        n << 20
    } else {
        n
    }
}

fn hash(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf29ce484222325, |h, &c| (h ^ c as u64).wrapping_mul(0x100000001b3))
}

/// GPU usage of a process from the DRM fdinfo interface. The descriptor list
/// is rescanned every few seconds; the counters are read every time.
pub fn gpu(pid: i32, st: &mut GpuFds, now: u64, buf: &mut Vec<u8>) -> Vec<GpuClient> {
    let period = 4_000_000_000 + (pid as u64 % 16) * 125_000_000;
    if st.scanned == 0 || now - st.scanned > period {
        st.scanned = now;
        st.fds.clear();
        if let Ok(rd) = std::fs::read_dir(format!("/proc/{pid}/fd")) {
            for e in rd.flatten() {
                if let Ok(t) = std::fs::read_link(e.path()) {
                    if t.as_os_str().as_encoded_bytes().starts_with(b"/dev/dri/") {
                        if let Some(n) = e.file_name().to_str().and_then(|s| s.parse().ok()) {
                            st.fds.push(n);
                        }
                    }
                }
            }
        }
    }
    let mut out: Vec<GpuClient> = Vec::new();
    st.fds.retain(|fd| {
        let Ok(s) = slurp(&format!("/proc/{pid}/fdinfo/{fd}"), buf) else { return false };
        let mut c = GpuClient::default();
        let (mut dev, mut id) = (0, None);
        let (mut res_v, mut res_g, mut old_v, mut old_g) = (None, None, 0, 0);
        for l in s.split(|&c| c == b'\n') {
            let Some(p) = l.iter().position(|&c| c == b':') else { continue };
            let (k, v) = (&l[..p], &l[p + 1..]);
            if !k.starts_with(b"drm-") {
                continue;
            }
            let k = &k[4..];
            if k == b"pdev" {
                dev = hash(v);
            } else if k == b"client-id" {
                id = Some(num(v));
            } else if let Some(e) = k.strip_prefix(b"engine-") {
                if !e.starts_with(b"capacity") {
                    if let Some(i) = engine_index(e) {
                        c.eng[i] += num(v);
                    }
                }
            } else if let Some(r) = k.strip_prefix(b"resident-") {
                if r.starts_with(b"vram") || r.starts_with(b"local") {
                    *res_v.get_or_insert(0) += size_field(v);
                } else if r.starts_with(b"gtt") || r.starts_with(b"system") {
                    *res_g.get_or_insert(0) += size_field(v);
                }
            } else if k == b"memory-vram" {
                old_v = size_field(v);
            } else if k == b"memory-gtt" {
                old_g = size_field(v);
            }
        }
        let Some(id) = id else { return false };
        c.id = dev ^ id.wrapping_mul(0x9e3779b97f4a7c15);
        c.vram = res_v.unwrap_or(old_v);
        c.gtt = res_g.unwrap_or(old_g);
        // Several descriptors can refer to one client; keep only the first.
        if out.iter().any(|o| o.id == c.id) {
            return false;
        }
        out.push(c);
        true
    });
    out
}

/// Signal a process only if it is still the one the user saw: the pidfd pins
/// the process and the start time check rules out a recycled PID.
pub fn signal(pid: i32, start: u64, sig: i32) -> i32 {
    unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_open, pid, 0) as i32;
        if fd < 0 {
            return errno();
        }
        let mut b = Vec::new();
        let r = match stat(pid, &mut b) {
            Some(s) if s.start == start => {
                if libc::syscall(libc::SYS_pidfd_send_signal, fd, sig, 0usize, 0) == 0 {
                    0
                } else {
                    errno()
                }
            }
            _ => libc::ESRCH,
        };
        libc::close(fd);
        r
    }
}

fn tasks(pid: i32) -> Vec<i32> {
    std::fs::read_dir(format!("/proc/{pid}/task"))
        .map(|d| d.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect())
        .unwrap_or_default()
}

fn same(pid: i32, start: u64) -> bool {
    stat(pid, &mut Vec::new()).is_some_and(|s| s.start == start)
}

/// Linux priorities are per thread, so apply them to all of them.
pub fn set_nice(pid: i32, start: u64, nice: i32) -> i32 {
    if !same(pid, start) {
        return libc::ESRCH;
    }
    let mut r = 0;
    for t in tasks(pid) {
        if unsafe { libc::setpriority(libc::PRIO_PROCESS, t as libc::id_t, nice) } != 0 {
            let e = errno();
            if e != libc::ESRCH {
                r = e;
            }
        }
    }
    r
}

pub fn set_affinity(pid: i32, start: u64, cpus: &[usize]) -> i32 {
    if !same(pid, start) {
        return libc::ESRCH;
    }
    let mut r = 0;
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        for &c in cpus.iter().filter(|&&c| c < libc::CPU_SETSIZE as usize) {
            libc::CPU_SET(c, &mut set);
        }
        for t in tasks(pid) {
            if libc::sched_setaffinity(t, std::mem::size_of_val(&set), &set) != 0 {
                let e = errno();
                if e != libc::ESRCH {
                    r = e;
                }
            }
        }
    }
    r
}

pub fn get_affinity(pid: i32) -> Vec<usize> {
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(pid, std::mem::size_of_val(&set), &mut set) != 0 {
            return Vec::new();
        }
        (0..libc::CPU_SETSIZE as usize).filter(|&c| libc::CPU_ISSET(c, &set)).collect()
    }
}
