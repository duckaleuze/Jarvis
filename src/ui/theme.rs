//! Colours and basic drawing.

use super::core::Core;
use super::desktop;
use super::presets::PRESETS;
use egui::epaint::{text::LayoutJob, Mesh};
use egui::{pos2, vec2, Align, Color32, CornerRadius, FontId, Galley, Margin, Painter, Pos2, Rect, Shadow, Stroke, TextFormat, TextStyle};
use jarvis_core::sys::{cpu_vendor, AMD, INTEL, NVIDIA};
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color32,
    pub chrome: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub line: Color32,
    /// Raised surfaces: fields, graphs, cards.
    pub card: Color32,
    pub on_accent: Color32,
    pub hover: Color32,
    pub select: Color32,
    pub select_line: Color32,
    pub section: Color32,
    pub accent: Color32,
    pub heat: Color32,
    pub graph: [Color32; 5],
    /// The GPU colour was not chosen by hand: each one follows its maker.
    pub gpu_auto: bool,
    brand: [Color32; 4],
    /// Ending and deleting.
    pub danger: Color32,
    /// One of the well-known themes, whose colours are kept as they are.
    preset: bool,
    /// No rounded corners.
    pub square: bool,
    pub heatmap: bool,
    pub family: String,
    pub font: FontId,
    /// Height of a line of text, and of a table row.
    pub fh: f32,
    pub row: f32,
}

pub fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub fn parse(s: &str) -> Option<Color32> {
    let h = s.strip_prefix('#').filter(|h| h.len() == 6)?;
    u32::from_str_radix(h, 16).ok().map(rgb)
}

pub fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

pub fn mix(a: Color32, b: Color32, f: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * f + 0.5) as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

pub fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
}

fn lightness(c: Color32) -> u32 {
    let v = [c.r(), c.g(), c.b()];
    (*v.iter().max().unwrap() as u32 + *v.iter().min().unwrap() as u32) / 2
}

/// WCAG contrast between two colours, from 1 to 21.
fn contrast(a: Color32, b: Color32) -> f32 {
    let l = |c: Color32| {
        let f = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b()) + 0.05
    };
    let (a, b) = (l(a), l(b));
    (a / b).max(b / a)
}

/// "Family,10,..." as Qt and KDE write it. Returns the family and pixel size.
fn parse_font(s: &str) -> Option<(String, f32)> {
    let mut f = s.split(',');
    let name = f.next()?.trim();
    let pt: f32 = f.next()?.trim().parse().ok()?;
    (!name.is_empty() && pt > 0.0).then(|| (name.to_string(), pt.clamp(5.0, 40.0) * 96.0 / 72.0))
}

pub fn system_font() -> (String, f32) {
    parse_font(&desktop::kde("General", "font")).unwrap_or(("sans-serif".into(), 10.0 * 96.0 / 72.0))
}

impl Theme {
    pub fn load(c: &Core) -> Self {
        let mode = c.get("theme");
        let sys = desktop::scheme_color("Colors:View", "BackgroundNormal");
        let mut t = Theme { dark: mode == "dark", ..Default::default() };
        if mode == "system" {
            t.dark = sys.map(|s| lightness(s) < 128).unwrap_or_else(desktop::prefers_dark);
        }
        if t.dark {
            (t.bg, t.chrome, t.text) = (rgb(0x141922), rgb(0x0d1117), rgb(0xe8edf4));
        } else {
            (t.bg, t.chrome, t.text) = (rgb(0xffffff), rgb(0xeef1f6), rgb(0x131a24));
        }
        t.accent = rgb(0x2ea8e6);
        t.heat = rgb(0xff9f43);
        t.danger = rgb(if t.dark { 0xff6b6b } else { 0xc92a2a });
        // Red for AMD, green for NVIDIA, blue for Intel, and for other makers.
        t.brand = [0xef4444, 0x86d31f, 0x3b8cff, 0x38bdf8].map(rgb);
        // Memory, disk, network.
        let mut lines = [0xa78bfa, 0x34d399, 0xfbbf24].map(rgb);
        let preset = PRESETS.iter().find(|p| p.id == mode);
        if let Some(p) = preset {
            t.preset = true;
            t.dark = p.dark;
            (t.bg, t.chrome, t.text) = (rgb(p.bg), rgb(p.chrome), rgb(p.text));
            (t.accent, t.heat) = (rgb(p.accent), rgb(p.orange));
            t.brand = [p.red, p.green, p.blue, p.blue].map(rgb);
            lines = [p.purple, p.teal, p.yellow].map(rgb);
            t.danger = t.legible(rgb(p.red), 4.0);
        }
        if let (true, Some(bg)) = (mode == "desktop", sys) {
            t.dark = lightness(bg) < 128;
            t.bg = bg;
            let take = |to: &mut Color32, g: &str, k: &str| {
                if let Some(c) = desktop::scheme_color(g, k) {
                    *to = c;
                }
            };
            take(&mut t.chrome, "Colors:Window", "BackgroundNormal");
            take(&mut t.text, "Colors:View", "ForegroundNormal");
            take(&mut t.accent, "Colors:Selection", "BackgroundNormal");
        }
        t.accent = parse(c.get("accent")).unwrap_or(t.accent);
        t.heat = parse(c.get("heat")).unwrap_or(t.heat);
        let dark = t.dark;
        let or = |a: f32, b: f32| if dark { a } else { b };
        t.line = mix(t.bg, t.text, or(0.10, 0.11));
        t.card = mix(t.bg, t.text, or(0.04, 0.03));
        t.dim = mix(t.bg, t.text, or(0.56, 0.58));
        if t.preset {
            t.dim = t.legible(t.dim, 3.8);
        }
        t.hover = mix(t.bg, t.text, or(0.055, 0.045));
        t.select = mix(t.bg, t.accent, or(0.24, 0.17));
        t.select_line = mix(t.bg, t.accent, 0.6);
        t.section = if dark { mix(t.accent, t.text, 0.25) } else { mix(t.accent, Color32::BLACK, 0.3) };
        t.on_accent = if lightness(t.accent) > 125 { rgb(0x06121b) } else { Color32::WHITE };
        let own = [t.maker(cpu_vendor()), lines[0], lines[1], lines[2], t.maker(0)];
        for (i, k) in ["color.cpu", "color.memory", "color.disk", "color.net", "color.gpu"].iter().enumerate() {
            t.graph[i] = t.readable(parse(c.get(k)).unwrap_or(own[i]));
        }
        t.gpu_auto = c.get("color.gpu").is_empty();
        t.square = !c.on("corners");
        t.heatmap = c.on("heatmap");
        let (family, px) = parse_font(c.get("font")).unwrap_or_else(system_font);
        t.family = family;
        t.font = FontId::proportional(px);
        t
    }

    /// Move a colour towards the text colour until it stands out enough.
    fn legible(&self, c: Color32, least: f32) -> Color32 {
        let steps = (0..=8).map(|i| mix(c, self.text, i as f32 / 8.0));
        steps.into_iter().find(|&x| contrast(x, self.bg) >= least).unwrap_or(self.text)
    }

    /// Colour for the maker of a CPU or GPU.
    pub fn maker(&self, vendor: u16) -> Color32 {
        self.brand[match vendor {
            AMD => 0,
            NVIDIA => 1,
            INTEL => 2,
            _ => 3,
        }]
    }

    /// Keep lines visible whatever the background.
    pub fn readable(&self, g: Color32) -> Color32 {
        if self.preset {
            return self.legible(g, 2.4);
        }
        match lightness(g) {
            l if self.dark && l < 110 => mix(g, Color32::WHITE, 0.25),
            l if !self.dark && l > 140 => mix(g, Color32::BLACK, 0.22),
            _ => g,
        }
    }

    /// A corner radius, or none if corners are square.
    pub fn radius(&self, r: f32) -> f32 {
        if self.square { 0.0 } else { r }
    }

    /// Style every egui widget to match. Call after the font is installed.
    pub fn apply(&mut self, ctx: &egui::Context, density: i64) {
        self.fh = ctx.fonts_mut(|f| f.row_height(&self.font)).round();
        self.row = self.fh + [5.0, 10.0, 16.0][density.clamp(0, 2) as usize];
        let t = self.clone();
        ctx.set_theme(if t.dark { egui::Theme::Dark } else { egui::Theme::Light });
        ctx.tessellation_options_mut(|o| {
            o.prerasterized_discs = false;
            o.feathering_size_in_pixels = 1.0;
        });
        ctx.all_styles_mut(|s| {
            for (k, f) in s.text_styles.iter_mut() {
                f.size = t.font.size * if *k == TextStyle::Heading { 1.2 } else { 1.0 };
            }
            // Movement for its own sake costs power and time.
            s.animation_time = 0.0;
            s.scroll_animation.duration = egui::Rangef::new(0.0, 0.0);
            s.interaction.selectable_labels = false;
            s.interaction.tooltip_delay = 0.5;
            let p = &mut s.spacing;
            p.item_spacing = vec2(8.0, 7.0);
            p.button_padding = vec2(10.0, 4.0);
            p.interact_size = vec2(30.0, t.fh + 8.0);
            p.menu_margin = Margin::same(5);
            p.menu_spacing = 0.0;
            p.icon_width = 14.0;
            p.icon_width_inner = 8.0;
            p.icon_spacing = 7.0;
            p.combo_width = 120.0;
            p.combo_height = 320.0;
            p.tooltip_width = 520.0;
            p.scroll = egui::style::ScrollStyle::solid();
            p.scroll.bar_width = 6.0;
            p.scroll.fade.strength = 0.0;
            p.default_area_size = vec2(600.0, 4000.0);
            let v = &mut s.visuals;
            v.dark_mode = t.dark;
            // egui thickens light text on dark; the font should look the same in both.
            v.text_options.color_transfer_function = egui::epaint::FontColorTransferFunction::Off;
            v.window_fill = t.bg;
            v.panel_fill = t.bg;
            v.window_stroke = Stroke::new(1.0, mix(t.bg, t.text, 0.16));
            v.window_corner_radius = CornerRadius::from(t.radius(12.0));
            v.menu_corner_radius = CornerRadius::from(t.radius(9.0));
            v.window_shadow = Shadow::NONE;
            v.popup_shadow = Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(if t.dark { 90 } else { 40 }) };
            v.extreme_bg_color = t.card;
            v.text_edit_bg_color = Some(t.card);
            v.faint_bg_color = mix(t.bg, t.text, 0.04);
            v.weak_text_color = Some(t.dim);
            v.selection.bg_fill = mix(t.bg, t.accent, 0.45);
            v.selection.stroke = Stroke::new(1.0, t.section);
            v.text_cursor.stroke = Stroke::new(1.0, t.text);
            v.hyperlink_color = t.section;
            v.disabled_alpha = 0.45;
            let base = mix(t.bg, t.text, 0.07);
            let edge = mix(t.bg, t.text, 0.16);
            let w = &mut v.widgets;
            for (x, bg, line) in [
                (&mut w.noninteractive, t.bg, t.line),
                (&mut w.inactive, base, edge),
                (&mut w.hovered, mix(base, t.accent, 0.18), t.accent),
                (&mut w.active, mix(base, t.accent, 0.4), t.accent),
                (&mut w.open, mix(base, t.accent, 0.18), t.accent),
            ] {
                x.bg_fill = bg;
                x.weak_bg_fill = bg;
                x.bg_stroke = Stroke::new(1.0, line);
                x.fg_stroke = Stroke::new(1.0, t.text);
                x.corner_radius = CornerRadius::from(t.radius(6.0));
                x.expansion = 0.0;
            }
        });
    }

    pub fn scaled(&self, k: f32) -> FontId {
        FontId::proportional(self.font.size * k)
    }

    /// Tint of a cell for a load between 0 and 1.
    pub fn heat_color(&self, f: f32) -> Color32 {
        mix(self.bg, self.heat, if self.dark { 0.05 + 0.60 * f } else { 0.10 + 0.70 * f })
    }

    // ---- drawing -----------------------------------------------------------

    /// Plain rectangle with exact pixel edges.
    pub fn fill(&self, p: &Painter, r: Rect, c: Color32) {
        let k = p.pixels_per_point();
        let q = |v: f32| (v * k).round() / k;
        let r = Rect::from_min_max(pos2(q(r.min.x), q(r.min.y)), pos2(q(r.max.x), q(r.max.y)));
        if r.width() <= 0.0 || r.height() <= 0.0 || !p.clip_rect().intersects(r) {
            return;
        }
        let mut m = Mesh::default();
        m.add_colored_rect(r, c);
        p.add(m);
    }

    pub fn round(&self, p: &Painter, r: Rect, radius: f32, c: Color32) {
        if self.square {
            self.fill(p, r, c);
        } else if p.clip_rect().intersects(r) {
            p.rect_filled(r, radius, c);
        }
    }

    pub fn outline(&self, p: &Painter, r: Rect, radius: f32, c: Color32) {
        p.rect_stroke(r, self.radius(radius), Stroke::new(1.0, c), egui::StrokeKind::Inside);
    }

    pub fn chevron(&self, p: &Painter, m: Pos2, d: egui::Vec2, s: Stroke) {
        // Points along the longer side, with the tip in the middle.
        let v = if d.x.abs() > d.y.abs() { [vec2(-d.x, d.y), vec2(0.0, -d.y), vec2(d.x, d.y)] } else { [vec2(-d.x, -d.y), vec2(d.x, 0.0), vec2(-d.x, d.y)] };
        p.line(v.iter().map(|&o| m + o).collect(), s);
    }

    /// One line of text, cut with an ellipsis if it does not fit.
    pub fn galley(&self, p: &Painter, s: &str, font: &FontId, c: Color32, width: f32) -> Arc<Galley> {
        let mut job = LayoutJob::simple_singleline(s.to_string(), font.clone(), c);
        if width.is_finite() {
            job.wrap.max_width = width;
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
        }
        p.layout_job(job)
    }

    /// Text centred vertically in a rectangle.
    pub fn put(&self, p: &Painter, r: Rect, side: Align, s: &str, font: &FontId, c: Color32) {
        if s.is_empty() || r.width() <= 0.0 || !p.clip_rect().intersects(r) {
            return;
        }
        let g = self.galley(p, s, font, c, r.width());
        let x = match side {
            Align::Min => r.min.x,
            Align::Center => r.center().x - g.size().x / 2.0,
            Align::Max => r.max.x - g.size().x,
        };
        p.galley(pos2(x, r.center().y - g.size().y / 2.0), g, c);
    }

    pub fn width(&self, p: &Painter, s: &str, font: &FontId) -> f32 {
        self.galley(p, s, font, self.text, f32::INFINITY).size().x
    }
}

/// Splits "&File" into the text and the position of the underlined letter.
pub fn mnemonic(s: &str) -> (String, Option<usize>) {
    match s.find('&') {
        Some(i) => (s.replacen('&', "", 1), Some(i)),
        None => (s.to_string(), None),
    }
}

pub fn mnemonic_key(s: &str) -> Option<egui::Key> {
    let i = s.find('&')?;
    egui::Key::from_name(&s[i + 1..i + 2].to_uppercase())
}

/// Text with its mnemonic underlined while Alt is held.
pub fn mnemonic_galley(p: &Painter, s: &str, font: &FontId, c: Color32) -> Arc<Galley> {
    let (t, at) = mnemonic(s);
    let plain = TextFormat { font_id: font.clone(), color: c, ..Default::default() };
    let mut job = LayoutJob::default();
    match at.filter(|_| p.ctx().input(|i| i.modifiers.alt)) {
        Some(i) => {
            job.append(&t[..i], 0.0, plain.clone());
            job.append(&t[i..i + 1], 0.0, TextFormat { underline: Stroke::new(1.0, c), ..plain.clone() });
            job.append(&t[i + 1..], 0.0, plain);
        }
        None => job.append(&t, 0.0, plain),
    }
    p.layout_job(job)
}
