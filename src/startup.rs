//! Programs started at login (XDG autostart).

use crate::apps::desktop_keys;
use crate::config::config_home;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub struct Item {
    pub file: String,
    pub name: String,
    pub icon: String,
    pub command: String,
    pub source: &'static str,
    pub enabled: bool,
    pub path: PathBuf,
}

fn user_dir() -> PathBuf {
    config_home().join("autostart")
}

/// Same rules the session uses: a user file overrides the system file of the
/// same name, and Only/NotShowIn restrict entries to certain desktops.
pub fn list() -> Vec<Item> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let here = |v: &str| v.split(';').any(|d| !d.is_empty() && desktop.split(':').any(|c| c == d));
    let sys = std::env::var("XDG_CONFIG_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/etc/xdg".into());
    let mut dirs = vec![(user_dir(), "User")];
    dirs.extend(sys.split(':').map(|d| (PathBuf::from(d).join("autostart"), "System")));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (d, source) in dirs {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            if !file.ends_with(".desktop") || !seen.insert(file.clone()) {
                continue;
            }
            let Ok(t) = std::fs::read_to_string(e.path()) else { continue };
            let k: HashMap<String, String> = desktop_keys(&t);
            let get = |n: &str| k.get(n).cloned().unwrap_or_default();
            if (k.contains_key("OnlyShowIn") && !here(&get("OnlyShowIn"))) || here(&get("NotShowIn")) {
                continue;
            }
            let name = get("Name");
            out.push(Item {
                name: if name.is_empty() { file.trim_end_matches(".desktop").into() } else { name },
                icon: get("Icon"),
                command: get("Exec"),
                source,
                enabled: get("Hidden") != "true" && get("X-GNOME-Autostart-enabled") != "false",
                path: e.path(),
                file,
            });
        }
    }
    out
}

/// Replace or add keys inside [Desktop Entry], leaving everything else as is.
fn with_keys(text: &str, keys: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let mut inside = false;
    for l in text.lines() {
        if l.starts_with('[') {
            inside = l.trim() == "[Desktop Entry]";
            out.push_str(l);
            out.push('\n');
            if inside {
                for (k, v) in keys {
                    out.push_str(&format!("{k}={v}\n"));
                }
            }
            continue;
        }
        if inside && keys.iter().any(|(k, _)| l.split('=').next().map(str::trim) == Some(k)) {
            continue;
        }
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// System entries are overridden by a copy in the user's directory, so this
/// never needs root and never touches /etc.
pub fn set_enabled(i: &Item, on: bool) -> std::io::Result<()> {
    let text = std::fs::read_to_string(&i.path)?;
    let has_gnome = text.lines().any(|l| l.starts_with("X-GNOME-Autostart-enabled"));
    let mut keys = vec![("Hidden", if on { "false" } else { "true" })];
    if has_gnome {
        keys.push(("X-GNOME-Autostart-enabled", if on { "true" } else { "false" }));
    }
    std::fs::create_dir_all(user_dir())?;
    // Follow symlinks so a dotfile setup keeps its links.
    let dest = user_dir().join(&i.file);
    let dest = std::fs::canonicalize(&dest).unwrap_or(dest);
    let tmp = dest.with_extension("desktop.tmp");
    std::fs::write(&tmp, with_keys(&text, &keys))?;
    std::fs::rename(tmp, dest)
}

#[cfg(test)]
mod tests {
    #[test]
    fn edits_only_the_main_section() {
        let t = "# c\n[Desktop Entry]\nName=A\nHidden=false\n[Desktop Action x]\nHidden=keep\n";
        assert_eq!(
            super::with_keys(t, &[("Hidden", "true")]),
            "# c\n[Desktop Entry]\nHidden=true\nName=A\n[Desktop Action x]\nHidden=keep\n"
        );
    }
}
