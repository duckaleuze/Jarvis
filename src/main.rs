mod ui;

use std::time::Duration;
use jarvis_core::{config::Config, engine};

/// Print one reading as plain text, for scripts and for checking accuracy.
fn dump(gap: f32) {
    // End quietly when the reader has seen enough, as with `| head`.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    let s = engine::sample_now(Duration::from_secs_f32(gap.clamp(0.1, 60.0)), 2);
    let m = &s.sys.mem;
    let mb = |b: u64| b as f64 / 1048576.0;
    println!("cpu_total {:.3}% kernel {:.3}%", s.sys.cpu.total * 100.0, s.sys.cpu.kernel * 100.0);
    let n = s.sys.cpu.cores.len().max(1) as f32;
    println!("cpu_sum_of_processes {:.3}%", s.procs.iter().map(|p| p.cpu).sum::<f32>() / n * 100.0);
    println!("mem_total_mb {:.1}", mb(m.total));
    println!("mem_in_use_mb {:.1} (total - available)", mb(m.in_use(true)));
    println!("mem_in_use_mb {:.1} (excluding all cache)", mb(m.in_use(false)));
    let sum = |f: fn(&engine::Proc) -> u64| mb(s.procs.iter().map(f).sum());
    println!("processes_pss_mb {:.1}", sum(|p| p.mem.pss));
    println!("processes_uss_mb {:.1}", sum(|p| p.mem.uss));
    println!("processes_rss_mb {:.1}", sum(|p| p.mem.rss));
    println!("processes_estimated {}", s.procs.iter().filter(|p| !p.mem_exact).count());
    for d in &s.sys.disks {
        println!("disk {} active {:.1}% read {:.0} B/s write {:.0} B/s", d.name, d.active * 100.0, d.read, d.write);
    }
    for x in &s.sys.nets {
        println!("net {} rx {:.0} B/s tx {:.0} B/s", x.name, x.rx, x.tx);
    }
    println!("sample_cost_ms {:.2}", s.cost_ms);
    println!("\ngroup\tcategory\tprocs\tcpu%\tpss_mb\tuss_mb\trss_mb");
    for g in &s.groups {
        let f = |k: fn(&engine::Proc) -> f64| g.members.iter().map(|&i| k(&s.procs[i as usize])).sum::<f64>();
        println!(
            "{}\t{}\t{}\t{:.2}\t{:.1}\t{:.1}\t{:.1}",
            g.name,
            ["app", "background", "system"][g.cat as usize],
            g.members.len(),
            f(|p| p.cpu as f64) / n as f64 * 100.0,
            f(|p| p.mem.pss as f64) / 1048576.0,
            f(|p| p.mem.uss as f64) / 1048576.0,
            f(|p| p.mem.rss as f64) / 1048576.0
        );
    }
    println!("\npid\tcpu%core\tpss_kb\tuss_kb\trss_kb\tread\twrite\tgpu%\tname");
    for p in s.procs.iter().filter(|p| !p.kthread) {
        let io = p.io.unwrap_or((-1.0, -1.0));
        println!(
            "{}\t{:.2}\t{}\t{}\t{}\t{:.0}\t{:.0}\t{:.1}\t{}{}",
            p.pid,
            p.cpu * 100.0,
            p.mem.pss / 1024,
            p.mem.uss / 1024,
            p.mem.rss / 1024,
            io.0,
            io.1,
            p.gpu * 100.0,
            p.info.name,
            if p.mem_exact { "" } else { " (estimated)" }
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect();
    match args.get(1).map(String::as_str) {
        Some("--dump") => return dump(args.get(2).and_then(|a| a.parse().ok()).unwrap_or(1.0)),
        Some("--version" | "-v") => return println!("jarvis {}", env!("CARGO_PKG_VERSION")),
        Some("--help" | "-h") => {
            return println!(
                "Usage: jarvis [--dump [SECONDS]]\n\n  --dump   print one reading measured over SECONDS (default 1) and exit"
            );
        }
        _ => {}
    }
    // Left by the AppImage runtime. Programs started from here must not inherit
    // them: ARGV0 alone is enough to confuse zsh.
    for v in ["ARGV0", "APPDIR", "APPIMAGE", "OWD"] {
        std::env::remove_var(v);
    }
    // One heap for all threads, and large blocks returned at once: this program
    // allocates little and should stay small. Only glibc needs this and has it.
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 1);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 64 * 1024);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 128 * 1024);
    }
    ui::run(Config::load());
}
