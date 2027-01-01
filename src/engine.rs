//! Background sampling thread. Produces immutable snapshots for the UI.

use crate::apps::{self, DesktopDb};
use crate::procfs::{self, now_ns, slurp, GpuClient, GpuFds, Mem, ENGINES};
use crate::sys::{Reader, Sys};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::MetadataExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Info {
    pub comm: String,
    pub name: Arc<str>,
    pub cmdline: Box<str>,
    pub exe: Box<str>,
    pub cgroup: Arc<str>,
    pub cgid: u64,
    pub unit: Box<str>,
    pub app_id: Option<Box<str>>,
}

#[derive(Clone, Default)]
pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    pub uid: u32,
    pub user: Arc<str>,
    pub start: u64,
    pub state: u8,
    pub threads: u32,
    pub nice: i32,
    pub kthread: bool,
    pub info: Arc<Info>,
    /// CPU cores in use, 1.0 = one core fully busy.
    pub cpu: f32,
    pub cpu_ns: u64,
    pub mem: Mem,
    pub mem_exact: bool,
    /// Storage bytes per second, None if we are not allowed to know.
    pub io: Option<(f32, f32)>,
    pub gpu: f32,
    pub gpu_engine: u8,
    pub vram: u64,
    pub gtt: u64,
    pub group: u32,
}

#[derive(Clone, Default)]
pub struct Group {
    pub id: u64,
    pub name: Arc<str>,
    pub icon: Arc<str>,
    pub cat: u8,
    pub kernel: bool,
    pub members: Vec<u32>,
    pub main: u32,
    pub cgids: Vec<u64>,
    pub net: Option<(f32, f32)>,
}

pub struct Window {
    pub pid: i32,
    pub app: String,
}

pub struct Snapshot {
    pub sys: Sys,
    pub procs: Vec<Proc>,
    pub groups: Vec<Group>,
    pub gpu_engines: [f32; ENGINES],
    /// Seconds covered by this sample.
    pub secs: f32,
    pub net_known: bool,
    /// Whether per process memory was refreshed for this sample.
    pub detailed: bool,
    pub cost_ms: f32,
}

#[derive(Clone, Default)]
pub struct Usage {
    pub icon: Arc<str>,
    pub cpu_ns: u64,
    pub read: u64,
    pub written: u64,
    pub net: u64,
    pub peak: u64,
}

pub struct Shared {
    pub latest: Mutex<Option<Arc<Snapshot>>>,
    pub windows: Mutex<Option<Vec<Window>>>,
    pub usage: Mutex<HashMap<Arc<str>, Usage>>,
    pub helper: Mutex<Option<Helper>>,
    pub helper_state: AtomicU8,
    pub helper_error: Mutex<String>,
    /// The helper can count network traffic.
    pub helper_net: AtomicBool,
    /// The helper that reads may also control, because polkit asked for both.
    pub helper_full: AtomicBool,
    /// The one that ends and changes processes of others.
    pub control: Mutex<Option<Helper>>,
    pub control_state: AtomicU8,
    /// Milliseconds between samples, 0 = paused.
    pub interval: AtomicU32,
    /// The visible page needs per process details.
    pub detail: AtomicBool,
    kick: Mutex<bool>,
    cond: Condvar,
}

pub static SHARED: std::sync::LazyLock<Shared> = std::sync::LazyLock::new(|| Shared {
    latest: Mutex::new(None),
    windows: Mutex::new(None),
    usage: Mutex::new(HashMap::new()),
    helper: Mutex::new(None),
    helper_state: AtomicU8::new(0),
    helper_error: Mutex::new(String::new()),
    helper_net: AtomicBool::new(false),
    helper_full: AtomicBool::new(false),
    control: Mutex::new(None),
    control_state: AtomicU8::new(0),
    interval: AtomicU32::new(1000),
    detail: AtomicBool::new(true),
    kick: Mutex::new(false),
    cond: Condvar::new(),
});

pub const HELPER_OFF: u8 = 0;
pub const HELPER_ASKING: u8 = 1;
pub const HELPER_ON: u8 = 2;
pub const HELPER_FAILED: u8 = 3;

/// Take a sample as soon as possible.
pub fn kick() {
    *SHARED.kick.lock().unwrap() = true;
    SHARED.cond.notify_all();
}

pub struct Helper {
    child: Child,
    tx: ChildStdin,
    rx: BufReader<ChildStdout>,
    pub net: bool,
}

#[derive(Default)]
struct HelperData {
    procs: HashMap<i32, (Mem, (u64, u64), Vec<GpuClient>)>,
    net: HashMap<u64, (u64, u64)>,
}

const POLICY: &str = "/usr/share/polkit-1/actions/org.jarvis.helper.policy";

impl Helper {
    fn path() -> Option<std::path::PathBuf> {
        // Prefer the installed copy, which only root can modify.
        let near = std::env::current_exe().ok()?.parent()?.join("jarvis-helper");
        ["/usr/local/lib/jarvis/jarvis-helper".into(), "/usr/lib/jarvis/jarvis-helper".into(), near]
            .into_iter()
            .find(|p: &std::path::PathBuf| p.exists())
    }

    /// Whether polkit knows reading and controlling as separate permissions.
    /// Only then can it remember one of them.
    pub fn separate() -> bool {
        let p = Self::path().unwrap_or_default();
        p.starts_with("/usr")
            && std::fs::read_to_string(POLICY).is_ok_and(|t| t.contains(".remember\"") && t.contains(&*p.to_string_lossy()))
    }

    /// Whether reading works without asking for a password.
    fn remembered() -> bool {
        Command::new("pkcheck")
            .args(["--action-id", "org.jarvis.helper.read", "--process", &std::process::id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    /// Start the helper that reads, asking for the administrator password if
    /// needed. With `once`, that password is the last one.
    pub fn launch(once: bool, done: fn()) {
        Self::launch_in(&SHARED.helper, &SHARED.helper_state, done, move || {
            let mode = match Self::separate() {
                false => "",
                true if once && !Self::remembered() => "remember",
                true => "read",
            };
            let h = Self::start(mode)?;
            SHARED.helper_net.store(h.net, Relaxed);
            SHARED.helper_full.store(mode.is_empty(), Relaxed);
            Ok(h)
        });
    }

    /// Start the helper that ends and changes processes.
    pub fn launch_control(done: fn()) {
        Self::launch_in(&SHARED.control, &SHARED.control_state, done, || Self::start("control"));
    }

    fn launch_in(
        slot: &'static Mutex<Option<Helper>>,
        state: &'static AtomicU8,
        done: fn(),
        start: impl FnOnce() -> Result<Helper, String> + Send + 'static,
    ) {
        if matches!(state.load(Relaxed), HELPER_ASKING | HELPER_ON) {
            return;
        }
        state.store(HELPER_ASKING, Relaxed);
        std::thread::spawn(move || {
            match start() {
                Ok(h) => {
                    *slot.lock().unwrap() = Some(h);
                    state.store(HELPER_ON, Relaxed);
                }
                Err(e) => {
                    *SHARED.helper_error.lock().unwrap() = e;
                    state.store(HELPER_FAILED, Relaxed);
                }
            }
            kick();
            done();
        });
    }

    /// Ask for the password again from now on. Needs none itself.
    pub fn forget() {
        std::thread::spawn(|| {
            if Self::separate() && Self::remembered() {
                if let Ok(mut h) = Self::start("read") {
                    h.command("forget");
                    h.close();
                }
            }
        });
    }

    /// Whether processes of others can be ended and changed right now.
    pub fn can_control() -> bool {
        SHARED.control_state.load(Relaxed) == HELPER_ON
            || SHARED.helper_state.load(Relaxed) == HELPER_ON && SHARED.helper_full.load(Relaxed)
    }

    /// Have a process ended or changed. Returns 0 or an errno value.
    pub fn control(cmd: &str) -> i32 {
        if SHARED.control_state.load(Relaxed) == HELPER_ON {
            let mut g = SHARED.control.lock().unwrap();
            let r = g.as_mut().map_or(libc::EPERM, |h| h.command(cmd));
            if r == libc::EPIPE {
                *g = None;
                SHARED.control_state.store(HELPER_OFF, Relaxed);
            }
            r
        } else if Self::can_control() {
            SHARED.helper.lock().unwrap().as_mut().map_or(libc::EPERM, |h| h.command(cmd))
        } else {
            libc::EPERM
        }
    }

    fn start(mode: &str) -> Result<Self, String> {
        let p = Self::path().ok_or("jarvis-helper was not found next to the program.")?;
        let copy = Self::outside_fuse(&p)?;
        let r = Self::start_at(copy.as_deref().unwrap_or(&p), mode);
        // It is loaded by now.
        if let Some(c) = copy {
            let _ = std::fs::remove_file(c);
        }
        r
    }

    /// Inside an AppImage the helper lies on a FUSE file system, which not even
    /// root may read when another user mounted it. Make a copy root can run.
    fn outside_fuse(p: &std::path::Path) -> Result<Option<std::path::PathBuf>, String> {
        use std::os::unix::{ffi::OsStrExt, fs::OpenOptionsExt};
        const FUSE: i64 = 0x6573_5546;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        let mut s: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statfs(c.as_ptr(), &mut s) } != 0 || s.f_type as i64 != FUSE {
            return Ok(None);
        }
        let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set.")?;
        let to = std::path::Path::new(&dir).join(format!("jarvis-helper-{}", std::process::id()));
        let copy = || {
            let _ = std::fs::remove_file(&to);
            // Never follows something already there.
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o500).open(&to)?;
            std::io::copy(&mut std::fs::File::open(p)?, &mut f)
        };
        copy().map_err(|e| format!("Could not prepare jarvis-helper: {e}"))?;
        Ok(Some(to))
    }

    fn start_at(p: &std::path::Path, mode: &str) -> Result<Self, String> {
        let mut child = Command::new("pkexec")
            .arg(p)
            .args((!mode.is_empty()).then_some(mode))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not run pkexec: {e}"))?;
        let tx = child.stdin.take().unwrap();
        let mut rx = BufReader::new(child.stdout.take().unwrap());
        let mut l = String::new();
        let _ = rx.read_line(&mut l);
        if !l.starts_with("ready") {
            let _ = child.wait();
            return Err("Administrator access was not granted.".into());
        }
        Ok(Self { child, tx, rx, net: l.trim() == "ready net" })
    }

    fn read(&mut self, pids: &[i32]) -> Option<HelperData> {
        let mut q = String::from("read");
        for p in pids {
            q.push(' ');
            q.push_str(&p.to_string());
        }
        q.push('\n');
        self.tx.write_all(q.as_bytes()).ok()?;
        let mut d = HelperData::default();
        let mut l = String::new();
        loop {
            l.clear();
            if self.rx.read_line(&mut l).ok()? == 0 {
                return None;
            }
            if l.starts_with('.') {
                return Some(d);
            }
            let v: Vec<u64> = l[1..].split_ascii_whitespace().filter_map(|x| x.parse().ok()).collect();
            match l.as_bytes()[0] {
                b'p' if v.len() >= 7 => {
                    let gpu = v[7..]
                        .chunks_exact(3 + ENGINES)
                        .map(|c| GpuClient { id: c[0], vram: c[1], gtt: c[2], eng: c[3..].try_into().unwrap() })
                        .collect();
                    let m = Mem { pss: v[1], uss: v[2], rss: v[3], swap: v[4] };
                    d.procs.insert(v[0] as i32, (m, (v[5], v[6]), gpu));
                }
                b'n' if v.len() == 3 => {
                    d.net.insert(v[0], (v[1], v[2]));
                }
                _ => {}
            }
        }
    }

    pub fn command(&mut self, c: &str) -> i32 {
        let mut l = String::new();
        if writeln!(self.tx, "{c}").is_err() || self.rx.read_line(&mut l).is_err() {
            return libc::EPIPE;
        }
        l.trim().parse().unwrap_or(libc::EIO)
    }

    fn close(mut self) {
        drop(self.tx);
        let _ = self.child.wait();
    }

    pub fn stop() {
        if let Some(h) = SHARED.helper.lock().unwrap().take() {
            h.close();
        }
        SHARED.helper_state.store(HELPER_OFF, Relaxed);
    }

    pub fn stop_control() {
        if let Some(h) = SHARED.control.lock().unwrap().take() {
            h.close();
        }
        SHARED.control_state.store(HELPER_OFF, Relaxed);
    }
}

struct Track {
    start: u64,
    seen: u64,
    born: u64,
    uid: u32,
    user: Arc<str>,
    info: Arc<Info>,
    cpu: (u64, u64),
    ppid: i32,
    io: Option<(u64, u64, u64)>,
    /// Totals of exited children that will show up, or already have, in this
    /// process's own counters: (read, written, last sample to expect it in).
    inherited: Vec<(u64, u64, u64)>,
    rss: u64,
    mem: Mem,
    mem_exact: bool,
    mem_at: u64,
    mem_cost: u64,
    denied: bool,
    fds: GpuFds,
    gpu: Vec<GpuClient>,
    gpu_at: u64,
}

#[derive(Default)]
struct Sampler {
    tick: u64,
    last: u64,
    tracks: HashMap<i32, Track>,
    users: HashMap<u32, Arc<str>>,
    cgroups: HashMap<Arc<str>, u64>,
    net: HashMap<u64, (u64, u64)>,
    net_at: u64,
    db: DesktopDb,
    buf: Vec<u8>,
}

pub fn user_name(uid: u32) -> Arc<str> {
    unsafe {
        let mut pw: libc::passwd = std::mem::zeroed();
        let mut b = vec![0i8 as libc::c_char; 4096];
        let mut res = std::ptr::null_mut();
        if libc::getpwuid_r(uid, &mut pw, b.as_mut_ptr(), b.len(), &mut res) == 0 && !res.is_null() {
            return std::ffi::CStr::from_ptr(pw.pw_name).to_string_lossy().as_ref().into();
        }
    }
    uid.to_string().as_str().into()
}

impl Sampler {
    fn info(&mut self, pid: i32, comm: &str, kthread: bool) -> Info {
        let mut i = Info {
            comm: comm.to_string(),
            name: comm.into(),
            cmdline: "".into(),
            exe: "".into(),
            cgroup: "".into(),
            cgid: 0,
            unit: "".into(),
            app_id: None,
        };
        if kthread {
            return i;
        }
        if let Ok(s) = slurp(&format!("/proc/{pid}/cmdline"), &mut self.buf) {
            let s = &s[..s.len().min(2048)];
            let t = String::from_utf8_lossy(s);
            let argv: Vec<&str> = t.split('\0').filter(|a| !a.is_empty()).collect();
            i.exe = apps::exe_path(pid, argv.first().unwrap_or(&"")).into();
            i.name = apps::full_name(comm, &argv, &i.exe).as_str().into();
            i.cmdline = argv.join(" ").into();
        }
        if let Ok(s) = slurp(&format!("/proc/{pid}/cgroup"), &mut self.buf) {
            let t = String::from_utf8_lossy(s);
            if let Some(p) = t.lines().find_map(|l| l.strip_prefix("0::")) {
                let (path, id) = match self.cgroups.get_key_value(p) {
                    Some((k, v)) => (k.clone(), *v),
                    None => {
                        let k: Arc<str> = p.into();
                        let id = std::fs::metadata(format!("/sys/fs/cgroup{p}")).map(|m| m.ino()).unwrap_or(0);
                        self.cgroups.insert(k.clone(), id);
                        (k, id)
                    }
                };
                let u = apps::unit_of(&path);
                i.app_id = apps::app_id(u).map(Into::into);
                i.unit = if u.contains('\\') { apps::unescape(u).into() } else { u.into() };
                i.cgroup = path;
                i.cgid = id;
            }
        }
        i
    }

    fn sample(&mut self, rd: &mut Reader, detail: bool) -> Snapshot {
        let t0 = now_ns();
        let first = self.last == 0;
        let span = t0 - self.last;
        let sys = rd.sample();
        self.tick += 1;
        let tick = self.tick;

        let mut procs: Vec<Proc> = Vec::with_capacity(self.tracks.len() + 16);
        let mut denied: Vec<i32> = Vec::new();
        let mut io_now: HashMap<i32, (u64, u64, u64)> = HashMap::new();
        let mut engines = [0f32; ENGINES];
        // GPU clients already counted: descriptors can be shared by processes.
        let mut clients: HashSet<u64> = HashSet::new();
        let helper_on = SHARED.helper_state.load(Relaxed) == HELPER_ON;
        let mut buf = std::mem::take(&mut self.buf);
        for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
            let Some(st) = procfs::stat(pid, &mut buf) else { continue };
            let t = now_ns();
            let Some(cpu) = procfs::cpu_clock_ns(pid) else { continue };
            let kthread = st.flags & 0x0020_0000 != 0;

            if self.tracks.get(&pid).is_none_or(|k| k.start != st.start) {
                let Ok(md) = std::fs::metadata(format!("/proc/{pid}")) else { continue };
                let uid = md.uid();
                let user = self.users.entry(uid).or_insert_with(|| user_name(uid)).clone();
                let info = Arc::new(self.info(pid, &st.comm, kthread));
                self.tracks.insert(
                    pid,
                    Track {
                        start: st.start,
                        seen: tick,
                        born: tick,
                        uid,
                        user,
                        info,
                        // A process that appeared since the last sample did all
                        // of its work in this interval, so count it from zero.
                        cpu: if first { (t, cpu) } else { (t - span, 0) },
                        ppid: st.ppid,
                        io: if first { None } else { Some((t - span, 0, 0)) },
                        inherited: Vec::new(),
                        rss: 0,
                        mem: Mem::default(),
                        mem_exact: false,
                        mem_at: 0,
                        mem_cost: 0,
                        denied: false,
                        fds: GpuFds::default(),
                        gpu: Vec::new(),
                        gpu_at: 0,
                    },
                );
            }
            // Programs rename themselves, exec others and are moved between
            // cgroups shortly after starting.
            let k = &self.tracks[&pid];
            let age = tick - k.born;
            if !kthread && (k.info.comm != st.comm || matches!(age, 1 | 3 | 8) || age % 64 == 63) {
                let info = Arc::new(self.info(pid, &st.comm, false));
                let uid = std::fs::metadata(format!("/proc/{pid}")).map(|m| m.uid()).unwrap_or(0);
                let user = self.users.entry(uid).or_insert_with(|| user_name(uid)).clone();
                let k = self.tracks.get_mut(&pid).unwrap();
                (k.info, k.uid, k.user) = (info, uid, user);
            }
            let k = self.tracks.get_mut(&pid).unwrap();
            k.seen = tick;
            k.ppid = st.ppid;
            let dt = (t - k.cpu.0).max(1);
            let cores = cpu.saturating_sub(k.cpu.1) as f64 / dt as f64;
            k.cpu = (t, cpu);

            let mut p = Proc {
                pid,
                ppid: st.ppid,
                uid: k.uid,
                user: k.user.clone(),
                start: st.start,
                state: st.state,
                threads: st.threads,
                nice: st.nice,
                kthread,
                info: k.info.clone(),
                cpu: cores as f32,
                cpu_ns: cpu,
                mem: Mem::default(),
                mem_exact: true,
                io: Some((0.0, 0.0)),
                gpu: 0.0,
                gpu_engine: 0,
                vram: 0,
                gtt: 0,
                group: 0,
            };
            if !kthread {
                p.io = None;
                if tick % 32 == pid as u64 % 32 {
                    k.denied = false; // permissions can change, try again
                }
                if !k.denied {
                    match procfs::io(pid, &mut buf) {
                        Ok((r, w)) => {
                            io_now.insert(pid, (t, r, w));
                        }
                        Err(libc::EACCES | libc::EPERM) => k.denied = true,
                        Err(_) => {}
                    }
                }
                if k.denied {
                    denied.push(pid);
                }
                // Exact memory means a page table walk. Skip it when nothing
                // changed, and never spend over 2.5% of the time on one process.
                let changed = st.rss_pages != k.rss;
                let old = t - k.mem_at > 6_000_000_000 + (pid as u64 % 8) * 500_000_000;
                if detail && !k.denied && (changed || old) {
                    if t - k.mem_at > k.mem_cost * 40 {
                        match procfs::smaps(pid, &mut buf) {
                            Ok(m) => {
                                k.mem_at = t;
                                k.mem_cost = now_ns() - t;
                                (k.mem, k.mem_exact, k.rss) = (m, true, st.rss_pages);
                            }
                            Err(libc::EACCES | libc::EPERM) => {
                                k.denied = true;
                                denied.push(pid);
                            }
                            Err(_) => {}
                        }
                    } else {
                        let page = 4096i64.max(unsafe { libc::sysconf(libc::_SC_PAGESIZE) });
                        let d = (st.rss_pages as i64 - k.rss as i64) * page;
                        let adj = |v: u64| (v as i64 + d).max(0) as u64;
                        k.mem.pss = adj(k.mem.pss);
                        k.mem.uss = adj(k.mem.uss);
                        k.mem.rss = adj(k.mem.rss);
                        k.rss = st.rss_pages;
                    }
                }
                if k.denied && detail && !helper_on && (changed || k.mem_exact) {
                    if let Some(m) = procfs::status_mem(pid, &mut buf) {
                        (k.mem, k.mem_exact, k.rss) = (m, false, st.rss_pages);
                    }
                }
                if detail && !k.denied {
                    let g = procfs::gpu(pid, &mut k.fds, t, &mut buf);
                    Self::gpu_rate(k, &mut p, t, g, &mut clients, &mut engines);
                }
                p.mem = k.mem;
                p.mem_exact = k.mem_exact;
            }
            procs.push(p);
        }
        self.buf = buf;
        if tick % 256 == 0 {
            self.cgroups.retain(|k, _| Arc::strong_count(k) > 1);
        }

        // Fill in what only root may read.
        let mut net_rate: HashMap<u64, (f32, f32)> = HashMap::new();
        let mut net_known = false;
        let mut net_bytes: HashMap<u64, u64> = HashMap::new();
        {
            let mut guard = SHARED.helper.lock().unwrap();
            if let Some(h) = guard.as_mut() {
                match h.read(if detail { &denied } else { &[] }) {
                    Some(d) => {
                        let t = now_ns();
                        for p in procs.iter_mut() {
                            let Some((m, io, g)) = d.procs.get(&p.pid) else { continue };
                            let Some(k) = self.tracks.get_mut(&p.pid) else { continue };
                            (p.mem, p.mem_exact) = (*m, true);
                            (k.mem, k.mem_exact) = (*m, true);
                            io_now.insert(p.pid, (t, io.0, io.1));
                            Self::gpu_rate(k, p, t, g.clone(), &mut clients, &mut engines);
                        }
                        if h.net {
                            net_known = self.net_at != 0;
                            let secs = (t - self.net_at) as f32 / 1e9;
                            for (id, v) in &d.net {
                                let o = self.net.get(id).copied().unwrap_or((0, 0));
                                let dv = (v.0.saturating_sub(o.0), v.1.saturating_sub(o.1));
                                net_rate.insert(*id, (dv.0 as f32 / secs, dv.1 as f32 / secs));
                                net_bytes.insert(*id, dv.0 + dv.1);
                            }
                            self.net = d.net;
                            self.net_at = t;
                        }
                    }
                    None => {
                        *guard = None;
                        SHARED.helper_state.store(HELPER_OFF, Relaxed);
                    }
                }
            } else {
                self.net_at = 0;
            }
        }

        self.settle_exits(tick);
        for p in procs.iter_mut() {
            if let (Some(&(t, r, w)), Some(k)) = (io_now.get(&p.pid), self.tracks.get_mut(&p.pid)) {
                p.io = Self::io_rate(k, tick, t, r, w);
            }
        }

        procs.sort_unstable_by_key(|p| p.pid);
        let mut groups = {
            let w = SHARED.windows.lock().unwrap();
            apps::build(&mut procs, w.as_deref().unwrap_or(&[]), w.is_some(), &mut self.db)
        };
        for g in &mut groups {
            if net_known && !g.kernel && !g.cgids.is_empty() {
                let r = g.cgids.iter().filter_map(|c| net_rate.get(c));
                g.net = Some(r.fold((0.0, 0.0), |a, r| (a.0 + r.0, a.1 + r.1)));
            }
        }
        let secs = if first { 0.0 } else { span as f32 / 1e9 };
        if !first {
            let mut u = SHARED.usage.lock().unwrap();
            for g in &groups {
                let (mut ns, mut r, mut w, mut mem) = (0f64, 0f64, 0f64, 0u64);
                for &m in &g.members {
                    let p = &procs[m as usize];
                    ns += p.cpu as f64 * span as f64;
                    mem += p.mem.pss;
                    if let Some(io) = p.io {
                        r += io.0 as f64 * secs as f64;
                        w += io.1 as f64 * secs as f64;
                    }
                }
                if ns < 1e6 && r + w < 1.0 && !u.contains_key(&g.name) {
                    continue;
                }
                let e = u.entry(g.name.clone()).or_default();
                e.icon = g.icon.clone();
                e.cpu_ns += ns as u64;
                e.read += r as u64;
                e.written += w as u64;
                if net_known {
                    e.net += g.cgids.iter().filter_map(|c| net_bytes.get(c)).sum::<u64>();
                }
                e.peak = e.peak.max(mem);
            }
        }
        self.last = t0;
        Snapshot {
            sys,
            procs,
            groups,
            gpu_engines: engines,
            secs,
            net_known,
            detailed: detail,
            cost_ms: (now_ns() - t0) as f32 / 1e6,
        }
    }

    /// Forget processes that ended, but first tell their parents.
    ///
    /// When a process is reaped, Linux adds its I/O totals to its parent's
    /// counters. Those bytes were already shown for the child, so without this
    /// a finished copy job would appear again as a huge burst in the shell
    /// that ran it, then in the terminal that ran the shell, and so on.
    fn settle_exits(&mut self, tick: u64) {
        let gone: Vec<(i32, u64, u64)> = self
            .tracks
            .values()
            .filter(|k| k.seen != tick)
            .flat_map(|k| {
                let mut up = k.ppid;
                for _ in 0..64 {
                    match self.tracks.get(&up) {
                        Some(p) if p.seen != tick => up = p.ppid,
                        _ => break,
                    }
                }
                // Pass on what this process was itself still waiting for.
                let own = k.io.map(|(_, r, w)| (up, r, w));
                own.into_iter().chain(k.inherited.iter().map(move |i| (up, i.0, i.1))).filter(|i| i.1 + i.2 > 0)
            })
            .collect();
        for (pid, r, w) in gone {
            if let Some(k) = self.tracks.get_mut(&pid) {
                k.inherited.push((r, w, tick + 2));
            }
        }
        self.tracks.retain(|_, k| k.seen == tick);
    }

    fn io_rate(k: &mut Track, tick: u64, t: u64, r: u64, w: u64) -> Option<(f32, f32)> {
        let o = k.io.replace((t, r, w));
        Some(match o {
            Some((lt, lr, lw)) if t > lt => {
                let s = (t - lt) as f32 / 1e9;
                let (mut dr, mut dw) = (r.saturating_sub(lr), w.saturating_sub(lw));
                // The child's totals arrive all at once, so only take them off
                // an increase large enough to contain them.
                k.inherited.retain(|&(ir, iw, until)| {
                    if dr >= ir && dw >= iw {
                        dr -= ir;
                        dw -= iw;
                        return false;
                    }
                    tick < until
                });
                (dr as f32 / s, dw as f32 / s)
            }
            _ => (0.0, 0.0),
        })
    }

    fn gpu_rate(
        k: &mut Track,
        p: &mut Proc,
        t: u64,
        g: Vec<GpuClient>,
        clients: &mut HashSet<u64>,
        total: &mut [f32; ENGINES],
    ) {
        let mut e = [0f32; ENGINES];
        let dt = (t - k.gpu_at) as f32;
        for c in &g {
            if !clients.insert(c.id) {
                continue;
            }
            p.vram += c.vram;
            p.gtt += c.gtt;
            if let Some(o) = k.gpu.iter().find(|o| o.id == c.id) {
                for i in 0..ENGINES {
                    e[i] += c.eng[i].saturating_sub(o.eng[i]) as f32 / dt;
                }
            }
        }
        for (i, v) in e.iter().enumerate() {
            total[i] += *v;
            if *v > p.gpu {
                p.gpu = v.min(1.0);
                p.gpu_engine = i as u8;
            }
        }
        k.gpu = g;
        k.gpu_at = t;
    }
}

/// Take `n` samples in the calling thread (used by --dump).
pub fn sample_now(gap: Duration, n: u32) -> Snapshot {
    let (mut s, mut r) = (Sampler::default(), Reader::new());
    let mut last = s.sample(&mut r, true);
    for _ in 1..n {
        std::thread::sleep(gap);
        last = s.sample(&mut r, true);
    }
    last
}

/// Start sampling. `wake` is called from the sampler after each snapshot.
pub fn start(wake: fn()) {
    std::thread::Builder::new()
        .name("sampler".into())
        .stack_size(512 * 1024)
        .spawn(move || {
            let (mut s, mut r) = (Sampler::default(), Reader::new());
            let mut begin = Instant::now();
            let mut quick = 2; // two fast samples so the first screen has rates
            loop {
                let snap = s.sample(&mut r, SHARED.detail.load(Relaxed));
                *SHARED.latest.lock().unwrap() = Some(Arc::new(snap));
                wake();
                let mut k = SHARED.kick.lock().unwrap();
                loop {
                    if *k {
                        // Leave enough time for rates to be meaningful.
                        let min = Duration::from_millis(100);
                        let el = begin.elapsed();
                        if el < min {
                            drop(k);
                            std::thread::sleep(min - el);
                            k = SHARED.kick.lock().unwrap();
                        }
                        *k = false;
                        begin = Instant::now();
                        break;
                    }
                    let ms = if quick > 0 { 250 } else { SHARED.interval.load(Relaxed) as u64 };
                    if ms == 0 {
                        k = SHARED.cond.wait(k).unwrap();
                        continue;
                    }
                    let due = Duration::from_millis(ms);
                    let el = begin.elapsed();
                    if el >= due {
                        // Keep a steady beat instead of adding our own run time.
                        begin = if el > due * 2 { Instant::now() } else { begin + due };
                        break;
                    }
                    k = SHARED.cond.wait_timeout(k, due - el).unwrap().0;
                }
                quick = quick.max(1) - 1;
            }
        })
        .expect("sampler thread");
}
