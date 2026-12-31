//! Plain key=value settings in ~/.config/jarvis/jarvis.conf

use std::collections::BTreeMap;
use std::path::PathBuf;

pub struct Config {
    map: BTreeMap<String, String>,
    path: PathBuf,
}

pub fn config_home() -> PathBuf {
    match std::env::var("XDG_CONFIG_HOME") {
        Ok(d) if d.starts_with('/') => d.into(),
        _ => PathBuf::from(crate::apps::home()).join(".config"),
    }
}

/// Default value of every setting that has one. The colours of the CPU and GPU
/// have none: they follow the maker.
fn default(k: &str) -> &'static str {
    match k {
        "interval" => "1000",
        "theme" => "system",
        "proc.view" => "apps",
        "accent" => "#2ea8e6",
        "heat" => "#ff9f43",
        "color.memory" => "#a78bfa",
        "color.disk" => "#34d399",
        "color.net" => "#fbbf24",
        "density" => "1",
        "mem.metric" => "pss",
        "mem.inuse" => "kernel",
        "units" => "windows",
        "mem.auto" => "0",
        "cpu.percore" => "0",
        "net.bits" => "1",
        "history" => "60",
        "graph.fill" | "graph.grid" | "heatmap" | "corners" | "group.type" | "confirm.system" => "1",
        "graph.width" => "1",
        "side.graphs" | "show.cpu" | "show.memory" | "show.disk" | "show.net" | "show.gpu" => "1",
        "tabs" => "processes,performance,history,startup,users,details,services",
        "start.tab" => "processes",
        _ => "",
    }
}

impl Config {
    pub fn load() -> Self {
        let path = config_home().join("jarvis/jarvis.conf");
        // The program used to have another name.
        let old = config_home().join("taskmgr/taskmgr.conf");
        let map = std::fs::read_to_string(&path)
            .or_else(|_| std::fs::read_to_string(old))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        Self { map, path }
    }

    pub fn get(&self, k: &str) -> &str {
        self.map.get(k).map(String::as_str).unwrap_or_else(|| default(k))
    }

    pub fn on(&self, k: &str) -> bool {
        self.get(k) == "1"
    }

    pub fn int(&self, k: &str) -> i64 {
        self.get(k).parse().unwrap_or_else(|_| default(k).parse().unwrap_or(0))
    }

    /// Returns true if the value changed. Defaults are not written out.
    pub fn set(&mut self, k: &str, v: &str) -> bool {
        if self.get(k) == v {
            return false;
        }
        if default(k) == v {
            self.map.remove(k);
        } else {
            self.map.insert(k.into(), v.replace('\n', " "));
        }
        self.save();
        true
    }

    pub fn reset(&mut self) {
        self.map.clear();
        self.save();
    }

    fn save(&self) {
        let text: String = self.map.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = self.path.with_extension("tmp");
        if std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &self.path)).is_err() {
            eprintln!("jarvis: could not save settings to {}", self.path.display());
        }
    }
}
