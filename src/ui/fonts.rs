//! Uses the system's fonts, found through fontconfig, instead of shipping any.
//! Files are mapped rather than read, so only the parts in use take memory.

use egui::epaint::text::{FallbackRequest, FontInsert, FontPriority, InsertFontFamily};
use egui::{FontData, FontDefinitions, FontFamily};
use std::process::Command;
use std::sync::Arc;

struct Mapped(*const u8, usize);
unsafe impl Send for Mapped {}
unsafe impl Sync for Mapped {}

impl AsRef<[u8]> for Mapped {
    fn as_ref(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.0, self.1) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.0 as *mut _, self.1) };
    }
}

fn map(path: &str) -> Option<Mapped> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(path).ok()?;
    let n = f.metadata().ok()?.len() as usize;
    if n == 0 {
        return None;
    }
    let p = unsafe { libc::mmap(std::ptr::null_mut(), n, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0) };
    (p != libc::MAP_FAILED).then_some(Mapped(p as *const u8, n))
}

fn load(path: &str, index: u32) -> Option<FontData> {
    Some(FontData::from_blob(Arc::new(map(path)?), index))
}

/// Best font file for a fontconfig pattern.
fn find(pattern: &str) -> Option<(String, u32)> {
    let o = Command::new("fc-match").args(["-f", "%{file}\t%{index}", pattern]).output().ok()?;
    let s = String::from_utf8(o.stdout).ok()?;
    let (f, i) = s.split_once('\t')?;
    // The upper half selects a named style of a variable font.
    Some((f.to_string(), i.parse::<u32>().unwrap_or(0) & 0xffff))
}

/// Without fontconfig, take any font there is.
fn any(dir: &str, depth: u32) -> Option<String> {
    let mut sub = Vec::new();
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path().to_string_lossy().into_owned();
        if p.ends_with(".ttf") || p.ends_with(".otf") {
            return Some(p);
        }
        if e.path().is_dir() && depth < 4 {
            sub.push(p);
        }
    }
    sub.iter().find_map(|d| any(d, depth + 1))
}

pub fn install(ctx: &egui::Context, family: &str) {
    let clean = family.replace([':', '-', ','], " ");
    let main = find(if clean.is_empty() { "sans-serif" } else { &clean })
        .and_then(|(f, i)| load(&f, i))
        .or_else(|| any("/usr/share/fonts", 0).and_then(|f| load(&f, 0)));
    let Some(main) = main else {
        eprintln!("jarvis: no fonts were found on this system");
        std::process::exit(1);
    };
    let mut d = FontDefinitions::empty();
    d.font_data.insert("main".into(), Arc::new(main));
    for f in [FontFamily::Proportional, FontFamily::Monospace] {
        d.families.insert(f, vec!["main".into()]);
    }
    ctx.set_fonts(d);
}

/// Find fonts for characters the main one lacks, when they first come up.
pub fn fallbacks(ctx: &egui::Context) {
    ctx.add_font_provider(Arc::new(|r: &FallbackRequest<'_>| {
        let c = r.cluster.chars().next()?;
        if c.is_control() {
            return None;
        }
        let (f, i) = find(&format!(":charset={:x}:color=false:scalable=true", c as u32))?;
        Some(FontInsert {
            name: format!("{f}#{i}"),
            data: load(&f, i)?,
            families: vec![InsertFontFamily { family: r.family.clone(), priority: FontPriority::Lowest }],
        })
    }));
}

/// Names of all installed families.
pub fn families() -> Vec<String> {
    let o = Command::new("fc-list").args([":scalable=true", "family"]).output();
    let s = o.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let mut v: Vec<String> = s.lines().filter_map(|l| l.split(',').next()).map(|l| l.replace('\\', "")).collect();
    v.sort_by_key(|x| x.to_lowercase());
    v.dedup();
    v
}
