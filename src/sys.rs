//! Machine wide readings: CPU, memory, disks, network adapters and GPUs.

use crate::procfs::{now_ns, num, read_str, read_u64, readlink, slurp};
use std::collections::{BTreeSet, HashMap};
use std::fs;

#[derive(Clone, Default)]
pub struct Cpu {
    /// Fraction of time spent not idle, 0..1.
    pub total: f32,
    pub kernel: f32,
    pub cores: Vec<(f32, f32)>,
    pub mhz: f32,
    pub temp: Option<f32>,
    pub threads: u32,
    pub files: u64,
    pub uptime: u64,
}

/// All values in bytes.
#[derive(Clone, Default)]
pub struct Memory {
    pub total: u64,
    pub free: u64,
    pub available: u64,
    pub cached: u64,
    pub dirty: u64,
    pub anon: u64,
    pub shmem: u64,
    pub slab_rec: u64,
    pub slab_unrec: u64,
    pub kernel: u64,
    pub gpu: u64,
    pub committed: u64,
    pub commit_limit: u64,
    pub swap_total: u64,
    pub swap_free: u64,
    /// RAM taken by compressed swap, and what it would be uncompressed.
    pub zram_used: u64,
    pub zram_data: u64,
}

impl Memory {
    /// Memory that cannot be handed to a new program. `kernel_def` follows the
    /// kernel's own MemAvailable estimate (same as `free`); the alternative
    /// subtracts all page cache (same as htop).
    pub fn in_use(&self, kernel_def: bool) -> u64 {
        if kernel_def {
            self.total.saturating_sub(self.available)
        } else {
            self.total.saturating_sub(self.free + self.cached + self.slab_rec).saturating_add(self.shmem).min(self.total)
        }
    }
}

#[derive(Clone, Default)]
pub struct Disk {
    pub name: String,
    pub model: String,
    pub kind: &'static str,
    pub virt: bool,
    pub mounts: Vec<String>,
    pub capacity: u64,
    pub formatted: u64,
    pub fs_used: u64,
    pub system: bool,
    pub swap: bool,
    pub active: f32,
    pub read: f32,
    pub write: f32,
    pub resp_ms: f32,
    pub temp: Option<f32>,
}

#[derive(Clone, Default)]
pub struct Net {
    pub name: String,
    pub wifi: bool,
    pub virt: bool,
    pub up: bool,
    pub driver: String,
    pub speed_mbit: u64,
    pub signal: Option<i32>,
    pub ipv4: String,
    pub ipv6: String,
    pub rx: f32,
    pub tx: f32,
    pub rx_total: u64,
    pub tx_total: u64,
}

#[derive(Clone, Default)]
pub struct Gpu {
    /// PCI vendor number.
    pub vendor: u16,
    pub name: String,
    pub driver: String,
    /// None when the driver has no counter; per process totals are used then.
    pub busy: Option<f32>,
    pub vram_used: u64,
    pub vram_total: u64,
    pub gtt_used: u64,
    pub gtt_total: u64,
    pub temp: Option<f32>,
    pub watts: Option<f32>,
    pub mhz: Option<f32>,
    pub link: String,
}

#[derive(Clone, Default)]
pub struct Sys {
    pub cpu: Cpu,
    pub mem: Memory,
    pub disks: Vec<Disk>,
    pub nets: Vec<Net>,
    pub gpus: Vec<Gpu>,
}

/// Facts that do not change while running.
#[derive(Default)]
pub struct Hardware {
    pub cpu_name: String,
    pub base_mhz: f32,
    pub sockets: usize,
    pub cores: usize,
    pub logical: usize,
    pub virt: &'static str,
    pub l1: u64,
    pub l2: u64,
    pub l3: u64,
    pub mem_speed: u64,
    pub mem_type: String,
    pub mem_form: String,
    pub mem_slots: usize,
    pub mem_slots_used: usize,
    pub mem_installed: u64,
}

impl Hardware {
    pub fn read() -> Self {
        let mut h = Hardware::default();
        let info = read_str("/proc/cpuinfo").unwrap_or_default();
        let field = |k: &str| {
            info.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_once(':')).map(|x| x.1.trim().to_string())
        };
        h.cpu_name = field("model name").or_else(|| field("Model")).unwrap_or_else(|| "Processor".into());
        let flags = field("flags").unwrap_or_default();
        let hv = flags.split(' ').any(|f| f == "hypervisor");
        h.virt = if std::path::Path::new("/dev/kvm").exists() {
            "Enabled"
        } else if flags.split(' ').any(|f| f == "vmx" || f == "svm") {
            "Disabled"
        } else if hv {
            "Virtual machine"
        } else {
            "Not available"
        };
        let mut cores = BTreeSet::new();
        let mut socks = BTreeSet::new();
        let mut caches = BTreeSet::new();
        for c in 0..4096 {
            let d = format!("/sys/devices/system/cpu/cpu{c}");
            if fs::metadata(&d).is_err() {
                break;
            }
            let Some(p) = read_str(&format!("{d}/topology/physical_package_id")) else { continue };
            h.logical += 1;
            cores.insert((p.clone(), read_str(&format!("{d}/topology/core_id"))));
            socks.insert(p);
            for i in 0..8 {
                let i = format!("{d}/cache/index{i}");
                let (Some(l), Some(t), Some(s), Some(m)) = (
                    read_u64(&format!("{i}/level")),
                    read_str(&format!("{i}/type")),
                    read_str(&format!("{i}/size")),
                    read_str(&format!("{i}/shared_cpu_list")),
                ) else {
                    break;
                };
                if caches.insert((l, t, m)) {
                    let b = num(s.as_bytes()) * if s.ends_with('M') { 1 << 20 } else { 1 << 10 };
                    match l {
                        1 => h.l1 += b,
                        2 => h.l2 += b,
                        3 => h.l3 += b,
                        _ => {}
                    }
                }
            }
        }
        h.cores = cores.len().max(1);
        h.sockets = socks.len().max(1);
        h.logical = h.logical.max(1);
        let f = "/sys/devices/system/cpu/cpu0/cpufreq/";
        h.base_mhz = read_u64(&format!("{f}base_frequency"))
            .or_else(|| read_u64("/sys/devices/system/cpu/cpu0/acpi_cppc/nominal_freq").map(|m| m * 1000))
            .or_else(|| read_u64(&format!("{f}cpuinfo_max_freq")))
            .unwrap_or(0) as f32
            / 1000.0;

        // udev publishes the DMI memory table, so no root access is needed.
        let mut sizes: HashMap<String, u64> = HashMap::new();
        for l in read_str("/run/udev/data/+dmi:id").unwrap_or_default().lines() {
            let Some((k, v)) = l.strip_prefix("E:MEMORY_").and_then(|l| l.split_once('=')) else { continue };
            if k == "ARRAY_NUM_DEVICES" {
                h.mem_slots = v.parse().unwrap_or(0);
            }
            let Some((slot, k)) = k.strip_prefix("DEVICE_").and_then(|k| k.split_once('_')) else { continue };
            let e = sizes.entry(slot.to_string()).or_default();
            match k {
                "SIZE" => *e = v.parse().unwrap_or(0),
                "CONFIGURED_SPEED_MTS" => h.mem_speed = h.mem_speed.max(v.parse().unwrap_or(0)),
                "TYPE" if v != "Unknown" => h.mem_type = v.into(),
                "FORM_FACTOR" if v != "Unknown" => h.mem_form = v.into(),
                _ => {}
            }
        }
        h.mem_slots = h.mem_slots.max(sizes.len());
        h.mem_slots_used = sizes.values().filter(|&&s| s > 0).count();
        h.mem_installed = sizes.values().sum();
        h
    }
}

struct DiskInfo {
    fixed: Disk,
    temp: Option<String>,
}

struct GpuInfo {
    dir: String,
    fixed: Gpu,
    temp: Option<String>,
    power: Option<String>,
    clock: Option<String>,
}

pub struct Reader {
    buf: Vec<u8>,
    tick: u64,
    cpu_t: u64,
    cpu_last: Vec<[u64; 3]>, // idle, kernel, steal in clock ticks; first entry is the total
    cpu_temp: Option<String>,
    disks: Vec<DiskInfo>,
    disk_names: Vec<String>,
    disk_last: HashMap<String, (u64, [u64; 7])>,
    nets: Vec<Net>,
    net_last: HashMap<String, (u64, u64, u64)>,
    gpus: Vec<GpuInfo>,
    zrams: Vec<String>,
}

fn hwmon(want: &[&str]) -> Option<String> {
    for name in want {
        for e in fs::read_dir("/sys/class/hwmon").ok()?.flatten() {
            let d = e.path().to_string_lossy().into_owned();
            if read_str(&format!("{d}/name")).as_deref() == Some(name) {
                let p = format!("{d}/temp1_input");
                if read_u64(&p).is_some() {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn hwmon_under(dir: &str) -> Option<String> {
    let first = |d: String| {
        fs::read_dir(d).ok()?.flatten().map(|e| e.path()).find(|p| {
            p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("hwmon")) && p.join("name").exists()
        })
    };
    first(format!("{dir}/hwmon")).or_else(|| first(dir.to_string())).map(|p| p.to_string_lossy().into_owned())
}

fn milli(p: &Option<String>) -> Option<f32> {
    read_u64(p.as_deref()?).map(|v| v as f32 / 1000.0)
}

/// Physical disks that a block device such as "dm-0" or "sda2" lives on.
fn base_disks(dev: &str, depth: u8) -> Vec<String> {
    let d = format!("/sys/class/block/{dev}");
    let slaves: Vec<String> = fs::read_dir(format!("{d}/slaves"))
        .map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    if !slaves.is_empty() && depth < 8 {
        return slaves.iter().flat_map(|s| base_disks(s, depth + 1)).collect();
    }
    if fs::metadata(format!("{d}/partition")).is_ok() {
        if let Some(p) = readlink(&d).and_then(|l| l.rsplit('/').nth(1).map(String::from)) {
            return vec![p];
        }
    }
    vec![dev.to_string()]
}

fn dev_name(path: &str) -> Option<String> {
    Some(fs::canonicalize(path).ok()?.file_name()?.to_string_lossy().into_owned())
}

fn unescape_mount(s: &str) -> String {
    s.replace("\\040", " ").replace("\\011", "\t").replace("\\134", "\\")
}

fn statvfs(path: &str) -> (u64, u64) {
    let Ok(c) = std::ffi::CString::new(path) else { return (0, 0) };
    unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c.as_ptr(), &mut s) != 0 {
            return (0, 0);
        }
        let b = s.f_frsize as u64;
        (s.f_blocks as u64 * b, (s.f_blocks - s.f_bfree) as u64 * b)
    }
}

pub const INTEL: u16 = 0x8086;
pub const AMD: u16 = 0x1002;
pub const NVIDIA: u16 = 0x10de;

/// Who made the processor, as the PCI number of the same company.
pub fn cpu_vendor() -> u16 {
    static V: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        let info = read_str("/proc/cpuinfo").unwrap_or_default();
        let id = info.lines().find(|l| l.starts_with("vendor_id")).and_then(|l| l.split_once(':')).map_or("", |x| x.1.trim());
        match id {
            "GenuineIntel" => INTEL,
            "AuthenticAMD" => AMD,
            _ => 0,
        }
    })
}

fn pci_name(vendor: &str, device: &str, rev: &str) -> Option<String> {
    let v = vendor.trim_start_matches("0x");
    let d = device.trim_start_matches("0x");
    if v == "1002" {
        let want = (d.to_uppercase(), rev.trim_start_matches("0x").to_uppercase());
        for l in read_str("/usr/share/libdrm/amdgpu.ids").unwrap_or_default().lines() {
            let mut f = l.split(',').map(|x| x.trim());
            if (f.next(), f.next()) == (Some(&want.0), Some(&want.1)) {
                return f.next().map(String::from);
            }
        }
    }
    let ids = fs::read("/usr/share/hwdata/pci.ids").ok()?;
    let ids = String::from_utf8_lossy(&ids);
    let mut inside = false;
    for l in ids.lines() {
        if !l.starts_with(['\t', '#']) {
            inside = l.starts_with(v);
        } else if inside && !l.starts_with("\t\t") {
            if let Some(n) = l.trim_start().strip_prefix(d) {
                let n = n.trim();
                // "Alder Lake-S GT1 [UHD Graphics 770]" -> the bracketed name
                return Some(match (n.find('['), n.rfind(']')) {
                    (Some(a), Some(b)) if a < b => n[a + 1..b].to_string(),
                    _ => n.to_string(),
                });
            }
        }
    }
    None
}

impl Reader {
    pub fn new() -> Self {
        let mut r = Reader {
            buf: Vec::with_capacity(16384),
            tick: 0,
            cpu_t: 0,
            cpu_last: Vec::new(),
            cpu_temp: hwmon(&["coretemp", "k10temp", "zenpower", "cpu_thermal"]),
            disks: Vec::new(),
            disk_names: Vec::new(),
            disk_last: HashMap::new(),
            nets: Vec::new(),
            net_last: HashMap::new(),
            gpus: Vec::new(),
            zrams: Vec::new(),
        };
        r.find_gpus();
        r
    }

    pub fn sample(&mut self) -> Sys {
        let s = Sys {
            cpu: self.cpu(),
            mem: self.memory(),
            disks: self.disks(),
            nets: self.nets(),
            gpus: self.gpus(),
        };
        self.tick += 1;
        s
    }

    fn cpu(&mut self) -> Cpu {
        let mut c = Cpu::default();
        // Usage is derived from idle time, which the kernel tracks in
        // nanoseconds. Busy time is only sampled at timer ticks and misses
        // short bursts of work.
        let mut cur: Vec<[u64; 3]> = Vec::with_capacity(self.cpu_last.len());
        let mut ids = Vec::with_capacity(self.cpu_last.len());
        let t = now_ns();
        if let Ok(s) = slurp("/proc/stat", &mut self.buf) {
            for l in s.split(|&c| c == b'\n').take_while(|l| l.starts_with(b"cpu")) {
                let f: Vec<u64> = l.split(|&c| c == b' ').skip(1).filter(|x| !x.is_empty()).map(num).collect();
                if f.len() >= 8 {
                    ids.push(num(l.split(|&c| c == b' ').next().unwrap()));
                    cur.push([f[3] + f[4], f[2] + f[5] + f[6], f[7]]);
                }
            }
        }
        if self.cpu_last.len() == cur.len() && t > self.cpu_t && cur.len() > 1 {
            let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
            let wall = (t - self.cpu_t) as f64 / 1e9 * hz;
            let n = (cur.len() - 1) as f64;
            let calc = |i: usize| {
                let w = if i == 0 { wall * n } else { wall };
                let d = |k: usize| cur[i][k].saturating_sub(self.cpu_last[i][k]) as f64 / w;
                let busy = (1.0 - d(0) - d(2)).clamp(0.0, 1.0);
                (busy as f32, d(1).min(busy) as f32)
            };
            (c.total, c.kernel) = calc(0);
            c.cores = (1..cur.len()).map(calc).collect();
        } else {
            c.cores = vec![(0.0, 0.0); cur.len().saturating_sub(1)];
        }
        self.cpu_t = t;
        self.cpu_last = cur;

        // Average speed of the work being done: a sleeping core's clock says
        // nothing about how fast programs are running.
        let (mut sum, mut n) = (0.0, 0.0);
        for (i, core) in ids.iter().skip(1).zip(&c.cores) {
            let p = format!("/sys/devices/system/cpu/cpu{i}/cpufreq/scaling_cur_freq");
            match slurp(&p, &mut self.buf) {
                Ok(s) => {
                    let w = core.0 as f64 + 0.01;
                    sum += num(s) as f64 / 1000.0 * w;
                    n += w;
                }
                Err(_) => break,
            }
        }
        if n > 0.0 {
            c.mhz = (sum / n) as f32;
        }
        c.temp = milli(&self.cpu_temp);
        if let Ok(s) = slurp("/proc/loadavg", &mut self.buf) {
            if let Some(p) = s.iter().position(|&c| c == b'/') {
                c.threads = num(&s[p..]) as u32;
            }
        }
        if let Ok(s) = slurp("/proc/sys/fs/file-nr", &mut self.buf) {
            c.files = num(s);
        }
        if let Ok(s) = slurp("/proc/uptime", &mut self.buf) {
            c.uptime = num(s);
        }
        c
    }

    fn memory(&mut self) -> Memory {
        let mut m = Memory::default();
        let (mut zs, mut zd) = (0, 0);
        let mut vm = 0;
        let mut stack = 0;
        let mut have_avail = false;
        if let Ok(s) = slurp("/proc/meminfo", &mut self.buf) {
            for l in s.split(|&c| c == b'\n') {
                let Some(p) = l.iter().position(|&c| c == b':') else { continue };
                let v = num(&l[p..]) * 1024;
                match &l[..p] {
                    b"MemTotal" => m.total = v,
                    b"MemFree" => m.free = v,
                    b"MemAvailable" => {
                        m.available = v;
                        have_avail = true;
                    }
                    b"Buffers" | b"Cached" => m.cached += v,
                    b"SwapTotal" => m.swap_total = v,
                    b"SwapFree" => m.swap_free = v,
                    b"Zswap" => zs = v,
                    b"Zswapped" => zd = v,
                    b"Dirty" | b"Writeback" => m.dirty += v,
                    b"AnonPages" => m.anon = v,
                    b"Shmem" => m.shmem = v,
                    b"SReclaimable" => m.slab_rec = v,
                    b"SUnreclaim" => m.slab_unrec = v,
                    b"KernelStack" => stack = v,
                    b"PageTables" | b"SecPageTables" | b"Percpu" => m.kernel += v,
                    b"VmallocUsed" => vm = v,
                    b"GPUActive" | b"GPUReclaim" => m.gpu += v,
                    b"Committed_AS" => m.committed = v,
                    b"CommitLimit" => m.commit_limit = v,
                    _ => {}
                }
            }
        }
        // Kernel stacks are allocated with vmalloc, so do not add both.
        m.kernel += m.slab_unrec + vm.max(stack);
        // The ZFS cache can be reclaimed but the kernel counts it as used.
        if let Some(s) = read_str("/proc/spl/kstat/zfs/arcstats") {
            let get = |k: &str| {
                s.lines()
                    .find(|l| l.split_whitespace().next() == Some(k))
                    .and_then(|l| l.split_whitespace().nth(2)?.parse::<u64>().ok())
                    .unwrap_or(0)
            };
            let arc = get("size").saturating_sub(get("c_min"));
            m.available = (m.available + arc).min(m.total);
            m.cached += arc;
        }
        if !have_avail {
            m.available = m.free + m.cached + m.slab_rec;
        }
        if self.tick % 16 == 0 {
            self.zrams = fs::read_dir("/sys/block")
                .map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>())
                .unwrap_or_default()
                .into_iter()
                .filter(|n| n.starts_with("zram"))
                .collect();
        }
        for z in &self.zrams {
            if let Ok(s) = slurp(&format!("/sys/block/{z}/mm_stat"), &mut self.buf) {
                let f: Vec<u64> = s.split(|c| c.is_ascii_whitespace()).filter(|x| !x.is_empty()).map(num).collect();
                if f.len() > 2 {
                    zd += f[0];
                    zs += f[2];
                }
            }
        }
        m.zram_used = zs;
        m.zram_data = zd;
        m
    }

    fn find_disks(&mut self, names: &[String]) {
        let mounts = read_str("/proc/self/mountinfo").unwrap_or_default();
        let mut by_disk: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for l in mounts.lines() {
            let Some((a, b)) = l.split_once(" - ") else { continue };
            let (Some(mp), Some(src)) = (a.split(' ').nth(4), b.split(' ').nth(1)) else { continue };
            if !src.starts_with("/dev/") {
                continue;
            }
            if let Some(d) = dev_name(src) {
                for b in base_disks(&d, 0) {
                    by_disk.entry(b).or_default().push((unescape_mount(mp), d.clone()));
                }
            }
        }
        let mut swaps = BTreeSet::new();
        for l in read_str("/proc/swaps").unwrap_or_default().lines().skip(1) {
            if let Some(d) = l.split_whitespace().next().and_then(dev_name) {
                swaps.extend(base_disks(&d, 0));
            }
        }
        self.disks.clear();
        for n in names {
            let d = format!("/sys/block/{n}");
            let virt = fs::metadata(format!("{d}/device")).is_err();
            let mut k = Disk { name: n.clone(), virt, swap: swaps.contains(n), ..Default::default() };
            k.model = read_str(&format!("{d}/device/model")).unwrap_or_else(|| {
                read_str(&format!("{d}/dm/name")).unwrap_or_else(|| n.clone())
            });
            let rot = read_u64(&format!("{d}/queue/rotational")) == Some(1);
            k.kind = if virt {
                "Virtual"
            } else if n.starts_with("nvme") {
                "SSD (NVMe)"
            } else if read_u64(&format!("{d}/removable")) == Some(1) {
                "Removable"
            } else if rot {
                "HDD"
            } else {
                "SSD"
            };
            k.capacity = read_u64(&format!("{d}/size")).unwrap_or(0) * 512;
            let mut seen = BTreeSet::new();
            for (mp, dev) in by_disk.remove(n).unwrap_or_default() {
                k.system |= mp == "/";
                if seen.insert(dev) {
                    let (t, u) = statvfs(&mp);
                    k.formatted += t;
                    k.fs_used += u;
                }
                k.mounts.push(mp);
            }
            k.mounts.sort_by_key(|m| (m.len(), m.clone()));
            let temp = hwmon_under(&format!("{d}/device")).map(|h| format!("{h}/temp1_input"));
            self.disks.push(DiskInfo { fixed: k, temp });
        }
    }

    fn disks(&mut self) -> Vec<Disk> {
        let t = now_ns();
        let mut cur: Vec<(String, [u64; 7])> = Vec::new();
        if let Ok(s) = slurp("/proc/diskstats", &mut self.buf) {
            for l in s.split(|&c| c == b'\n') {
                let mut f = l.split(|&c| c == b' ').filter(|x| !x.is_empty()).skip(2);
                let Some(n) = f.next() else { continue };
                if n.starts_with(b"loop") || n.starts_with(b"ram") {
                    continue;
                }
                let v: Vec<u64> = f.map(num).collect();
                if v.len() >= 11 {
                    let n = String::from_utf8_lossy(n).into_owned();
                    // reads, sectors, ms, writes, sectors, ms, busy ms
                    cur.push((n, [v[0], v[2], v[3], v[4], v[6], v[7], v[9]]));
                }
            }
        }
        // Partitions are listed too; only whole disks have a /sys/block entry.
        if self.tick % 16 == 0 || cur.iter().any(|(n, _)| !self.disk_last.contains_key(n)) {
            self.disk_names =
                cur.iter().map(|c| c.0.clone()).filter(|n| fs::metadata(format!("/sys/block/{n}")).is_ok()).collect();
            let names = self.disk_names.clone();
            self.find_disks(&names);
        }
        let mut out = Vec::new();
        for i in &self.disks {
            let Some((_, v)) = cur.iter().find(|c| c.0 == i.fixed.name) else { continue };
            let mut d = i.fixed.clone();
            if let Some((lt, l)) = self.disk_last.get(&d.name) {
                let secs = (t - lt) as f32 / 1e9;
                let x = |k: usize| v[k].saturating_sub(l[k]) as f32;
                if secs > 0.0 {
                    d.active = (x(6) / 1000.0 / secs).min(1.0);
                    d.read = x(1) * 512.0 / secs;
                    d.write = x(4) * 512.0 / secs;
                    let ios = x(0) + x(3);
                    d.resp_ms = if ios > 0.0 { (x(2) + x(5)) / ios } else { 0.0 };
                }
            }
            d.temp = milli(&i.temp);
            out.push(d);
        }
        self.disk_last = cur.into_iter().map(|(n, v)| (n, (t, v))).collect();
        out
    }

    fn find_nets(&mut self) {
        let mut addrs: HashMap<String, (String, String)> = HashMap::new();
        unsafe {
            let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
            if libc::getifaddrs(&mut list) == 0 {
                let mut p = list;
                while !p.is_null() {
                    let a = &*p;
                    p = a.ifa_next;
                    if a.ifa_addr.is_null() {
                        continue;
                    }
                    let n = std::ffi::CStr::from_ptr(a.ifa_name).to_string_lossy().into_owned();
                    let e = addrs.entry(n).or_default();
                    match (*a.ifa_addr).sa_family as i32 {
                        libc::AF_INET if e.0.is_empty() => {
                            let s = &*(a.ifa_addr as *const libc::sockaddr_in);
                            e.0 = std::net::Ipv4Addr::from(u32::from_be(s.sin_addr.s_addr)).to_string();
                        }
                        libc::AF_INET6 => {
                            let s = &*(a.ifa_addr as *const libc::sockaddr_in6);
                            let ip = std::net::Ipv6Addr::from(s.sin6_addr.s6_addr);
                            // Prefer a global address over fe80::
                            if e.1.is_empty() || e.1.starts_with("fe80") {
                                e.1 = ip.to_string();
                            }
                        }
                        _ => {}
                    }
                }
                libc::freeifaddrs(list);
            }
        }
        let wl = read_str("/proc/net/wireless").unwrap_or_default();
        self.nets.clear();
        for e in fs::read_dir("/sys/class/net").into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let d = format!("/sys/class/net/{n}");
            if n == "lo" || fs::metadata(format!("{d}/statistics")).is_err() {
                continue;
            }
            let (v4, v6) = addrs.remove(&n).unwrap_or_default();
            self.nets.push(Net {
                wifi: fs::metadata(format!("{d}/phy80211")).is_ok() || fs::metadata(format!("{d}/wireless")).is_ok(),
                virt: fs::metadata(format!("{d}/device")).is_err(),
                up: read_str(&format!("{d}/operstate")).is_some_and(|s| s != "down"),
                driver: readlink(&format!("{d}/device/driver"))
                    .and_then(|l| l.rsplit('/').next().map(String::from))
                    .unwrap_or_default(),
                speed_mbit: read_u64(&format!("{d}/speed")).unwrap_or(0),
                signal: wl.lines().find(|l| l.trim_start().starts_with(&format!("{n}:"))).and_then(|l| {
                    l.split_whitespace().nth(3)?.trim_end_matches('.').parse().ok()
                }),
                ipv4: v4,
                ipv6: v6,
                name: n,
                ..Default::default()
            });
        }
        self.nets.sort_by(|a, b| (a.virt, a.wifi, &a.name).cmp(&(b.virt, b.wifi, &b.name)));
    }

    fn nets(&mut self) -> Vec<Net> {
        if self.tick % 8 == 0 {
            self.find_nets();
        }
        let mut out = self.nets.clone();
        for n in &mut out {
            let g = |k: &str, b: &mut Vec<u8>| {
                slurp(&format!("/sys/class/net/{}/statistics/{k}", n.name), b).map(num).unwrap_or(0)
            };
            let (rx, tx) = (g("rx_bytes", &mut self.buf), g("tx_bytes", &mut self.buf));
            let t = now_ns();
            if let Some((lt, lr, lx)) = self.net_last.get(&n.name) {
                let secs = (t - lt) as f32 / 1e9;
                if secs > 0.0 {
                    n.rx = rx.saturating_sub(*lr) as f32 / secs;
                    n.tx = tx.saturating_sub(*lx) as f32 / secs;
                }
            }
            n.rx_total = rx;
            n.tx_total = tx;
            self.net_last.insert(n.name.clone(), (t, rx, tx));
        }
        out
    }

    fn find_gpus(&mut self) {
        let mut cards: Vec<String> = fs::read_dir("/sys/class/drm")
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("card") && !n.contains('-'))
            .collect();
        cards.sort();
        for c in cards {
            let d = format!("/sys/class/drm/{c}/device");
            let r = |k: &str| read_str(&format!("{d}/{k}")).unwrap_or_default();
            let vendor = r("vendor");
            if vendor.is_empty() {
                continue;
            }
            let driver =
                readlink(&format!("{d}/driver")).and_then(|l| l.rsplit('/').next().map(String::from)).unwrap_or_default();
            let hw = hwmon_under(&d);
            let file = |names: &[&str]| {
                let h = hw.as_ref()?;
                names.iter().map(|n| format!("{h}/{n}")).find(|p| read_u64(p).is_some())
            };
            let link = match (r("current_link_speed"), r("current_link_width")) {
                (s, w) if !s.is_empty() && !w.is_empty() => format!("{} x{w}", s.trim_end_matches(" PCIe")),
                _ => String::new(),
            };
            self.gpus.push(GpuInfo {
                fixed: Gpu {
                    vendor: u16::from_str_radix(vendor.trim_start_matches("0x"), 16).unwrap_or(0),
                    name: pci_name(&vendor, &r("device"), &r("revision")).unwrap_or_else(|| driver.clone()),
                    driver,
                    vram_total: read_u64(&format!("{d}/mem_info_vram_total")).unwrap_or(0),
                    gtt_total: read_u64(&format!("{d}/mem_info_gtt_total")).unwrap_or(0),
                    link,
                    ..Default::default()
                },
                temp: file(&["temp1_input"]),
                power: file(&["power1_average", "power1_input"]),
                clock: file(&["freq1_input"]),
                dir: d,
            });
        }
    }

    fn gpus(&mut self) -> Vec<Gpu> {
        self.gpus
            .iter()
            .map(|g| {
                let d = &g.dir;
                let mut o = g.fixed.clone();
                o.busy = read_u64(&format!("{d}/gpu_busy_percent")).map(|v| v as f32 / 100.0);
                o.vram_used = read_u64(&format!("{d}/mem_info_vram_used")).unwrap_or(0);
                o.gtt_used = read_u64(&format!("{d}/mem_info_gtt_used")).unwrap_or(0);
                o.temp = milli(&g.temp);
                o.watts = g.power.as_deref().and_then(read_u64).map(|v| v as f32 / 1e6);
                o.mhz = g.clock.as_deref().and_then(read_u64).map(|v| v as f32 / 1e6);
                o
            })
            .collect()
    }
}
