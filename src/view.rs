//! Turns snapshots into the rows and cells shown by each tab.

use crate::apps::{APP, BACKGROUND, SYSTEM};
use crate::config::Config;
use crate::engine::{Proc, Snapshot, Usage, SHARED};
use crate::fmt::{self, Units};
use crate::procfs::ENGINE_NAMES;
use crate::startup;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Col {
    Name, Type, Status, User, Pid, Parent, ProcName, Cmd, Path, Unit, Cpu, CpuTime, Mem, Private, Resident, Swap,
    Disk, DiskR, DiskW, Net, Gpu, GpuEngine, Vram, Gtt, Threads, Nice,
    HCpu, HRead, HWritten, HNet, HPeak,
    SEnabled, SSource, Desc, SStatus, SGroup,
}
use Col::*;

pub struct Def {
    pub id: &'static str,
    pub title: &'static str,
    pub width: i32,
    pub right: bool,
    pub heat: bool,
}

pub fn def(c: Col) -> Def {
    let d = |id, title, width, right, heat| Def { id, title, width, right, heat };
    match c {
        Name => d("name", "Name", 330, false, false),
        Type => d("type", "Type", 130, false, false),
        Status => d("status", "Status", 90, false, false),
        User => d("user", "User name", 110, false, false),
        Pid => d("pid", "PID", 70, true, false),
        Parent => d("ppid", "Parent PID", 80, true, false),
        ProcName => d("process", "Process name", 180, false, false),
        Cmd => d("cmd", "Command line", 420, false, false),
        Path => d("path", "Image path name", 300, false, false),
        Unit => d("unit", "Systemd unit", 220, false, false),
        Cpu => d("cpu", "CPU", 75, true, true),
        CpuTime => d("cputime", "CPU time", 85, true, false),
        Mem => d("mem", "Memory", 95, true, true),
        Private => d("private", "Memory (private)", 125, true, true),
        Resident => d("rss", "Memory (resident)", 130, true, true),
        Swap => d("swap", "Swapped out", 100, true, true),
        Disk => d("disk", "Disk", 90, true, true),
        DiskR => d("read", "Disk read", 90, true, true),
        DiskW => d("write", "Disk write", 90, true, true),
        Net => d("net", "Network", 90, true, true),
        Gpu => d("gpu", "GPU", 70, true, true),
        GpuEngine => d("gpueng", "GPU engine", 120, false, false),
        Vram => d("vram", "Dedicated GPU memory", 160, true, true),
        Gtt => d("gtt", "Shared GPU memory", 145, true, true),
        Threads => d("threads", "Threads", 75, true, false),
        Nice => d("nice", "Priority", 100, false, false),
        HCpu => d("hcpu", "CPU time", 100, true, true),
        HRead => d("hread", "Disk read", 110, true, true),
        HWritten => d("hwrite", "Disk written", 110, true, true),
        HNet => d("hnet", "Network", 110, true, true),
        HPeak => d("hpeak", "Peak memory", 110, true, true),
        SEnabled => d("enabled", "Status", 100, false, false),
        SSource => d("source", "Set by", 90, false, false),
        Desc => d("desc", "Description", 380, false, false),
        SStatus => d("sstatus", "Status", 110, false, false),
        SGroup => d("sgroup", "Group", 90, false, false),
    }
}

pub const PROCESSES: usize = 0;
pub const HISTORY: usize = 1;
pub const STARTUP: usize = 2;
pub const USERS: usize = 3;
pub const DETAILS: usize = 4;
pub const SERVICES: usize = 5;
pub const COMPACT: usize = 6;
pub const TABLES: usize = 7;

const TABLE_IDS: [&str; TABLES] = ["processes", "history", "startup", "users", "details", "services", "compact"];

const PROC_COLS: &[Col] = &[
    Name, Type, Status, User, Pid, ProcName, Cmd, Path, Unit, Cpu, CpuTime, Mem, Private, Resident, Swap, Disk, DiskR,
    DiskW, Net, Gpu, GpuEngine, Vram, Gtt, Threads, Nice,
];

fn available(t: usize) -> &'static [Col] {
    match t {
        PROCESSES => PROC_COLS,
        HISTORY => &[Name, HCpu, HRead, HWritten, HNet, HPeak],
        STARTUP => &[Name, SEnabled, SSource, Cmd],
        USERS => &[Name, Status, Cpu, CpuTime, Mem, Private, Swap, Disk, DiskR, DiskW, Gpu, Vram, Gtt, Threads, Pid],
        DETAILS => &[
            Name, Pid, Parent, Status, User, Cpu, CpuTime, Mem, Private, Resident, Swap, Disk, DiskR, DiskW, Gpu,
            GpuEngine, Vram, Gtt, Threads, Nice, Unit, Path, Cmd,
        ],
        SERVICES => &[Name, Pid, Desc, SStatus, SGroup],
        _ => &[Name],
    }
}

fn default_cols(t: usize) -> &'static [Col] {
    match t {
        PROCESSES => &[Name, Status, Cpu, Mem, Disk, Net, Gpu],
        USERS => &[Name, Status, Cpu, Mem, Disk, Gpu],
        DETAILS => &[Name, Pid, Status, User, Cpu, Mem, Threads, Cmd],
        _ => available(t),
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Src {
    Section(u8, u32),
    Group(u32),
    Proc(u32),
    User(u32),
    Item(u32),
}

#[derive(Clone, Copy)]
pub struct Row {
    pub id: u64,
    pub src: Src,
    pub depth: u8,
    pub expandable: bool,
    pub expanded: bool,
}

pub const F_EXPANDABLE: u32 = 1;
pub const F_EXPANDED: u32 = 2;
pub const F_SYSTEM: u32 = 4;
pub const F_SUSPENDED: u32 = 8;
pub const F_ESTIMATED: u32 = 16;
pub const F_KERNEL: u32 = 32;
pub const F_DIM: u32 = 64;
pub const F_PROC: u32 = 128;
pub const F_SECTION: u32 = 256;
pub const F_USER_UNIT: u32 = 512;

pub struct Service {
    pub name: String,
    pub desc: String,
    pub active: String,
    pub sub: String,
    pub user: bool,
    pub pid: i32,
}

pub struct UserRow {
    uid: u32,
    name: Arc<str>,
    members: Vec<u32>,
    agg: Agg,
}

#[derive(Clone, Default)]
pub struct Agg {
    cpu: f32,
    cpu_ns: u64,
    mem: u64,
    uss: u64,
    rss: u64,
    swap: u64,
    read: f32,
    write: f32,
    io_known: bool,
    net: Option<f32>,
    gpu: f32,
    engine: u8,
    vram: u64,
    gtt: u64,
    threads: u32,
    estimated: bool,
    suspended: bool,
}

struct Table {
    cols: Vec<(Col, i32)>,
    sort: Col,
    desc: bool,
    filter: String,
    expanded: HashSet<u64>,
    rows: Vec<Row>,
    dirty: bool,
}

enum Key {
    Num(f64),
    Text(String),
}

pub struct View {
    pub cfg: Config,
    pub snap: Option<Arc<Snapshot>>,
    pub units: Units,
    metric: u8,
    by_type: bool,
    kernel_def: bool,
    tables: Vec<Table>,
    groups: Vec<Agg>,
    users: Vec<UserRow>,
    pub startup: Vec<startup::Item>,
    pub services: Vec<Service>,
    usage: Vec<(Arc<str>, Usage)>,
}

pub fn proc_id(p: &Proc) -> u64 {
    (p.start & 0xff_ffff) << 32 | p.pid as u64
}

fn text_id(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |h, c| (h ^ c as u64).wrapping_mul(0x100000001b3)) >> 3 | 1 << 61
}

pub fn nice_name(n: i32) -> &'static str {
    match n {
        ..=-15 => "Highest",
        -14..=-8 => "High",
        -7..=-1 => "Above normal",
        0 => "Normal",
        1..=9 => "Below normal",
        _ => "Low",
    }
}

impl View {
    pub fn new(cfg: Config) -> Self {
        let mut v = View {
            units: Units::new(&cfg, 1),
            cfg,
            snap: None,
            metric: 0,
            by_type: true,
            kernel_def: true,
            tables: Vec::new(),
            groups: Vec::new(),
            users: Vec::new(),
            startup: Vec::new(),
            services: Vec::new(),
            usage: Vec::new(),
        };
        v.load_tables();
        v.reload();
        v
    }

    fn load_tables(&mut self) {
        self.tables.clear();
        for t in 0..TABLES {
            let avail = available(t);
            let find = |id: &str| avail.iter().copied().find(|&c| def(c).id == id);
            let mut cols: Vec<(Col, i32)> = self
                .cfg
                .get(&format!("cols.{}", TABLE_IDS[t]))
                .split(',')
                .filter_map(|s| s.split_once(':'))
                .filter_map(|(id, w)| Some((find(id)?, w.parse::<i32>().ok()?.clamp(24, 4000))))
                .collect();
            if !cols.iter().any(|c| c.0 == Name) {
                cols = default_cols(t).iter().map(|&c| (c, def(c).width)).collect();
                if matches!(t, DETAILS | SERVICES | HISTORY) {
                    cols[0].1 = 240;
                }
            }
            let s = self.cfg.get(&format!("sort.{}", TABLE_IDS[t])).to_string();
            let (sort, desc) = match s.split_once(':').and_then(|(c, d)| Some((find(c)?, d == "1"))) {
                Some(x) => x,
                None if t == HISTORY => (HCpu, true),
                None => (Name, false),
            };
            self.tables.push(Table {
                cols,
                sort,
                desc,
                filter: String::new(),
                expanded: HashSet::new(),
                rows: Vec::new(),
                dirty: true,
            });
        }
    }

    /// Re-read the settings that affect the numbers.
    pub fn reload(&mut self) {
        let n = self.snap.as_ref().map_or(1, |s| s.sys.cpu.cores.len());
        self.units = Units::new(&self.cfg, n);
        self.metric = match self.cfg.get("mem.metric") {
            "private" => 1,
            "rss" => 2,
            _ => 0,
        };
        self.by_type = self.cfg.on("group.type");
        self.kernel_def = self.cfg.get("mem.inuse") != "cache";
        self.aggregate();
    }

    pub fn reset(&mut self) {
        self.cfg.reset();
        self.load_tables();
        self.reload();
    }

    pub fn mem_in_use(&self, s: &Snapshot) -> u64 {
        s.sys.mem.in_use(self.kernel_def)
    }

    pub fn update(&mut self, s: Arc<Snapshot>) {
        self.snap = Some(s);
        self.reload();
        let mut u: Vec<_> = SHARED.usage.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        u.sort_by(|a, b| a.0.cmp(&b.0));
        self.usage = u;
        self.link_services();
    }

    fn metric_of(&self, p: &Proc) -> u64 {
        match self.metric {
            1 => p.mem.uss,
            2 => p.mem.rss,
            _ => p.mem.pss,
        }
    }

    fn sum<'a>(&self, it: impl Iterator<Item = &'a Proc>) -> Agg {
        let mut a = Agg { suspended: true, io_known: true, ..Default::default() };
        let mut eng = [0f32; ENGINE_NAMES.len()];
        for p in it {
            a.cpu += p.cpu;
            a.cpu_ns += p.cpu_ns;
            a.mem += self.metric_of(p);
            a.uss += p.mem.uss;
            a.rss += p.mem.rss;
            a.swap += p.mem.swap;
            match p.io {
                Some((r, w)) => {
                    a.read += r;
                    a.write += w;
                }
                None => a.io_known = false,
            }
            eng[p.gpu_engine as usize] += p.gpu;
            a.vram += p.vram;
            a.gtt += p.gtt;
            a.threads += p.threads;
            a.estimated |= !p.mem_exact;
            a.suspended &= p.state == b'T';
        }
        for (i, e) in eng.iter().enumerate() {
            if *e > a.gpu {
                a.gpu = e.min(1.0);
                a.engine = i as u8;
            }
        }
        a
    }

    fn aggregate(&mut self) {
        let Some(s) = self.snap.clone() else { return };
        self.groups = s
            .groups
            .iter()
            .map(|g| {
                let mut a = self.sum(g.members.iter().map(|&m| &s.procs[m as usize]));
                a.net = g.net.map(|n| n.0 + n.1);
                if g.kernel {
                    // Memory the kernel itself holds, so the list adds up.
                    a.mem = s.sys.mem.kernel;
                    a.uss = a.mem;
                    a.rss = a.mem;
                }
                a
            })
            .collect();
        let mut by: HashMap<u32, Vec<u32>> = HashMap::new();
        for (i, p) in s.procs.iter().enumerate().filter(|(_, p)| !p.kthread) {
            by.entry(p.uid).or_default().push(i as u32);
        }
        self.users = by
            .into_iter()
            .map(|(uid, members)| UserRow {
                uid,
                name: s.procs[members[0] as usize].user.clone(),
                agg: self.sum(members.iter().map(|&m| &s.procs[m as usize])),
                members,
            })
            .collect();
        self.tables.iter_mut().for_each(|t| t.dirty = true);
    }

    pub fn link_services(&mut self) {
        let Some(s) = &self.snap else { return };
        if self.services.is_empty() {
            return;
        }
        let mut pids: HashMap<(&str, bool), i32> = HashMap::new();
        for p in s.procs.iter().filter(|p| !p.info.unit.is_empty()) {
            // The unit in the snapshot is unescaped, so compare it that way.
            pids.entry((&p.info.unit, p.info.cgroup.contains("/user@"))).or_insert(p.pid);
        }
        for v in &mut self.services {
            let n = if v.name.contains('\\') { crate::apps::unescape(&v.name) } else { v.name.clone() };
            v.pid = if v.active == "active" { pids.get(&(n.as_str(), v.user)).copied().unwrap_or(0) } else { 0 };
        }
        self.tables[SERVICES].dirty = true;
    }

    pub fn touch(&mut self, t: usize) {
        self.tables[t].dirty = true;
    }

    // ---- columns -------------------------------------------------------

    /// Visible columns. Network needs the helper, so it is hidden without it.
    pub fn cols(&self, t: usize) -> Vec<(Col, i32)> {
        let net = self.snap.as_ref().is_some_and(|s| s.net_known);
        self.tables[t].cols.iter().copied().filter(|c| net || !matches!(c.0, Net | HNet)).collect()
    }

    pub fn avail(&self, t: usize) -> &'static [Col] {
        available(t)
    }

    pub fn col_shown(&self, t: usize, c: Col) -> bool {
        self.tables[t].cols.iter().any(|x| x.0 == c)
    }

    pub fn sort_of(&self, t: usize) -> (Col, bool) {
        (self.tables[t].sort, self.tables[t].desc)
    }

    fn save_cols(&mut self, t: usize) {
        let v: Vec<String> = self.tables[t].cols.iter().map(|(c, w)| format!("{}:{w}", def(*c).id)).collect();
        self.cfg.set(&format!("cols.{}", TABLE_IDS[t]), &v.join(","));
    }

    pub fn col_resize(&mut self, t: usize, i: usize, w: i32, save: bool) {
        if let Some(&(c, _)) = self.cols(t).get(i) {
            if let Some(x) = self.tables[t].cols.iter_mut().find(|x| x.0 == c) {
                x.1 = w.clamp(24, 4000);
            }
        }
        if save {
            self.save_cols(t);
        }
    }

    pub fn col_move(&mut self, t: usize, from: usize, to: usize) {
        let vis = self.cols(t);
        // The name column stays first.
        if from == 0 || to == 0 || from >= vis.len() || to >= vis.len() || from == to {
            return;
        }
        let list = &mut self.tables[t].cols;
        let a = list.iter().position(|x| x.0 == vis[from].0).unwrap();
        let c = list.remove(a);
        let b = list.iter().position(|x| x.0 == vis[to].0).unwrap();
        list.insert(if to > from { b + 1 } else { b }, c);
        self.save_cols(t);
    }

    pub fn col_toggle(&mut self, t: usize, k: usize) {
        let Some(&c) = available(t).get(k) else { return };
        if c == Name {
            return;
        }
        let list = &mut self.tables[t].cols;
        if let Some(i) = list.iter().position(|x| x.0 == c) {
            list.remove(i);
        } else {
            list.push((c, def(c).width));
        }
        self.save_cols(t);
    }

    pub fn col_reset(&mut self, t: usize) {
        self.cfg.set(&format!("cols.{}", TABLE_IDS[t]), "");
        self.tables[t].cols = default_cols(t).iter().map(|&c| (c, def(c).width)).collect();
        self.tables[t].dirty = true;
    }

    pub fn sort(&mut self, t: usize, i: usize) {
        let Some(&(c, _)) = self.cols(t).get(i) else { return };
        let x = &mut self.tables[t];
        if x.sort == c {
            x.desc = !x.desc;
        } else {
            x.sort = c;
            x.desc = def(c).right && !matches!(c, Pid | Parent);
        }
        x.dirty = true;
        let v = format!("{}:{}", def(c).id, x.desc as u8);
        self.cfg.set(&format!("sort.{}", TABLE_IDS[t]), &v);
    }

    /// Machine wide figure shown above a column title.
    pub fn total(&self, t: usize, c: Col) -> String {
        if !matches!(t, PROCESSES | USERS) {
            return String::new();
        }
        let Some(s) = &self.snap else { return String::new() };
        match c {
            Cpu => fmt::pct(s.sys.cpu.total),
            Mem => fmt::pct(self.mem_in_use(s) as f32 / s.sys.mem.total.max(1) as f32),
            Disk => fmt::pct(s.sys.disks.iter().filter(|d| !d.virt).map(|d| d.active).fold(0.0, f32::max)),
            Net => {
                let mut best = 0f32;
                for n in s.sys.nets.iter().filter(|n| !n.virt && n.speed_mbit > 0) {
                    best = best.max(n.rx.max(n.tx) * 8.0 / 1e6 / n.speed_mbit as f32);
                }
                fmt::pct(best.min(1.0))
            }
            Gpu => fmt::pct(self.gpu_busy(s)),
            Swap if s.sys.mem.swap_total > 0 => fmt::pct(
                (s.sys.mem.swap_total - s.sys.mem.swap_free) as f32 / s.sys.mem.swap_total as f32,
            ),
            _ => String::new(),
        }
    }

    pub fn gpu_busy(&self, s: &Snapshot) -> f32 {
        let fall = s.gpu_engines.iter().copied().fold(0.0, f32::max).min(1.0);
        s.sys.gpus.iter().map(|g| g.busy.unwrap_or(fall)).fold(0.0, f32::max)
    }

    // ---- rows ----------------------------------------------------------

    pub fn set_filter(&mut self, t: usize, f: &str) {
        self.tables[t].filter = f.to_lowercase();
        self.tables[t].dirty = true;
    }

    pub fn expand(&mut self, t: usize, id: u64, on: bool) {
        let x = &mut self.tables[t];
        if on {
            x.expanded.insert(id);
        } else {
            x.expanded.remove(&id);
        }
        x.dirty = true;
    }

    pub fn expand_all(&mut self, t: usize, on: bool) {
        let ids: Vec<u64> = self.rows(t).iter().filter(|r| r.expandable).map(|r| r.id).collect();
        let x = &mut self.tables[t];
        x.expanded.clear();
        if on {
            x.expanded.extend(ids);
        }
        x.dirty = true;
    }

    pub fn rows(&mut self, t: usize) -> &[Row] {
        if self.tables[t].dirty {
            let rows = self.build(t);
            self.tables[t].rows = rows;
            self.tables[t].dirty = false;
        }
        &self.tables[t].rows
    }

    fn matches(&self, s: &Snapshot, i: u32, f: &str) -> bool {
        let p = &s.procs[i as usize];
        p.info.name.to_lowercase().contains(f)
            || p.info.comm.to_lowercase().contains(f)
            || p.pid.to_string() == f
            || p.info.exe.to_lowercase().contains(f)
    }

    fn sorted(&self, t: usize, mut v: Vec<Src>) -> Vec<Src> {
        let (c, desc) = (self.tables[t].sort, self.tables[t].desc);
        let mut k: Vec<(Key, String, u64, Src)> =
            v.drain(..).map(|s| (self.key(t, s, c), self.text(t, s, Name).to_lowercase(), self.id(t, s), s)).collect();
        k.sort_by(|a, b| {
            let o = match (&a.0, &b.0) {
                (Key::Num(x), Key::Num(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
                (Key::Text(x), Key::Text(y)) => x.cmp(y),
                _ => Ordering::Equal,
            };
            // Ties keep a fixed order so rows do not jump around.
            (if desc { o.reverse() } else { o }).then_with(|| a.1.cmp(&b.1)).then(a.2.cmp(&b.2))
        });
        k.into_iter().map(|x| x.3).collect()
    }

    pub fn id(&self, t: usize, src: Src) -> u64 {
        let s = self.snap.as_ref();
        match src {
            Src::Section(c, _) => c as u64 + 1,
            Src::Group(g) => s.map_or(0, |s| s.groups[g as usize].id),
            Src::Proc(p) => s.map_or(0, |s| proc_id(&s.procs[p as usize])),
            Src::User(u) => 1 << 60 | self.users[u as usize].uid as u64,
            Src::Item(i) => match t {
                HISTORY => text_id(&self.usage[i as usize].0),
                STARTUP => text_id(&self.startup[i as usize].file),
                _ => text_id(&self.services[i as usize].name) ^ self.services[i as usize].user as u64,
            },
        }
    }

    fn build(&self, t: usize) -> Vec<Row> {
        let tab = &self.tables[t];
        let f = tab.filter.as_str();
        let mut out: Vec<Row> = Vec::new();
        let plain = |src| Row { id: self.id(t, src), src, depth: 0, expandable: false, expanded: false };
        let has = |s: &str| f.is_empty() || s.to_lowercase().contains(f);
        match t {
            HISTORY => {
                let v = (0..self.usage.len()).filter(|&i| has(&self.usage[i].0)).map(|i| Src::Item(i as u32));
                out.extend(self.sorted(t, v.collect()).into_iter().map(plain));
                return out;
            }
            STARTUP => {
                let v = (0..self.startup.len()).filter(|&i| has(&self.startup[i].name));
                out.extend(self.sorted(t, v.map(|i| Src::Item(i as u32)).collect()).into_iter().map(plain));
                return out;
            }
            SERVICES => {
                let v = (0..self.services.len())
                    .filter(|&i| has(&self.services[i].name) || has(&self.services[i].desc));
                out.extend(self.sorted(t, v.map(|i| Src::Item(i as u32)).collect()).into_iter().map(plain));
                return out;
            }
            _ => {}
        }
        let Some(s) = &self.snap else { return out };
        let kthreads = self.cfg.on("show.kthreads");
        match t {
            _ if t == DETAILS || (t == PROCESSES && self.cfg.get("proc.view") == "all") => {
                let v = (0..s.procs.len() as u32)
                    .filter(|&i| kthreads || !s.procs[i as usize].kthread)
                    .filter(|&i| f.is_empty() || self.matches(s, i, f));
                let mut v: Vec<Src> = v.map(Src::Proc).collect();
                if t == PROCESSES && !kthreads {
                    // One row stands for all kernel threads, so the list adds up.
                    let k = s.groups.iter().position(|g| g.kernel && g.name.to_lowercase().contains(f));
                    v.extend(k.map(|i| Src::Group(i as u32)));
                }
                out.extend(self.sorted(t, v).into_iter().map(plain));
            }
            USERS => {
                for u in self.sorted(t, (0..self.users.len() as u32).map(Src::User).collect()) {
                    let Src::User(i) = u else { continue };
                    let m: Vec<Src> = self.users[i as usize]
                        .members
                        .iter()
                        .filter(|&&p| f.is_empty() || self.matches(s, p, f))
                        .map(|&p| Src::Proc(p))
                        .collect();
                    if m.is_empty() {
                        continue;
                    }
                    let id = self.id(t, u);
                    let open = tab.expanded.contains(&id) || !f.is_empty();
                    out.push(Row { id, src: u, depth: 0, expandable: true, expanded: open });
                    if open {
                        out.extend(self.sorted(t, m).into_iter().map(|c| Row { depth: 1, ..plain(c) }));
                    }
                }
            }
            _ => {
                let mut cats: [Vec<Src>; 3] = Default::default();
                for (i, g) in s.groups.iter().enumerate() {
                    if t == COMPACT && g.cat != APP {
                        continue;
                    }
                    if !has(&g.name) && !g.members.iter().any(|&m| self.matches(s, m, f)) {
                        continue;
                    }
                    let c = if self.by_type || t == COMPACT { g.cat } else { APP };
                    cats[c as usize].push(Src::Group(i as u32));
                }
                for (c, list) in cats.into_iter().enumerate() {
                    if list.is_empty() {
                        continue;
                    }
                    if self.by_type && t != COMPACT {
                        out.push(plain(Src::Section(c as u8, list.len() as u32)));
                    }
                    for g in self.sorted(t, list) {
                        let Src::Group(i) = g else { continue };
                        let grp = &s.groups[i as usize];
                        let id = grp.id;
                        let many = grp.members.len() > 1 && t != COMPACT;
                        let hit = !f.is_empty() && !has(&grp.name);
                        let open = many && (tab.expanded.contains(&id) || hit);
                        out.push(Row { id, src: g, depth: 0, expandable: many, expanded: open });
                        if open {
                            let m = grp.members.iter().filter(|&&m| !hit || self.matches(s, m, f));
                            let m = self.sorted(t, m.map(|&m| Src::Proc(m)).collect());
                            out.extend(m.into_iter().map(|c| Row { depth: 1, ..plain(c) }));
                        }
                    }
                }
            }
        }
        out
    }

    fn agg(&self, src: Src) -> Option<Agg> {
        let s = self.snap.as_ref()?;
        Some(match src {
            Src::Group(g) => self.groups[g as usize].clone(),
            Src::User(u) => self.users[u as usize].agg.clone(),
            Src::Proc(p) => self.sum(std::iter::once(&s.procs[p as usize])),
            _ => return None,
        })
    }

    /// The process a row stands for (the main one, for a group).
    pub fn main_proc(&self, src: Src) -> Option<&Proc> {
        let s = self.snap.as_ref()?;
        match src {
            Src::Group(g) => s.procs.get(s.groups[g as usize].main as usize),
            Src::Proc(p) => s.procs.get(p as usize),
            _ => None,
        }
    }

    pub fn members(&self, src: Src) -> Vec<Proc> {
        let Some(s) = self.snap.as_ref() else { return Vec::new() };
        match src {
            Src::Group(g) => s.groups[g as usize].members.iter().map(|&m| s.procs[m as usize].clone()).collect(),
            Src::Proc(p) => vec![s.procs[p as usize].clone()],
            _ => Vec::new(),
        }
    }

    /// A process and everything it started.
    pub fn tree(&self, src: Src) -> Vec<Proc> {
        let mut v = self.members(src);
        let Some(s) = self.snap.as_ref() else { return v };
        let mut have: HashSet<i32> = v.iter().map(|p| p.pid).collect();
        loop {
            let more: Vec<Proc> =
                s.procs.iter().filter(|p| have.contains(&p.ppid) && !have.contains(&p.pid)).cloned().collect();
            if more.is_empty() {
                return v;
            }
            have.extend(more.iter().map(|p| p.pid));
            v.extend(more);
        }
    }

    pub fn find(&self, t: usize, id: u64) -> Option<Src> {
        self.tables[t].rows.iter().find(|r| r.id == id).map(|r| r.src)
    }

    pub fn flags(&self, t: usize, r: &Row) -> u32 {
        let mut f = 0;
        if r.expandable {
            f |= F_EXPANDABLE;
        }
        if r.expanded {
            f |= F_EXPANDED;
        }
        let Some(s) = &self.snap else { return f };
        match r.src {
            Src::Section(..) => f |= F_SECTION,
            Src::Group(g) => {
                let (g, a) = (&s.groups[g as usize], &self.groups[g as usize]);
                f |= F_PROC;
                if g.cat == SYSTEM {
                    f |= F_SYSTEM;
                }
                if g.kernel {
                    f |= F_KERNEL;
                }
                if a.suspended && !g.kernel {
                    f |= F_SUSPENDED;
                }
                if a.estimated {
                    f |= F_ESTIMATED;
                }
            }
            Src::Proc(p) => {
                let p = &s.procs[p as usize];
                f |= F_PROC;
                if p.kthread {
                    f |= F_KERNEL;
                }
                if p.state == b'T' {
                    f |= F_SUSPENDED;
                }
                if !p.mem_exact {
                    f |= F_ESTIMATED;
                }
                if s.groups[p.group as usize].cat == SYSTEM {
                    f |= F_SYSTEM;
                }
            }
            Src::User(_) => {}
            Src::Item(i) => {
                let i = i as usize;
                if t == STARTUP && !self.startup[i].enabled {
                    f |= F_DIM;
                }
                if t == SERVICES {
                    if self.services[i].active != "active" {
                        f |= F_DIM;
                    }
                    if self.services[i].user {
                        f |= F_USER_UNIT;
                    }
                }
            }
        }
        f
    }

    pub fn icon(&self, t: usize, src: Src) -> &str {
        let Some(s) = &self.snap else { return "" };
        match src {
            Src::Group(g) if s.groups[g as usize].kernel => "@gear",
            Src::Group(g) if s.groups[g as usize].icon.is_empty() => "@app",
            Src::Group(g) => &s.groups[g as usize].icon,
            Src::Proc(p) => {
                let g = &s.groups[s.procs[p as usize].group as usize];
                if g.kernel {
                    "@gear"
                } else if g.icon.is_empty() {
                    "@app"
                } else {
                    &g.icon
                }
            }
            Src::User(_) => "@user",
            Src::Item(i) if t == HISTORY => match &*self.usage[i as usize].1.icon {
                "" => "@app",
                x => x,
            },
            Src::Item(i) if t == STARTUP => match self.startup[i as usize].icon.as_str() {
                "" => "@app",
                x => x,
            },
            Src::Item(_) => "@gear",
            _ => "",
        }
    }

    fn status(&self, src: Src, a: &Agg, details: bool) -> &'static str {
        if a.suspended {
            return "Suspended";
        }
        match (src, self.snap.as_ref()) {
            (Src::Proc(p), Some(s)) => match s.procs[p as usize].state {
                b'Z' => "Zombie",
                b'D' if details => "Disk wait",
                _ if details => "Running",
                _ => "",
            },
            _ => "",
        }
    }

    fn key(&self, t: usize, src: Src, c: Col) -> Key {
        use Key::*;
        if let Src::Item(i) = src {
            let i = i as usize;
            return match (t, c) {
                (HISTORY, HCpu) => Num(self.usage[i].1.cpu_ns as f64),
                (HISTORY, HRead) => Num(self.usage[i].1.read as f64),
                (HISTORY, HWritten) => Num(self.usage[i].1.written as f64),
                (HISTORY, HNet) => Num(self.usage[i].1.net as f64),
                (HISTORY, HPeak) => Num(self.usage[i].1.peak as f64),
                (SERVICES, Pid) => Num(self.services[i].pid as f64),
                _ => Text(self.text(t, src, c).to_lowercase()),
            };
        }
        let Some(a) = self.agg(src) else { return Num(0.0) };
        Num(match c {
            Cpu => a.cpu as f64,
            CpuTime => a.cpu_ns as f64,
            Mem => a.mem as f64,
            Private => a.uss as f64,
            Resident => a.rss as f64,
            Swap => a.swap as f64,
            Disk => (a.read + a.write) as f64,
            DiskR => a.read as f64,
            DiskW => a.write as f64,
            Net => a.net.unwrap_or(-1.0) as f64,
            Gpu => a.gpu as f64,
            Vram => a.vram as f64,
            Gtt => a.gtt as f64,
            Threads => a.threads as f64,
            Pid => self.main_proc(src).map_or(0.0, |p| p.pid as f64),
            Parent => self.main_proc(src).map_or(0.0, |p| p.ppid as f64),
            Nice => self.main_proc(src).map_or(0.0, |p| -p.nice as f64),
            _ => return Text(self.text(t, src, c).to_lowercase()),
        })
    }

    pub fn text(&self, t: usize, src: Src, c: Col) -> String {
        let u = &self.units;
        let dash = || "\u{2014}".to_string();
        if let Src::Section(cat, n) = src {
            if c != Name {
                return String::new();
            }
            let n = fmt::group(n as f64, 0);
            return match cat {
                APP if self.by_type => format!("Apps ({n})"),
                BACKGROUND => format!("Background processes ({n})"),
                _ => format!("System processes ({n})"),
            };
        }
        if let Src::Item(i) = src {
            let i = i as usize;
            return match t {
                HISTORY => {
                    let (n, h) = &self.usage[i];
                    match c {
                        HCpu => fmt::hms(h.cpu_ns / 1_000_000_000),
                        HRead => u.size(h.read),
                        HWritten => u.size(h.written),
                        HNet => u.size(h.net),
                        HPeak => u.mem(h.peak),
                        _ => n.to_string(),
                    }
                }
                STARTUP => {
                    let s = &self.startup[i];
                    match c {
                        SEnabled => if s.enabled { "Enabled" } else { "Disabled" }.into(),
                        SSource => s.source.into(),
                        Cmd => s.command.clone(),
                        _ => s.name.clone(),
                    }
                }
                _ => {
                    let s = &self.services[i];
                    match c {
                        Pid if s.pid > 0 => s.pid.to_string(),
                        Pid => String::new(),
                        Desc => s.desc.clone(),
                        SStatus => match (s.active.as_str(), s.sub.as_str()) {
                            ("active", "running") => "Running".into(),
                            ("active", _) => "Active".into(),
                            ("inactive", _) => "Stopped".into(),
                            ("failed", _) => "Failed".into(),
                            (a, _) => {
                                let mut a = a.to_string();
                                if let Some(f) = a.get_mut(0..1) {
                                    f.make_ascii_uppercase();
                                }
                                a
                            }
                        },
                        SGroup => if s.user { "User" } else { "System" }.into(),
                        _ => crate::apps::unescape(s.name.trim_end_matches(".service")),
                    }
                }
            };
        }
        let Some(s) = &self.snap else { return String::new() };
        if c == Name {
            return match src {
                Src::Group(g) => {
                    let g = &s.groups[g as usize];
                    if g.members.len() > 1 && t != COMPACT {
                        format!("{} ({})", g.name, g.members.len())
                    } else {
                        g.name.to_string()
                    }
                }
                Src::User(x) => {
                    let x = &self.users[x as usize];
                    format!("{} ({})", x.name, x.members.len())
                }
                Src::Proc(p) => s.procs[p as usize].info.name.to_string(),
                _ => String::new(),
            };
        }
        let Some(a) = self.agg(src) else { return String::new() };
        let est = |v: u64| if a.estimated { format!("~{}", u.mem(v)) } else { u.mem(v) };
        let io = |v: f32| if a.io_known || v > 0.0 { u.disk(v) } else { dash() };
        match c {
            Cpu => u.cpu(a.cpu),
            CpuTime => fmt::hms(a.cpu_ns / 1_000_000_000),
            Mem => {
                if self.metric == 2 {
                    u.mem(a.mem)
                } else {
                    est(a.mem)
                }
            }
            Private => est(a.uss),
            Resident => u.mem(a.rss),
            Swap => u.mem(a.swap),
            Disk => io(a.read + a.write),
            DiskR => io(a.read),
            DiskW => io(a.write),
            Net => a.net.map(|n| u.net_list(n)).unwrap_or_else(|| if matches!(src, Src::Proc(_)) { String::new() } else { dash() }),
            Gpu => fmt::pct1(a.gpu),
            GpuEngine if a.gpu > 0.0 => format!("GPU - {}", ENGINE_NAMES[a.engine as usize]),
            GpuEngine => String::new(),
            Vram => u.mem(a.vram),
            Gtt => u.mem(a.gtt),
            Threads => a.threads.to_string(),
            Status => self.status(src, &a, t == DETAILS).into(),
            Type => match src {
                Src::Group(g) => match s.groups[g as usize].cat {
                    APP => "App",
                    BACKGROUND => "Background process",
                    _ => "System process",
                }
                .into(),
                _ => String::new(),
            },
            _ => {
                let Some(p) = self.main_proc(src) else { return String::new() };
                if matches!(src, Src::Group(g) if s.groups[g as usize].kernel) {
                    return String::new();
                }
                match c {
                    User => p.user.to_string(),
                    Pid => p.pid.to_string(),
                    Parent => p.ppid.to_string(),
                    ProcName => p.info.name.to_string(),
                    Cmd => p.info.cmdline.to_string(),
                    Path => p.info.exe.to_string(),
                    Unit => p.info.unit.to_string(),
                    Nice if p.nice == 0 => "Normal".into(),
                    Nice => format!("{} ({})", nice_name(p.nice), p.nice),
                    _ => String::new(),
                }
            }
        }
    }

    /// Background strength of a cell, 0..1, or negative for no colouring.
    pub fn heat(&self, t: usize, src: Src, c: Col) -> f32 {
        if !def(c).heat || matches!(src, Src::Section(..)) || t == DETAILS {
            return -1.0;
        }
        let Some(s) = &self.snap else { return -1.0 };
        let ram = s.sys.mem.total.max(1) as f32;
        let root = |f: f32| f.clamp(0.0, 1.0).sqrt();
        let log = |v: f32, max: f32| ((1.0 + v).ln() / (1.0 + max).ln()).clamp(0.0, 1.0);
        if let Src::Item(i) = src {
            let h = &self.usage[i as usize].1;
            let top = |f: fn(&Usage) -> u64| self.usage.iter().map(|x| f(&x.1)).max().unwrap_or(1).max(1) as f32;
            return match c {
                HCpu => root(h.cpu_ns as f32 / top(|u| u.cpu_ns)),
                HRead => root(h.read as f32 / top(|u| u.read)),
                HWritten => root(h.written as f32 / top(|u| u.written)),
                HNet => root(h.net as f32 / top(|u| u.net)),
                _ => root(h.peak as f32 / ram),
            };
        }
        let Some(a) = self.agg(src) else { return -1.0 };
        let mb = 1e6;
        match c {
            Cpu => root(a.cpu / self.units.ncpu),
            Mem => root(a.mem as f32 / ram),
            Private => root(a.uss as f32 / ram),
            Resident => root(a.rss as f32 / ram),
            Swap => root(a.swap as f32 / s.sys.mem.swap_total.max(1) as f32),
            Disk => log((a.read + a.write) / mb, 1000.0),
            DiskR => log(a.read / mb, 1000.0),
            DiskW => log(a.write / mb, 1000.0),
            Net => log(a.net.unwrap_or(0.0) / mb, 125.0),
            Gpu => root(a.gpu),
            Vram => root(a.vram as f32 / s.sys.gpus.iter().map(|g| g.vram_total).max().unwrap_or(1).max(1) as f32),
            Gtt => root(a.gtt as f32 / ram),
            _ => -1.0,
        }
    }
}
