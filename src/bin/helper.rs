//! Optional root helper, started through pkexec only when the user asks for
//! it. It has no interface, opens no sockets and ends when its stdin closes.
//!
//! Requests, one per line:
//!   read PID...              exact memory, disk and GPU counters, network totals
//!   kill PID START SIGNAL
//!   nice PID START VALUE
//!   cpus PID START CPU...

use std::collections::HashMap;
use std::io::{BufRead, Write};
use jarvis_core::{netbpf::NetCounters, procfs};

fn main() {
    let net = NetCounters::attach();
    let stdin = std::io::stdin();
    let mut out = std::io::BufWriter::new(std::io::stdout());
    match &net {
        Ok(_) => writeln!(out, "ready net").unwrap(),
        Err(e) => writeln!(out, "ready {e}").unwrap(),
    }
    let _ = out.flush();

    let mut gpus: HashMap<i32, procfs::GpuFds> = HashMap::new();
    let mut buf = Vec::new();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let mut w = line.split_ascii_whitespace();
        let cmd = w.next().unwrap_or("");
        let args: Vec<i64> = w.filter_map(|x| x.parse().ok()).collect();
        let ok = match (cmd, args.as_slice()) {
            ("read", pids) => {
                let now = procfs::now_ns();
                gpus.retain(|p, _| pids.contains(&(*p as i64)));
                for &p in pids {
                    let p = p as i32;
                    let Ok(m) = procfs::smaps(p, &mut buf) else { continue };
                    let (r, wr) = procfs::io(p, &mut buf).unwrap_or((0, 0));
                    let _ = write!(out, "p {p} {} {} {} {} {r} {wr}", m.pss, m.uss, m.rss, m.swap);
                    for g in procfs::gpu(p, gpus.entry(p).or_default(), now, &mut buf) {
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
            ("kill", &[p, s, sig]) => writeln!(out, "{}", procfs::signal(p as i32, s as u64, sig as i32)),
            ("nice", &[p, s, n]) => writeln!(out, "{}", procfs::set_nice(p as i32, s as u64, n as i32)),
            ("cpus", [p, s, c @ ..]) if !c.is_empty() => {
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
