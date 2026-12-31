//! Works out which application each process belongs to.

use crate::engine::{Group, Proc, Window};
use crate::procfs::{now_ns, readlink};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub const APP: u8 = 0;
pub const BACKGROUND: u8 = 1;
pub const SYSTEM: u8 = 2;

pub struct Entry {
    pub name: Arc<str>,
    pub icon: Arc<str>,
    pub hidden: bool,
}

#[derive(Default)]
pub struct DesktopDb {
    by_id: HashMap<String, Arc<Entry>>,
    by_exe: HashMap<String, Arc<Entry>>,
    stamp: Vec<Option<std::time::SystemTime>>,
    checked: u64,
}

pub fn home() -> String {
    std::env::var("HOME").unwrap_or_else(|_| "/".into())
}

pub fn data_dirs() -> Vec<PathBuf> {
    let local = std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| format!("{}/.local/share", home()));
    let sys = std::env::var("XDG_DATA_DIRS").ok().filter(|s| !s.is_empty());
    let sys = sys.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut v: Vec<PathBuf> = vec![local.clone().into(), format!("{local}/flatpak/exports/share").into()];
    v.extend(sys.split(':').map(PathBuf::from));
    v.push("/var/lib/flatpak/exports/share".into());
    v.dedup();
    v
}

/// Read keys of the [Desktop Entry] section, preferring the user's language.
pub fn desktop_keys(text: &str) -> HashMap<String, String> {
    let lang = std::env::var("LC_MESSAGES").or_else(|_| std::env::var("LANG")).unwrap_or_default();
    let full = lang.split('.').next().unwrap_or("").to_string();
    let short = full.split('_').next().unwrap_or("").to_string();
    let mut m: HashMap<String, (u8, String)> = HashMap::new();
    let mut inside = false;
    for l in text.lines() {
        if l.starts_with('[') {
            inside = l.trim() == "[Desktop Entry]";
            continue;
        }
        let Some((k, v)) = l.split_once('=') else { continue };
        if !inside || l.starts_with('#') {
            continue;
        }
        let (k, rank) = match k.trim().split_once('[') {
            Some((b, loc)) => {
                let loc = loc.trim_end_matches(']');
                let r = if loc == full {
                    3
                } else if loc == short {
                    2
                } else {
                    continue;
                };
                (b, r)
            }
            None => (k.trim(), 1),
        };
        let e = m.entry(k.to_string()).or_default();
        if rank > e.0 {
            *e = (rank, v.trim().to_string());
        }
    }
    m.into_iter().map(|(k, v)| (k, v.1)).collect()
}

/// Programs that run other programs: never identify an app by these.
fn generic_exe(e: &str) -> bool {
    e.starts_with("python")
        || e.starts_with("electron")
        || matches!(
            e,
            "sh" | "bash" | "zsh" | "fish" | "dash" | "env" | "java" | "node" | "perl" | "ruby" | "flatpak" | "bwrap"
                | "gjs" | "wine" | "sudo" | "pkexec" | "xdg-open" | "systemctl" | "kcmshell6" | "gapplication" | "qdbus6"
        )
}

fn base(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

impl DesktopDb {
    fn refresh(&mut self) {
        let dirs: Vec<PathBuf> = data_dirs().iter().map(|d| d.join("applications")).collect();
        let stamp: Vec<_> = dirs.iter().map(|d| d.metadata().and_then(|m| m.modified()).ok()).collect();
        if stamp == self.stamp {
            return;
        }
        self.stamp = stamp;
        self.by_id.clear();
        self.by_exe.clear();
        for d in dirs {
            self.scan(&d, "", 0);
        }
        self.by_id.shrink_to_fit();
        self.by_exe.shrink_to_fit();
    }

    fn scan(&mut self, dir: &std::path::Path, prefix: &str, depth: u8) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let p = e.path();
            if p.is_dir() {
                if depth < 3 {
                    self.scan(&p, &format!("{prefix}{n}-"), depth + 1);
                }
                continue;
            }
            let Some(id) = n.strip_suffix(".desktop") else { continue };
            let id = format!("{prefix}{id}").to_lowercase();
            if self.by_id.contains_key(&id) {
                continue;
            }
            let Ok(t) = std::fs::read_to_string(&p) else { continue };
            let k = desktop_keys(&t);
            if k.get("Type").is_some_and(|t| t != "Application") {
                continue;
            }
            let get = |n: &str| k.get(n).map(String::as_str).unwrap_or("");
            let ent = Arc::new(Entry {
                name: get("Name").into(),
                icon: get("Icon").into(),
                hidden: get("NoDisplay") == "true" || get("Hidden") == "true" || get("Terminal") == "true",
            });
            let exe = get("Exec")
                .split_whitespace()
                .map(|w| w.trim_matches('"'))
                .find(|w| !w.contains('=') && base(w) != "env")
                .map(base)
                .unwrap_or("")
                .to_string();
            if !exe.is_empty() && !ent.hidden && !generic_exe(&exe) {
                self.by_exe.entry(exe.to_lowercase()).or_insert_with(|| ent.clone());
            }
            let wm = get("StartupWMClass").to_lowercase();
            if !wm.is_empty() {
                self.by_id.entry(wm).or_insert_with(|| ent.clone());
            }
            self.by_id.insert(id, ent);
        }
    }

    fn id(&self, id: &str) -> Option<&Arc<Entry>> {
        if id.is_empty() {
            return None;
        }
        self.by_id.get(&id.to_lowercase())
    }
}

/// Undo systemd's \x2d style escaping.
pub fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && b.get(i + 1) == Some(&b'x') && i + 4 <= b.len() {
            if let Some(v) = s.get(i + 2..i + 4).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                o.push(v);
                i += 4;
                continue;
            }
        }
        o.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// Application id from a unit following the systemd desktop naming scheme:
/// app[-<launcher>]-<id>-<random>.scope or app[-<launcher>]-<id>@<random>.service
pub fn app_id(unit: &str) -> Option<String> {
    let (stem, kind) = unit.rsplit_once('.')?;
    let stem = stem.strip_prefix("app-")?;
    let stem = match kind {
        "scope" => stem.rsplit_once('-').map_or(stem, |x| x.0),
        "service" => stem.split_once('@').map_or(stem, |x| x.0),
        _ => return None,
    };
    let id = stem.rsplit('-').next()?;
    Some(unescape(id))
}

/// Last path component that is a systemd unit.
pub fn unit_of(cgroup: &str) -> &str {
    cgroup
        .rsplit('/')
        .find(|s| {
            [".service", ".scope", ".mount", ".socket", ".swap"].iter().any(|e| s.ends_with(e)) && !s.starts_with("user@")
        })
        .unwrap_or("")
}

fn hash(s: &str) -> u64 {
    // Keep below the ranges used for process and section rows.
    s.bytes().fold(0xcbf29ce484222325u64, |h, c| (h ^ c as u64).wrapping_mul(0x100000001b3)) >> 2 | 1 << 62
}

pub fn build(procs: &mut [Proc], wins: &[Window], have_wins: bool, db: &mut DesktopDb) -> Vec<Group> {
    let now = now_ns();
    if db.checked == 0 || now - db.checked > 20_000_000_000 {
        db.checked = now;
        db.refresh();
    }
    let index: HashMap<i32, usize> = procs.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
    let win_of: HashMap<i32, &Window> = wins.iter().map(|w| (w.pid, w)).collect();

    // The window that represents each unit: one matching the unit's own id,
    // otherwise the oldest process that has a window.
    let mut primary: HashMap<&str, (bool, i32)> = HashMap::new();
    for w in wins {
        let Some(&i) = index.get(&w.pid) else { continue };
        let inf = &procs[i].info;
        let m = inf.app_id.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(&w.app));
        let e = primary.entry(&inf.cgroup).or_insert((m, w.pid));
        if (m && !e.0) || (m == e.0 && w.pid < e.1) {
            *e = (m, w.pid);
        }
    }

    let mut keys: Vec<(String, Option<i32>)> = Vec::with_capacity(procs.len());
    for p in procs.iter() {
        if p.kthread {
            keys.push(("kernel".into(), None));
            continue;
        }
        let unit = p.info.unit.as_ref();
        let session = unit.is_empty() || unit.starts_with("session-") || unit == "init.scope";
        let prim = primary.get(p.info.cgroup.as_ref()).map(|x| x.1);
        let prim_app = prim.and_then(|x| win_of.get(&x)).map(|w| w.app.as_str());
        // A program with its own window started from inside another app (an
        // editor from a terminal, a game from its launcher) is its own app.
        let mut owner = None;
        let mut cur = p;
        for _ in 0..24 {
            if let Some(w) = win_of.get(&cur.pid) {
                if session || Some(w.app.as_str()) != prim_app {
                    owner = Some(cur.pid);
                }
                break;
            }
            match index.get(&cur.ppid) {
                Some(&i) if procs[i].info.cgroup == p.info.cgroup => cur = &procs[i],
                _ => break,
            }
        }
        if let Some(o) = owner {
            keys.push((format!("w{o}"), Some(o)));
        } else if session {
            // No unit to go by: follow parents while they run the same program.
            let mut cur = p;
            for _ in 0..24 {
                match index.get(&cur.ppid) {
                    Some(&i)
                        if !cur.info.exe.is_empty()
                            && procs[i].info.exe == cur.info.exe
                            && procs[i].info.cgroup == cur.info.cgroup =>
                    {
                        cur = &procs[i]
                    }
                    _ => break,
                }
            }
            keys.push((format!("p{}", cur.pid), None));
        } else {
            keys.push((p.info.cgroup.to_string(), prim));
        }
    }

    // Programs that restart themselves while starting (Discord, Steam) and
    // browsers that move to a unit of their own leave some processes behind in
    // the first unit. A process whose parent runs the same program for the same
    // application in another unit still belongs with its parent.
    let mut joined: HashMap<String, usize> = HashMap::new();
    for (i, p) in procs.iter().enumerate() {
        let Some(&q) = index.get(&p.ppid) else { continue };
        let o = &procs[q];
        let same = p.info.cgroup != o.info.cgroup
            && !p.info.exe.is_empty()
            && p.info.exe == o.info.exe
            && p.info.app_id.is_some()
            && p.info.app_id == o.info.app_id;
        // Programs with a window of their own keep their own row.
        if same && keys[i].0 != keys[q].0 && *keys[i].0 == *p.info.cgroup {
            joined.insert(keys[i].0.clone(), q);
        }
    }
    if !joined.is_empty() {
        for i in 0..keys.len() {
            for _ in 0..8 {
                let Some(&q) = joined.get(&keys[i].0) else { break };
                let own = keys[i].1;
                keys[i] = (keys[q].0.clone(), keys[q].1.or(own));
            }
        }
    }

    let mut groups: Vec<Group> = Vec::new();
    let mut at: HashMap<&str, usize> = HashMap::new();
    let mut wpid: Vec<Option<i32>> = Vec::new();
    for (i, (k, w)) in keys.iter().enumerate() {
        let g = *at.entry(k).or_insert_with(|| {
            groups.push(Group { id: hash(k), ..Default::default() });
            wpid.push(*w);
            groups.len() - 1
        });
        groups[g].members.push(i as u32);
        procs[i].group = g as u32;
    }

    for (gi, g) in groups.iter_mut().enumerate() {
        let first = g.members[0] as usize;
        if procs[first].kthread {
            g.name = "Linux kernel".into();
            g.cat = SYSTEM;
            g.kernel = true;
            g.main = g.members[0];
            continue;
        }
        // Main process: the window owner, or the one whose parent is outside.
        g.main = wpid[gi]
            .and_then(|w| index.get(&w).map(|&i| i as u32))
            .filter(|i| g.members.contains(i))
            .or_else(|| {
                g.members.iter().copied().find(|&m| {
                    index.get(&procs[m as usize].ppid).is_none_or(|&pi| procs[pi].group as usize != gi)
                })
            })
            .unwrap_or(g.members[0]);
        let m = &procs[g.main as usize];
        let inf = &m.info;
        let unit = inf.unit.as_ref();
        let own_window = keys[g.main as usize].0.starts_with('w');
        let win = wpid[gi].and_then(|w| win_of.get(&w)).copied().or_else(|| {
            // Sandboxed X11 clients report a PID from their own namespace.
            let id = inf.app_id.as_deref()?;
            wins.iter().find(|w| !index.contains_key(&w.pid) && w.app.eq_ignore_ascii_case(id))
        });
        let exe = base(&inf.exe);
        let ent = win
            .and_then(|w| db.id(&w.app))
            .or_else(|| if own_window { None } else { inf.app_id.as_deref().and_then(|a| db.id(a)) })
            .or_else(|| if exe.is_empty() || generic_exe(exe) { None } else { db.by_exe.get(&exe.to_lowercase()) })
            .cloned();
        let cg = inf.cgroup.as_ref();
        let sys = cg.starts_with("/system.slice")
            || cg.starts_with("/init.scope")
            || cg.contains("/session.slice/")
            || unit == "init.scope"
            || (m.uid < 1000 && !cg.contains("/user@"));
        let autostarted = unit.contains("autostart") || unit.starts_with("dbus-");
        g.cat = if win.is_some() {
            APP
        } else if sys {
            SYSTEM
        } else if !have_wins && !autostarted && ent.as_ref().is_some_and(|e| !e.hidden) {
            // Without window information, trust the launcher's bookkeeping.
            APP
        } else {
            BACKGROUND
        };
        match ent {
            Some(e) if !e.name.is_empty() => {
                g.name = e.name.clone();
                g.icon = e.icon.clone();
            }
            _ => g.name = inf.name.clone(),
        }
        if !own_window {
            g.cgids = g.members.iter().map(|&m| procs[m as usize].info.cgid).filter(|&c| c != 0).collect();
            g.cgids.sort_unstable();
            g.cgids.dedup();
        }
    }
    groups
}

/// Readable program name. The kernel truncates names to 15 characters, so
/// recover the full one from the command line where they agree.
pub fn full_name(comm: &str, argv: &[&str], exe: &str) -> String {
    // The start script of an AppImage: the program itself has a better name.
    if comm == "AppRun" && !exe.is_empty() {
        return base(exe).to_string();
    }
    if comm.len() >= 15 {
        for c in argv.iter().take(3).map(|a| base(a.split(' ').next().unwrap_or(""))).chain([base(exe)]) {
            if c.starts_with(comm) {
                return c.to_string();
            }
        }
    }
    comm.to_string()
}

pub fn exe_path(pid: i32, argv0: &str) -> String {
    match readlink(&format!("/proc/{pid}/exe")) {
        Some(e) => e.trim_end_matches(" (deleted)").to_string(),
        None if argv0.starts_with('/') => argv0.split(' ').next().unwrap_or("").to_string(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Info;

    fn proc(pid: i32, ppid: i32, exe: &str, unit: &str) -> Proc {
        let info = Info {
            name: base(exe).into(),
            exe: exe.into(),
            cgroup: format!("/user.slice/user@1000.service/app.slice/{unit}").as_str().into(),
            unit: unit.into(),
            app_id: app_id(unit).map(|s| s.into()),
            ..Default::default()
        };
        Proc { pid, ppid, uid: 1000, info: Arc::new(info), ..Default::default() }
    }

    #[test]
    fn restarted_program_is_one_app() {
        let d = "/home/a/.config/discord/Discord";
        let mut p = vec![
            proc(10, 1, d, "app-discord-10.scope"),
            proc(11, 10, d, "app-discord-5.scope"),
            proc(12, 11, d, "app-discord-5.scope"),
            proc(13, 10, d, "app-discord-10.scope"),
            // Another program started by it stays separate.
            proc(14, 10, "/usr/bin/game", "app-game-14.scope"),
        ];
        let w = [Window { pid: 10, app: "discord".into() }];
        let mut db = DesktopDb { checked: now_ns(), ..Default::default() };
        let g = build(&mut p, &w, true, &mut db);
        let mut n: Vec<usize> = g.iter().map(|g| g.members.len()).collect();
        n.sort();
        assert_eq!(n, [1, 4]);
        assert_eq!(p[0].group, p[2].group);
        assert_eq!(g[p[0].group as usize].cat, APP);
    }
}
