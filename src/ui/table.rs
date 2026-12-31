//! The list used by every tab except Performance. Only visible cells are asked
//! for, so its cost does not depend on the number of rows.

use super::core::Core;
use super::icons::Icons;
use super::theme::{mix, Theme};
use super::widgets::{key, scroll_bar, BAR};
use egui::{pos2, vec2, Align, Color32, CursorIcon, Event, Key, PointerButton, Pos2, Rect, Sense, Stroke, Ui};
use jarvis_core::view::*;

#[derive(Default)]
pub struct Table {
    pub sel: u64,
    at: Option<usize>,
    /// Keep the selected row in view when drawing next.
    follow: bool,
    y: f32,
    x: f32,
    resize: Option<usize>,
    /// Column being pressed, where, and whether it has moved.
    drag: Option<(usize, f32, bool)>,
}

#[derive(Default)]
pub struct Out {
    /// Double click or Enter on the selected row.
    pub open: bool,
    pub menu: Option<Pos2>,
    pub header_menu: Option<Pos2>,
}

struct Column {
    col: Col,
    x: f32,
    w: f32,
}

pub fn current(core: &mut Core, t: usize, st: &Table) -> Option<(Row, u32)> {
    let r = *core.view.rows(t).get(st.at?).filter(|r| st.sel != 0 && r.id == st.sel)?;
    Some((r, core.view.flags(t, &r)))
}

fn tree(t: usize) -> bool {
    t == PROCESSES || t == USERS
}

impl Table {
    pub fn select(&mut self, id: u64) {
        self.sel = id;
        self.at = None;
        self.follow = true;
    }

    /// Rows move between updates; find the selected one again.
    pub fn locate(&mut self, core: &mut Core, t: usize) {
        if self.sel == 0 {
            self.at = None;
            return;
        }
        let rows = core.view.rows(t);
        if self.at.is_none_or(|a| rows.get(a).is_none_or(|r| r.id != self.sel)) {
            self.at = rows.iter().position(|r| r.id == self.sel);
        }
        if self.at.is_none() {
            self.sel = 0;
        }
    }

    pub fn show(&mut self, ui: &mut Ui, rect: Rect, core: &mut Core, th: &Theme, icons: &mut Icons, t: usize, keys: bool) -> Out {
        let mut out = Out::default();
        self.locate(core, t);
        let id = ui.scope_id().with(("table", t));
        let rh = th.row;
        let head = match t {
            COMPACT => 0.0,
            PROCESSES | USERS => (th.fh * 2.5 + 18.0).floor(),
            _ => th.fh + 16.0,
        };
        if keys {
            self.keyboard(ui, core, t, ((rect.height() - head) / rh).floor().max(1.0) as usize, &mut out);
            if out.menu.is_some() {
                let y = (self.at.unwrap_or(0) as f32 + 1.0) * rh - self.y;
                out.menu = Some(pos2(rect.min.x + 40.0, rect.min.y + head + y.clamp(0.0, rect.height() - head)));
            }
        }

        // Sizes and scrolling.
        let n = core.view.rows(t).len();
        let total = n as f32 * rh;
        let mut cols = Vec::new();
        let mut x = 0.0;
        for (col, w) in core.view.cols(t) {
            cols.push(Column { col, x, w: w as f32 });
            x += w as f32;
        }
        let mut view = rect;
        let tall = total > rect.height() - head;
        if tall {
            view.max.x -= BAR;
        }
        if t == COMPACT {
            cols.iter_mut().for_each(|c| c.w = view.width());
            x = view.width();
        }
        let wide = x > view.width() + 0.5;
        if wide {
            view.max.y -= BAR;
        }
        let page = view.height() - head;
        let resp = ui.interact(view, id, Sense::CLICK | Sense::DRAG);
        if resp.contains_pointer() {
            let d = ui.input(|i| i.smooth_scroll_delta());
            self.y -= d.y;
            self.x -= d.x;
        }
        if std::mem::take(&mut self.follow) {
            if let Some(a) = self.at {
                let y = a as f32 * rh;
                self.y = self.y.min(y).max(y + rh - page);
            }
        }
        let vbar = Rect::from_min_max(pos2(view.max.x, rect.min.y + head), pos2(rect.max.x, view.max.y));
        scroll_bar(ui, th, id.with("v"), vbar, true, total, page, &mut self.y);
        let hbar = Rect::from_min_max(pos2(rect.min.x, view.max.y), pos2(view.max.x, rect.max.y));
        scroll_bar(ui, th, id.with("h"), hbar, false, x, view.width(), &mut self.x);
        self.x = self.x.round();

        // Pointer.
        let ptr = resp.interact_pointer_pos().or(resp.hover_pos());
        let edge = |x: f32| cols.iter().rposition(|c| (x - c.x - c.w).abs() <= 4.0);
        let col_at = |x: f32| cols.iter().position(|c| x >= c.x && x < c.x + c.w);
        let (px, py) = ptr.map_or((-1.0, -1.0), |p| (p.x - view.min.x + self.x, p.y - view.min.y));
        let in_head = ptr.is_some() && py < head;
        let over = resp.hovered() || resp.is_pointer_button_down_on();
        let row_at = |y: f32, s: f32| (y >= head).then(|| ((y - head + s) / rh) as usize).filter(|&r| r < n);
        let hover_row = ptr.filter(|_| over && self.resize.is_none() && self.drag.is_none()).and_then(|_| row_at(py, self.y));
        let pressed = |b| resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.button_pressed(b));
        let mut drop_at = None;
        let mut stop = false;
        if in_head && pressed(PointerButton::Primary) {
            self.resize = edge(px);
            self.drag = if self.resize.is_none() { col_at(px).map(|c| (c, px, false)) } else { None };
        }
        if let Some(c) = self.resize {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeColumn);
            let up = ui.input(|i| i.pointer.primary_released()) || !resp.is_pointer_button_down_on();
            if let Some(k) = cols.get(c) {
                let w = if ptr.is_some() { px - k.x } else { k.w };
                core.view.col_resize(t, c, w as i32, up);
            }
            if up {
                self.resize = None;
            }
            ui.ctx().request_repaint();
        } else if let Some((c, from, moved)) = self.drag {
            let moved = moved || (ptr.is_some() && (px - from).abs() > 8.0);
            self.drag = Some((c, from, moved));
            if moved && c > 0 {
                drop_at = col_at(px).map(|d| d.max(1));
            }
            if !resp.is_pointer_button_down_on() {
                self.drag = None;
                if !moved {
                    core.view.sort(t, c);
                } else if let Some(d) = drop_at.take() {
                    core.view.col_move(t, c, d);
                }
                ui.ctx().request_repaint();
                // The columns read above are out of date.
                stop = true;
            }
        } else if in_head && over && edge(px).is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeColumn);
        }
        if stop {
            return self.show(ui, rect, core, th, icons, t, false);
        }
        if in_head {
            if resp.double_clicked() {
                if let Some(c) = edge(px) {
                    self.fit(ui, core, th, t, c, page);
                }
            } else if resp.secondary_clicked() {
                out.header_menu = ptr;
            }
        } else if pressed(PointerButton::Primary) || pressed(PointerButton::Secondary) {
            let r = hover_row.map(|i| (i, core.view.rows(t)[i]));
            let r = r.map(|(i, r)| (i, r, core.view.flags(t, &r))).filter(|r| r.2 & F_SECTION == 0);
            match r {
                Some((_, r, f)) if f & F_EXPANDABLE != 0 && px < 24.0 && pressed(PointerButton::Primary) => {
                    core.view.expand(t, r.id, !r.expanded);
                    ui.ctx().request_repaint();
                }
                Some((i, r, _)) => {
                    self.sel = r.id;
                    self.at = Some(i);
                }
                None => {
                    self.sel = 0;
                    self.at = None;
                }
            }
        } else if resp.secondary_clicked() && self.sel != 0 && hover_row == self.at {
            out.menu = ptr;
        } else if resp.double_clicked() && self.sel != 0 && hover_row == self.at && px >= 24.0 {
            if let Some((r, f)) = current(core, t, self) {
                if f & F_EXPANDABLE != 0 {
                    core.view.expand(t, r.id, !r.expanded);
                    ui.ctx().request_repaint();
                } else {
                    out.open = true;
                }
            }
        }

        // Rows.
        let p = ui.painter_at(view);
        th.fill(&p, view, th.bg);
        let isz = if t == COMPACT { (rh - 4.0).min(24.0) } else { 16.0 };
        let top = (self.y / rh) as usize;
        // Counted again: a click above may just have closed a group.
        let last = core.view.rows(t).len().min(top + (page / rh) as usize + 2);
        let body = p.with_clip_rect(view.with_min_y(view.min.y + head));
        let mut tip = String::new();
        for i in top..last {
            let r = core.view.rows(t)[i];
            let f = core.view.flags(t, &r);
            let y = (view.min.y + head + i as f32 * rh - self.y).round();
            let line = Rect::from_min_size(pos2(view.min.x, y), vec2(view.width(), rh));
            let (sel, hov) = (self.sel != 0 && r.id == self.sel, hover_row == Some(i));
            if f & F_SECTION != 0 {
                let s = core.view.text(t, r.src, Col::Name);
                th.put(&body, line.with_min_x(view.min.x + 12.0 - self.x), Align::Min, &s, &th.font, th.section);
                continue;
            }
            if sel || hov {
                th.round(&body, line.shrink2(vec2(4.0, 1.0)), 6.0, if sel { th.select } else { th.hover });
            }
            for (c, k) in cols.iter().enumerate() {
                let cell = Rect::from_min_size(pos2(view.min.x + k.x - self.x, y), vec2(k.w, rh));
                if cell.max.x < view.min.x || cell.min.x >= view.max.x {
                    continue;
                }
                let s = core.view.text(t, r.src, k.col);
                let heat = core.view.heat(t, r.src, k.col);
                // Idle cells stay clear so that busy ones stand out.
                if heat > 0.03 && th.heatmap {
                    let mut b = th.heat_color(heat);
                    if sel || hov {
                        b = mix(b, th.accent, if sel { 0.22 } else { 0.06 });
                    }
                    th.round(&body, cell.shrink2(vec2(2.0, 2.0)), 5.0, b);
                }
                let mut text = Rect::from_min_max(pos2(cell.min.x + 8.0, y), pos2(cell.max.x - 8.0, cell.max.y));
                if c == 0 {
                    let mut x = cell.min.x + if tree(t) { 8.0 } else { 6.0 } + r.depth as f32 * 20.0;
                    if f & F_EXPANDABLE != 0 {
                        let d = if f & F_EXPANDED != 0 { vec2(3.5, -1.8) } else { vec2(1.8, 3.5) };
                        th.chevron(&body, pos2(x + 4.0, y + rh / 2.0), d, Stroke::new(1.3, th.dim));
                    }
                    if tree(t) {
                        x += 16.0;
                    }
                    let clip = body.with_clip_rect(cell.with_max_x(cell.max.x - 1.0).intersect(body.clip_rect()));
                    let at = Rect::from_min_size(pos2(x, y + ((rh - isz) / 2.0).floor()), vec2(isz, isz));
                    icons.draw(&clip, th, at, core.view.icon(t, r.src));
                    text.min.x = x + isz + 7.0;
                }
                // On strong heat use whichever of black and white is readable.
                let zero = heat >= 0.0 && s.trim_start_matches('0').starts_with([' ', '%']) && s.starts_with('0');
                let pen = if th.dark && heat > 0.75 && th.heatmap {
                    Color32::WHITE
                } else if zero || s == "\u{2014}" {
                    mix(th.bg, th.dim, 0.75)
                } else if f & F_DIM != 0 {
                    th.dim
                } else {
                    th.text
                };
                let side = if def(k.col).right { Align::Max } else { Align::Min };
                th.put(&body, text, side, &s, &th.font, pen);
                if hov && px >= k.x && px < k.x + k.w {
                    if s.starts_with('~') {
                        tip = "Estimate. Linux only lets an administrator read the exact memory of this process.\nTurn on Options > Administrator readings to see it.".into();
                    } else if s == "\u{2014}" {
                        tip = "Not available without Options > Administrator readings.".into();
                    } else if th.width(&body, &s, &th.font) > text.width() {
                        tip = s.chars().take(1200).collect();
                    }
                }
            }
            if sel && keys {
                th.outline(&body, line.shrink2(vec2(4.0, 1.0)), 6.0, th.select_line);
            }
        }
        if head > 0.0 {
            let hov = col_at(px).filter(|_| in_head && over && self.drag.is_none() && self.resize.is_none());
            let p = p.with_clip_rect(view.with_max_y(view.min.y + head));
            self.header(&p, core, th, t, &cols, view.with_max_y(view.min.y + head), hov, drop_at);
            if tall {
                let c = Rect::from_min_max(pos2(view.max.x, rect.min.y), pos2(rect.max.x, rect.min.y + head));
                th.fill(ui.painter(), c.with_min_y(c.max.y - 1.0), th.line);
            }
        }
        if !tip.is_empty() && !resp.is_pointer_button_down_on() {
            resp.on_hover_text_at_pointer(tip);
        }
        out
    }

    fn header(&self, p: &egui::Painter, core: &Core, th: &Theme, t: usize, cols: &[Column], r: Rect, hover: Option<usize>, drop: Option<usize>) {
        let tall = tree(t);
        th.fill(p, r, th.bg);
        let big = th.scaled(1.35);
        let (sort, desc) = core.view.sort_of(t);
        for (i, c) in cols.iter().enumerate() {
            let q = Rect::from_min_size(pos2(r.min.x + c.x - self.x, r.min.y), vec2(c.w, r.height()));
            if q.max.x < r.min.x || q.min.x > r.max.x {
                continue;
            }
            let inner = Rect::from_min_max(q.min, q.max - vec2(0.0, 1.0));
            let d = def(c.col);
            let total = core.view.total(t, c.col);
            if tall && d.heat && th.heatmap {
                // Only alarming totals colour the header.
                let f = total.trim_end_matches('%').parse::<f32>().unwrap_or(0.0) / 100.0;
                if f >= 0.8 {
                    th.round(p, inner.shrink(3.0), 7.0, th.heat_color(f.min(1.0)));
                }
            }
            if hover == Some(i) {
                th.round(p, inner.shrink(3.0), 7.0, th.hover);
                // Shows where to drag to resize.
                th.fill(p, Rect::from_min_max(pos2(q.max.x - 1.0, inner.min.y + 8.0), pos2(q.max.x, inner.max.y - 8.0)), mix(th.bg, th.text, 0.25));
            }
            let side = if d.right { Align::Max } else { Align::Min };
            let (a, b) = (q.min.x + 8.0, q.max.x - 8.0);
            let at = |y: f32, h: f32| Rect::from_min_max(pos2(a, y), pos2(b, y + h));
            th.put(p, at(r.max.y - th.fh * 2.5 - 8.0, th.fh * 1.5), side, &total, &big, th.text);
            let title = if c.col == Col::Name && t == USERS { "User" } else { d.title };
            th.put(p, at(r.max.y - th.fh - 8.0, th.fh + 2.0), side, title, &th.font, if sort == c.col { th.section } else { th.dim });
            if sort == c.col {
                let v = vec2(3.5, if desc { -1.8 } else { 1.8 });
                th.chevron(p, pos2(if d.right { q.min.x + 12.0 } else { q.max.x - 14.0 }, r.max.y - th.fh / 2.0 - 7.0), v, Stroke::new(1.4, th.section));
            }
            if let (Some(d), Some((from, _, _))) = (drop.filter(|&d| d == i), self.drag) {
                if d != from {
                    let x = if d > from { q.max.x - 3.0 } else { q.min.x };
                    th.fill(p, Rect::from_min_size(pos2(x, r.min.y), vec2(3.0, r.height())), th.accent);
                }
            }
        }
        th.fill(p, r.with_min_y(r.max.y - 1.0), th.line);
    }

    /// Fit a column to what is on screen.
    fn fit(&self, ui: &Ui, core: &mut Core, th: &Theme, t: usize, c: usize, page: f32) {
        let Some(&(col, _)) = core.view.cols(t).get(c) else { return };
        let p = ui.painter();
        let mut w = th.width(p, def(col).title, &th.font) + 20.0;
        let top = (self.y / th.row) as usize;
        let end = core.view.rows(t).len().min(top + (page / th.row) as usize + 2);
        for i in top..end {
            let r = core.view.rows(t)[i];
            if core.view.flags(t, &r) & F_SECTION == 0 {
                let extra = if c > 0 { 20.0 } else { 68.0 + r.depth as f32 * 20.0 };
                w = w.max(th.width(p, &core.view.text(t, r.src, col), &th.font) + extra);
            }
        }
        core.view.col_resize(t, c, w.ceil() as i32, true);
        ui.ctx().request_repaint();
    }

    fn go(&mut self, core: &mut Core, t: usize, i: usize) {
        if let Some(r) = core.view.rows(t).get(i) {
            self.sel = r.id;
            self.at = Some(i);
            self.follow = true;
        }
    }

    fn keyboard(&mut self, ui: &Ui, core: &mut Core, t: usize, page: usize, out: &mut Out) {
        let n = core.view.rows(t).len() as i64;
        if n == 0 {
            return;
        }
        let cur = current(core, t, self);
        let at = self.at.map_or(-1, |a| a as i64);
        let page = page as i64;
        for (k, to, dir) in [
            (Key::ArrowDown, at + 1, 1),
            (Key::ArrowUp, at - 1, -1),
            (Key::PageDown, at + page, -1),
            (Key::PageUp, at - page, 1),
            (Key::Home, 0, 1),
            (Key::End, n - 1, -1),
        ] {
            if key(ui, k) {
                let mut to = to.clamp(0, n - 1);
                // Section titles cannot be selected.
                while to >= 0 && to < n && self.section(core, t, to as usize) {
                    to += dir;
                }
                if to >= 0 && to < n {
                    self.go(core, t, to as usize);
                }
                return;
            }
        }
        if let Some((r, f)) = cur {
            for (k, on) in [(Key::ArrowRight, true), (Key::ArrowLeft, false)] {
                if !key(ui, k) {
                    continue;
                }
                if f & F_EXPANDABLE != 0 {
                    core.view.expand(t, r.id, on);
                } else if r.depth > 0 && !on {
                    // Jump to the row this one belongs to.
                    let up = (0..at as usize).rev().find(|&i| core.view.rows(t)[i].depth == 0);
                    if let Some(i) = up {
                        self.go(core, t, i);
                    }
                }
            }
            if key(ui, Key::Enter) {
                out.open = true;
            }
            let menu = key(ui, Key::Menu) || ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, Key::F10));
            if menu {
                out.menu = Some(Pos2::ZERO); // placed by the caller
            }
        }
        // Typing jumps to the next row starting with that letter.
        let typed = ui.input(|i| {
            if i.modifiers.alt || i.modifiers.command {
                return None;
            }
            i.events.iter().find_map(|e| match e {
                Event::Text(s) if s.chars().count() == 1 && s.chars().all(char::is_alphanumeric) => Some(s.to_lowercase()),
                _ => None,
            })
        });
        if let Some(c) = typed {
            for k in 1..=n {
                let i = ((at.max(0) + k) % n) as usize;
                let r = core.view.rows(t)[i];
                if !self.section(core, t, i) && core.view.text(t, r.src, Col::Name).to_lowercase().starts_with(&c) {
                    return self.go(core, t, i);
                }
            }
        }
    }

    fn section(&self, core: &mut Core, t: usize, i: usize) -> bool {
        let r = core.view.rows(t)[i];
        core.view.flags(t, &r) & F_SECTION != 0
    }
}
