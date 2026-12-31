//! The Performance page: device list on the left, graphs on the right.

use super::core::Core;
use super::theme::{alpha, brand, mix, Theme};
use super::widgets::{key, scroll_bar, BAR};
use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{pos2, vec2, Align, Color32, FontId, Key, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui};
use jarvis_core::perf::{Graph, Page};

pub struct PerfPage {
    id: String,
    index: usize,
    scroll: f32,
}

#[derive(Default)]
pub struct Out {
    pub summary: bool,
    pub menu: Option<Pos2>,
    /// The chosen device changed.
    pub picked: Option<String>,
}

fn points(core: &Core) -> usize {
    let ms = core.int("interval");
    let ms = if ms == 0 { 1000 } else { ms.max(100) };
    (core.int("history") * 1000 / ms + 1).max(2) as usize
}

fn color(th: &Theme, pg: &Page) -> Color32 {
    if pg.kind == 4 && th.gpu_auto {
        return th.readable(brand(pg.vendor));
    }
    th.graph[(pg.kind as usize).min(4)]
}

fn draw_graph(p: &Painter, core: &Core, th: &Theme, r: Rect, g: &Graph, col: Color32, mini: bool) {
    let r = Rect::from_min_max(r.min.round(), r.max.round());
    if r.width() < 4.0 || r.height() < 4.0 {
        return;
    }
    let points = points(core);
    let step = r.width() / (points - 1) as f32;
    let radius = if mini { 5.0 } else if g.weight == 0 { 6.0 } else { 9.0 };
    th.round(p, r, radius, if mini { mix(th.bg, col, 0.08) } else { th.card });
    if !mini && core.on("graph.grid") {
        let c = mix(th.card, th.text, 0.06);
        let rows = if r.height() < 160.0 { 4 } else { 5 };
        for i in 1..rows {
            let y = (r.min.y + r.height() * i as f32 / rows as f32).floor();
            th.fill(p, Rect::from_min_size(pos2(r.min.x, y), vec2(r.width(), 1.0)), c);
        }
        // Vertical lines move along with the data.
        let n = g.series.first().map_or(0, |s| core.perf.series(&s.key).len());
        let every = ((points - 1) / if g.weight == 0 { 4 } else { 10 }).max(1);
        for i in (n % every..points).step_by(every) {
            let x = r.max.x - 1.0 - (i as f32 * step).floor();
            th.fill(p, Rect::from_min_size(pos2(x, r.min.y), vec2(1.0, r.height())), c);
        }
    }
    let clip = p.with_clip_rect(r.intersect(p.clip_rect()));
    let width = if mini { 1.3 } else { core.int("graph.width").clamp(1, 4) as f32 + 0.5 };
    let fill = core.on("graph.fill");
    for s in &g.series {
        let d = core.perf.series(&s.key);
        let d = &d[d.len().saturating_sub(points)..];
        if d.is_empty() {
            continue;
        }
        let line: Vec<Pos2> = d
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let v = if g.max > 0.0 { (v / g.max).clamp(0.0, 1.0) } else { 0.0 };
                pos2(r.max.x - 0.5 - (d.len() - 1 - i) as f32 * step, r.max.y - 0.5 - v * (r.height() - 1.0))
            })
            .collect();
        if fill && s.style != 2 {
            // Fades out towards the bottom.
            let top = if s.style == 1 { 0.45 } else if th.dark { 0.40 } else { 0.30 };
            let shade = |y: f32| alpha(col, 0.06 + top * ((r.max.y - y) / r.height()).clamp(0.0, 1.0).sqrt());
            let foot = alpha(col, 0.03);
            let mut m = Mesh::default();
            for q in &line {
                m.vertices.push(Vertex { pos: *q, uv: WHITE_UV, color: shade(q.y) });
                m.vertices.push(Vertex { pos: pos2(q.x, r.max.y), uv: WHITE_UV, color: foot });
            }
            for i in 0..line.len() as u32 - 1 {
                m.indices.extend([0, 1, 2, 1, 2, 3].map(|k| i * 2 + k));
            }
            clip.add(m);
        }
        let pen = Stroke::new(width, col);
        if s.style == 2 {
            clip.extend(Shape::dashed_line(&line, pen, 3.0 * width, 2.0 * width));
        } else {
            clip.line(line, pen);
        }
    }
    th.outline(p, r, radius, if mini { mix(th.bg, col, 0.25) } else { th.line });
}

fn span(core: &Core) -> String {
    let s = core.int("history");
    if s % 60 != 0 || s < 120 { format!("{s} seconds") } else { format!("{} minutes", s / 60) }
}

fn captions(p: &Painter, th: &Theme, x: egui::Rangef, y: f32, a: &str, b: &str) {
    let r = Rect::from_x_y_ranges(x, y..=y + th.fh);
    th.put(p, r, Align::Min, a, &th.font, th.dim);
    th.put(p, r, Align::Max, b, &th.font, th.dim);
}

impl PerfPage {
    pub fn new(core: &Core) -> Self {
        Self { id: core.get("perf.page").to_string(), index: 0, scroll: 0.0 }
    }

    pub fn page<'a>(&self, core: &'a Core) -> Option<&'a Page> {
        core.perf.pages.get(self.index)
    }

    fn pick(&mut self, core: &Core, i: usize, out: &mut Out) {
        if let Some(p) = core.perf.pages.get(i) {
            self.id = p.id.clone();
            self.index = i;
            out.picked = Some(self.id.clone());
        }
    }

    pub fn show(&mut self, ui: &mut Ui, rect: Rect, core: &Core, th: &Theme, summary: bool, keys: bool) -> Out {
        let mut out = Out::default();
        // Stay on the same device when others come and go.
        self.index = core.perf.pages.iter().position(|p| p.id == self.id).unwrap_or(0);
        let side = if summary { 0.0 } else { (rect.width() * 0.32).clamp(160.0, 270.0).round() };
        if !summary {
            self.list(ui, rect.with_max_x(rect.min.x + side), core, th, keys, &mut out);
        }
        self.graphs(ui, rect.with_min_x(rect.min.x + side), core, th, summary, &mut out);
        out
    }

    fn list(&mut self, ui: &mut Ui, rect: Rect, core: &Core, th: &Theme, keys: bool, out: &mut Out) {
        let ih = th.fh * 3.0 + 22.0;
        let n = core.perf.pages.len();
        let id = ui.scope_id().with("devices");
        let total = ih * n as f32;
        if keys && n > 0 {
            for (k, d) in [(Key::ArrowDown, 1), (Key::ArrowUp, -1)] {
                if key(ui, k) {
                    let i = (self.index as i64 + d).clamp(0, n as i64 - 1) as usize;
                    self.pick(core, i, out);
                    let y = i as f32 * ih;
                    self.scroll = self.scroll.min(y).max(y + ih - rect.height());
                }
            }
        }
        let mut view = rect;
        if total > rect.height() {
            view.max.x -= BAR;
        }
        let resp = ui.interact(view, id, Sense::CLICK);
        if resp.contains_pointer() {
            self.scroll -= ui.input(|i| i.smooth_scroll_delta().y);
        }
        scroll_bar(ui, th, id.with("v"), rect.with_min_x(view.max.x), true, total, rect.height(), &mut self.scroll);
        let hover = resp.hover_pos().map(|p| ((p.y - view.min.y + self.scroll) / ih) as usize).filter(|&i| i < n);
        if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
            if let Some(i) = hover {
                self.pick(core, i, out);
            }
        }
        let p = ui.painter_at(view);
        th.fill(&p, view, th.bg);
        let graphs = core.on("side.graphs");
        for (i, pg) in core.perf.pages.iter().enumerate() {
            let y = (view.min.y + i as f32 * ih - self.scroll).round();
            if y + ih < view.min.y || y > view.max.y {
                continue;
            }
            let r = Rect::from_min_size(pos2(view.min.x, y), vec2(view.width(), ih));
            if i == self.index || hover == Some(i) {
                th.round(&p, r.shrink2(vec2(6.0, 3.0)), 9.0, if i == self.index { th.select } else { th.hover });
            }
            let mut x = view.min.x + 16.0;
            if let (true, Some(g)) = (graphs, pg.graphs.first()) {
                let b = Rect::from_min_size(pos2(x, y + ((ih - 44.0) / 2.0).floor()), vec2(66.0, 44.0));
                draw_graph(&p, core, th, b, g, color(th, pg), true);
                x += 78.0;
            } else {
                th.round(&p, Rect::from_min_size(pos2(x, y + 14.0), vec2(4.0, ih - 28.0)), 2.0, color(th, pg));
                x += 16.0;
            }
            let lines = 1.0 + pg.side.len() as f32;
            let mut ty = y + (ih - lines * th.fh - th.fh / 3.0) / 2.0;
            let at = |y: f32, h: f32| Rect::from_min_max(pos2(x, y), pos2(view.max.x - 12.0, y + h));
            th.put(&p, at(ty, th.fh * 4.0 / 3.0), Align::Min, &pg.title, &th.scaled(1.2), th.text);
            ty += th.fh * 4.0 / 3.0;
            for s in &pg.side {
                th.put(&p, at(ty, th.fh), Align::Min, s, &th.font, th.dim);
                ty += th.fh;
            }
        }
    }

    fn graphs(&mut self, ui: &mut Ui, rect: Rect, core: &Core, th: &Theme, summary: bool, out: &mut Out) {
        let resp = ui.interact(rect, ui.scope_id().with("graphs"), Sense::CLICK);
        if resp.double_clicked() {
            out.summary = true;
        } else if resp.secondary_clicked() {
            out.menu = resp.interact_pointer_pos();
        }
        let p = ui.painter_at(rect);
        th.fill(&p, rect, th.bg);
        let Some(pg) = self.page(core) else { return };
        let col = color(th, pg);
        let h = th.fh;
        let m = if summary { 8.0 } else { 20.0 };
        let mut area = rect.shrink2(vec2(m, m / 2.0));
        let hover = resp.hover_pos();
        let mut tip = String::new();

        // Title and device name.
        let big = th.scaled(1.7);
        let bh = p.fonts_mut(|f| f.row_height(&big)).round();
        let head = area.with_max_y(area.min.y + bh + 6.0);
        th.put(&p, head, Align::Min, &pg.title, &big, th.text);
        let room = head.with_min_x(head.min.x + th.width(&p, &pg.title, &big) + 24.0);
        th.put(&p, room, Align::Max, &pg.name, &th.font, th.dim);
        area.min.y = head.max.y + 4.0;

        // Figures at the bottom.
        if !summary {
            area.max.y = figures(&p, th, area, pg) - 14.0;
        }

        // Memory composition bar.
        if let (Some(parts), false) = (pg.parts, summary) {
            let bar = (area.height() / 10.0).clamp(16.0, 30.0).floor();
            let r = area.with_min_y((area.max.y - bar).round());
            captions(&p, th, r.x_range(), r.min.y - h - 4.0, "Memory composition", "");
            th.round(&p, r, 8.0, mix(th.bg, col, 0.07));
            let mut x = r.min.x;
            for (i, strength) in [0.75, 0.45, 0.22, 0.0].iter().enumerate() {
                let w = parts[i] * r.width();
                let q = Rect::from_min_max(pos2(x, r.min.y), pos2((x + w).min(r.max.x), r.max.y));
                if i < 3 && w >= 1.0 {
                    // Only the ends of the whole bar are round.
                    let left = if i == 0 && !th.square { 8 } else { 0 };
                    let k = egui::CornerRadius { nw: left, sw: left, ne: 0, se: 0 };
                    p.rect_filled(q.with_max_x((q.max.x - 1.0).max(q.min.x)), k, mix(th.bg, col, *strength));
                }
                if hover.is_some_and(|m| q.contains(m)) {
                    tip = pg.tips.get(i).cloned().unwrap_or_default();
                }
                x += w;
            }
            area.max.y = r.min.y - h - 14.0;
        }

        let mut boxes = Vec::new();
        if pg.graphs.first().is_some_and(|g| g.weight == 0) {
            grid(&p, core, th, area, pg, col, &mut boxes);
        } else {
            let n = pg.graphs.len();
            let total: f32 = pg.graphs.iter().map(|g| g.weight as f32).sum::<f32>().max(1.0);
            let labels = (h + 4.0) * (n + 1) as f32 + n.saturating_sub(1) as f32 * 8.0;
            let mut y = area.min.y;
            for (i, g) in pg.graphs.iter().enumerate() {
                captions(&p, th, area.x_range(), y, &g.left, &g.right);
                y += h + 4.0;
                let r = Rect::from_x_y_ranges(area.x_range(), y..=y + (area.height() - labels) * g.weight as f32 / total);
                draw_graph(&p, core, th, r, g, col, false);
                boxes.push(r);
                y = r.max.y;
                if i == n - 1 {
                    captions(&p, th, area.x_range(), y + 2.0, &span(core), "0");
                }
                y += 8.0;
            }
        }
        for (i, b) in boxes.iter().enumerate() {
            if hover.is_some_and(|m| b.contains(m)) {
                tip = if pg.graphs[i].weight == 0 {
                    format!("CPU {i}")
                } else if pg.kind == 2 && i == 1 {
                    "Solid line: read speed\nDashed line: write speed".into()
                } else if pg.kind == 3 {
                    "Solid line: receive\nDashed line: send".into()
                } else {
                    continue;
                };
            }
        }
        if !tip.is_empty() {
            resp.on_hover_text_at_pointer(tip);
        }
    }

    /// Everything on the page as text.
    pub fn copy(&self, core: &Core) -> String {
        let Some(p) = self.page(core) else { return String::new() };
        let mut t = format!("{}\n\n\t{}\n\n", p.title, p.name);
        p.facts.iter().for_each(|f| t += &format!("\t{}\t{}\n", f.0, f.1));
        p.big.iter().for_each(|f| t += &format!("\t{}\t{}\n", f.1, f.2));
        t
    }
}

/// Draws the large figures and the list of facts, returns their top edge.
fn figures(p: &Painter, th: &Theme, area: Rect, pg: &Page) -> f32 {
    let val: FontId = th.scaled(1.5);
    let vh = p.fonts_mut(|f| f.row_height(&val)).round();
    let w = |s: &str, f: &FontId| th.width(p, s, f).ceil();
    let (bh, fh) = (th.fh + vh + 8.0, th.fh + 3.0);
    let rows = pg.big.iter().map(|b| b.0 as usize + 1).max().unwrap_or(0);
    // Place cells column by column so that the rows line up.
    let mut cells = Vec::new();
    let (mut x, mut right) = (area.min.x, area.min.x);
    for c in 0.. {
        let mut widest = None;
        for r in 0..rows {
            if let Some(b) = pg.big.iter().filter(|b| b.0 as usize == r).nth(c) {
                let need = w(&b.1, &th.font).max(w(&b.2, &val));
                widest = Some(widest.map_or(need, |x: f32| x.max(need)));
                cells.push((x, r as f32, b));
            }
        }
        let Some(n) = widest else { break };
        right = x + n;
        x = right + 22.0;
    }
    let mut facts = &pg.facts[..];
    let lw = facts.iter().map(|f| w(&f.0, &th.font)).fold(0.0, f32::max);
    let vw = facts.iter().map(|f| w(&f.1, &th.font)).fold(0.0, f32::max);
    let one = lw + 12.0 + vw;
    let figs = rows as f32 * bh;
    // Facts go to the right of the figures, or below them if too wide.
    let beside = right + 30.0 + one <= area.max.x;
    let n = facts.len();
    let cols = if beside { 1 } else { (((area.width() + 24.0) / (one + 24.0)) as usize).clamp(1, n.max(1)) };
    let per = n.div_ceil(cols).max(1);
    let mut high = if beside { figs.max(n as f32 * fh) } else { figs + per as f32 * fh };
    // In a small window the graph matters more than what never changes.
    let least = 9.0 * th.fh;
    if area.height() - high < least {
        facts = &[];
        high = if area.height() - figs < least * 0.6 { 0.0 } else { figs };
    }
    if high == 0.0 {
        return area.max.y + 14.0;
    }
    let top = (area.max.y - high).round();
    let end = area.max.x;
    for (x, r, b) in cells {
        let y = top + r * bh;
        th.put(p, Rect::from_min_max(pos2(x, y), pos2(end, y + th.fh)), Align::Min, &b.1, &th.font, th.dim);
        th.put(p, Rect::from_min_max(pos2(x, y + th.fh), pos2(end, y + th.fh + vh)), Align::Min, &b.2, &val, th.text);
    }
    for (i, f) in facts.iter().enumerate() {
        let (x, y) = if beside {
            (right + 30.0, top + i as f32 * fh)
        } else {
            (area.min.x + (i / per) as f32 * (one + 24.0), top + figs + (i % per) as f32 * fh)
        };
        let at = |x: f32| Rect::from_min_max(pos2(x, y), pos2(end, y + th.fh));
        th.put(p, at(x), Align::Min, &f.0, &th.font, th.dim);
        th.put(p, at(x + lw + 12.0), Align::Min, &f.1, &th.font, th.text);
    }
    top
}

/// One small graph per logical processor.
fn grid(p: &Painter, core: &Core, th: &Theme, area: Rect, pg: &Page, col: Color32, boxes: &mut Vec<Rect>) {
    let n = pg.graphs.len();
    let h = th.fh;
    captions(p, th, area.x_range(), area.min.y, &pg.graphs[0].left, &pg.graphs[0].right);
    captions(p, th, area.x_range(), area.max.y - h, &span(core), "0");
    let a = area.shrink2(vec2(0.0, h + 4.0));
    if a.height() < 10.0 {
        return;
    }
    // Pick the column count giving cells closest to 3:2.
    let miss = |c: usize| {
        let ratio = (a.width() / c as f32) / (a.height() / n.div_ceil(c) as f32);
        (ratio / 1.5).ln().abs() + if n % c != 0 { 0.25 } else { 0.0 }
    };
    let cols = (1..=n).min_by(|&x, &y| miss(x).total_cmp(&miss(y))).unwrap_or(1);
    let rows = n.div_ceil(cols) as f32;
    let gap = 7.0;
    let (sx, sy) = ((a.width() + gap) / cols as f32, (a.height() + gap) / rows);
    for (i, g) in pg.graphs.iter().enumerate() {
        let (c, r) = ((i % cols) as f32, (i / cols) as f32);
        let min = pos2(a.min.x + sx * c, a.min.y + sy * r).round();
        let max = pos2(a.min.x + sx * (c + 1.0) - gap, a.min.y + sy * (r + 1.0) - gap).round();
        let b = Rect::from_min_max(min, max);
        draw_graph(p, core, th, b, g, col, false);
        boxes.push(b);
    }
}
