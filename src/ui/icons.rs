//! Program icons from the desktop's icon theme.

use super::desktop;
use super::theme::Theme;
use egui::{pos2, vec2, Color32, ColorImage, Painter, Rect, Stroke, TextureHandle, TextureOptions};
use resvg::{tiny_skia, usvg};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

struct Dir {
    path: PathBuf,
    /// Pixel sizes it is meant for.
    min: u32,
    max: u32,
}

#[derive(Default)]
pub struct Icons {
    themes: Option<Vec<Vec<Dir>>>,
    cache: HashMap<String, Option<TextureHandle>>,
    px: u32,
    logo: Option<(u32, TextureHandle)>,
}

/// The program's own icon.
pub const LOGO: &[u8] = include_bytes!("../../assets/jarvis.svg");

fn roots() -> Vec<PathBuf> {
    let home = jarvis_core::apps::home();
    let data = std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| format!("{home}/.local/share"));
    let sys = std::env::var("XDG_DATA_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or("/usr/local/share:/usr/share".into());
    let mut v = vec![PathBuf::from(format!("{home}/.icons")), PathBuf::from(data).join("icons")];
    for d in sys.split(':').chain(["/usr/share"]) {
        let p = Path::new(d).join("icons");
        if !v.contains(&p) {
            v.push(p);
        }
    }
    v.retain(|p| p.is_dir());
    v
}

/// Read a theme's index. Returns its folders and the themes it builds on.
fn read_theme(name: &str, roots: &[PathBuf]) -> (Vec<Dir>, Vec<String>) {
    let bases: Vec<PathBuf> = roots.iter().map(|r| r.join(name)).filter(|p| p.is_dir()).collect();
    let text = bases.iter().find_map(|b| std::fs::read_to_string(b.join("index.theme")).ok()).unwrap_or_default();
    let (mut dirs, mut up) = (Vec::new(), Vec::new());
    for sec in text.split("\n[").map(|s| s.trim_start_matches('[')) {
        let Some((head, body)) = sec.split_once(']') else { continue };
        let get = |k: &str| body.lines().filter_map(|l| l.split_once('=')).find(|x| x.0.trim() == k).map(|x| x.1.trim());
        if head == "Icon Theme" {
            up = get("Inherits").unwrap_or("").split(',').filter(|s| !s.is_empty()).map(|s| s.trim().to_string()).collect();
            continue;
        }
        // Folders of action and status icons never hold programs.
        if get("Context").is_some_and(|c| !matches!(c, "Applications" | "Legacy" | "Categories" | "Devices" | "Places")) {
            continue;
        }
        let num = |k: &str| get(k).and_then(|v| v.parse::<u32>().ok());
        let Some(size) = num("Size") else { continue };
        let scale = num("Scale").unwrap_or(1).max(1);
        let (min, max) = match get("Type").unwrap_or("Threshold") {
            "Fixed" => (size, size),
            "Scalable" => (num("MinSize").unwrap_or(size), num("MaxSize").unwrap_or(size)),
            _ => {
                let t = num("Threshold").unwrap_or(2);
                (size.saturating_sub(t), size + t)
            }
        };
        for b in &bases {
            let path = b.join(head);
            if path.is_dir() {
                dirs.push(Dir { path, min: min * scale, max: max * scale });
            }
        }
    }
    (dirs, up)
}

impl Icons {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    fn load_themes(px: u32) -> Vec<Vec<Dir>> {
        let roots = roots();
        let mut queue = vec![desktop::kde("Icons", "Theme")];
        let mut seen: Vec<String> = Vec::new();
        let mut out = Vec::new();
        let mut spare = vec!["hicolor", "Adwaita", "breeze"];
        loop {
            if queue.is_empty() {
                match spare.pop() {
                    Some(s) => queue.push(s.into()),
                    None => break,
                }
            }
            let n = queue.remove(0);
            if n.is_empty() || seen.contains(&n) {
                continue;
            }
            let (mut dirs, up) = read_theme(&n, &roots);
            // Nearest size first; a larger picture is better than a smaller one.
            dirs.sort_by_key(|d| if px < d.min { d.min - px } else if px > d.max { 1000 + px - d.max } else { 0 });
            out.push(dirs);
            // hicolor is everyone's last resort, not a real parent.
            queue.splice(0..0, up.into_iter().filter(|u| u != "hicolor"));
            seen.push(n);
        }
        out
    }

    fn find(&mut self, name: &str, px: u32) -> Option<PathBuf> {
        if name.starts_with('/') {
            return Some(name.into());
        }
        let themes = self.themes.get_or_insert_with(|| Self::load_themes(px));
        for t in themes.iter() {
            for d in t {
                for ext in ["svg", "png"] {
                    let p = d.path.join(format!("{name}.{ext}"));
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
        // Icons outside any theme.
        let loose = roots().into_iter().chain(["/usr/share/pixmaps".into()]);
        loose.flat_map(|d: PathBuf| ["svg", "png"].map(|e| d.join(format!("{name}.{e}")))).find(|p| p.exists())
    }

    fn load(&mut self, name: &str, px: u32) -> Option<ColorImage> {
        let f = self.find(name, px)?;
        let data = std::fs::read(&f).ok()?;
        let ext = f.extension()?.to_str()?;
        let rgba = if ext.starts_with("svg") { svg(&data, px)? } else { shrink(&tiny_skia::Pixmap::decode_png(&data).ok()?, px) };
        Some(ColorImage::from_rgba_premultiplied([px as usize; 2], &rgba))
    }

    pub fn draw_logo(&mut self, p: &Painter, r: Rect) {
        let px = (r.width() * p.pixels_per_point()).round() as u32;
        if self.logo.as_ref().is_none_or(|l| l.0 != px) {
            let Some(d) = svg(LOGO, px) else { return };
            let i = ColorImage::from_rgba_premultiplied([px as usize; 2], &d);
            self.logo = Some((px, p.ctx().load_texture("logo", i, TextureOptions::NEAREST)));
        }
        if let Some((_, t)) = &self.logo {
            p.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
    }

    pub fn draw(&mut self, p: &Painter, th: &Theme, r: Rect, name: &str) {
        if name.starts_with('@') {
            return drawn(p, th, r, name);
        }
        let px = (r.width() * p.pixels_per_point()).round() as u32;
        if px != self.px {
            self.clear();
            self.px = px;
        }
        if !self.cache.contains_key(name) {
            let t = if name.is_empty() { None } else { self.load(name, px) };
            let t = t.map(|i| p.ctx().load_texture(name, i, TextureOptions::NEAREST));
            self.cache.insert(name.to_string(), t);
        }
        match &self.cache[name] {
            Some(t) => {
                p.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            None => drawn(p, th, r, "@app"),
        }
    }
}

pub fn svg(data: &[u8], px: u32) -> Option<Vec<u8>> {
    let tree = usvg::Tree::from_data(data, &usvg::Options::default(), &usvg::Resolvers::default()).ok()?;
    let mut pm = tiny_skia::Pixmap::new(px, px)?;
    let s = tree.size();
    let k = px as f32 / s.width().max(s.height());
    let (dx, dy) = ((px as f32 - s.width() * k) / 2.0, (px as f32 - s.height() * k) / 2.0);
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k).post_translate(dx, dy), &mut pm.as_mut());
    Some(pm.take())
}

/// Scale a picture by averaging, keeping its shape.
fn shrink(p: &tiny_skia::Pixmap, px: u32) -> Vec<u8> {
    let (w, h) = (p.width() as f32, p.height() as f32);
    let k = w.max(h) / px as f32;
    let (ox, oy) = ((px as f32 - w / k) / 2.0, (px as f32 - h / k) / 2.0);
    let d = p.data();
    let mut out = Vec::with_capacity((px * px * 4) as usize);
    for y in 0..px {
        for x in 0..px {
            let span = |v: u32, o: f32, max: f32| {
                let a = ((v as f32 - o) * k).max(0.0);
                let b = ((v as f32 - o + 1.0) * k).min(max);
                (a as usize, (b.ceil() as usize).max(a as usize + 1).min(max as usize), b > a)
            };
            let ((x0, x1, a), (y0, y1, b)) = (span(x, ox, w), span(y, oy, h));
            let mut s = [0u32; 4];
            let mut n = 0;
            if a && b {
                for yy in y0..y1 {
                    for xx in x0..x1 {
                        let at = (yy * p.width() as usize + xx) * 4;
                        (0..4).for_each(|i| s[i] += d[at + i] as u32);
                        n += 1;
                    }
                }
            }
            out.extend(s.map(|v| (v / n.max(1)) as u8));
        }
    }
    out
}

/// Stand-ins for programs, users and services without an icon.
fn drawn(p: &Painter, th: &Theme, r: Rect, name: &str) {
    let c = super::theme::mix(th.dim, th.accent, 0.35);
    let kind = match name {
        "@gear" => "services",
        "@user" => "users",
        _ => "window",
    };
    line_icon(p, r, kind, c);
}

/// Line icons on a 16 by 16 grid.
pub fn line_icon(p: &Painter, r: Rect, name: &str, c: Color32) {
    use egui::StrokeKind::Middle;
    let u = r.width() / 16.0;
    let at = |x: f32, y: f32| r.min + vec2(x, y) * u;
    let s = Stroke::new(1.4 * u, c);
    let line = |v: &[(f32, f32)]| {
        p.line(v.iter().map(|q| at(q.0, q.1)).collect(), s);
    };
    let boxed = |x: f32, y: f32, w: f32, h: f32, k: f32| {
        p.rect_stroke(Rect::from_min_size(at(x, y), vec2(w, h) * u), k * u, s, Middle);
    };
    match name {
        "processes" => {
            for (x, y) in [(2.0, 2.0), (9.5, 2.0), (2.0, 9.5), (9.5, 9.5)] {
                boxed(x, y, 4.5, 4.5, 1.2);
            }
        }
        "performance" => line(&[(1.0, 8.5), (4.3, 8.5), (6.5, 2.8), (9.6, 13.2), (11.7, 8.5), (15.0, 8.5)]),
        "history" => {
            p.circle_stroke(at(8.0, 8.0), 6.2 * u, s);
            line(&[(8.0, 4.4), (8.0, 8.3), (10.6, 9.8)]);
        }
        "startup" => line(&[(9.2, 1.5), (3.4, 9.0), (7.6, 9.0), (6.8, 14.5), (12.6, 7.0), (8.4, 7.0), (9.2, 1.5)]),
        "users" => {
            p.circle_stroke(at(8.0, 5.2), 2.9 * u, s);
            line(&[(2.6, 14.0), (3.0, 12.0), (4.6, 10.6), (6.6, 10.1), (9.4, 10.1), (11.4, 10.6), (13.0, 12.0), (13.4, 14.0)]);
        }
        "details" => {
            for y in [3.5, 8.0, 12.5] {
                line(&[(1.8, y), (3.0, y)]);
                line(&[(5.6, y), (14.2, y)]);
            }
        }
        "services" => {
            for i in 0..8 {
                let (a, b) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                let d = vec2(a, b) * u;
                p.line_segment([at(8.0, 8.0) + d * 4.6, at(8.0, 8.0) + d * 6.6], Stroke::new(2.0 * u, c));
            }
            p.circle_stroke(at(8.0, 8.0), 4.4 * u, s);
            p.circle_stroke(at(8.0, 8.0), 1.5 * u, Stroke::new(1.2 * u, c));
        }
        "settings" => {
            for (y, x) in [(4.0, 10.5), (8.0, 5.0), (12.0, 9.0)] {
                line(&[(1.8, y), (x - 1.7, y)]);
                line(&[(x + 1.7, y), (14.2, y)]);
                p.circle_stroke(at(x, y), 1.7 * u, s);
            }
        }
        "compact" => {
            boxed(1.8, 2.8, 12.4, 10.4, 1.8);
            boxed(8.0, 7.6, 3.8, 3.2, 0.6);
        }
        "search" => {
            p.circle_stroke(at(6.8, 6.8), 4.4 * u, s);
            line(&[(10.1, 10.1), (14.0, 14.0)]);
        }
        "more" => {
            for x in [3.0, 8.0, 13.0] {
                p.circle_filled(at(x, 8.0), 1.4 * u, c);
            }
        }
        "add" => {
            line(&[(8.0, 2.8), (8.0, 13.2)]);
            line(&[(2.8, 8.0), (13.2, 8.0)]);
        }
        "close" => {
            line(&[(4.2, 4.2), (11.8, 11.8)]);
            line(&[(11.8, 4.2), (4.2, 11.8)]);
        }
        _ => {
            boxed(2.0, 3.0, 12.0, 10.0, 1.8);
            line(&[(2.0, 6.2), (14.0, 6.2)]);
        }
    }
}
