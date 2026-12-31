//! Pages and graphs of the Performance tab.

use crate::engine::Snapshot;
use crate::fmt;
use crate::sys::{Hardware, Memory};
use crate::view::View;
use std::collections::HashMap;

pub const MAX_POINTS: usize = 3600;

pub struct Series {
    pub key: String,
    /// 0 = line with fill, 1 = second line without fill, 2 = dashed line
    pub style: u8,
}

pub struct Graph {
    pub left: String,
    pub right: String,
    pub max: f32,
    /// Relative height; 0 marks one cell of the logical processor grid.
    pub weight: u8,
    pub series: Vec<Series>,
}

#[derive(Default)]
pub struct Page {
    pub id: String,
    /// 0 CPU, 1 memory, 2 disk, 3 network, 4 GPU
    pub kind: u8,
    /// PCI vendor number of a CPU or GPU.
    pub vendor: u16,
    pub title: String,
    pub name: String,
    pub side: Vec<String>,
    pub graphs: Vec<Graph>,
    /// Large figures as (row, label, value).
    pub big: Vec<(u8, String, String)>,
    pub facts: Vec<(String, String)>,
    /// Memory composition: in use, modified, standby, free.
    pub parts: Option<[f32; 4]>,
    pub tips: Vec<String>,
}

pub struct Perf {
    pub hw: Hardware,
    hist: HashMap<String, Vec<f32>>,
    pub pages: Vec<Page>,
}

/// Round a graph's top up to 1, 2 or 5 times a power of ten.
fn nice_max(v: f32, floor: f32) -> f32 {
    let v = v.max(floor);
    let p = 10f32.powf(v.log10().floor());
    [1.0, 2.0, 5.0, 10.0].iter().map(|m| m * p).find(|&m| m >= v * 0.999).unwrap_or(v)
}

fn composition(m: &Memory, used: u64) -> [u64; 4] {
    // Dirty pages are part of the cache but must be written before reuse.
    let free = m.free.min(m.total - used);
    let rest = m.total - used - free;
    let dirty = m.dirty.min(rest);
    [used, dirty, rest - dirty, free]
}

impl Perf {
    pub fn new() -> Self {
        Self { hw: Hardware::read(), hist: HashMap::new(), pages: Vec::new() }
    }

    pub fn series(&self, key: &str) -> &[f32] {
        self.hist.get(key).map(Vec::as_slice).unwrap_or(&[])
    }

    fn push(&mut self, key: &str, v: f32) {
        let h = match self.hist.get_mut(key) {
            Some(h) => h,
            None => self.hist.entry(key.to_string()).or_default(),
        };
        if h.len() >= MAX_POINTS {
            h.drain(..MAX_POINTS / 4);
        }
        h.push(v);
    }

    fn peak(&self, keys: &[&str], n: usize) -> f32 {
        keys.iter()
            .flat_map(|k| {
                let s = self.series(k);
                s[s.len().saturating_sub(n)..].iter().copied()
            })
            .fold(0.0, f32::max)
    }

    pub fn record(&mut self, v: &View, s: &Snapshot) {
        self.push("cpu", s.sys.cpu.total);
        self.push("cpu.k", s.sys.cpu.kernel);
        for (i, c) in s.sys.cpu.cores.iter().enumerate() {
            self.push(&format!("cpu{i}"), c.0);
            self.push(&format!("cpu{i}.k"), c.1);
        }
        self.push("mem", v.mem_in_use(s) as f32);
        for d in &s.sys.disks {
            self.push(&format!("disk.{}.a", d.name), d.active);
            self.push(&format!("disk.{}.r", d.name), d.read);
            self.push(&format!("disk.{}.w", d.name), d.write);
        }
        for n in &s.sys.nets {
            self.push(&format!("net.{}.r", n.name), n.rx);
            self.push(&format!("net.{}.t", n.name), n.tx);
        }
        let busy = v.gpu_busy(s);
        for (i, g) in s.sys.gpus.iter().enumerate() {
            self.push(&format!("gpu{i}"), g.busy.unwrap_or(busy));
            self.push(&format!("gpu{i}.v"), g.vram_used as f32);
        }
    }

    pub fn build(&mut self, v: &View, s: &Snapshot) {
        let u = &v.units;
        let c = &v.cfg;
        let hw = &self.hw;
        let points = (c.int("history") * 1000 / c.int("interval").max(100)) as usize;
        let mut pages = Vec::new();
        let virt = c.on("show.virtual");
        let series = |k: &str, style| Series { key: k.to_string(), style };

        if c.on("show.cpu") {
            let x = &s.sys.cpu;
            let mut p = Page { id: "cpu".into(), kind: 0, vendor: crate::sys::cpu_vendor(), title: "CPU".into(), name: hw.cpu_name.clone(), ..Default::default() };
            let speed = if x.mhz > 0.0 { fmt::ghz(x.mhz) } else { String::new() };
            p.side = vec![format!("{}  {speed}", fmt::pct(x.total))];
            let kernel = c.on("cpu.kernel");
            let both = |k: String| {
                let mut l = vec![series(&k, 0)];
                if kernel {
                    l.push(series(&format!("{k}.k"), 1));
                }
                l
            };
            if c.get("cpu.graph") == "logical" {
                for i in 0..x.cores.len() {
                    p.graphs.push(Graph {
                        left: if i == 0 { "% Utilization".into() } else { String::new() },
                        right: if i == 0 { "100%".into() } else { String::new() },
                        max: 1.0,
                        weight: 0,
                        series: both(format!("cpu{i}")),
                    });
                }
            } else {
                p.graphs.push(Graph {
                    left: "% Utilization".into(),
                    right: "100%".into(),
                    max: 1.0,
                    weight: 1,
                    series: both("cpu".into()),
                });
            }
            let mut b = |r, l: &str, t: String| p.big.push((r, l.into(), t));
            b(0, "Utilization", fmt::pct(x.total));
            if x.mhz > 0.0 {
                b(0, "Speed", speed);
            }
            if let Some(t) = x.temp {
                b(0, "Temperature", format!("{t:.0} \u{b0}C"));
            }
            b(1, "Processes", s.procs.iter().filter(|p| !p.kthread).count().to_string());
            b(1, "Threads", x.threads.to_string());
            b(1, "Open files", x.files.to_string());
            b(2, "Up time", fmt::uptime(x.uptime));
            let mut f = |l: &str, t: String| p.facts.push((l.into(), t));
            if hw.base_mhz > 0.0 {
                f("Base speed:", fmt::ghz(hw.base_mhz));
            }
            f("Sockets:", hw.sockets.to_string());
            f("Cores:", hw.cores.to_string());
            f("Logical processors:", hw.logical.to_string());
            f("Virtualization:", hw.virt.into());
            for (l, b) in [("L1 cache:", hw.l1), ("L2 cache:", hw.l2), ("L3 cache:", hw.l3)] {
                if b > 0 {
                    f(l, u.size(b));
                }
            }
            pages.push(p);
        }

        if c.on("show.memory") {
            let m = &s.sys.mem;
            let used = v.mem_in_use(s);
            let gb = u.gb_name();
            let mut p = Page { id: "mem".into(), kind: 1, title: "Memory".into(), ..Default::default() };
            let inst = if hw.mem_installed >= m.total { hw.mem_installed } else { m.total };
            p.name = format!("{} {gb} {}", u.gb(inst, 1), hw.mem_type);
            p.side = vec![format!(
                "{}/{} {gb} ({})",
                u.gb(used, 1),
                u.gb(m.total, 1),
                fmt::pct(used as f32 / m.total.max(1) as f32)
            )];
            p.graphs.push(Graph {
                left: "Memory usage".into(),
                right: format!("{} {gb}", u.gb(m.total, 1)),
                max: m.total as f32,
                weight: 1,
                series: vec![series("mem", 0)],
            });
            let parts = composition(m, used);
            p.parts = Some(parts.map(|x| x as f32 / m.total.max(1) as f32));
            p.tips = vec![
                format!("In use ({})\nMemory that programs and the system need.", u.size(parts[0])),
                format!("Modified ({})\nFile data waiting to be written to disk.", u.size(parts[1])),
                format!("Standby ({})\nCached files. Given back as soon as a program needs it.", u.size(parts[2])),
                format!("Free ({})\nNot used for anything.", u.size(parts[3])),
            ];
            let mut b = |r, l: &str, t: String| p.big.push((r, l.into(), t));
            if m.zram_data > 0 {
                b(0, "In use (Compressed)", format!("{} {gb} ({})", u.gb(used, 2), u.size(m.zram_used)));
            } else {
                b(0, "In use", format!("{} {gb}", u.gb(used, 2)));
            }
            b(0, "Available", format!("{} {gb}", u.gb(m.available, 2)));
            b(1, "Committed", format!("{}/{} {gb}", u.gb(m.committed, 1), u.gb(m.commit_limit, 1)));
            b(1, "Cached", format!("{} {gb}", u.gb(m.cached.saturating_sub(m.shmem) + m.slab_rec, 2)));
            if m.swap_total > 0 {
                b(2, "Swap", format!("{}/{} {gb}", u.gb(m.swap_total - m.swap_free, 1), u.gb(m.swap_total, 1)));
            }
            b(2, "Kernel", u.size(m.kernel));
            b(2, "Shared", u.size(m.shmem));
            let mut f = |l: &str, t: String| p.facts.push((l.into(), t));
            if hw.mem_speed > 0 {
                f("Speed:", format!("{} MT/s", hw.mem_speed));
            }
            if hw.mem_slots > 0 {
                f("Slots used:", format!("{} of {}", hw.mem_slots_used, hw.mem_slots));
            }
            if !hw.mem_form.is_empty() {
                f("Form factor:", hw.mem_form.clone());
            }
            if inst > m.total {
                f("Hardware reserved:", u.size(inst - m.total));
            }
            f("Programs:", u.size(m.anon));
            if m.gpu > 0 {
                f("GPU buffers:", u.size(m.gpu));
            }
            if m.zram_data > 0 {
                f("Compressed from:", u.size(m.zram_data));
            }
            pages.push(p);
        }

        if c.on("show.disk") {
            for (i, d) in s.sys.disks.iter().filter(|d| virt || !d.virt).enumerate() {
                let k = |x: &str| format!("disk.{}.{x}", d.name);
                let mut p = Page { id: format!("disk.{}", d.name), kind: 2, name: d.model.clone(), ..Default::default() };
                p.title = match d.mounts.first() {
                    Some(m) => format!("Disk {i} ({m})"),
                    None => format!("Disk {i} ({})", d.name),
                };
                p.side = vec![d.kind.into(), fmt::pct(d.active)];
                p.graphs.push(Graph {
                    left: "Active time".into(),
                    right: "100%".into(),
                    max: 1.0,
                    weight: 3,
                    series: vec![series(&k("a"), 0)],
                });
                let peak = self.peak(&[&k("r"), &k("w")], points);
                let unit = u.rate_unit(peak);
                let top = nice_max(peak / unit, if peak < 100.0 * unit { 1.0 } else { 100.0 }).max(100.0 * 1024.0 / unit) * unit;
                p.graphs.push(Graph {
                    left: "Disk transfer rate".into(),
                    right: u.rate(top),
                    max: top,
                    weight: 1,
                    series: vec![series(&k("r"), 0), series(&k("w"), 2)],
                });
                let mut b = |r, l: &str, t: String| p.big.push((r, l.into(), t));
                b(0, "Active time", fmt::pct(d.active));
                b(0, "Average response time", format!("{:.1} ms", d.resp_ms));
                b(1, "Read speed", u.rate(d.read));
                b(1, "Write speed", u.rate(d.write));
                if let Some(t) = d.temp {
                    b(1, "Temperature", format!("{t:.0} \u{b0}C"));
                }
                let yn = |x| if x { "Yes" } else { "No" }.to_string();
                let mut f = |l: &str, t: String| p.facts.push((l.into(), t));
                f("Capacity:", u.size(d.capacity));
                if d.formatted > 0 {
                    f("Formatted:", u.size(d.formatted));
                    f("Used:", format!("{} ({})", u.size(d.fs_used), fmt::pct(d.fs_used as f32 / d.formatted as f32)));
                }
                f("System disk:", yn(d.system));
                f("Swap:", yn(d.swap));
                f("Type:", d.kind.into());
                pages.push(p);
            }
        }

        if c.on("show.net") {
            for n in s.sys.nets.iter().filter(|n| virt || (!n.virt && n.up)) {
                let (kr, kt) = (format!("net.{}.r", n.name), format!("net.{}.t", n.name));
                let kind = if n.virt {
                    "Virtual"
                } else if n.wifi {
                    "Wi-Fi"
                } else {
                    "Ethernet"
                };
                let mut p = Page { id: format!("net.{}", n.name), kind: 3, title: kind.into(), ..Default::default() };
                p.name = if n.driver.is_empty() { n.name.clone() } else { format!("{} ({})", n.name, n.driver) };
                p.side = vec![n.name.clone(), format!("S: {}  R: {}", u.net(n.tx), u.net(n.rx))];
                // Scale in the displayed unit so the label is a round number.
                let k = if u.bits { 125.0 } else { 1024.0 };
                let top = nice_max(self.peak(&[&kr, &kt], points) / k, 100.0) * k;
                p.graphs.push(Graph {
                    left: "Throughput".into(),
                    right: u.net(top),
                    max: top,
                    weight: 1,
                    series: vec![series(&kr, 0), series(&kt, 2)],
                });
                p.big = vec![
                    (0, "Send".into(), u.net(n.tx)),
                    (1, "Receive".into(), u.net(n.rx)),
                    (0, "Sent in total".into(), u.size(n.tx_total)),
                    (1, "Received in total".into(), u.size(n.rx_total)),
                ];
                let mut f = |l: &str, t: String| p.facts.push((l.into(), t));
                f("Adapter name:", n.name.clone());
                f("Connection type:", kind.into());
                if n.speed_mbit > 0 && n.speed_mbit < 10_000_000 {
                    f("Link speed:", if n.speed_mbit >= 1000 {
                        format!("{} Gbps", n.speed_mbit as f32 / 1000.0)
                    } else {
                        format!("{} Mbps", n.speed_mbit)
                    });
                }
                if let Some(x) = n.signal {
                    f("Signal:", format!("{x} dBm"));
                }
                if !n.ipv4.is_empty() {
                    f("IPv4 address:", n.ipv4.clone());
                }
                if !n.ipv6.is_empty() {
                    f("IPv6 address:", n.ipv6.clone());
                }
                pages.push(p);
            }
        }

        if c.on("show.gpu") {
            let busy = v.gpu_busy(s);
            for (i, g) in s.sys.gpus.iter().enumerate() {
                let use_ = g.busy.unwrap_or(busy);
                let mut p = Page { id: format!("gpu{i}"), kind: 4, vendor: g.vendor, title: format!("GPU {i}"), name: g.name.clone(), ..Default::default() };
                p.side = vec![
                    g.name.clone(),
                    match g.temp {
                        Some(t) => format!("{} ({t:.0} \u{b0}C)", fmt::pct(use_)),
                        None => fmt::pct(use_),
                    },
                ];
                p.graphs.push(Graph {
                    left: "% Utilization".into(),
                    right: "100%".into(),
                    max: 1.0,
                    weight: 3,
                    series: vec![series(&format!("gpu{i}"), 0)],
                });
                let gb = u.gb_name();
                if g.vram_total > 0 {
                    p.graphs.push(Graph {
                        left: "Dedicated GPU memory usage".into(),
                        right: format!("{} {gb}", u.gb(g.vram_total, 1)),
                        max: g.vram_total as f32,
                        weight: 1,
                        series: vec![series(&format!("gpu{i}.v"), 0)],
                    });
                }
                let mut b = |r, l: &str, t: String| p.big.push((r, l.into(), t));
                b(0, "Utilization", fmt::pct(use_));
                if let Some(t) = g.temp {
                    b(0, "Temperature", format!("{t:.0} \u{b0}C"));
                }
                if let Some(w) = g.watts {
                    b(0, "Power", format!("{w:.0} W"));
                }
                if g.vram_total > 0 {
                    b(1, "Dedicated GPU memory", format!("{}/{} {gb}", u.gb(g.vram_used, 1), u.gb(g.vram_total, 1)));
                }
                if g.gtt_total > 0 {
                    b(1, "Shared GPU memory", format!("{}/{} {gb}", u.gb(g.gtt_used, 1), u.gb(g.gtt_total, 1)));
                }
                if let Some(m) = g.mhz {
                    b(2, "Clock speed", format!("{m:.0} MHz"));
                }
                let mut f = |l: &str, t: String| p.facts.push((l.into(), t));
                f("Driver:", g.driver.clone());
                if !g.link.is_empty() {
                    f("PCI Express link:", g.link.clone());
                }
                pages.push(p);
            }
        }
        self.pages = pages;
    }
}
