//! Number formatting in the style of the Windows 10 task manager.

use crate::config::Config;

#[derive(Clone, Copy)]
pub struct Units {
    base: f64,
    names: [&'static str; 5],
    pub auto: bool,
    pub bits: bool,
    pub percore: bool,
    pub ncpu: f32,
}

impl Units {
    pub fn new(c: &Config, ncpu: usize) -> Self {
        let (base, names) = match c.get("units") {
            "iec" => (1024.0, ["B", "KiB", "MiB", "GiB", "TiB"]),
            "si" => (1000.0, ["B", "kB", "MB", "GB", "TB"]),
            _ => (1024.0, ["B", "KB", "MB", "GB", "TB"]),
        };
        Self {
            base,
            names,
            auto: c.on("mem.auto"),
            bits: c.on("net.bits"),
            percore: c.on("cpu.percore"),
            ncpu: ncpu.max(1) as f32,
        }
    }

    /// List style: always megabytes unless automatic units are on.
    pub fn mem(&self, b: u64) -> String {
        if self.auto {
            return self.size(b);
        }
        format!("{} {}", group(b as f64 / self.base / self.base, 1), self.names[2])
    }

    pub fn size(&self, b: u64) -> String {
        let mut v = b as f64;
        let mut i = 0;
        while v >= self.base && i < 4 {
            v /= self.base;
            i += 1;
        }
        let d = if i == 0 || v >= 100.0 { 0 } else { 1 };
        format!("{v:.d$} {}", self.names[i])
    }

    /// Value only, in gigabytes, with the unit name separate.
    pub fn gb(&self, b: u64, d: usize) -> String {
        format!("{:.d$}", b as f64 / self.base.powi(3))
    }

    pub fn gb_name(&self) -> &'static str {
        self.names[3]
    }

    pub fn disk(&self, bps: f32) -> String {
        let v = bps as f64 / self.base / self.base;
        // Show activity too small to round to 0.1 instead of hiding it.
        if bps >= 1.0 && v < 0.05 {
            return format!("<0.1 {}/s", self.names[2]);
        }
        format!("{} {}/s", group(v, if v == 0.0 { 0 } else { 1 }), self.names[2])
    }

    pub fn rate(&self, bps: f32) -> String {
        if bps < 1.0 {
            return format!("0 {}/s", self.names[1]);
        }
        let k = bps as f64 / self.base;
        if k < self.base {
            format!("{k:.*} {}/s", if k < 10.0 { 1 } else { 0 }, self.names[1])
        } else {
            let m = k / self.base;
            format!("{} {}/s", group(m, if m < 100.0 { 1 } else { 0 }), self.names[2])
        }
    }

    /// Size in bytes of the unit that `rate` picks for a value.
    pub fn rate_unit(&self, bps: f32) -> f32 {
        if (bps as f64) < self.base * self.base { self.base as f32 } else { (self.base * self.base) as f32 }
    }

    /// Network speeds; bits always use powers of 1000.
    pub fn net(&self, bps: f32) -> String {
        if !self.bits {
            return self.rate(bps);
        }
        let k = bps as f64 * 8.0 / 1000.0;
        if k < 1000.0 {
            format!("{k:.*} Kbps", if k == 0.0 || k >= 10.0 { 0 } else { 1 })
        } else if k < 1e6 {
            format!("{:.1} Mbps", k / 1e3)
        } else {
            format!("{:.2} Gbps", k / 1e6)
        }
    }

    pub fn net_list(&self, bps: f32) -> String {
        if !self.bits {
            return self.disk(bps);
        }
        let m = bps as f64 * 8.0 / 1e6;
        if bps >= 1.0 && m < 0.05 {
            return "<0.1 Mbps".into();
        }
        format!("{m:.*} Mbps", if m == 0.0 { 0 } else { 1 })
    }

    /// `cores` = number of cores kept busy.
    pub fn cpu(&self, cores: f32) -> String {
        let v = if self.percore { cores * 100.0 } else { cores / self.ncpu * 100.0 };
        if v < 0.05 {
            "0%".into()
        } else {
            format!("{v:.1}%")
        }
    }
}

pub fn pct(f: f32) -> String {
    format!("{:.0}%", f * 100.0)
}

pub fn pct1(f: f32) -> String {
    if f < 0.0005 {
        "0%".into()
    } else {
        format!("{:.1}%", f * 100.0)
    }
}

/// Thousands separators.
pub fn group(v: f64, d: usize) -> String {
    let s = format!("{v:.d$}");
    let (i, f) = s.split_once('.').unwrap_or((&s, ""));
    let mut o = String::with_capacity(s.len() + 4);
    for (n, c) in i.chars().enumerate() {
        if n > 0 && (i.len() - n) % 3 == 0 && i.as_bytes()[n - 1] != b'-' {
            o.push(',');
        }
        o.push(c);
    }
    if !f.is_empty() {
        o.push('.');
        o.push_str(f);
    }
    o
}

pub fn hms(secs: u64) -> String {
    format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

pub fn uptime(s: u64) -> String {
    format!("{}:{:02}:{:02}:{:02}", s / 86400, s / 3600 % 24, s / 60 % 60, s % 60)
}

pub fn ghz(mhz: f32) -> String {
    format!("{:.2} GHz", mhz / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separators() {
        assert_eq!(group(1234567.89, 1), "1,234,567.9");
        assert_eq!(group(999.95, 1), "1,000.0");
        assert_eq!(group(12.0, 0), "12");
        assert_eq!(group(100.0, 1), "100.0");
    }

    #[test]
    fn times() {
        assert_eq!(hms(3661), "1:01:01");
        assert_eq!(uptime(90061), "1:01:01:01");
    }
}
