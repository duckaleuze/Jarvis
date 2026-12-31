//! D-Bus: single instance, window list from KWin, systemd services, file
//! chooser. Also reads the desktop's own font, colour and icon settings.

use super::core::{post, Msg};
use dbus::arg::{PropMap, Variant};
use dbus::blocking::Connection;
use dbus::channel::{MatchingReceiver, Sender};
use dbus::message::MatchRule;
use dbus::{Message, MessageType, Path as DPath};
use egui::Color32;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use jarvis_core::engine::Window;
use jarvis_core::view::Service;

/// Test builds leave a running copy alone.
const NAME: &str = if cfg!(feature = "shots") { "org.jarvis.Test" } else { "org.jarvis.Jarvis" };
const PATH: &str = "/Jarvis";
const SCRIPTS: [&str; 3] = if cfg!(feature = "shots") {
    ["jarvistest-windows", "jarvistest-above", "jarvistest-raise"]
} else {
    ["jarvis-windows", "jarvis-above", "jarvis-raise"]
};
const SEC: Duration = Duration::from_secs(1);

fn thread(f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().stack_size(256 * 1024).spawn(f);
}

/// Returns false if another copy is running; it has been brought to the front.
pub fn claim_instance() -> bool {
    let Ok(bus) = Connection::new_session() else { return true };
    match bus.request_name(NAME, false, false, true) {
        Ok(dbus::blocking::stdintf::org_freedesktop_dbus::RequestNameReply::Exists) => {
            let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
            // If the other copy hangs, start anyway.
            let p = bus.with_proxy(NAME, PATH, SEC * 3 / 2);
            let r: Result<(), _> = p.method_call(NAME, "Activate", (token,));
            if r.is_ok() {
                return false;
            }
        }
        Err(_) => return true,
        _ => {}
    }
    thread(move || listen(bus));
    true
}

/// Serves our own bus name for as long as the program runs.
fn listen(bus: Connection) {
    bus.start_receive(
        MatchRule::new().with_type(MessageType::MethodCall),
        Box::new(|m, c| {
            let member = m.member().map(|x| x.to_string()).unwrap_or_default();
            match member.as_str() {
                "Windows" => post(Msg::Windows(parse_windows(m.read1().unwrap_or("")))),
                "Activate" => post(Msg::Activate),
                _ => {
                    let _ = c.send(m.error(&"org.freedesktop.DBus.Error.UnknownMethod".into(), c"Unknown method"));
                    return true;
                }
            }
            if !m.get_no_reply() {
                let _ = c.send(m.method_return());
            }
            true
        }),
    );
    if has_kwin(&bus) {
        let code = r#"
function report() {
    const out = [];
    for (const w of workspace.windowList())
        if ((w.normalWindow || w.dialog) && !w.skipTaskbar && w.pid > 0)
            out.push(w.pid + "\t" + w.desktopFileName);
    callDBus("@ME", "@PATH", "@NAME", "Windows", out.join("\n"));
}
workspace.windowAdded.connect(report);
workspace.windowRemoved.connect(report);
report();
"#;
        let code = code.replace("@ME", &bus.unique_name()).replace("@PATH", PATH).replace("@NAME", NAME);
        run_script(&bus, SCRIPTS[0], &code);
    }
    while bus.process(SEC * 3600).is_ok() {}
}

/// One window per line: PID, tab, application id.
fn parse_windows(s: &str) -> Vec<Window> {
    s.lines()
        .filter_map(|l| l.split_once('\t'))
        .filter_map(|(p, a)| Some(Window { pid: p.parse().ok()?, app: a.to_string() }))
        .collect()
}

fn has_kwin(bus: &Connection) -> bool {
    let p = bus.with_proxy("org.freedesktop.DBus", "/", SEC);
    let r: Result<(bool,), _> = p.method_call("org.freedesktop.DBus", "NameHasOwner", ("org.kde.KWin",));
    r.is_ok_and(|x| x.0)
}

fn script_path(name: &str) -> PathBuf {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(dir).join(format!("{name}.js"))
}

/// Load a small script into KWin. KWin reads the file in the background, so it
/// stays in the runtime directory until we exit.
fn run_script(bus: &Connection, name: &str, code: &str) {
    let file = script_path(name);
    if std::fs::write(&file, code).is_err() {
        return;
    }
    let p = bus.with_proxy("org.kde.KWin", "/Scripting", SEC);
    let i = "org.kde.kwin.Scripting";
    let r: Result<(bool,), _> = p.method_call(i, "unloadScript", (name,));
    if r.is_err() {
        return;
    }
    let _: Result<(i32,), _> = p.method_call(i, "loadScript", (file.to_string_lossy().as_ref(), name));
    // Not Script<id>.run: KWin reuses ids after scripts are unloaded, so that
    // could run someone else's script. start() runs whatever is not running.
    let _: Result<(), _> = p.method_call(i, "start", ());
}

fn once(name: &'static str, body: String) {
    thread(move || {
        let Ok(bus) = Connection::new_session() else { return };
        if has_kwin(&bus) {
            let me = std::process::id();
            run_script(&bus, name, &format!("for (const w of workspace.windowList()) if (w.pid === {me} && w.normalWindow) {{ {body} }}"));
        }
    });
}

/// Wayland does not let programs do these two themselves, but KWin can.
pub fn keep_above(on: bool) {
    once(SCRIPTS[1], format!("w.keepAbove = {on};"));
}

pub fn raise() {
    once(SCRIPTS[2], "w.minimized = false; workspace.activeWindow = w;".into());
}

/// Remove our scripts from KWin.
pub fn cleanup() {
    let used: Vec<_> = SCRIPTS.iter().filter(|n| script_path(n).exists()).collect();
    if used.is_empty() {
        return;
    }
    let bus = Connection::new_session().ok().filter(has_kwin);
    for n in used {
        if let Some(b) = &bus {
            let p = b.with_proxy("org.kde.KWin", "/Scripting", SEC / 2);
            let _: Result<(bool,), _> = p.method_call("org.kde.kwin.Scripting", "unloadScript", (*n,));
        }
        let _ = std::fs::remove_file(script_path(n));
    }
}

type Unit =
    (String, String, String, String, String, String, DPath<'static>, u32, String, DPath<'static>);

pub fn load_services() {
    thread(|| {
        for user in [false, true] {
            let bus = if user { Connection::new_session() } else { Connection::new_system() };
            let Ok(bus) = bus else { continue };
            let p = bus.with_proxy("org.freedesktop.systemd1", "/org/freedesktop/systemd1", SEC * 5);
            let r: Result<(Vec<Unit>,), _> = p.method_call("org.freedesktop.systemd1.Manager", "ListUnits", ());
            let Ok((units,)) = r else { continue };
            let list = units
                .into_iter()
                .filter(|u| u.0.ends_with(".service") && u.2 != "not-found")
                .map(|u| Service { name: u.0, desc: u.1, active: u.3, sub: u.4, user, pid: 0 })
                .collect();
            post(Msg::Services(user, list));
        }
    });
}

/// `systemctl` lets the desktop ask for the password when one is needed.
pub fn service_action(unit: String, user: bool, verb: &'static str) {
    if cfg!(feature = "shots") {
        return eprintln!("not done: {verb} {unit} (user: {user})");
    }
    thread(move || {
        let mut c = Command::new("systemctl");
        if user {
            c.arg("--user");
        }
        let r = c.args([verb, "--", &unit]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).output();
        match r {
            Err(e) => post(Msg::Error(format!("systemctl could not be run: {e}"))),
            Ok(o) if !o.status.success() => {
                let e = String::from_utf8_lossy(&o.stderr).trim().to_string();
                post(Msg::Error(if e.is_empty() { format!("{unit} could not be changed.") } else { e }));
            }
            _ => {}
        }
        post(Msg::Refresh);
    });
}

/// Ask the desktop's own file chooser for a program.
pub fn pick_file() {
    if cfg!(feature = "shots") {
        return eprintln!("not done: file chooser");
    }
    thread(|| match portal_file() {
        Ok(Some(f)) => post(Msg::Picked(f)),
        Ok(None) => {}
        Err(e) => post(Msg::Error(format!("The desktop's file chooser is not available: {e}"))),
    });
}

fn portal_file() -> Result<Option<String>, dbus::Error> {
    let bus = Connection::new_session()?;
    let rule = MatchRule::new_signal("org.freedesktop.portal.Request", "Response");
    bus.add_match_no_cb(&rule.match_str())?;
    let answer = std::sync::Arc::new(Mutex::new(None));
    let a = answer.clone();
    bus.start_receive(
        rule,
        Box::new(move |m: Message, _| {
            *a.lock().unwrap() = Some(m);
            true
        }),
    );
    let p = bus.with_proxy("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", SEC * 25);
    let _: (DPath,) = p.method_call("org.freedesktop.portal.FileChooser", "OpenFile", ("", "Browse", PropMap::new()))?;
    let m = loop {
        bus.process(SEC * 3600)?;
        if let Some(m) = answer.lock().unwrap().take() {
            break m;
        }
    };
    let (code, res): (u32, PropMap) = m.read2()?;
    let uris: Option<&Vec<String>> = dbus::arg::prop_cast(&res, "uris");
    Ok(uris.filter(|_| code == 0).and_then(|u| u.first()).and_then(|u| u.strip_prefix("file://")).map(decode))
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        o.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// Open a folder or web page with the program chosen in the desktop.
pub fn open(what: &str) {
    if cfg!(feature = "shots") {
        return eprintln!("not opened: {what}");
    }
    let c = Command::new("xdg-open").arg(what).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if let Ok(mut c) = c {
        thread(move || {
            let _ = c.wait();
        });
    }
}

/// What to do when the desktop has no KDE colours: ask the settings portal.
pub fn prefers_dark() -> bool {
    static KNOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *KNOWN.get_or_init(|| {
        let Ok(bus) = Connection::new_session() else { return false };
        let p = bus.with_proxy("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", SEC);
        let r: Result<(Variant<Variant<u32>>,), _> =
            p.method_call("org.freedesktop.portal.Settings", "Read", ("org.freedesktop.appearance", "color-scheme"));
        r.is_ok_and(|x| x.0 .0 .0 == 1)
    })
}

// ---- kdeglobals ------------------------------------------------------------

#[derive(Default)]
struct Kde {
    stamp: Option<SystemTime>,
    all: HashMap<String, String>,
}

static KDE: Mutex<Option<Kde>> = Mutex::new(None);

fn kde_path() -> PathBuf {
    jarvis_core::config::config_home().join("kdeglobals")
}

fn kde_stamp() -> Option<SystemTime> {
    std::fs::metadata(kde_path()).and_then(|m| m.modified()).ok()
}

/// True if the desktop's settings changed since they were last read.
pub fn kde_changed() -> bool {
    KDE.lock().unwrap().as_ref().is_some_and(|k| k.stamp != kde_stamp())
}

pub fn kde(group: &str, key: &str) -> String {
    let mut k = KDE.lock().unwrap();
    let stamp = kde_stamp();
    if k.as_ref().is_none_or(|k| k.stamp != stamp) {
        let mut all = HashMap::new();
        let mut g = String::new();
        for l in std::fs::read_to_string(kde_path()).unwrap_or_default().lines() {
            let l = l.trim();
            if let Some(x) = l.strip_prefix('[') {
                g = x.trim_end_matches(']').to_string();
            } else if let Some((a, b)) = l.split_once('=') {
                // Only what we use, to keep this small.
                if g.starts_with("Colors:") || g == "General" || g == "Icons" {
                    all.insert(format!("{g}/{a}"), b.to_string());
                }
            }
        }
        *k = Some(Kde { stamp, all });
    }
    k.as_ref().unwrap().all.get(&format!("{group}/{key}")).cloned().unwrap_or_default()
}

pub fn scheme_color(group: &str, key: &str) -> Option<Color32> {
    let v = kde(group, key);
    let c: Vec<u8> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    if c.len() >= 3 {
        return Some(Color32::from_rgb(c[0], c[1], c[2]));
    }
    super::theme::parse(&v)
}
