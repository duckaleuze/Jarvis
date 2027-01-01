//! Optional root helper, started through pkexec only when the user asks for
//! it. It has no interface, opens no sockets and ends when its stdin closes.
//!
//! What it accepts depends on its argument, because each one is a permission of
//! its own in org.jarvis.helper.policy:
//!   read      only reading
//!   remember  the same, and lets this user start `read` without a password
//!   control   only changing processes
//!   (none)    both, for when the policy is not installed and polkit always asks
//!
//! Requests, one per line:
//!   read PID...              exact memory, disk and GPU counters, network totals
//!   forget                   ask for the password again from now on
//!   kill PID START SIGNAL
//!   nice PID START VALUE
//!   cpus PID START CPU...

use std::collections::HashMap;
use std::io::{BufRead, Write};
use jarvis_core::{netbpf::NetCounters, procfs};

const RULES: &str = "/etc/polkit-1/rules.d";

/// The polkit rule that lets one user read without a password. Only names that
/// need no quoting, so that a name can never add anything to the rule.
fn rule(user: &str) -> Option<String> {
    if user.is_empty() || !user.chars().all(|c| c.is_ascii_alphanumeric() || "._-@".contains(c)) {
        return None;
    }
    Some(format!(
        "// Written by Jarvis. Lets {user} read exact figures of system processes without\n\
         // a password. It does not allow changing them. Delete this file to undo it.\n\
         polkit.addRule(function(action, subject) {{\n    \
         if (action.id == \"org.jarvis.helper.read\" && subject.user == \"{user}\" && subject.local && subject.active) {{\n        \
         return polkit.Result.YES;\n    }}\n}});\n"
    ))
}

/// The user who started this through pkexec, and the file with their rule.
fn caller() -> Option<(u32, String)> {
    let uid = std::env::var("PKEXEC_UID").ok()?.parse().ok()?;
    Some((uid, format!("{RULES}/49-jarvis-{uid}.rules")))
}

fn remember() -> Option<()> {
    use std::os::unix::fs::PermissionsExt;
    let (uid, file) = caller()?;
    let text = rule(&jarvis_core::engine::user_name(uid))?;
    // Without the folder, this polkit is too old to know such rules.
    let tmp = format!("{file}.new");
    std::fs::write(&tmp, text).ok()?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)).ok()?;
    std::fs::rename(&tmp, &file).ok()
}

fn forget() -> i32 {
    match caller().map(|c| std::fs::remove_file(c.1)) {
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => e.raw_os_error().unwrap_or(libc::EIO),
        Some(_) => 0,
        None => libc::EINVAL,
    }
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    let (reads, controls) = match mode.as_str() {
        "read" | "remember" => (true, false),
        "control" => (false, true),
        "" => (true, true),
        _ => std::process::exit(2),
    };
    if mode == "remember" {
        // Otherwise it asks again next time, which is no reason to stop.
        let _ = remember();
    }
    let net = if reads { NetCounters::attach() } else { Err("off".into()) };
    let stdin = std::io::stdin();
    let mut out = std::io::BufWriter::new(std::io::stdout());
    match &net {
        Ok(_) => writeln!(out, "ready net").unwrap(),
        Err(e) => writeln!(out, "ready {e}").unwrap(),
    }
    let _ = out.flush();

    let mut tracks: HashMap<i32, (procfs::MemTrack, procfs::GpuFds)> = HashMap::new();
    let mut buf = Vec::new();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let mut w = line.split_ascii_whitespace();
        let cmd = w.next().unwrap_or("");
        let args: Vec<i64> = w.filter_map(|x| x.parse().ok()).collect();
        let ok = match (cmd, args.as_slice()) {
            ("read", pids) if reads => {
                let now = procfs::now_ns();
                tracks.retain(|p, _| pids.contains(&(*p as i64)));
                for &p in pids {
                    let p = p as i32;
                    let Some(st) = procfs::stat(p, &mut buf) else { continue };
                    let (mem, fds) = tracks.entry(p).or_default();
                    let Ok(m) = mem.read(p, &st, now, 6, &mut buf) else { continue };
                    let (r, wr) = procfs::io(p, &mut buf).unwrap_or((0, 0));
                    let _ = write!(out, "p {p} {} {} {} {} {r} {wr}", m.pss, m.uss, m.rss, m.swap);
                    for g in procfs::gpu(p, fds, now, &mut buf) {
                        let _ = write!(out, " {} {} {}", g.id, g.vram, g.gtt);
                        for e in g.eng {
                            let _ = write!(out, " {e}");
                        }
                    }
                    let _ = writeln!(out);
                }
                if let Ok(n) = &net {
                    for (id, rx, tx) in n.read() {
                        let _ = writeln!(out, "n {id} {rx} {tx}");
                    }
                }
                writeln!(out, ".")
            }
            ("forget", []) if reads => writeln!(out, "{}", forget()),
            ("kill", &[p, s, sig]) if controls => writeln!(out, "{}", procfs::signal(p as i32, s as u64, sig as i32)),
            ("nice", &[p, s, n]) if controls => writeln!(out, "{}", procfs::set_nice(p as i32, s as u64, n as i32)),
            ("cpus", [p, s, c @ ..]) if controls && !c.is_empty() => {
                let c: Vec<usize> = c.iter().map(|&x| x as usize).collect();
                writeln!(out, "{}", procfs::set_affinity(*p as i32, *s as u64, &c))
            }
            _ => writeln!(out, "{}", libc::EINVAL),
        };
        if ok.is_err() || out.flush().is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::rule;

    #[test]
    fn rule_allows_one_user_to_read() {
        let r = rule("ana.b-2").unwrap();
        assert!(r.contains(r#"action.id == "org.jarvis.helper.read" && subject.user == "ana.b-2""#));
        for bad in ["", "a\"", "a b", "a\n", "a\\", "a*/"] {
            assert!(rule(bad).is_none(), "{bad}");
        }
    }
}
