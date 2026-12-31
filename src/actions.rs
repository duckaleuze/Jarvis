//! Things done to processes. Each returns 0 or an errno value.

use crate::engine::{Proc, SHARED};
use crate::procfs;
use std::process::{Command, Stdio};

fn denied(e: i32) -> bool {
    e == libc::EPERM || e == libc::EACCES
}

/// Try as the user first; if refused, use the helper when it is running.
fn attempt(direct: i32, cmd: impl Fn() -> String) -> i32 {
    if denied(direct) {
        if let Some(h) = SHARED.helper.lock().unwrap().as_mut() {
            return h.command(&cmd());
        }
        return libc::EPERM;
    }
    direct
}

pub fn signal(p: &Proc, sig: i32) -> i32 {
    attempt(procfs::signal(p.pid, p.start, sig), || format!("kill {} {} {sig}", p.pid, p.start))
}

pub fn nice(p: &Proc, n: i32) -> i32 {
    attempt(procfs::set_nice(p.pid, p.start, n), || format!("nice {} {} {n}", p.pid, p.start))
}

pub fn affinity(p: &Proc, cpus: &[usize]) -> i32 {
    attempt(procfs::set_affinity(p.pid, p.start, cpus), || {
        let l: Vec<String> = cpus.iter().map(|c| c.to_string()).collect();
        format!("cpus {} {} {}", p.pid, p.start, l.join(" "))
    })
}

/// Start a command in its own systemd scope so that it is listed as a separate
/// application and survives this program.
pub fn run(cmd: &str, root: bool) -> Result<(), String> {
    let word = cmd.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("");
    let name: String = word.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '_' }).collect();
    let mut c;
    if root {
        c = Command::new("pkexec");
        c.args(["sh", "-c", cmd]);
    } else if std::path::Path::new("/run/systemd/system").exists() {
        c = Command::new("systemd-run");
        let unit = format!("app-jarvis-{name}-{}.scope", procfs::now_ns() / 1_000_000);
        c.args(["--user", "--scope", "--quiet", "--collect", "--slice=app.slice"]);
        c.arg(format!("--unit={unit}")).args(["--", "sh", "-c", cmd]);
    } else {
        c = Command::new("setsid");
        c.args(["sh", "-c", cmd]);
    }
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).current_dir(crate::apps::home());
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    // Collect the exit status so no zombie is left behind.
    std::thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(move || {
            let _ = child.wait();
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}
