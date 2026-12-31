//! What the interface needs from the engine, in one place.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Mutex, OnceLock};
use jarvis_core::engine::{self, Window, SHARED};
use jarvis_core::perf::Perf;
use jarvis_core::view::{self, Col, Service, Src, View};
use jarvis_core::{actions, config::Config, procfs, startup};

/// Things other threads report to the interface.
pub enum Msg {
    Tick,
    Windows(Vec<Window>),
    Services(bool, Vec<Service>),
    Activate,
    Error(String),
    /// A file chosen in the "Run new task" dialog.
    Picked(String),
    Refresh,
    Quit,
}

static QUEUE: Mutex<Vec<Msg>> = Mutex::new(Vec::new());
pub static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

pub fn post(m: Msg) {
    QUEUE.lock().unwrap().push(m);
    if let Some(w) = WAKE.get() {
        w();
    }
}

pub fn messages() -> Vec<Msg> {
    std::mem::take(&mut *QUEUE.lock().unwrap())
}

pub fn wake() {
    post(Msg::Tick);
}

#[derive(Clone)]
pub enum Op {
    Signal { tree: bool, sig: i32 },
    Nice(i32),
    Affinity(Vec<usize>),
}

/// Something to do to a row's processes, kept so that it can be tried again
/// with administrator rights.
#[derive(Clone)]
pub struct Act {
    pub t: usize,
    pub id: u64,
    pub op: Op,
    pub label: String,
}

pub struct Core {
    pub view: View,
    pub perf: Perf,
}

impl Core {
    pub fn new(cfg: Config) -> Self {
        Self { view: View::new(cfg), perf: Perf::new() }
    }

    /// Take the newest snapshot. Returns false if there was nothing new.
    pub fn tick(&mut self) -> bool {
        let Some(s) = SHARED.latest.lock().unwrap().take() else { return false };
        self.view.update(s.clone());
        if s.secs > 0.0 {
            self.perf.record(&self.view, &s);
        }
        self.perf.build(&self.view, &s);
        true
    }

    pub fn apply(&mut self) {
        set_interval(self.view.cfg.int("interval"));
        self.view.reload();
        self.rebuild();
    }

    pub fn rebuild(&mut self) {
        if let Some(s) = self.view.snap.clone() {
            self.perf.build(&self.view, &s);
        }
    }

    pub fn get(&self, k: &str) -> &str {
        self.view.cfg.get(k)
    }

    pub fn on(&self, k: &str) -> bool {
        self.view.cfg.on(k)
    }

    pub fn int(&self, k: &str) -> i64 {
        self.view.cfg.int(k)
    }

    pub fn set(&mut self, k: &str, v: &str) {
        if self.view.cfg.set(k, v) {
            self.apply();
            if k == "interval" {
                engine::kick();
            }
        }
    }

    pub fn main_proc(&self, t: usize, id: u64) -> Option<&engine::Proc> {
        self.view.find(t, id).and_then(|s| self.view.main_proc(s))
    }

    pub fn name(&self, t: usize, id: u64) -> String {
        self.view.find(t, id).map(|s| self.view.text(t, s, Col::Name)).unwrap_or_default()
    }

    /// Label and value of everything shown under Properties.
    pub fn summary(&self, t: usize, id: u64) -> Vec<(&'static str, String)> {
        let Some(p) = self.main_proc(t, id) else { return Vec::new() };
        let m = &self.view.units;
        let mut v = vec![
            ("Process:", p.info.name.to_string()),
            ("PID:", p.pid.to_string()),
            ("User:", p.user.to_string()),
            ("Image path:", p.info.exe.to_string()),
            ("Command line:", p.info.cmdline.to_string()),
            ("Systemd unit:", p.info.unit.to_string()),
        ];
        if p.mem_exact {
            v.push(("Memory (proportional):", m.mem(p.mem.pss)));
            v.push(("Memory (private):", m.mem(p.mem.uss)));
        } else {
            v.push(("Memory:", format!("about {} (exact value needs administrator readings)", m.mem(p.mem.pss))));
        }
        v.push(("Memory (resident):", m.mem(p.mem.rss)));
        v.push(("Swapped out:", m.mem(p.mem.swap)));
        v.push(("Threads:", p.threads.to_string()));
        v
    }

    pub fn affinity(&self, t: usize, id: u64) -> Vec<bool> {
        let mut v = vec![false; self.perf.hw.logical as usize];
        if let Some(p) = self.main_proc(t, id) {
            for c in procfs::get_affinity(p.pid) {
                if let Some(x) = v.get_mut(c as usize) {
                    *x = true;
                }
            }
        }
        v
    }

    /// Returns 0 or an errno value.
    pub fn perform(&self, a: &Act) -> i32 {
        let Some(s) = self.view.find(a.t, a.id) else { return libc::ESRCH };
        let list = match a.op {
            Op::Signal { tree: true, .. } => self.view.tree(s),
            _ => self.view.members(s),
        };
        if list.is_empty() {
            return libc::ESRCH;
        }
        // Test builds may only touch the process they were told to.
        #[cfg(feature = "shots")]
        if !list.iter().all(|p| std::env::var("JARVIS_TARGET").is_ok_and(|t| t == p.pid.to_string())) {
            eprintln!("not done: {}", a.label);
            return 0;
        }
        let mut res = 0;
        for p in list.iter().filter(|p| !p.kthread) {
            let r = match &a.op {
                Op::Nice(n) => actions::nice(p, *n),
                Op::Affinity(c) => actions::affinity(p, c),
                Op::Signal { sig, .. } => {
                    let r = actions::signal(p, *sig);
                    // A suspended process only notices that it should end once resumed.
                    if r == 0 && *sig == libc::SIGTERM && p.state == b'T' {
                        actions::signal(p, libc::SIGCONT);
                    }
                    // A process that is already gone is what we wanted.
                    if r == libc::ESRCH { 0 } else { r }
                }
            };
            if r != 0 {
                res = r;
            }
        }
        engine::kick();
        res
    }

    pub fn load_startup(&mut self) {
        self.view.startup = startup::list();
        self.view.touch(view::STARTUP);
    }

    pub fn startup_item(&self, id: u64) -> Option<&startup::Item> {
        match self.view.find(view::STARTUP, id) {
            Some(Src::Item(i)) => self.view.startup.get(i as usize),
            _ => None,
        }
    }

    pub fn set_services(&mut self, user: bool, list: Vec<Service>) {
        self.view.services.retain(|x| x.user != user);
        self.view.services.extend(list);
        self.view.link_services();
        self.view.touch(view::SERVICES);
    }

    pub fn unit(&self, id: u64) -> String {
        match self.view.find(view::SERVICES, id) {
            Some(Src::Item(i)) => self.view.services[i as usize].name.clone(),
            _ => String::new(),
        }
    }
}

/// 0 pauses; otherwise faster than 100 ms makes the rates meaningless.
pub fn set_interval(ms: i64) {
    SHARED.interval.store(if ms == 0 { 0 } else { ms.clamp(100, 60_000) as u32 }, Relaxed);
}

pub fn detail(on: bool) {
    if !SHARED.detail.swap(on, Relaxed) && on {
        engine::kick();
    }
}

pub fn helper_state() -> u8 {
    SHARED.helper_state.load(Relaxed)
}

pub fn error_text(e: i32) -> String {
    let s = std::io::Error::from_raw_os_error(e).to_string();
    s.split(" (os error").next().unwrap_or("").to_string()
}
